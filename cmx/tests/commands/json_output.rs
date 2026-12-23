//! What commands print with `--json`.

use crate::world::{
    World, populated, populated_in_home, tracked_lock_entry, versioned_agent, versioned_skill,
};
use cmx::platform::Platform;
use cmx::types::{
    ArtifactKind, CmxConfig, LockEntry, LockFile, LockSource, SetDef, SetState, SetsFile,
};
use serde_json::{Value, json};
use std::path::Path;

fn assert_no_human_placeholders(value: &Value) {
    match value {
        Value::String(s) => assert!(
            !matches!(s.as_str(), "-" | " " | "✅" | "⚠️" | "⛔"),
            "JSON should not contain human placeholder strings: {s}"
        ),
        Value::Array(items) => {
            for item in items {
                assert_no_human_placeholders(item);
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                assert_no_human_placeholders(item);
            }
        }
        _ => {}
    }
}

/// Install a skill in the folder that a project's Hermes skills go in, but below the
/// home folder, and lock it as a local one.
fn add_hermes_style_home_local_skill(world: &World) {
    let config_path = world.config_dir.join("config.json");
    let mut config: CmxConfig = world.read_json(&config_path);
    config.platforms = vec![Platform::Claude, Platform::Hermes];
    world.write_json(&config_path, &config);

    let local_skill_dir = world.home.join(".agents/skills/home-local-skill");
    world.fs.add_file(
        world.source_root.join("home-local-skill/SKILL.md"),
        versioned_skill("Hermes home-local skill", "1.1.0"),
    );
    world.fs.add_file(
        local_skill_dir.join("SKILL.md"),
        versioned_skill("Hermes home-local skill", "1.0.0"),
    );

    let checksum = world.checksum(ArtifactKind::Skill, &local_skill_dir);
    world.write_lock(
        &world.home.join(".context-mixer/cmx-lock-hermes.json"),
        "home-local-skill",
        tracked_lock_entry(ArtifactKind::Skill, "home-local-skill", checksum.clone(), checksum),
    );
}

#[test]
fn list_and_outdated_from_home_do_not_duplicate_global_artifacts_as_local() {
    let world = populated_in_home();
    add_hermes_style_home_local_skill(&world);

    let agent_list = world.run_json(&["agent", "list", "--json"]);
    let agent_artifacts = agent_list["artifacts"].as_array().unwrap();
    assert_eq!(agent_artifacts.len(), 1, "global agent should not be duplicated as local");
    assert_eq!(agent_artifacts[0]["name"], "rust-agent");
    assert_eq!(agent_artifacts[0]["scope"], "global");

    let skill_list = world.run_json(&["skill", "list", "--json"]);
    let skill_artifacts = skill_list["artifacts"].as_array().unwrap();
    assert_eq!(skill_artifacts.len(), 1, "global skill should not be duplicated as local");
    assert_eq!(skill_artifacts[0]["name"], "focus-skill");
    assert_eq!(skill_artifacts[0]["scope"], "global");
    assert!(
        skill_artifacts.iter().all(|artifact| artifact["name"] != "home-local-skill"),
        "HOME cwd must disable Hermes-style local skills entirely: {skill_artifacts:?}"
    );

    let list = world.run_json(&["list", "--json"]);
    let artifacts = list["artifacts"].as_array().unwrap();
    assert_eq!(
        artifacts.len(),
        2,
        "combined list should contain one global agent and one global skill"
    );
    assert!(
        artifacts.iter().all(|artifact| artifact["scope"] == "global"),
        "home cwd must not synthesize local-scope duplicates: {artifacts:?}"
    );

    let outdated = world.run_json(&["outdated", "--json"]);
    let outdated_artifacts = outdated["artifacts"].as_array().unwrap();
    assert_eq!(outdated_artifacts.len(), 1, "outdated should report the global agent once");
    assert_eq!(outdated_artifacts[0]["name"], "rust-agent");
    assert_eq!(outdated_artifacts[0]["scope"], "global");
    assert!(
        outdated_artifacts.iter().all(|artifact| artifact["name"] != "home-local-skill"),
        "HOME cwd must not report Hermes-style local rows in outdated: {outdated_artifacts:?}"
    );

    let hermes_outdated = world.run_json(&["--platform", "hermes", "outdated", "--json"]);
    let hermes_outdated_artifacts = hermes_outdated["artifacts"].as_array().unwrap();
    assert!(
        hermes_outdated_artifacts.iter().all(|artifact| artifact["scope"] != "local"),
        "HOME cwd must suppress outdated Hermes-local rows: {hermes_outdated_artifacts:?}"
    );

    let doctor = world.run_json(&["doctor", "--local", "--all", "--json"]);
    let doctor_artifacts = doctor["artifacts"].as_array().unwrap();
    assert_eq!(
        doctor_artifacts.len(),
        2,
        "doctor should report one global agent and one global skill"
    );
    assert!(
        doctor_artifacts.iter().all(|artifact| artifact["scope"] == "global"),
        "home cwd must not synthesize local-scope duplicates in doctor: {doctor_artifacts:?}"
    );
    assert!(
        doctor_artifacts.iter().all(|artifact| artifact["name"] != "home-local-skill"),
        "HOME cwd must disable Hermes-style local survey rows entirely: {doctor_artifacts:?}"
    );
}

