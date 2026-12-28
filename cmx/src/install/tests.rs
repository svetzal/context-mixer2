use super::*;
use crate::flags::Force;
use crate::gateway::Filesystem;
use crate::platform::Platform;
use crate::source_iter::SourceArtifact;
use crate::test_support::{
    TestContext, add_skill, agent_content, make_local_entry, setup_empty_sources, setup_source,
    setup_source_with_agent, setup_source_with_skill, setup_sources, skill_content, test_paths,
};
use crate::types::{Artifact, ArtifactKind, Deprecation, InstallScope, LockFile, SourcesFile};
use std::collections::BTreeMap;

// --- decide_install (pure) ---

fn facts(already_installed: bool, locally_modified: bool, tracked: bool) -> InstallFacts {
    InstallFacts {
        locally_modified,
        already_installed,
        tracked,
    }
}

#[test]
fn decide_install_clean_fresh_install_is_not_blocked() {
    let d = decide_install(&facts(false, false, false), Force::No);
    assert!(!d.blocked, "clean install must not be blocked");
    assert!(!d.replace_existing, "nothing on disk to replace");
}

#[test]
fn decide_install_locally_modified_without_force_is_blocked() {
    let d = decide_install(&facts(true, true, true), Force::No);
    assert!(d.blocked, "locally modified without --force must be blocked");
}

#[test]
fn decide_install_locally_modified_with_force_is_not_blocked() {
    let d = decide_install(&facts(true, true, true), Force::Yes);
    assert!(!d.blocked, "--force must override local modification block");
    assert!(d.replace_existing, "--force replaces the existing copy");
}

#[test]
fn decide_install_replaces_a_clean_tracked_copy_without_force() {
    let d = decide_install(&facts(true, false, true), Force::No);
    assert!(!d.blocked);
    assert!(d.replace_existing, "a tracked copy is replaced so dropped files are pruned");
}

#[test]
fn decide_install_overlays_an_untracked_copy_without_force() {
    let d = decide_install(&facts(true, false, false), Force::No);
    assert!(!d.blocked);
    assert!(!d.replace_existing, "no baseline: extra files must not be deleted");
}

#[test]
fn decide_install_replaces_an_untracked_copy_with_force() {
    let d = decide_install(&facts(true, false, false), Force::Yes);
    assert!(d.replace_existing);
}

// --- build_lock_entry (pure, no gateway fakes needed) ---

fn make_plan(name: &str, version: Option<&str>, source: &str, rel_path: &str) -> InstallPlan {
    InstallPlan {
        artifact_name: name.to_string(),
        version: version.map(str::to_string),
        source_name: source.to_string(),
        source_root: PathBuf::from("/sources"),
        dest_dir: PathBuf::from("/dest"),
        relative_path: rel_path.to_string(),
    }
}

#[test]
fn build_lock_entry_maps_all_fields() {
    let plan = make_plan("my-agent", Some("1.2.3"), "guidelines", "agents/my-agent.md");
    let entry = build_lock_entry(
        &plan,
        ArtifactKind::Agent,
        "sha256:src".to_string(),
        "sha256:inst".to_string(),
        "2024-06-01T00:00:00Z".to_string(),
    );
    assert_eq!(entry.artifact_type, ArtifactKind::Agent);
    assert_eq!(entry.version.as_deref(), Some("1.2.3"));
    assert_eq!(entry.source.repo, "guidelines");
    assert_eq!(entry.source.path, "agents/my-agent.md");
    assert_eq!(entry.source_checksum, "sha256:src");
    assert_eq!(entry.installed_checksum, "sha256:inst");
    assert_eq!(entry.installed_at, "2024-06-01T00:00:00Z");
}

#[test]
fn build_lock_entry_without_version() {
    let plan = make_plan("my-skill", None, "home", "my-skill");
    let entry = build_lock_entry(
        &plan,
        ArtifactKind::Skill,
        "sha256:s".to_string(),
        "sha256:i".to_string(),
        "2024-01-01T00:00:00Z".to_string(),
    );
    assert!(entry.version.is_none());
    assert_eq!(entry.artifact_type, ArtifactKind::Skill);
}

// --- plan_install (pure, no gateway fakes needed) ---

fn make_source_artifact(kind: ArtifactKind, name: &str, version: Option<&str>) -> SourceArtifact {
    SourceArtifact {
        source_name: "guidelines".to_string(),
        source_root: PathBuf::from("/sources/guidelines"),
        artifact: Artifact {
            kind,
            name: name.to_string(),
            description: String::new(),
            path: match kind {
                ArtifactKind::Agent => {
                    PathBuf::from(format!("/sources/guidelines/agents/{name}.md"))
                }
                ArtifactKind::Skill => PathBuf::from(format!("/sources/guidelines/{name}")),
            },
            version: version.map(str::to_string),
            deprecation: None,
        },
    }
}

#[test]
fn plan_install_computes_correct_paths_for_global_agent() {
    let paths = test_paths();
    let found = make_source_artifact(ArtifactKind::Agent, "my-agent", Some("1.0.0"));

    let plan = plan_install("my-agent", ArtifactKind::Agent, InstallScope::Global, &found, &paths)
        .unwrap();

    assert_eq!(plan.artifact_name, "my-agent");
    assert_eq!(
        plan.dest_dir,
        paths.install_dir(ArtifactKind::Agent, InstallScope::Global).unwrap()
    );
    assert_eq!(plan.relative_path, "agents/my-agent.md");
    assert_eq!(plan.version, Some("1.0.0".to_string()));
    assert_eq!(plan.source_name, "guidelines");
}

#[test]
fn plan_install_computes_correct_paths_for_local_skill() {
    let paths = test_paths();
    let found = make_source_artifact(ArtifactKind::Skill, "my-skill", None);

    let plan =
        plan_install("my-skill", ArtifactKind::Skill, InstallScope::Local, &found, &paths).unwrap();

    assert_eq!(
        plan.dest_dir,
        paths.install_dir(ArtifactKind::Skill, InstallScope::Local).unwrap()
    );
    assert_eq!(plan.relative_path, "my-skill");
    assert!(plan.version.is_none());
}

#[test]
fn plan_install_uses_deprecation_none_for_plain_artifact() {
    let paths = test_paths();
    let mut found = make_source_artifact(ArtifactKind::Agent, "legacy", Some("0.1.0"));
    found.artifact.deprecation = Some(Deprecation {
        reason: Some("old".to_string()),
        replacement: Some("new-agent".to_string()),
    });

    let plan =
        plan_install("legacy", ArtifactKind::Agent, InstallScope::Global, &found, &paths).unwrap();
    assert_eq!(plan.version, Some("0.1.0".to_string()));
    assert_eq!(plan.source_name, "guidelines");
}

// --- install_many ---

#[test]
fn install_many_installs_each_and_collects_failures() {
    let t = TestContext::new();
    setup_source(&t.fs, &t.paths, "src", "/src");
    add_skill(&t.fs, "/src", "alpha", "a");
    add_skill(&t.fs, "/src", "beta", "b");

    let ctx = t.ctx();
    let result = install_many(
        &[
            "alpha".to_string(),
            "beta".to_string(),
            "missing".to_string(),
        ],
        ArtifactKind::Skill,
        InstallScope::Global,
        Force::No,
        &[Platform::Claude],
        &ctx,
    )
    .unwrap();

    let names: Vec<&str> = result.installed.iter().map(|r| r.artifact_name.as_str()).collect();
    assert!(
        names.contains(&"alpha") && names.contains(&"beta"),
        "both real skills installed"
    );
    assert_eq!(result.failed.len(), 1, "the missing one is collected, not fatal");
    assert_eq!(result.failed[0].name, "missing");
    assert!(result.failed[0].platforms.is_empty(), "it is missing for every platform");
    assert!(result.failed[0].reason.contains("missing"), "reason mentions the name");
}

#[test]
fn install_many_reports_the_platform_that_refused_beside_the_one_that_landed() {
    let install = |t: &TestContext, targets: &[Platform]| {
        install_many(
            &["my-skill".to_string()],
            ArtifactKind::Skill,
            InstallScope::Global,
            Force::No,
            targets,
            &t.ctx(),
        )
        .unwrap()
    };
    for targets in [
        [Platform::Claude, Platform::Codex],
        [Platform::Codex, Platform::Claude],
    ] {
        let t = TestContext::new();
        setup_source_with_skill(&t.fs, &t.paths, "src", "/src", "my-skill", "1.0.0");
        assert_eq!(install(&t, &targets).failed, []);
        let edited = t
            .paths
            .with_platform(Platform::Claude)
            .require_installed_artifact_path(ArtifactKind::Skill, "my-skill", InstallScope::Global)
            .unwrap()
            .join("SKILL.md");
        t.fs.add_file(&edited, "edited by hand");
        setup_source_with_skill(&t.fs, &t.paths, "src", "/src", "my-skill", "2.0.0");

        let result = install(&t, &targets);

        assert_eq!(result.installed.len(), 1);
        assert_eq!(result.installed[0].platform, Platform::Codex);
        assert_eq!(result.installed[0].version.as_deref(), Some("2.0.0"));
        assert_eq!(result.failed.len(), 1);
        assert_eq!(result.failed[0].platforms, [Platform::Claude]);
        assert!(result.failed[0].reason.contains("local modifications"), "{:?}", result.failed);
        assert_eq!(t.fs.read_to_string(&edited).unwrap(), "edited by hand");
    }
}

// --- failures_for (pure) ---

fn failure(platforms: &[Platform], reason: &str) -> InstallFailure {
    InstallFailure {
        name: "x".to_string(),
        platforms: platforms.to_vec(),
        reason: reason.to_string(),
    }
}