#[test]
fn distinct_project_local_artifacts_still_appear_in_local_scope() {
    let world = populated();
    let local_agent_dir = world.project.join(".claude").join("agents");
    let local_lock_path = world.project.join(".context-mixer").join("cmx-lock.json");
    let local_agent_path = local_agent_dir.join("project-agent.md");
    let source_agent_path = world.source_root.join("agents").join("project-agent.md");

    world.fs.add_file(&source_agent_path, versioned_agent("1.0.0"));
    world.fs.add_file(&local_agent_path, versioned_agent("1.0.0"));

    let local_checksum = world.checksum(ArtifactKind::Agent, &local_agent_path);
    world.write_lock(
        &local_lock_path,
        "project-agent",
        tracked_lock_entry(
            ArtifactKind::Agent,
            "agents/project-agent.md",
            local_checksum.clone(),
            local_checksum,
        ),
    );

    let agent_list = world.run_json(&["agent", "list", "--json"]);
    let agent_artifacts = agent_list["artifacts"].as_array().unwrap();
    assert!(
        agent_artifacts
            .iter()
            .any(|artifact| artifact["name"] == "project-agent" && artifact["scope"] == "local"),
        "distinct project-local agent must remain visible in local scope: {agent_artifacts:?}"
    );

    let local_skill_dir = world.project.join(".agents").join("skills").join("project-skill");
    let local_skill_path = local_skill_dir.join("SKILL.md");
    let source_skill_dir = world.source_root.join("project-skill");
    let source_skill_path = source_skill_dir.join("SKILL.md");

    world
        .fs
        .add_file(&source_skill_path, versioned_skill("Project-local skill", "1.0.0"));
    world
        .fs
        .add_file(&local_skill_path, versioned_skill("Project-local skill", "1.0.0"));

    let local_skill_checksum = world.checksum(ArtifactKind::Skill, &local_skill_dir);
    let mut local_lock: LockFile = world.read_json(&local_lock_path);
    local_lock.packages.insert(
        "project-skill".to_string(),
        tracked_lock_entry(
            ArtifactKind::Skill,
            "project-skill",
            local_skill_checksum.clone(),
            local_skill_checksum,
        ),
    );
    world.write_json(&local_lock_path, &local_lock);

    let skill_list = world.run_json(&["skill", "list", "--json"]);
    let skill_artifacts = skill_list["artifacts"].as_array().unwrap();
    assert!(
        skill_artifacts
            .iter()
            .any(|artifact| artifact["name"] == "project-skill" && artifact["scope"] == "local"),
        "distinct project-local Hermes-style skill must remain visible in local scope: {skill_artifacts:?}"
    );
}