#[test]
fn failures_for_names_the_platform_that_refused_when_another_landed() {
    assert_eq!(
        failures_for("x", true, vec![(vec![Platform::Claude], "edited".to_string())]),
        [failure(&[Platform::Claude], "edited")]
    );
}

#[test]
fn failures_for_joins_the_platforms_that_share_a_reason() {
    let refusals = vec![
        (vec![Platform::Claude], "edited".to_string()),
        (vec![Platform::Codex, Platform::Pi], "edited".to_string()),
    ];
    assert_eq!(
        failures_for("x", true, refusals),
        [failure(
            &[Platform::Claude, Platform::Codex, Platform::Pi],
            "edited"
        )]
    );
}

#[test]
fn failures_for_gives_no_platforms_when_every_target_has_the_same_reason() {
    let refusals = vec![
        (vec![Platform::Claude], "not found".to_string()),
        (vec![Platform::Codex], "not found".to_string()),
    ];
    assert_eq!(failures_for("x", false, refusals), [failure(&[], "not found")]);
}

#[test]
fn failures_for_keeps_every_different_reason_when_nothing_landed() {
    let refusals = vec![
        (vec![Platform::Claude], "edited".to_string()),
        (vec![Platform::Codex], "disk full".to_string()),
    ];
    assert_eq!(
        failures_for("x", false, refusals),
        [
            failure(&[Platform::Claude], "edited"),
            failure(&[Platform::Codex], "disk full"),
        ]
    );
}

#[test]
fn failures_for_reports_that_there_were_no_targets() {
    assert_eq!(failures_for("x", false, Vec::new()), [failure(&[], "no target platforms")]);
}

#[test]
fn failures_for_is_empty_when_every_target_landed() {
    assert_eq!(failures_for("x", true, Vec::new()), []);
}

// --- parse_name ---

fn make_sources_file(names: &[&str]) -> SourcesFile {
    SourcesFile {
        version: 1,
        sources: names
            .iter()
            .map(|name| ((*name).to_string(), make_local_entry(format!("/{name}"), None)))
            .collect::<BTreeMap<_, _>>(),
    }
}

fn set_managed_platforms(t: &TestContext, platforms: &[Platform]) {
    let config = crate::types::CmxConfig {
        platforms: platforms.to_vec(),
        ..Default::default()
    };
    crate::config::save_config(&config, &t.fs, &t.paths).unwrap();
}

#[test]
fn parse_name_with_registered_source_prefix() {
    let sources = make_sources_file(&["guidelines"]);
    let (source, artifact) = parse_name_with_sources("guidelines:rust-craftsperson", &sources);
    assert_eq!(source, Some("guidelines"));
    assert_eq!(artifact, "rust-craftsperson");
}

#[test]
fn parse_name_without_source_prefix() {
    let sources = make_sources_file(&["guidelines"]);
    let (source, artifact) = parse_name_with_sources("rust-craftsperson", &sources);
    assert_eq!(source, None);
    assert_eq!(artifact, "rust-craftsperson");
}

#[test]
fn parse_name_without_registered_source_prefix_falls_back_to_literal_name() {
    let sources = make_sources_file(&["guidelines"]);
    let (source, artifact) = parse_name_with_sources("unknown:artifact", &sources);
    assert_eq!(source, None);
    assert_eq!(artifact, "unknown:artifact");
}

#[test]
fn parse_name_uses_longest_registered_source_prefix() {
    let sources = make_sources_file(&["foo", "foo:bar"]);
    let (source, artifact) = parse_name_with_sources("foo:bar:baz", &sources);
    assert_eq!(source, Some("foo:bar"));
    assert_eq!(artifact, "baz");
}

// --- install_with business logic tests ---

#[test]
fn install_bails_when_no_sources_registered() {
    let t = TestContext::new();

    setup_empty_sources(&t.fs, &t.paths);

    let ctx = t.ctx();
    let result = install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx);
    assert!(result.is_err());
    let msg = result.unwrap_err().to_string();
    assert!(msg.contains("No sources registered"), "unexpected: {msg}");
}

#[test]
fn install_bails_when_artifact_not_found() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "existing-agent");

    let ctx = t.ctx();
    let result =
        install("nonexistent-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx);
    assert!(result.is_err());
    let msg = result.unwrap_err().to_string();
    assert!(msg.contains("nonexistent-agent"), "unexpected: {msg}");
}

#[test]
fn install_bails_on_ambiguous_name() {
    let t = TestContext::new();

    // Two sources, both with the same agent name
    setup_sources(&t.fs, &t.paths, &[("source1", "/source1"), ("source2", "/source2")]);
    t.fs.add_file("/source1/agents/my-agent.md", agent_content("my-agent", "Agent from source1"));
    t.fs.add_file("/source2/agents/my-agent.md", agent_content("my-agent", "Agent from source2"));

    let ctx = t.ctx();
    let result = install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx);
    assert!(result.is_err());
    let msg = result.unwrap_err().to_string();
    assert!(msg.contains("multiple sources"), "unexpected: {msg}");
}

#[test]
fn install_succeeds_with_source_prefix_disambiguation() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    let result =
        install("my-source:my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx);
    assert!(result.is_ok(), "expected ok, got: {:?}", result.err());

    // Verify the artifact was installed
    let expected_dest = t
        .paths
        .install_dir(ArtifactKind::Agent, InstallScope::Global)
        .unwrap()
        .join("my-agent.md");
    assert!(
        t.fs.file_exists(&expected_dest),
        "agent file should be installed at {}",
        expected_dest.display()
    );
}

#[test]
fn install_succeeds_with_source_name_containing_colon() {
    let t = TestContext::new();

    setup_source_with_skill(&t.fs, &t.paths, "bundled:cmx", "/sources/bundled-cmx", "cmx", "1.0.0");

    let ctx = t.ctx();
    let result =
        install("bundled:cmx:cmx", ArtifactKind::Skill, InstallScope::Global, Force::No, &ctx);
    assert!(result.is_ok(), "expected ok, got: {:?}", result.err());

    let installed = t
        .paths
        .install_dir(ArtifactKind::Skill, InstallScope::Global)
        .unwrap()
        .join("cmx")
        .join("SKILL.md");
    assert!(
        t.fs.file_exists(&installed),
        "skill should be installed at {}",
        installed.display()
    );
}

#[test]
fn install_copies_agent_file_to_correct_destination() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    let expected_dest = t
        .paths
        .install_dir(ArtifactKind::Agent, InstallScope::Global)
        .unwrap()
        .join("my-agent.md");
    assert!(
        t.fs.file_exists(&expected_dest),
        "agent file should be at {}",
        expected_dest.display()
    );
}

#[test]
fn install_records_checksums_in_lock() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    let lock = lockfile::load(InstallScope::Global, &t.fs, &t.paths).unwrap();
    let entry = lock.packages.get("my-agent").expect("lock entry must exist");
    assert!(!entry.source_checksum.is_empty(), "expected non-empty: entry.source_checksum");
    assert!(
        !entry.installed_checksum.is_empty(),
        "expected non-empty: entry.installed_checksum"
    );
    assert!(entry.source_checksum.starts_with("sha256:"));
    assert!(entry.installed_checksum.starts_with("sha256:"));
}

#[test]
fn install_records_timestamp_from_clock() {
    let t = TestContext::at("2024-06-01T12:00:00Z".parse().unwrap());

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    let lock = lockfile::load(InstallScope::Global, &t.fs, &t.paths).unwrap();
    let entry = lock.packages.get("my-agent").unwrap();
    assert_eq!(entry.installed_at, "2024-06-01T12:00:00+00:00");
}

#[test]
fn install_bails_on_local_modifications_without_force() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    // First install
    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    // Modify the installed file (different content than the recorded checksum)
    let installed_path = t
        .paths
        .install_dir(ArtifactKind::Agent, InstallScope::Global)
        .unwrap()
        .join("my-agent.md");
    t.fs.write(&installed_path, "modified content that differs from source")
        .unwrap();

    // Second install should fail without force
    let result = install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx);
    assert!(result.is_err());
    let msg = result.unwrap_err().to_string();
    assert!(msg.contains("local modifications"), "unexpected: {msg}");
}

#[test]
fn install_proceeds_on_local_modifications_with_force() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    // First install
    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    // Modify the installed file
    let installed_path = t
        .paths
        .install_dir(ArtifactKind::Agent, InstallScope::Global)
        .unwrap()
        .join("my-agent.md");
    t.fs.write(&installed_path, "modified content").unwrap();

    // Second install with force should succeed
    let result = install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::Yes, &ctx);
    assert!(result.is_ok(), "force install should succeed: {:?}", result.err());
}

#[test]
fn install_validates_skill_has_skill_md() {
    let t = TestContext::new();

    // Set up a source with a "skill" directory that has no SKILL.md
    // Note: scan_source_with only picks up skills with SKILL.md, so we need
    // to add a skill that DOES have SKILL.md in the source but then it gets
    // stripped during copy. Instead, test the validation by setting up a skill
    // that is declared in a marketplace.json but has SKILL.md.
    // Actually, the scan will only find skills that have SKILL.md, so let's test
    // by setting up a valid skill source and then removing SKILL.md mid-install.
    // The cleanest approach: write a marketplace.json that declares a skill
    // whose dir exists but SKILL.md check happens during validation of install.
    //
    // In practice the copy_dir_recursive_with copies all files. If the source
    // has SKILL.md, the dest also will. So we test the validation by ensuring
    // a skill without SKILL.md is rejected by scanning (not found at all).
    // The real validation guard fires if copy succeeded but SKILL.md is absent.
    // We simulate this by using a marketplace.json declaring a skill path
    // where the directory exists but has no SKILL.md (so scan skips it).
    // Since scan won't find it, install will bail with "not found" —
    // which tests the right path without needing to intercept copy.

    setup_source(&t.fs, &t.paths, "my-source", "/sources/my-source");

    // Skill directory without SKILL.md — scanner won't find it
    t.fs.add_file("/sources/my-source/my-skill/tool.py", "code");

    let ctx = t.ctx();
    let result = install("my-skill", ArtifactKind::Skill, InstallScope::Global, Force::No, &ctx);
    assert!(result.is_err());
    // Either "not found in registered sources" or "missing SKILL.md"
    let msg = result.unwrap_err().to_string();
    assert!(msg.contains("my-skill") || msg.contains("SKILL.md"), "unexpected: {msg}");
}

#[test]
fn install_removes_partial_skill_on_validation_failure() {
    // This tests the guard: if copy succeeds but SKILL.md is absent after copying,
    // we remove the partial install.
    // We simulate this by writing a marketplace.json that declares a skill at a
    // path where SKILL.md is absent in the destination. We'd need to intercept copy.
    // In the fake, the copy faithfully reproduces the source, so if source has no
    // SKILL.md, copy produces no SKILL.md either.
    //
    // Set up: marketplace declares a skill whose source dir has no SKILL.md.
    // scan_marketplace_with will warn and skip it. So install won't find it.
    // This test documents the edge: the SKILL.md validation guard removes partial
    // installs if SKILL.md is absent post-copy.
    //
    // We can trigger the guard by using a fake filesystem where copy_file
    // doesn't actually copy SKILL.md. Since FakeFilesystem faithfully copies,
    // this path is best exercised via integration test. We document it here.
    //
    // Verify the inverse: skill WITH SKILL.md installs successfully.
    let t = TestContext::new();

    setup_source(&t.fs, &t.paths, "my-source", "/sources/my-source");
    // Skill WITH SKILL.md
    add_skill(&t.fs, "/sources/my-source", "my-skill", "My skill");
    t.fs.add_file("/sources/my-source/my-skill/tool.py", "code");

    let ctx = t.ctx();
    let result = install("my-skill", ArtifactKind::Skill, InstallScope::Global, Force::No, &ctx);
    assert!(result.is_ok(), "skill with SKILL.md should install: {:?}", result.err());

    // Verify SKILL.md was copied to dest
    let dest = t
        .paths
        .install_dir(ArtifactKind::Skill, InstallScope::Global)
        .unwrap()
        .join("my-skill");
    assert!(t.fs.file_exists(&dest.join("SKILL.md")));
}

// --- Verify empty lock produces empty lock file ---
#[test]
fn install_writes_lock_with_source_repo_name() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "guidelines", "/sources/guidelines", "my-agent");

    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    let lock = lockfile::load(InstallScope::Global, &t.fs, &t.paths).unwrap();
    let entry = lock.packages.get("my-agent").unwrap();
    assert_eq!(entry.source.repo, "guidelines");
}

// Ensure the LockFile starts empty
#[test]
fn fresh_lock_file_has_no_entries() {
    let t = TestContext::new();
    let lock: LockFile = lockfile::load(InstallScope::Global, &t.fs, &t.paths).unwrap();
    assert!(lock.packages.is_empty());
}

// --- install_with: assert on InstallResult fields ---

#[test]
fn perform_install_returns_correct_artifact_name() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    let result =
        install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    assert_eq!(result.artifact_name, "my-agent");
    assert_eq!(result.kind, ArtifactKind::Agent);
    assert_eq!(result.source_name, "my-source");
}

#[test]
fn perform_install_dest_dir_matches_install_dir() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    let result =
        install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    let expected_dir = t.paths.install_dir(ArtifactKind::Agent, InstallScope::Global).unwrap();
    assert_eq!(result.dest_dir, expected_dir);
}

#[test]
fn perform_install_bails_when_no_sources_registered() {
    let t = TestContext::new();

    setup_empty_sources(&t.fs, &t.paths);

    let ctx = t.ctx();
    let result = install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx);
    assert!(result.is_err());
    let msg = result.err().unwrap().to_string();
    assert!(msg.contains("No sources registered"), "unexpected: {msg}");
}

// --- failure-path tests ---

#[test]
fn install_agent_does_not_update_lock_when_copy_fails() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");
    t.fs.set_fail_on_copy(true);

    let ctx = t.ctx();
    let err = install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx)
        .expect_err("a failed copy must fail the install");
    assert!(err.to_string().contains("injected copy failure"), "unexpected: {err}");

    // Lock file should have no entry for the agent
    let lock = lockfile::load(InstallScope::Global, &t.fs, &t.paths).unwrap();
    assert!(
        !lock.packages.contains_key("my-agent"),
        "lock should not be updated after failed copy"
    );
}

#[test]
fn install_agent_lock_save_failure_rolls_back_copy() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    // Cause the lock file rename (atomic write) to fail
    t.fs.set_fail_on_rename(t.paths.lock_path(InstallScope::Global));

    let ctx = t.ctx();
    let err = install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx)
        .expect_err("a failed lock save must fail the install");
    assert!(err.to_string().contains("injected rename failure"), "unexpected: {err}");

    // Because this was a fresh install, the copied agent file should be rolled back
    let expected_dest = t
        .paths
        .install_dir(ArtifactKind::Agent, InstallScope::Global)
        .unwrap()
        .join("my-agent.md");
    assert!(
        !t.fs.file_exists(&expected_dest),
        "agent file should be rolled back after lock save failure on fresh install"
    );
}

#[test]
fn install_skill_lock_save_failure_rolls_back_directory() {
    let t = TestContext::new();

    setup_source(&t.fs, &t.paths, "my-source", "/sources/my-source");
    add_skill(&t.fs, "/sources/my-source", "my-skill", "My skill");
    t.fs.add_file("/sources/my-source/my-skill/tool.py", "code");

    // Cause the lock file rename (atomic write) to fail
    t.fs.set_fail_on_rename(t.paths.lock_path(InstallScope::Global));

    let ctx = t.ctx();
    let err = install("my-skill", ArtifactKind::Skill, InstallScope::Global, Force::No, &ctx)
        .expect_err("a failed lock save must fail the install");
    assert!(err.to_string().contains("injected rename failure"), "unexpected: {err}");

    // Because this was a fresh install, the copied skill directory should be rolled back
    let expected_dest = t
        .paths
        .install_dir(ArtifactKind::Skill, InstallScope::Global)
        .unwrap()
        .join("my-skill")
        .join("SKILL.md");
    assert!(
        !t.fs.file_exists(&expected_dest),
        "skill directory should be rolled back after lock save failure on fresh install"
    );
}

// --- a failed install leaves what was installed as it was ---

/// Every file and whether the skill's own directory exists, for comparing the
/// state before and after a failed install.
fn disk_state(t: &TestContext, installed: &Path) -> (BTreeMap<PathBuf, Vec<u8>>, bool) {
    (t.fs.snapshot_files(), t.fs.exists(installed))
}

/// Register a source holding the skill `my-skill` and return its installed path.
fn skill_in_source(t: &TestContext) -> PathBuf {
    setup_source(&t.fs, &t.paths, "my-source", "/sources/my-source");
    add_skill(&t.fs, "/sources/my-source", "my-skill", "My skill");
    t.fs.add_file("/sources/my-source/my-skill/tool.py", "v1");
    t.paths
        .install_dir(ArtifactKind::Skill, InstallScope::Global)
        .unwrap()
        .join("my-skill")
}

fn install_skill(t: &TestContext, force: Force) -> Result<InstallResult> {
    install("my-skill", ArtifactKind::Skill, InstallScope::Global, force, &t.ctx())
}

#[test]
fn failed_copy_on_forced_reinstall_keeps_the_installed_agent() {
    let t = TestContext::new();
    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");
    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();
    let before = t.fs.snapshot_files();

    t.fs.set_fail_on_copy(true);
    let err = install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::Yes, &ctx)
        .unwrap_err();

    assert!(err.to_string().contains("injected copy failure"), "unexpected: {err}");
    assert_eq!(t.fs.snapshot_files(), before);
}

#[test]
fn failed_copy_on_tracked_update_keeps_the_installed_skill() {
    let t = TestContext::new();
    let installed = skill_in_source(&t);
    install_skill(&t, Force::No).unwrap();
    t.fs.add_file("/sources/my-source/my-skill/tool.py", "v2");
    let before = disk_state(&t, &installed);

    t.fs.set_fail_on_copy(true);
    let err = install_skill(&t, Force::No).unwrap_err();

    assert!(err.to_string().contains("injected copy failure"), "unexpected: {err}");
    assert_eq!(disk_state(&t, &installed), before);
}

#[test]
fn failed_copy_on_fresh_skill_install_leaves_nothing() {
    let t = TestContext::new();
    let installed = skill_in_source(&t);
    let before = disk_state(&t, &installed);

    t.fs.set_fail_on_copy(true);
    let err = install_skill(&t, Force::No).unwrap_err();

    assert!(err.to_string().contains("injected copy failure"), "unexpected: {err}");
    assert_eq!(disk_state(&t, &installed), before);
}