#[test]
fn data_reporting_commands_accept_json_and_emit_expected_fields() {
    let world = populated();

    let before = world.fs.snapshot_files();
    for args in [
        vec!["list", "--json"],
        vec!["list", "--all", "--json"],
        vec!["skill", "list", "--json"],
        vec!["skill", "list", "--all", "--json"],
        vec!["agent", "list", "--json"],
        vec!["agent", "list", "--all", "--json"],
        vec!["outdated", "--json"],
        vec!["search", "focus", "--json"],
        vec!["info", "focus-skill", "--json"],
        vec!["skill", "info", "focus-skill", "--json"],
        vec!["agent", "info", "rust-agent", "--json"],
        vec!["source", "list", "--json"],
        vec!["source", "browse", "guidelines", "--json"],
        vec!["set", "list", "--json"],
        vec!["set", "show", "daily", "--json"],
        vec!["config", "show", "--json"],
        vec!["home", "path", "--json"],
    ] {
        let _ = world.run_json(&args);
        assert_eq!(world.fs.snapshot_files(), before, "{args:?} must only read");
    }

    let list = world.run_json(&["list", "--json"]);
    let list_artifact = list["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|artifact| artifact["name"] == "rust-agent")
        .unwrap();
    assert_eq!(list_artifact["kind"], "agent");
    assert_eq!(list_artifact["scope"], "global");
    assert_eq!(list_artifact["available_version"], "2.0.0");
    assert_eq!(list_artifact["platforms"], json!(["claude"]));
    assert_eq!(list_artifact["status"], "outdated");

    let outdated = world.run_json(&["outdated", "--json"]);
    assert_eq!(outdated["artifacts"][0]["name"], "rust-agent");
    assert_eq!(outdated["artifacts"][0]["status"], "outdated");
    assert_eq!(outdated["artifacts"][0]["locally_modified"], false);

    let search = world.run_json(&["search", "focus", "--json"]);
    assert_eq!(search["query"], "focus");
    assert_eq!(search["results"][0]["version"], "1.5.0");
    assert!(
        search["results"][0]["description"]
            .as_str()
            .unwrap()
            .contains("triaging multiple threads calmly"),
        "search JSON should keep the full description"
    );

    let info = world.run_json(&["info", "focus-skill", "--json"]);
    assert_eq!(info["name"], "focus-skill");
    assert_eq!(info["kind"], "skill");
    assert_eq!(info["scope"], "global");
    assert_eq!(info["version"], "1.5.0");
    assert_eq!(info["source"], "guidelines (focus-skill)");
    assert_eq!(
        info["activation_description"],
        "Use this skill when you need sustained focus during deep work sessions while triaging multiple threads calmly and deliberately."
    );
    assert!(info["summary"].is_null());
    assert_eq!(info["files"][0]["name"], "SKILL.md");

    let agent_info = world.run_json(&["agent", "info", "rust-agent", "--json"]);
    assert_eq!(agent_info["kind"], "agent");
    assert_eq!(agent_info["available_version"], "2.0.0");

    let source_list = world.run_json(&["source", "list", "--json"]);
    assert_eq!(source_list["sources"][0]["name"], "guidelines");
    assert_eq!(source_list["sources"][0]["type"], "local");

    let source_browse = world.run_json(&["source", "browse", "guidelines", "--json"]);
    assert_eq!(source_browse["source"], "guidelines");
    assert_eq!(source_browse["skills"][0]["name"], "focus-skill");
    assert_eq!(source_browse["skills"][0]["files"], json!(["SKILL.md", "notes.md"]));
    assert!(
        source_browse["skills"][0]["description"]
            .as_str()
            .unwrap()
            .contains("triaging multiple threads calmly")
    );

    let set_list = world.run_json(&["set", "list", "--json"]);
    assert_eq!(set_list["scope"], "global");
    assert_eq!(set_list["sets"][0]["name"], "daily");
    assert_eq!(set_list["sets"][0]["state"], "active");

    let set_show = world.run_json(&["set", "show", "daily", "--json"]);
    assert_eq!(set_show["name"], "daily");
    assert_eq!(set_show["description"], "Daily tools");
    assert_eq!(set_show["members"][0]["source"], "guidelines");
    assert_eq!(set_show["members"][0]["installed"], true);

    let config = world.run_json(&["config", "show", "--json"]);
    assert_eq!(config["gateway"], "openai");
    assert_eq!(config["platforms"], json!(["claude", "codex"]));
    assert_eq!(config["platforms_inferred"], false);

    let home = world.run_json(&["home", "path", "--json"]);
    assert_eq!(home["path"], world.config_dir.join("home").display().to_string());
}

#[test]
fn empty_state_json_is_valid_and_machine_readable() {
    let world = World::new();

    let list = world.run_json(&["list", "--json"]);
    assert_eq!(list["artifacts"], json!([]));

    let agent_list = world.run_json(&["agent", "list", "--json"]);
    assert_eq!(agent_list["artifacts"], json!([]));

    let skill_list = world.run_json(&["skill", "list", "--json"]);
    assert_eq!(skill_list["artifacts"], json!([]));

    let outdated = world.run_json(&["outdated", "--json"]);
    assert_eq!(outdated["artifacts"], json!([]));

    let search = world.run_json(&["search", "missing", "--json"]);
    assert_eq!(search["results"], json!([]));

    let source_list = world.run_json(&["source", "list", "--json"]);
    assert_eq!(source_list["sources"], json!([]));

    let empty_source = Path::new("/work/empty-source");
    world.fs.add_dir(empty_source);
    world.register_source("empty", empty_source);

    let source_browse = world.run_json(&["source", "browse", "empty", "--json"]);
    assert_eq!(source_browse["agents"], json!([]));
    assert_eq!(source_browse["skills"], json!([]));

    let set_list = world.run_json(&["set", "list", "--json"]);
    assert_eq!(set_list["sets"], json!([]));

    world.write_json(
        &world.config_dir.join("sets.json"),
        &SetsFile {
            version: 1,
            sets: [(
                "empty-set".to_string(),
                SetDef {
                    description: None,
                    state: SetState::Inactive,
                    members: vec![],
                },
            )]
            .into(),
        },
    );

    let set_show = world.run_json(&["set", "show", "empty-set", "--json"]);
    assert_eq!(set_show["members"], json!([]));

    let config = world.run_json(&["config", "show", "--json"]);
    assert_eq!(config["external"], json!([]));

    let home = world.run_json(&["home", "path", "--json"]);
    assert!(home["path"].as_str().unwrap().ends_with(".config/context-mixer/home"));
}

#[test]
fn init_json_reports_drifted_and_forced_update_statuses() {
    let world = World::new();
    let initial = world.run_json(&["init", "--json"]);
    assert_eq!(initial["targets"][0]["status"], "installed");

    let skill_md = world.home.join(".claude").join("skills").join("cmx").join("SKILL.md");
    world.fs.add_file(
        &skill_md,
        concat!(
            "---\n",
            "description: Locally edited.\n",
            "metadata:\n",
            "  version: \"",
            env!("CARGO_PKG_VERSION"),
            "\"\n",
            "  author: Test\n",
            "---\n",
            "# locally edited\n"
        ),
    );

    let before = world.fs.snapshot_files();
    let skipped = world.run(&["init", "--json"]);
    assert!(!skipped.success, "drift refusal should exit non-zero");
    assert_eq!(world.fs.snapshot_files(), before, "a refusal changes nothing");
    let skipped_json: Value = serde_json::from_str(&skipped.stdout).unwrap();
    assert_eq!(skipped_json["targets"][0]["action"], "drifted_skip");
    assert_eq!(skipped_json["targets"][0]["status"], "skipped_drifted");

    let forced = world.run_json(&["init", "--force", "--json"]);
    assert_eq!(forced["targets"][0]["action"], "update");
    assert_eq!(forced["targets"][0]["status"], "updated");
}

#[test]
fn unversioned_json_uses_null_versions_and_enum_statuses() {
    let world = World::new();
    let source_skill_dir = world.source_root.join("focus-skill");
    let installed_skill_dir = world.home.join(".claude").join("skills").join("focus-skill");

    world.fs.add_file(
        source_skill_dir.join("SKILL.md"),
        concat!(
            "---\n",
            "description: Use this skill when you need focus.\n",
            "---\n",
            "# focus-skill\n",
            "updated source copy\n"
        ),
    );
    world.fs.add_file(
        installed_skill_dir.join("SKILL.md"),
        concat!(
            "---\n",
            "description: Use this skill when you need focus.\n",
            "---\n",
            "# focus-skill\n",
            "installed copy\n"
        ),
    );

    let installed_checksum = world.checksum(ArtifactKind::Skill, &installed_skill_dir);

    world.register_source("guidelines", &world.source_root);
    world.write_lock(
        &world.config_dir.join("cmx-lock.json"),
        "focus-skill",
        LockEntry {
            artifact_type: ArtifactKind::Skill,
            version: None,
            installed_at: "2026-07-05T00:00:00Z".to_string(),
            source: LockSource {
                repo: "guidelines".to_string(),
                path: "focus-skill".to_string(),
            },
            source_checksum: installed_checksum.clone(),
            installed_checksum,
        },
    );

    let list = world.run_json(&["skill", "list", "--json"]);
    let list_artifact = &list["artifacts"][0];
    assert!(list_artifact["installed_version"].is_null());
    assert!(list_artifact["available_version"].is_null());
    assert_eq!(list_artifact["status"], "unversioned");

    let outdated = world.run_json(&["outdated", "--json"]);
    let outdated_artifact = &outdated["artifacts"][0];
    assert!(outdated_artifact["installed_version"].is_null());
    assert!(outdated_artifact["available_version"].is_null());
    assert_eq!(outdated_artifact["status"], "outdated");

    let search = world.run_json(&["search", "focus", "--json"]);
    assert!(search["results"][0]["version"].is_null());

    assert_no_human_placeholders(&list);
    assert_no_human_placeholders(&outdated);
    assert_no_human_placeholders(&search);
}

#[test]
fn skill_info_prefers_the_copy_of_the_chosen_platform() {
    let world = populated();
    let claude_skill_dir = world.home.join(".claude").join("skills").join("shared-skill");
    let codex_skill_dir = world.home.join(".agents").join("skills").join("shared-skill");

    world.fs.add_file(
        claude_skill_dir.join("SKILL.md"),
        concat!("---\n", "description: Claude copy.\n", "---\n", "# shared-skill\n"),
    );
    world.fs.add_file(
        codex_skill_dir.join("SKILL.md"),
        concat!("---\n", "description: Codex copy.\n", "---\n", "# shared-skill\n"),
    );

    let default_info = world.run_json(&["skill", "info", "shared-skill", "--json"]);
    assert_eq!(default_info["activation_description"], "Claude copy.");
    assert!(
        default_info["path"].as_str().unwrap().contains("/.claude/skills/shared-skill"),
        "default lookup should prefer the default active platform"
    );

    let info = world.run_json(&[
        "skill",
        "info",
        "shared-skill",
        "--json",
        "--platform",
        "codex",
    ]);
    assert_eq!(info["name"], "shared-skill");
    assert_eq!(info["kind"], "skill");
    assert_eq!(info["activation_description"], "Codex copy.");
    assert!(
        info["path"].as_str().unwrap().contains("/.agents/skills/shared-skill"),
        "--platform codex should change the preferred copy"
    );
}