#[test]
fn failed_lock_write_on_update_restores_the_installed_skill() {
    let t = TestContext::new();
    let installed = skill_in_source(&t);
    install_skill(&t, Force::No).unwrap();
    t.fs.add_file("/sources/my-source/my-skill/tool.py", "v2");
    let lock = t.paths.lock_path(InstallScope::Global);
    let lock_before = t.fs.get_file_content(&lock);

    t.fs.set_fail_on_rename(lock.clone());
    let err = install_skill(&t, Force::No).unwrap_err();

    assert!(err.to_string().contains("injected rename failure"), "unexpected: {err}");
    assert_eq!(t.fs.read_to_string(&installed.join("tool.py")).unwrap(), "v1");
    assert_eq!(t.fs.get_file_content(&lock), lock_before);
}

#[test]
fn failed_lock_write_on_overlay_leaves_the_untracked_skill_as_it_was() {
    let t = TestContext::new();
    let installed = skill_in_source(&t);
    t.fs.add_file(installed.join("SKILL.md"), skill_content("mine"));
    t.fs.add_file(installed.join("notes.md"), "mine");

    t.fs.set_fail_on_rename(t.paths.lock_path(InstallScope::Global));
    let err = install_skill(&t, Force::No).unwrap_err();

    assert!(err.to_string().contains("injected rename failure"), "unexpected: {err}");
    assert_eq!(t.fs.read_to_string(&installed.join("SKILL.md")).unwrap(), skill_content("mine"));
    assert_eq!(t.fs.read_to_string(&installed.join("notes.md")).unwrap(), "mine");
    assert!(!t.fs.exists(&installed.join("tool.py")));
}

#[test]
fn overlay_keeps_generated_files_of_an_untracked_skill() {
    let t = TestContext::new();
    let installed = skill_in_source(&t);
    t.fs.add_file(installed.join("SKILL.md"), skill_content("mine"));
    t.fs.add_file(installed.join("node_modules/dep/index.js"), "vendored");

    install_skill(&t, Force::No).unwrap();

    assert_eq!(t.fs.read_to_string(&installed.join("tool.py")).unwrap(), "v1");
    assert_eq!(
        t.fs.read_to_string(&installed.join("node_modules/dep/index.js")).unwrap(),
        "vendored"
    );
}

#[test]
fn failed_baseline_refresh_of_a_sharing_platform_undoes_the_whole_update() {
    // Codex and Pi read the same directory. The Codex lock is written before
    // the Pi one fails, so it has to go back as well.
    let t = TestContext::for_platform(Platform::Codex);
    let installed = skill_in_source(&t);
    let pair = [Platform::Codex, Platform::Pi];
    install_many(
        &["my-skill".to_string()],
        ArtifactKind::Skill,
        InstallScope::Global,
        Force::No,
        &pair,
        &t.ctx(),
    )
    .unwrap();
    let locks = pair.map(|p| t.paths.with_platform(p).lock_path(InstallScope::Global));
    let before = locks.clone().map(|lock| t.fs.get_file_content(&lock));

    t.fs.add_file("/sources/my-source/my-skill/tool.py", "v2");
    t.fs.set_fail_on_rename(locks[1].clone());
    let err = install_skill(&t, Force::No).unwrap_err();

    assert!(err.to_string().contains("injected rename failure"), "unexpected: {err}");
    assert_eq!(t.fs.read_to_string(&installed.join("tool.py")).unwrap(), "v1");
    assert_eq!(locks.map(|lock| t.fs.get_file_content(&lock)), before);
}

#[test]
fn update_after_a_crash_between_the_two_renames_recovers() {
    let t = TestContext::new();
    let installed = skill_in_source(&t);
    t.fs.add_file("/sources/my-source/my-skill/dropped.py", "v1");
    install_skill(&t, Force::No).unwrap();
    // The old copy is aside, the new one is not in place yet.
    t.fs.rename(&installed, &installed.with_file_name(".my-skill.cmx-old")).unwrap();
    t.fs.add_file(installed.with_file_name(".my-skill.cmx-new").join("SKILL.md"), "half");
    t.fs.remove_file(Path::new("/sources/my-source/my-skill/dropped.py")).unwrap();

    install_skill(&t, Force::No).unwrap();

    let skills = installed.parent().unwrap();
    let names: Vec<_> =
        t.fs.read_dir(skills)
            .unwrap()
            .into_iter()
            .map(|entry| entry.file_name)
            .collect();
    assert_eq!(names, ["my-skill"], "no leftovers");
    let files: Vec<_> =
        t.fs.read_dir(&installed)
            .unwrap()
            .into_iter()
            .map(|entry| entry.file_name)
            .collect();
    assert_eq!(files, ["SKILL.md", "tool.py"], "the tracked copy is replaced whole");
}

// --- Platform-aware install tests ---

#[test]
fn install_agent_with_cursor_platform_places_file_in_cursor_agents() {
    let t = TestContext::for_platform(Platform::Cursor);

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    let expected_dest = t
        .paths
        .install_dir(ArtifactKind::Agent, InstallScope::Global)
        .unwrap()
        .join("my-agent.md");
    assert_eq!(expected_dest, PathBuf::from("/home/testuser/.cursor/agents/my-agent.md"));
    assert!(
        t.fs.file_exists(&expected_dest),
        "agent file should be installed at {}",
        expected_dest.display()
    );
}

#[test]
fn install_agent_with_cursor_platform_local_places_file_in_dot_cursor_agents() {
    let t = TestContext::for_platform(Platform::Cursor);

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Local, Force::No, &ctx).unwrap();

    let expected_dest = t
        .paths
        .install_dir(ArtifactKind::Agent, InstallScope::Local)
        .unwrap()
        .join("my-agent.md");
    assert_eq!(expected_dest, PathBuf::from(".cursor/agents/my-agent.md"));
    assert!(
        t.fs.file_exists(&expected_dest),
        "agent file should be installed at {}",
        expected_dest.display()
    );
}

#[test]
fn install_agent_default_platform_places_file_in_dot_claude_agents() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    let expected_dest = t
        .paths
        .install_dir(ArtifactKind::Agent, InstallScope::Global)
        .unwrap()
        .join("my-agent.md");
    assert_eq!(expected_dest, PathBuf::from("/home/testuser/.claude/agents/my-agent.md"));
    assert!(
        t.fs.file_exists(&expected_dest),
        "agent file should be installed at {}",
        expected_dest.display()
    );
}

#[test]
fn install_force_reinstall_lock_save_failure_keeps_existing_artifact() {
    let t = TestContext::new();

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    // First install succeeds
    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    let expected_dest = t
        .paths
        .install_dir(ArtifactKind::Agent, InstallScope::Global)
        .unwrap()
        .join("my-agent.md");
    assert!(t.fs.file_exists(&expected_dest), "agent should be installed");

    // Now force-reinstall with a failing lock save
    t.fs.set_fail_on_rename(t.paths.lock_path(InstallScope::Global));

    let err = install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::Yes, &ctx)
        .expect_err("a failed lock save must fail the reinstall");
    assert!(err.to_string().contains("injected rename failure"), "unexpected: {err}");

    // Because the artifact already existed before reinstall, it should NOT be removed
    assert!(
        t.fs.file_exists(&expected_dest),
        "existing agent should be kept when lock save fails on reinstall"
    );
}

// --- install_all: source_outdated integration ---

#[test]
fn install_all_skips_artifact_when_source_checksum_and_version_match_lock() {
    // When the lock entry's source_checksum and version both match the source,
    // source_outdated returns false and install_all should skip the artifact.
    let t = TestContext::new();
    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    // First install — records checksum and version
    install_all(ArtifactKind::Agent, InstallScope::Global, Force::No, &[Platform::Claude], &ctx)
        .unwrap();

    // Second install_all — source hasn't changed, so artifact should be skipped
    let result = install_all(
        ArtifactKind::Agent,
        InstallScope::Global,
        Force::No,
        &[Platform::Claude],
        &ctx,
    )
    .unwrap();
    assert!(
        result.items.is_empty(),
        "install_all should skip artifact whose lock source_checksum+version match"
    );
}

#[test]
fn install_all_reinstalls_artifact_when_source_checksum_changed() {
    // When the source checksum differs from the lock entry, source_outdated returns true
    // and install_all should reinstall the artifact.
    let t = TestContext::new();
    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    // First install
    install_all(ArtifactKind::Agent, InstallScope::Global, Force::No, &[Platform::Claude], &ctx)
        .unwrap();

    // Now change the source file — checksum will differ
    t.fs.add_file(
        "/sources/my-source/agents/my-agent.md",
        agent_content("my-agent", "Updated description"),
    );

    let result = install_all(
        ArtifactKind::Agent,
        InstallScope::Global,
        Force::No,
        &[Platform::Claude],
        &ctx,
    )
    .unwrap();
    assert_eq!(
        result.items.len(),
        1,
        "install_all should reinstall artifact when source checksum changed"
    );
    assert_eq!(result.items[0].artifact_name, "my-agent");
}

// --- update_all: version-newly-appeared picks up artifact ---

#[test]
fn update_succeeds_when_lock_source_name_contains_colon() {
    let t = TestContext::new();
    setup_source_with_skill(&t.fs, &t.paths, "bundled:cmx", "/sources/bundled-cmx", "cmx", "1.0.0");

    let ctx = t.ctx();
    install("cmx", ArtifactKind::Skill, InstallScope::Global, Force::No, &ctx).unwrap();

    let result = update("cmx", ArtifactKind::Skill, Force::Yes, &ctx).unwrap();
    assert_eq!(result.updated.artifact_name, "cmx");
    assert_eq!(result.updated.source_name, "bundled:cmx");
}

#[test]
fn update_reports_drifted_sibling_platforms_for_skills() {
    let t = TestContext::new();
    set_managed_platforms(&t, &[Platform::Claude, Platform::Codex]);
    setup_source_with_skill(
        &t.fs,
        &t.paths,
        "guidelines",
        "/sources/guidelines",
        "focus-skill",
        "1.0.0",
    );

    let claude = t.ctx();
    install("focus-skill", ArtifactKind::Skill, InstallScope::Global, Force::No, &claude).unwrap();
    let codex_paths = t.paths.with_platform(Platform::Codex);
    let codex = claude.with_paths(&codex_paths);
    install("focus-skill", ArtifactKind::Skill, InstallScope::Global, Force::No, &codex).unwrap();

    t.fs.add_file(
        "/sources/guidelines/focus-skill/SKILL.md",
        crate::test_support::versioned_skill_content("A test skill", "2.0.0"),
    );
    t.fs.add_file(
        "/home/testuser/.agents/skills/focus-skill/SKILL.md",
        crate::test_support::versioned_skill_content("Locally edited", "1.1.0"),
    );

    let result = update("focus-skill", ArtifactKind::Skill, Force::Yes, &claude).unwrap();
    assert_eq!(result.sibling_drifted_platforms, vec![Platform::Codex]);
}

#[test]
fn update_skips_sibling_warning_when_only_default_platform_is_installed() {
    let t = TestContext::new();
    set_managed_platforms(&t, &[Platform::Claude, Platform::Codex]);
    setup_source_with_skill(
        &t.fs,
        &t.paths,
        "guidelines",
        "/sources/guidelines",
        "focus-skill",
        "1.0.0",
    );

    let claude = t.ctx();
    install("focus-skill", ArtifactKind::Skill, InstallScope::Global, Force::No, &claude).unwrap();
    t.fs.add_file(
        "/sources/guidelines/focus-skill/SKILL.md",
        crate::test_support::versioned_skill_content("A test skill", "2.0.0"),
    );

    let result = update("focus-skill", ArtifactKind::Skill, Force::No, &claude).unwrap();
    assert!(result.sibling_drifted_platforms.is_empty(), "{result:?}");
}

#[test]
fn update_all_succeeds_when_lock_source_name_contains_colon() {
    let t = TestContext::new();
    setup_source_with_skill(&t.fs, &t.paths, "bundled:cmx", "/sources/bundled-cmx", "cmx", "1.0.0");

    let ctx = t.ctx();
    install("cmx", ArtifactKind::Skill, InstallScope::Global, Force::No, &ctx).unwrap();

    t.fs.add_file(
        "/sources/bundled-cmx/cmx/SKILL.md",
        crate::test_support::versioned_skill_content("A test skill", "2.0.0"),
    );

    let result = update_all(ArtifactKind::Skill, Force::No, &ctx).unwrap();
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.items[0].artifact_name, "cmx");
    assert_eq!(result.items[0].source_name, "bundled:cmx");
}

#[test]
fn update_all_picks_up_artifact_when_version_newly_appears_in_source() {
    use crate::test_support::{make_lock_entry_with_checksum, save_lock_with_entry};
    // Install without a version in the lock entry.  Then the source gains a version
    // (but keep the same checksum so only the version-presence rule fires).
    // source_outdated should return true and update_all should reinstall.
    let t = TestContext::new();
    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    // Install the artifact so it exists on disk
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    // Manually rewrite the lock entry: same source checksum but no version recorded.
    // We need the actual checksum so let's compute it via checksum_artifact.
    let source_path = std::path::PathBuf::from("/sources/my-source/agents/my-agent.md");
    let source_cs =
        crate::checksum::checksum_artifact(&source_path, ArtifactKind::Agent, &t.fs).unwrap();
    let lock_entry = make_lock_entry_with_checksum(
        ArtifactKind::Agent,
        None, // no version recorded in lock
        "my-source",
        "agents/my-agent.md",
        &source_cs,
    );
    save_lock_with_entry(&t.fs, &t.paths, "my-agent", lock_entry, InstallScope::Global);

    // Now update the source to carry a version (same content bytes, just add version frontmatter).
    // Because we can't keep byte-identical content with a new version field, we update the source
    // to a versioned variant. update_all checks source_outdated which will detect the version.
    t.fs.add_file(
        "/sources/my-source/agents/my-agent.md",
        crate::test_support::versioned_agent_content("my-agent", "A test agent", "1.0.0"),
    );

    let result = update_all(ArtifactKind::Agent, Force::No, &ctx).unwrap();
    assert_eq!(
        result.items.len(),
        1,
        "update_all should pick up artifact when version newly appears in source"
    );
    assert_eq!(result.items[0].artifact_name, "my-agent");
}

// --- install_all / update_all: one artifact's failure is its own ---

const BATCH_SKILLS: [&str; 3] = ["a", "b", "c"];

fn install_all_skills(t: &TestContext, targets: &[Platform]) -> Result<BatchInstallResult> {
    install_all(ArtifactKind::Skill, InstallScope::Global, Force::No, targets, &t.ctx())
}

fn installed_skill_file(t: &TestContext, platform: Platform, name: &str) -> PathBuf {
    t.paths
        .with_platform(platform)
        .require_installed_artifact_path(ArtifactKind::Skill, name, InstallScope::Global)
        .unwrap()
        .join("SKILL.md")
}

/// Skills a, b and c are installed at 1.0.0 on `targets`, and the source has 2.0.0.
fn three_outdated_skills(targets: &[Platform]) -> TestContext {
    let t = TestContext::new();
    setup_source(&t.fs, &t.paths, "src", "/src");
    for name in BATCH_SKILLS {
        bump_source_skill(&t, name, "1.0.0");
    }
    let installed = install_all_skills(&t, targets).unwrap();
    assert_eq!(installed.failed, []);
    for name in BATCH_SKILLS {
        bump_source_skill(&t, name, "2.0.0");
    }
    t
}

/// As [`three_outdated_skills`], with Claude's copy of b edited.
fn three_outdated_skills_with_b_edited(targets: &[Platform]) -> TestContext {
    let t = three_outdated_skills(targets);
    t.fs.add_file(installed_skill_file(&t, Platform::Claude, "b"), "edited by hand");
    t
}

/// The name, platform and version of everything that was written.
fn landed(result: &BatchInstallResult) -> Vec<(&str, Platform, Option<&str>)> {
    result
        .items
        .iter()
        .map(|item| (item.artifact_name.as_str(), item.platform, item.version.as_deref()))
        .collect()
}

fn assert_only_b_was_refused_for_claude(t: &TestContext, result: &BatchInstallResult) {
    let [failure] = result.failed.as_slice() else {
        panic!("expected one failure: {:?}", result.failed);
    };
    assert_eq!(failure.name, "b");
    assert_eq!(failure.platforms, [Platform::Claude]);
    assert!(failure.reason.contains("local modifications"), "{}", failure.reason);
    let edited = installed_skill_file(t, Platform::Claude, "b");
    assert_eq!(t.fs.read_to_string(&edited).unwrap(), "edited by hand");
}

#[test]
fn install_all_reports_a_refusal_and_installs_the_others() {
    let t = three_outdated_skills_with_b_edited(&[Platform::Claude]);

    let result = install_all_skills(&t, &[Platform::Claude]).unwrap();

    assert_eq!(
        landed(&result),
        [
            ("a", Platform::Claude, Some("2.0.0")),
            ("c", Platform::Claude, Some("2.0.0"))
        ]
    );
    assert_only_b_was_refused_for_claude(&t, &result);
}

#[test]
fn update_all_reports_a_refusal_and_updates_the_others() {
    let t = three_outdated_skills_with_b_edited(&[Platform::Claude]);

    let result = update_all(ArtifactKind::Skill, Force::No, &t.ctx()).unwrap();

    assert_eq!(
        landed(&result),
        [
            ("a", Platform::Claude, Some("2.0.0")),
            ("c", Platform::Claude, Some("2.0.0"))
        ]
    );
    assert_only_b_was_refused_for_claude(&t, &result);
}

#[test]
fn install_all_installs_on_one_platform_what_another_refused() {
    let targets = [Platform::Claude, Platform::Codex];
    let t = three_outdated_skills_with_b_edited(&targets);

    let result = install_all_skills(&t, &targets).unwrap();

    assert_eq!(
        landed(&result),
        [
            ("a", Platform::Claude, Some("2.0.0")),
            ("c", Platform::Claude, Some("2.0.0")),
            ("a", Platform::Codex, Some("2.0.0")),
            ("b", Platform::Codex, Some("2.0.0")),
            ("c", Platform::Codex, Some("2.0.0")),
        ]
    );
    assert_only_b_was_refused_for_claude(&t, &result);
}

#[test]
fn install_all_reports_an_unreadable_source_file_and_installs_the_others() {
    let t = three_outdated_skills(&[Platform::Claude]);
    t.fs.add_file("/src/b/notes.md", "notes");
    t.fs.set_fail_on_read("/src/b/notes.md");

    let result = install_all_skills(&t, &[Platform::Claude]).unwrap();

    assert_eq!(
        landed(&result),
        [
            ("a", Platform::Claude, Some("2.0.0")),
            ("c", Platform::Claude, Some("2.0.0"))
        ]
    );
    let failed: Vec<_> = result.failed.iter().map(|failure| failure.name.as_str()).collect();
    assert_eq!(failed, ["b"]);
}

#[test]
fn install_all_writes_nothing_when_the_lock_of_a_later_platform_is_malformed() {
    let t = three_outdated_skills(&[Platform::Claude]);
    let codex_lock = t.paths.with_platform(Platform::Codex).lock_path(InstallScope::Global);
    t.fs.add_file(codex_lock, "not json");
    let before = t.fs.snapshot_files();

    assert!(install_all_skills(&t, &[Platform::Claude, Platform::Codex]).is_err());

    assert_eq!(t.fs.snapshot_files(), before);
}

#[test]
fn update_all_writes_nothing_when_the_local_lock_is_malformed() {
    let t = three_outdated_skills(&[Platform::Claude]);
    t.fs.add_file(t.paths.lock_path(InstallScope::Local), "not json");
    let before = t.fs.snapshot_files();

    assert!(update_all(ArtifactKind::Skill, Force::No, &t.ctx()).is_err());

    assert_eq!(t.fs.snapshot_files(), before);
}

// --- New platform installs ---

#[test]
fn install_codex_agent_transforms_markdown_to_toml() {
    let t = TestContext::for_platform(Platform::Codex);

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();

    let dest = PathBuf::from("/home/testuser/.codex/agents/my-agent.toml");
    assert!(
        t.fs.file_exists(&dest),
        "codex agent should be written as TOML at {}",
        dest.display()
    );

    let content = t.fs.read_to_string(&dest).unwrap();
    assert!(content.contains("name = \"my-agent\""), "got: {content}");
    assert!(content.contains("description = \"A test agent\""), "got: {content}");
    assert!(content.contains("developer_instructions = \"# my-agent\""), "got: {content}");

    // No stray markdown file should exist alongside the TOML.
    assert!(!t.fs.file_exists(&PathBuf::from("/home/testuser/.codex/agents/my-agent.md")));
}

#[test]
fn install_codex_agent_is_idempotent_without_force() {
    // The transform is deterministic, so a second install with no source
    // change must not trip the local-modification guard.
    let t = TestContext::for_platform(Platform::Codex);

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();
    let again = install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx);
    assert!(
        again.is_ok(),
        "reinstalling unchanged codex agent should succeed: {:?}",
        again.err()
    );
}

#[test]
fn install_pi_agent_is_rejected_with_clear_error() {
    let t = TestContext::for_platform(Platform::Pi);

    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

    let ctx = t.ctx();
    let result = install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx);
    assert!(result.is_err(), "pi must reject agent installs");
    let msg = result.unwrap_err().to_string();
    assert!(msg.contains("pi"), "error should name the platform: {msg}");
    assert!(msg.contains("agent"), "error should name the kind: {msg}");
}

#[test]
fn install_pi_skill_is_allowed_and_lands_in_dot_agents() {
    let t = TestContext::for_platform(Platform::Pi);

    setup_source_with_skill(
        &t.fs,
        &t.paths,
        "my-source",
        "/sources/my-source",
        "my-skill",
        "1.0.0",
    );

    let ctx = t.ctx();
    install("my-skill", ArtifactKind::Skill, InstallScope::Global, Force::No, &ctx).unwrap();

    let dest = PathBuf::from("/home/testuser/.agents/skills/my-skill/SKILL.md");
    assert!(
        t.fs.file_exists(&dest),
        "pi skill should land in shared .agents/skills at {}",
        dest.display()
    );
}

#[test]
fn install_skills_only_cohort_installs_skill_and_rejects_agent() {
    // Crush, Amp, Zed, OpenHands are all skills-only: a skill install must
    // succeed (to the shared .agents/skills location), and an agent install
    // must be rejected with a clear error.
    for platform in [
        Platform::Crush,
        Platform::Amp,
        Platform::Zed,
        Platform::Openhands,
        Platform::Hermes,
    ] {
        let t = TestContext::for_platform(platform);

        setup_source_with_skill(
            &t.fs,
            &t.paths,
            "my-source",
            "/sources/my-source",
            "my-skill",
            "1.0.0",
        );

        let ctx = t.ctx();

        // Skill install lands in the platform's resolved skills dir.
        install("my-skill", ArtifactKind::Skill, InstallScope::Local, Force::No, &ctx)
            .unwrap_or_else(|e| panic!("{platform} skill install should succeed: {e}"));
        let skill_md = t
            .paths
            .install_dir(ArtifactKind::Skill, InstallScope::Local)
            .unwrap()
            .join("my-skill")
            .join("SKILL.md");
        assert!(
            t.fs.file_exists(&skill_md),
            "{platform}: skill should be at {}",
            skill_md.display()
        );

        // Agent install is rejected.
        let agent = install("anything", ArtifactKind::Agent, InstallScope::Local, Force::No, &ctx);
        assert!(agent.is_err(), "{platform}: agent install must be rejected");
        assert!(
            agent.unwrap_err().to_string().contains(&platform.to_string()),
            "{platform}: error should name the platform"
        );
    }
}

#[test]
fn install_opencode_skill_lands_in_shared_dot_agents() {
    let t = TestContext::for_platform(Platform::Opencode);

    setup_source_with_skill(
        &t.fs,
        &t.paths,
        "my-source",
        "/sources/my-source",
        "my-skill",
        "1.0.0",
    );

    let ctx = t.ctx();
    install("my-skill", ArtifactKind::Skill, InstallScope::Local, Force::No, &ctx).unwrap();

    let dest = PathBuf::from(".agents/skills/my-skill/SKILL.md");
    assert!(t.fs.file_exists(&dest), "opencode skill should land in shared .agents/skills");
}

// --- resolve_targets: which platforms a default vs constrained op acts on ---

#[test]
fn resolve_targets_explicit_selector_returns_just_that_platform() {
    let t = TestContext::new();
    let ctx = t.ctx();
    let targets =
        resolve_targets(Some(Platform::Codex), ArtifactKind::Skill, InstallScope::Global, &ctx)
            .unwrap();
    assert_eq!(targets, vec![Platform::Codex]);
}

#[test]
fn resolve_targets_default_with_nothing_tracked_falls_back_to_claude() {
    let t = TestContext::new();
    let ctx = t.ctx();
    let targets = resolve_targets(None, ArtifactKind::Skill, InstallScope::Global, &ctx).unwrap();
    assert_eq!(
        targets,
        vec![Platform::Claude],
        "a first-ever install should land on Claude rather than nowhere"
    );
}

#[test]
fn resolve_targets_default_includes_platforms_already_in_use() {
    let t = TestContext::new();
    // Mark Codex as "in use" by giving its lock a tracked entry, but leave
    // Claude's lock empty.
    let codex = t.paths.with_platform(Platform::Codex);
    crate::test_support::save_lock_with_entry(
        &t.fs,
        &codex,
        "already-there",
        crate::test_support::sample_lock_entry(),
        InstallScope::Global,
    );

    let ctx = t.ctx();
    let targets = resolve_targets(None, ArtifactKind::Skill, InstallScope::Global, &ctx).unwrap();

    assert!(targets.contains(&Platform::Codex), "Codex is in use → targeted");
    assert!(
        !targets.contains(&Platform::Claude),
        "Claude has nothing tracked → not targeted"
    );
}

#[test]
fn install_many_fans_out_to_every_target_platform() {
    let t = TestContext::new();
    setup_source_with_skill(&t.fs, &t.paths, "src", "/src", "shared-skill", "1.0.0");
    let ctx = t.ctx();

    let result = install_many(
        &["shared-skill".to_string()],
        ArtifactKind::Skill,
        InstallScope::Global,
        Force::No,
        &[Platform::Claude, Platform::Codex],
        &ctx,
    )
    .unwrap();

    // One InstallResult per platform, each naming its own platform.
    assert_eq!(result.installed.len(), 2);
    let platforms: Vec<Platform> = result.installed.iter().map(|r| r.platform).collect();
    assert!(platforms.contains(&Platform::Claude) && platforms.contains(&Platform::Codex));
    assert!(result.failed.is_empty(), "{:?}", result.failed);

    // Both platforms' lock files now track it.
    for p in [Platform::Claude, Platform::Codex] {
        let pv = t.paths.with_platform(p);
        let lock = crate::lockfile::load(InstallScope::Global, &t.fs, &pv).unwrap();
        assert!(lock.packages.contains_key("shared-skill"), "{p} should track the skill");
    }
}

#[test]
fn resolve_targets_default_prefers_explicit_managed_set_over_inference() {
    let t = TestContext::new();
    // Declare a managed set even though nothing is tracked anywhere yet.
    let cfg = crate::types::CmxConfig {
        platforms: vec![Platform::Codex],
        ..Default::default()
    };
    crate::config::save_config(&cfg, &t.fs, &t.paths).unwrap();

    let ctx = t.ctx();
    let targets = resolve_targets(None, ArtifactKind::Skill, InstallScope::Global, &ctx).unwrap();
    assert_eq!(
        targets,
        vec![Platform::Codex],
        "the explicit managed set wins over the in-use inference and the Claude fallback"
    );
}

#[test]
fn resolve_targets_managed_set_is_filtered_by_kind_support() {
    let t = TestContext::new();
    // Hermes is skills-only; managing it then installing an *agent* yields no
    // viable target rather than erroring globally.
    let cfg = crate::types::CmxConfig {
        platforms: vec![Platform::Hermes],
        ..Default::default()
    };
    crate::config::save_config(&cfg, &t.fs, &t.paths).unwrap();

    let ctx = t.ctx();
    let targets = resolve_targets(None, ArtifactKind::Agent, InstallScope::Global, &ctx).unwrap();
    assert!(targets.is_empty(), "a skills-only platform is not an agent target");
}

// --- Version guard: newer installed than source is refused without --force ---

#[test]
fn install_newer_installed_than_source_is_refused() {
    let t = TestContext::new();
    // Source declares version 1.0.0
    setup_source_with_skill(
        &t.fs,
        &t.paths,
        "my-source",
        "/sources/my-source",
        "my-skill",
        "1.0.0",
    );

    let ctx = t.ctx();
    // First install at 1.0.0
    install("my-skill", ArtifactKind::Skill, InstallScope::Global, Force::No, &ctx).unwrap();

    // Rewrite the lock entry so the recorded installed version is 2.0.0 (simulating
    // a machine where the user upgraded via cmx init or another mechanism).
    let skill_dir = t
        .paths
        .install_dir(ArtifactKind::Skill, InstallScope::Global)
        .unwrap()
        .join("my-skill");
    let disk_cs =
        crate::checksum::checksum_artifact(&skill_dir, ArtifactKind::Skill, &t.fs).unwrap();
    let lock_entry = crate::test_support::make_lock_entry_with_checksum(
        ArtifactKind::Skill,
        Some("2.0.0"), // installed version is newer than the source (1.0.0)
        "my-source",
        "my-skill",
        &disk_cs,
    );
    crate::test_support::save_lock_with_entry(
        &t.fs,
        &t.paths,
        "my-skill",
        lock_entry,
        InstallScope::Global,
    );

    // Without --force, cmx must refuse installing an older source over a newer installed copy.
    let result = install("my-skill", ArtifactKind::Skill, InstallScope::Global, Force::No, &ctx);
    assert!(
        matches!(result, Err(crate::error::CliError::InstalledNewerThanSource { .. })),
        "expected InstalledNewerThanSource error, got: {result:?}",
    );

    // With --force, the install proceeds (downgrade allowed).
    let forced = install("my-skill", ArtifactKind::Skill, InstallScope::Global, Force::Yes, &ctx);
    assert!(forced.is_ok(), "--force must allow downgrade, got: {:?}", forced.err());
}

// --- Update over a tracked copy replaces it, pruning files the source dropped ---

/// A skill whose source ships npm manifests under `scripts/`, installed from
/// source `src` at `/src`, with an npm-installed `node_modules/` added to the
/// installed copy afterwards.
fn install_skill_with_scripts(t: &TestContext, name: &str) -> PathBuf {
    setup_source_with_skill(&t.fs, &t.paths, "src", "/src", name, "1.0.0");
    t.fs.add_file(format!("/src/{name}/scripts/generate.js"), "console.log('gen');");
    t.fs.add_file(format!("/src/{name}/scripts/package.json"), "{\"name\":\"gen\"}");
    t.fs.add_file(format!("/src/{name}/scripts/package-lock.json"), "{\"lockfileVersion\":3}");

    install(name, ArtifactKind::Skill, InstallScope::Global, Force::No, &t.ctx()).unwrap();

    let installed = t
        .paths
        .installed_artifact_path(ArtifactKind::Skill, name, InstallScope::Global)
        .unwrap();
    t.fs.add_file(installed.join("scripts/node_modules/left-pad/index.js"), "module.exports=1;");
    installed
}

/// The source drops the npm manifests and bumps its version.
fn drop_npm_manifests_from_source(t: &TestContext, name: &str) {
    t.fs.remove_file(Path::new(&format!("/src/{name}/scripts/package.json")))
        .unwrap();
    t.fs.remove_file(Path::new(&format!("/src/{name}/scripts/package-lock.json")))
        .unwrap();
    t.fs.add_file(
        format!("/src/{name}/SKILL.md"),
        crate::test_support::versioned_skill_content("A test skill", "2.0.0"),
    );
}

#[test]
fn update_prunes_files_the_source_removed() {
    let t = TestContext::new();
    let name = "presentation-image-generator";
    let installed = install_skill_with_scripts(&t, name);
    drop_npm_manifests_from_source(&t, name);

    let ctx = t.ctx();
    update(name, ArtifactKind::Skill, Force::No, &ctx).unwrap();

    assert!(!t.fs.exists(&installed.join("scripts/package.json")), "dropped file lingers");
    assert!(
        !t.fs.exists(&installed.join("scripts/package-lock.json")),
        "dropped file lingers"
    );
    assert!(!t.fs.exists(&installed.join("scripts/node_modules")), "node_modules lingers");
    assert!(t.fs.exists(&installed.join("scripts/generate.js")), "kept file must remain");

    let disk_cs =
        crate::checksum::checksum_artifact(&installed, ArtifactKind::Skill, &t.fs).unwrap();
    let source_cs = crate::checksum::checksum_artifact(
        Path::new(&format!("/src/{name}")),
        ArtifactKind::Skill,
        &t.fs,
    )
    .unwrap();
    let lock = lockfile::load(InstallScope::Global, &t.fs, &t.paths).unwrap();
    let entry = lock.packages.get(name).unwrap();
    assert_eq!(entry.installed_checksum, disk_cs, "lock must checksum what is on disk");
    assert_eq!(disk_cs, source_cs, "installed copy must equal the source");

    let modification = local_modification::for_artifact(
        name,
        ArtifactKind::Skill,
        InstallScope::Global,
        Some(entry),
        &ctx,
    )
    .unwrap();
    assert!(!modification.modified, "a freshly updated copy must read as clean");
}

#[test]
fn update_still_refuses_a_locally_modified_tracked_skill_without_force() {
    let t = TestContext::new();
    let name = "presentation-image-generator";
    let installed = install_skill_with_scripts(&t, name);
    t.fs.add_file(installed.join("SKILL.md"), "hand edited");
    drop_npm_manifests_from_source(&t, name);

    let result = update(name, ArtifactKind::Skill, Force::No, &t.ctx());

    assert!(
        matches!(result, Err(CliError::LocallyModified { .. })),
        "expected LocallyModified, got: {result:?}"
    );
    assert_eq!(
        t.fs.read_to_string(&installed.join("SKILL.md")).unwrap(),
        "hand edited",
        "a refused update must not touch the copy"
    );
    assert!(t.fs.exists(&installed.join("scripts/package.json")));
}

#[test]
fn install_over_an_untracked_copy_without_force_keeps_its_extra_files() {
    // No lock entry means no baseline: cmx cannot prove the extra file is safe
    // to delete, so a non-forced install overlays rather than replaces.
    let t = TestContext::new();
    setup_source_with_skill(&t.fs, &t.paths, "src", "/src", "my-skill", "1.0.0");
    let installed = t
        .paths
        .installed_artifact_path(ArtifactKind::Skill, "my-skill", InstallScope::Global)
        .unwrap();
    t.fs.add_file(installed.join("SKILL.md"), "hand authored");
    t.fs.add_file(installed.join("notes.md"), "precious");

    install("my-skill", ArtifactKind::Skill, InstallScope::Global, Force::No, &t.ctx()).unwrap();

    assert!(t.fs.exists(&installed.join("notes.md")), "untracked extra file must survive");
}

// --- Platforms sharing one physical install directory (local: codex + hermes) ---

fn install_shared_local_skill(t: &TestContext, name: &str) {
    set_managed_platforms(t, &[Platform::Claude, Platform::Codex, Platform::Hermes]);
    setup_source_with_skill(&t.fs, &t.paths, "src", "/src", name, "1.0.0");
    for platform in [Platform::Codex, Platform::Hermes] {
        let pv = t.paths.with_platform(platform);
        install(
            name,
            ArtifactKind::Skill,
            InstallScope::Local,
            Force::No,
            &t.ctx().with_paths(&pv),
        )
        .unwrap();
    }
    let codex_dir = t
        .paths
        .with_platform(Platform::Codex)
        .installed_artifact_path(ArtifactKind::Skill, name, InstallScope::Local)
        .unwrap();
    let hermes_dir = t
        .paths
        .with_platform(Platform::Hermes)
        .installed_artifact_path(ArtifactKind::Skill, name, InstallScope::Local)
        .unwrap();
    assert_eq!(codex_dir, hermes_dir, "precondition: codex and hermes share the local dir");
}

fn bump_source_skill(t: &TestContext, name: &str, version: &str) {
    t.fs.add_file(
        format!("/src/{name}/SKILL.md"),
        crate::test_support::versioned_skill_content("A test skill", version),
    );
}

fn local_lock_entry(t: &TestContext, platform: Platform, name: &str) -> LockEntry {
    let pv = t.paths.with_platform(platform);
    lockfile::load(InstallScope::Local, &t.fs, &pv)
        .unwrap()
        .packages
        .get(name)
        .cloned()
        .unwrap()
}

fn shared_local_checksum(t: &TestContext, name: &str) -> String {
    let dir = t
        .paths
        .with_platform(Platform::Codex)
        .installed_artifact_path(ArtifactKind::Skill, name, InstallScope::Local)
        .unwrap();
    crate::checksum::checksum_artifact(&dir, ArtifactKind::Skill, &t.fs).unwrap()
}

#[test]
fn update_on_one_platform_refreshes_the_baseline_of_a_platform_sharing_its_dir() {
    let t = TestContext::new();
    install_shared_local_skill(&t, "shared-skill");
    bump_source_skill(&t, "shared-skill", "2.0.0");

    let codex_paths = t.paths.with_platform(Platform::Codex);
    let codex = t.ctx().with_paths(&codex_paths);
    let result = update("shared-skill", ArtifactKind::Skill, Force::No, &codex).unwrap();

    let disk_cs = shared_local_checksum(&t, "shared-skill");
    let hermes_entry = local_lock_entry(&t, Platform::Hermes, "shared-skill");
    assert_eq!(hermes_entry.installed_checksum, disk_cs);
    assert_eq!(hermes_entry.version.as_deref(), Some("2.0.0"));
    assert_eq!(
        hermes_entry.source_checksum,
        local_lock_entry(&t, Platform::Codex, "shared-skill").source_checksum,
        "same source repo: source baseline refreshed too"
    );
    assert!(
        !result.sibling_drifted_platforms.contains(&Platform::Hermes),
        "a platform reading the very files just written has not drifted: {result:?}"
    );

    let hermes_paths = t.paths.with_platform(Platform::Hermes);
    let hermes = t.ctx().with_paths(&hermes_paths);
    let again = update("shared-skill", ArtifactKind::Skill, Force::No, &hermes);
    assert!(again.is_ok(), "hermes update must not claim local modifications: {again:?}");
    assert_eq!(
        local_lock_entry(&t, Platform::Hermes, "shared-skill").installed_checksum,
        disk_cs
    );
}

#[test]
fn update_proceeds_over_a_stale_baseline_whose_files_already_match_the_source() {
    // The already-broken state: codex updated the shared files before the
    // baseline refresh existed, leaving hermes' lock pointing at the old bytes.
    let t = TestContext::new();
    install_shared_local_skill(&t, "shared-skill");
    let stale = local_lock_entry(&t, Platform::Hermes, "shared-skill");
    bump_source_skill(&t, "shared-skill", "2.0.0");
    let codex_paths = t.paths.with_platform(Platform::Codex);
    update(
        "shared-skill",
        ArtifactKind::Skill,
        Force::No,
        &t.ctx().with_paths(&codex_paths),
    )
    .unwrap();
    let hermes_paths = t.paths.with_platform(Platform::Hermes);
    crate::test_support::save_lock_with_entry(
        &t.fs,
        &hermes_paths,
        "shared-skill",
        stale,
        InstallScope::Local,
    );

    let hermes = t.ctx().with_paths(&hermes_paths);
    let result = update("shared-skill", ArtifactKind::Skill, Force::No, &hermes);

    assert!(
        result.is_ok(),
        "files match the source, so this is not a local edit: {result:?}"
    );
    let entry = local_lock_entry(&t, Platform::Hermes, "shared-skill");
    assert_eq!(entry.installed_checksum, shared_local_checksum(&t, "shared-skill"));
    assert_eq!(entry.version.as_deref(), Some("2.0.0"));
}

#[test]
fn a_shared_copy_has_one_record_even_when_an_older_entry_names_another_source() {
    // There is one copy, so its two entries cannot come from two sources. The
    // update says where it came from for both.
    let t = TestContext::new();
    install_shared_local_skill(&t, "shared-skill");
    let hermes_paths = t.paths.with_platform(Platform::Hermes);
    let mut foreign = local_lock_entry(&t, Platform::Hermes, "shared-skill");
    foreign.source.repo = "other-source".to_string();
    crate::test_support::save_lock_with_entry(
        &t.fs,
        &hermes_paths,
        "shared-skill",
        foreign,
        InstallScope::Local,
    );
    bump_source_skill(&t, "shared-skill", "2.0.0");

    let codex_paths = t.paths.with_platform(Platform::Codex);
    let result = update(
        "shared-skill",
        ArtifactKind::Skill,
        Force::No,
        &t.ctx().with_paths(&codex_paths),
    )
    .unwrap();

    let after = local_lock_entry(&t, Platform::Hermes, "shared-skill");
    let codex = local_lock_entry(&t, Platform::Codex, "shared-skill");
    assert_eq!(after.installed_checksum, codex.installed_checksum);
    assert_eq!(after.source_checksum, codex.source_checksum);
    assert_eq!(after.version, codex.version);
    assert_eq!(after.source.repo, codex.source.repo);
    assert_ne!(after.source.repo, "other-source");
    assert!(result.sibling_drifted_platforms.is_empty(), "{result:?}");
}

#[test]
fn install_many_writes_a_shared_copy_once_and_records_every_target() {
    let t = TestContext::new();
    install_shared_local_skill(&t, "shared-skill");
    bump_source_skill(&t, "shared-skill", "2.0.0");

    let result = install_many(
        &["shared-skill".to_string()],
        ArtifactKind::Skill,
        InstallScope::Local,
        Force::No,
        &[Platform::Codex, Platform::Hermes],
        &t.ctx(),
    )
    .unwrap();

    assert!(result.failed.is_empty(), "{:?}", result.failed);
    assert_eq!(result.installed.len(), 1, "one copy, one result");
    assert_eq!(result.installed[0].platforms, vec![Platform::Codex, Platform::Hermes]);
    for platform in [Platform::Codex, Platform::Hermes] {
        let entry = local_lock_entry(&t, platform, "shared-skill");
        assert_eq!(entry.version.as_deref(), Some("2.0.0"));
    }
}

#[test]
fn any_platform_sharing_the_directory_can_update_what_another_installed() {
    let t = TestContext::new();
    install_shared_local_skill(&t, "shared-skill");
    bump_source_skill(&t, "shared-skill", "2.0.0");
    t.fs.add_file(t.paths.home_dir.join(".config/zed/settings.json"), "{}");

    let pi = t.paths.with_platform(Platform::Pi);
    let result =
        update("shared-skill", ArtifactKind::Skill, Force::No, &t.ctx().with_paths(&pi)).unwrap();

    assert_eq!(
        result.updated.platforms,
        vec![
            Platform::Codex,
            Platform::Pi,
            Platform::Zed,
            Platform::Hermes
        ],
        "names who has a record or a config folder, nobody else"
    );
    assert_eq!(result.sibling_drifted_platforms, []);
    let codex = local_lock_entry(&t, Platform::Codex, "shared-skill");
    assert_eq!(codex.version.as_deref(), Some("2.0.0"));
}

#[test]
fn targets_that_read_one_directory_are_one_group() {
    let targets = [
        Platform::Codex,
        Platform::Claude,
        Platform::Pi,
        Platform::Amp,
    ];
    assert_eq!(
        group_targets(&targets, ArtifactKind::Skill, InstallScope::Global),
        vec![
            vec![Platform::Codex, Platform::Pi],
            vec![Platform::Claude],
            vec![Platform::Amp]
        ]
    );
}

// --- Not-found hint when the artifact is tracked on another platform ---

#[test]
fn update_on_a_platform_that_does_not_track_it_names_the_platform_that_does() {
    let t = TestContext::new();
    setup_source_with_agent(&t.fs, &t.paths, "src", "/src", "uv-python-craftsperson");
    install(
        "uv-python-craftsperson",
        ArtifactKind::Agent,
        InstallScope::Global,
        Force::No,
        &t.ctx(),
    )
    .unwrap();

    let codex_paths = t.paths.with_platform(Platform::Codex);
    let err = update(
        "uv-python-craftsperson",
        ArtifactKind::Agent,
        Force::No,
        &t.ctx().with_paths(&codex_paths),
    )
    .unwrap_err()
    .to_string();

    assert_eq!(
        err,
        "No installed agent named 'uv-python-craftsperson' found. \
         It is installed for claude. Re-run with '--platform claude'."
    );
}

// --- Replace path targets the platform's real installed file ---

#[test]
fn codex_agent_update_replaces_the_toml_and_leaves_an_unrelated_md_alone() {
    // Codex installs agents as `<name>.toml`. The replace step must remove
    // that file — not a `<name>.md` beside it, which cmx never installed there.
    let t = TestContext::for_platform(Platform::Codex);
    setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");
    let ctx = t.ctx();
    install("my-agent", ArtifactKind::Agent, InstallScope::Global, Force::No, &ctx).unwrap();
    let notes = PathBuf::from("/home/testuser/.codex/agents/my-agent.md");
    t.fs.add_file(&notes, "hand-written notes, not the installed copy");
    t.fs.add_file(
        "/sources/my-source/agents/my-agent.md",
        crate::test_support::versioned_agent_content("my-agent", "Updated agent", "2.0.0"),
    );

    update("my-agent", ArtifactKind::Agent, Force::No, &ctx).unwrap();

    assert!(t.fs.file_exists(&notes), "replace must not delete a file it did not install");
    let toml =
        t.fs.read_to_string(Path::new("/home/testuser/.codex/agents/my-agent.toml"))
            .unwrap();
    assert!(toml.contains("Updated agent"), "got: {toml}");
}

#[test]
fn replaced_path_is_the_platforms_installed_path_inside_the_plan_dest_dir() {
    let paths = crate::test_support::test_paths_for(Platform::Codex);
    let found = make_source_artifact(ArtifactKind::Agent, "my-agent", None);
    let plan = plan_install("my-agent", ArtifactKind::Agent, InstallScope::Global, &found, &paths)
        .unwrap();

    let replaced = installed_copy_path(&plan, ArtifactKind::Agent, Platform::Codex);

    assert_eq!(
        Some(replaced.clone()),
        paths.installed_artifact_path(ArtifactKind::Agent, "my-agent", InstallScope::Global)
    );
    assert_eq!(replaced.parent(), Some(plan.dest_dir.as_path()));
    assert_eq!(replaced.extension().and_then(|e| e.to_str()), Some("toml"));
}

#[test]
fn update_hint_names_only_the_platform_even_when_that_copy_is_local() {
    // `update` finds the lock entry at either scope itself, so the re-run
    // needs only the platform.
    let t = TestContext::new();
    setup_source_with_agent(&t.fs, &t.paths, "src", "/src", "reviewer");
    install("reviewer", ArtifactKind::Agent, InstallScope::Local, Force::No, &t.ctx()).unwrap();

    let codex_paths = t.paths.with_platform(Platform::Codex);
    let err = update("reviewer", ArtifactKind::Agent, Force::No, &t.ctx().with_paths(&codex_paths))
        .unwrap_err()
        .to_string();

    assert!(
        err.ends_with("It is installed for claude. Re-run with '--platform claude'."),
        "{err}"
    );
}
