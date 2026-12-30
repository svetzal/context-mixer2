//! What commands tell a person, and on which of the two outputs they say it.

use crate::world::{World, populated, tracked_lock_entry, versioned_agent, versioned_skill};
use cmx::gateway::Filesystem;
use cmx::platform::Platform;
use cmx::types::{ArtifactKind, SetDef, SetMember, SetState, SetsFile, SourcesFile};
use std::path::PathBuf;

const HAND_AUTHORED_SKILL: &str =
    "---\ndescription: A hand-authored skill.\nversion: 1.0.0\n---\n# focus-skill\n";

/// Put a skill that nothing tracks in Claude's skills folder, which is returned.
fn add_orphan_skill(world: &World) -> PathBuf {
    let skills = world.home.join(".claude/skills");
    world.fs.add_file(skills.join("focus-skill/SKILL.md"), HAND_AUTHORED_SKILL);
    skills
}

/// Give the source a plugin `workbench` with its agent and its skill.
fn add_plugin(world: &World) {
    world.fs.add_file(
        world.source_root.join(".claude-plugin/marketplace.json"),
        r#"{"name":"test","plugins":[{"name":"workbench","agents":["./agents/rust-agent.md"],"skills":["./focus-skill"]}]}"#,
    );
}

/// A skill that is installed for three platforms, has a newer version in the source,
/// and was edited in the copies of Codex and Hermes.
fn skill_drifted_on_two_platforms() -> World {
    let world = World::new();
    let source = world.source_root.join("focus-skill");
    let installed = [
        (world.home.join(".claude/skills/focus-skill"), "cmx-lock.json"),
        (world.home.join(".agents/skills/focus-skill"), "cmx-lock-codex.json"),
        (world.home.join(".hermes/skills/focus-skill"), "cmx-lock-hermes.json"),
    ];
    let original = versioned_skill("A test skill", "1.0.0");
    world.fs.add_file(source.join("SKILL.md"), original.clone());
    world.register_source("guidelines", &world.source_root);
    world.configure(vec![Platform::Claude, Platform::Codex, Platform::Hermes], vec![]);
    for (skill, lock) in &installed {
        world.fs.add_file(skill.join("SKILL.md"), original.clone());
        world.write_lock(
            &world.config_dir.join(lock),
            "focus-skill",
            tracked_lock_entry(
                ArtifactKind::Skill,
                "focus-skill",
                world.checksum(ArtifactKind::Skill, &source),
                world.checksum(ArtifactKind::Skill, skill),
            ),
        );
    }

    let [_, (codex, _), (hermes, _)] = &installed;
    world
        .fs
        .add_file(source.join("SKILL.md"), versioned_skill("A test skill", "2.0.0"));
    world
        .fs
        .add_file(codex.join("SKILL.md"), versioned_skill("Codex local edit", "1.1.0"));
    world
        .fs
        .add_file(hermes.join("SKILL.md"), versioned_skill("Hermes local edit", "1.2.0"));
    world
}

/// An agent that is installed for two platforms, has a newer version in the source,
/// and was edited in the copy of Cursor.
fn agent_drifted_on_one_platform() -> World {
    let world = World::new();
    let source = world.source_root.join("agents/rust-agent.md");
    let cursor = world.home.join(".cursor/agents/rust-agent.md");
    let installed = [
        (world.home.join(".claude/agents/rust-agent.md"), "cmx-lock.json"),
        (cursor.clone(), "cmx-lock-cursor.json"),
    ];
    world.fs.add_file(&source, versioned_agent("1.0.0"));
    world.register_source("guidelines", &world.source_root);
    world.configure(vec![Platform::Claude, Platform::Cursor], vec![]);
    for (agent, lock) in &installed {
        world.fs.add_file(agent, versioned_agent("1.0.0"));
        world.write_lock(
            &world.config_dir.join(lock),
            "rust-agent",
            tracked_lock_entry(
                ArtifactKind::Agent,
                "agents/rust-agent.md",
                world.checksum(ArtifactKind::Agent, &source),
                world.checksum(ArtifactKind::Agent, agent),
            ),
        );
    }

    world.fs.add_file(&source, versioned_agent("2.0.0"));
    world.fs.add_file(&cursor, versioned_agent("1.1.0"));
    world
}

#[test]
fn outdated_empty_state_human_output_is_successful() {
    let world = World::new();
    let output = world.run(&["outdated"]);
    output.assert_success();
    assert_eq!(&output.stdout, "Everything is up to date.\n");
}

#[test]
fn init_force_lists_discarded_file_paths_in_human_output() {
    let world = World::new();
    let initial = world.run(&["init"]);
    initial.assert_success();

    let skill_dir = world.home.join(".claude").join("skills").join("cmx");
    let skill_md = skill_dir.join("SKILL.md");
    let local_only = skill_dir.join("local-only.md");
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
    world.fs.add_file(&local_only, "scratch notes\n");

    let forced = world.run(&["init", "--force"]);
    forced.assert_success();

    let stdout = &forced.stdout;
    assert!(stdout.contains("Discarding local modification:"), "{stdout}");
    assert!(stdout.contains(&skill_md.display().to_string()), "{stdout}");
    assert!(stdout.contains(&local_only.display().to_string()), "{stdout}");
    assert!(!world.exists(&local_only), "local-only file should be discarded on forced init");
}

#[test]
fn adopt_from_dir_succeeds_without_deprecation_warning() {
    let world = World::new();
    let orphans = add_orphan_skill(&world).display().to_string();
    let output = world.run(&["skill", "adopt", "--all", "--from-dir", &orphans]);
    output.assert_success();

    let stdout = &output.stdout;
    let stderr = &output.stderr;
    assert!(!stdout.contains("--from is deprecated; use --from-dir"), "{stdout}");
    assert!(!stderr.contains("--from is deprecated; use --from-dir"), "{stderr}");
    assert!(world.exists(&world.config_dir.join("home/skills/focus-skill/SKILL.md")));
}

#[test]
fn adopt_deprecated_from_warns_on_stderr_only() {
    let world = World::new();
    let orphans = add_orphan_skill(&world).display().to_string();
    let output = world.run(&["skill", "adopt", "--all", "--from", &orphans]);
    output.assert_success();

    let stdout = &output.stdout;
    let stderr = &output.stderr;
    assert!(!stdout.contains("--from is deprecated; use --from-dir"), "{stdout}");
    assert!(stderr.contains("--from is deprecated; use --from-dir"), "{stderr}");
    assert!(world.exists(&world.config_dir.join("home/skills/focus-skill/SKILL.md")));
}

#[test]
fn uninstall_without_args_prints_try_line_on_stderr() {
    let world = populated();
    let before = world.fs.snapshot_files();
    let output = world.run(&["skill", "uninstall"]);
    assert!(!output.success, "command should fail without args");
    assert_eq!(world.fs.snapshot_files(), before, "a refusal changes nothing");
    let stderr = &output.stderr;
    assert!(stderr.contains("Provide artifact name(s) to uninstall"), "{stderr}");
    assert!(stderr.contains("try: cmx skill uninstall <name>"), "{stderr}");
}

#[test]
fn info_near_miss_suggests_closest_artifact() {
    let world = populated();
    let output = world.run(&["info", "focus-skll"]);
    assert!(!output.success, "unknown artifact should fail");
    let stderr = &output.stderr;
    assert!(stderr.contains("focus-skll"), "{stderr}");
    assert!(stderr.contains("Did you mean 'focus-skill'?"), "{stderr}");
}

#[test]
fn set_create_from_plugin_succeeds_without_deprecation_warning() {
    let world = populated();
    add_plugin(&world);

    let output = world.run(&[
        "set",
        "create",
        "seeded",
        "--from-plugin",
        "guidelines:workbench",
    ]);
    output.assert_success();

    let stdout = &output.stdout;
    let stderr = &output.stderr;
    assert!(!stdout.contains("--from is deprecated; use --from-plugin"), "{stdout}");
    assert!(!stderr.contains("--from is deprecated; use --from-plugin"), "{stderr}");

    let sets: SetsFile = world.read_json(&world.config_dir.join("sets.json"));
    let seeded = sets.sets.get("seeded").expect("set created");
    assert_eq!(seeded.members.len(), 2);
}

#[test]
fn set_create_deprecated_from_warns_on_stderr_only() {
    let world = populated();
    add_plugin(&world);

    let output = world.run(&["set", "create", "seeded", "--from", "guidelines:workbench"]);
    output.assert_success();

    let stdout = &output.stdout;
    let stderr = &output.stderr;
    assert!(!stdout.contains("--from is deprecated; use --from-plugin"), "{stdout}");
    assert!(stderr.contains("--from is deprecated; use --from-plugin"), "{stderr}");

    let sets: SetsFile = world.read_json(&world.config_dir.join("sets.json"));
    let seeded = sets.sets.get("seeded").expect("set created");
    assert_eq!(seeded.members.len(), 2);
}

#[test]
fn set_activate_deprecated_dry_run_warns_on_stderr_only() {
    let world = populated();
    let sets = [(
        "focus".to_string(),
        SetDef {
            description: None,
            state: SetState::Inactive,
            members: vec![SetMember {
                kind: ArtifactKind::Skill,
                name: "focus-skill".to_string(),
                source: Some("guidelines".to_string()),
            }],
        },
    )]
    .into();
    world.write_json(&world.config_dir.join("sets.json"), &SetsFile { version: 1, sets });

    let before = world.fs.snapshot_files();
    let output = world.run(&["set", "activate", "focus", "--dry-run"]);
    output.assert_success();
    assert_eq!(world.fs.snapshot_files(), before, "a plan changes nothing");

    let stdout = &output.stdout;
    let stderr = &output.stderr;
    let warning =
        "--dry-run is deprecated; the plan is now shown by default — pass --apply to execute";
    assert!(!stdout.contains(warning), "{stdout}");
    assert!(stderr.contains(warning), "{stderr}");
    assert!(stdout.contains("Re-run with --apply to make these changes."), "{stdout}");

    let sets: SetsFile = world.read_json(&world.config_dir.join("sets.json"));
    assert_eq!(sets.sets.get("focus").unwrap().state, SetState::Inactive);
}

#[test]
fn update_force_lists_discarded_file_paths() {
    let world = populated();
    let skill_dir = world.home.join(".claude").join("skills").join("focus-skill");
    let skill_md = skill_dir.join("SKILL.md");
    let extra = skill_dir.join("local-only.md");
    world.fs.add_file(
        &skill_md,
        concat!(
            "---\n",
            "description: Locally edited.\n",
            "version: 2.0.0\n",
            "---\n",
            "# locally edited\n"
        ),
    );
    world.fs.add_file(&extra, "local notes\n");

    let output = world.run(&["skill", "update", "focus-skill", "--force"]);
    output.assert_success();

    let stdout = &output.stdout;
    assert!(stdout.contains(&skill_md.display().to_string()), "{stdout}");
    assert!(stdout.contains(&extra.display().to_string()), "{stdout}");
    assert!(!world.exists(&extra), "local-only file should be discarded on forced update");
}

#[test]
fn skill_update_warns_about_drifted_sibling_platforms_on_stderr() {
    let world = skill_drifted_on_two_platforms();
    let output = world.run(&["skill", "update", "focus-skill", "--force"]);
    output.assert_success();

    let stdout = &output.stdout;
    let stderr = &output.stderr;
    assert!(stdout.contains("Installed focus-skill"), "{stdout}");
    assert!(stdout.contains("for claude"), "{stdout}");
    assert!(stderr.contains("codex, hermes"), "{stderr}");
    assert!(stderr.contains("cmx skill sync focus-skill"), "{stderr}");
    assert!(stderr.contains("'update' only targets claude"), "{stderr}");
}

#[test]
fn skill_update_without_sibling_installs_emits_no_warning_note() {
    let world = populated();
    let source_skill = world.source_root.join("focus-skill").join("SKILL.md");
    world.fs.add_file(&source_skill, versioned_skill("Updated focus", "2.0.0"));

    let output = world.run(&["skill", "update", "focus-skill"]);
    output.assert_success();

    let stderr = &output.stderr;
    assert!(!stderr.contains("'update' only targets"), "{stderr}");
}

#[test]
fn agent_update_warns_about_drifted_sibling_platforms_on_stderr() {
    let world = agent_drifted_on_one_platform();
    let output = world.run(&["agent", "update", "rust-agent"]);
    output.assert_success();

    let stdout = &output.stdout;
    let stderr = &output.stderr;
    assert!(stdout.contains("Installed rust-agent"), "{stdout}");
    assert!(stdout.contains("for claude"), "{stdout}");
    assert!(stderr.contains("cursor"), "{stderr}");
    assert!(
        stderr.contains("cmx agent update rust-agent --platform <platform> --force"),
        "{stderr}"
    );
    assert!(stderr.contains("'update' only targets claude"), "{stderr}");
}

/// Devin has no agents. Each command says so in the way that it reports other failures.
#[test]
fn a_platform_without_agents_is_refused_as_any_other_failure() {
    const REASON: &str =
        "The devin platform does not support agents. devin has no native agent concept.";
    let world = populated();
    let before = world.fs.snapshot_files();
    let refused = |args: &[&str]| {
        let outcome = world.run(&[&["--platform", "devin"], args].concat());
        assert!(!outcome.success, "{}", outcome.stdout);
        assert_eq!(world.fs.snapshot_files(), before);
        (outcome.stdout, outcome.stderr)
    };

    assert_eq!(
        refused(&["agent", "install", "rust-agent", "guidelines:other"]),
        (
            format!("Failed: rust-agent — {REASON}\nFailed: guidelines:other — {REASON}\n"),
            String::new()
        )
    );
    assert_eq!(
        refused(&["agent", "install", "--all"]),
        (String::new(), format!("Error: {REASON}\n"))
    );
    let (stdout, stderr) = refused(&["agent", "install"]);
    assert_eq!(stdout, "");
    assert!(stderr.contains("Provide artifact name(s) or use --all"), "{stderr}");
    assert_eq!(
        refused(&["agent", "uninstall", "rust-agent"]),
        (
            "Not found (nothing to uninstall): rust-agent. It is installed for claude. \
             Re-run with '--platform claude'.\n"
                .to_string(),
            String::new()
        )
    );
}

/// A populated world whose source also has a skill that nobody closed the frontmatter of.
fn with_malformed_skill() -> World {
    let world = populated();
    world
        .fs
        .add_file(world.source_root.join("broken-skill/SKILL.md"), "---\ndescription: Oops\n");
    world
}

const MALFORMED_NOTICE: &str = "Warning: source 'guidelines': skipped skill \
    '/work/guidelines/broken-skill/SKILL.md': no second '---' line closes its frontmatter\n";

#[test]
fn installing_a_malformed_skill_says_why_it_is_not_found() {
    let world = with_malformed_skill();
    let output = world.run(&["skill", "install", "broken-skill"]);
    assert!(!output.success, "{}", output.stdout);
    assert_eq!(output.stderr, MALFORMED_NOTICE);
}

#[test]
fn a_command_that_fails_with_an_error_gives_the_notice_and_its_own_error() {
    let world = with_malformed_skill();
    let output = world.run(&["info", "broken-skill"]);
    assert!(!output.success, "{}", output.stdout);
    let error = output.stderr.strip_prefix(MALFORMED_NOTICE).expect(&output.stderr);
    assert!(error.starts_with("Error: ") && error.contains("broken-skill"), "{error}");
}

#[test]
fn installing_all_skills_names_the_one_that_was_skipped() {
    let world = with_malformed_skill();
    let output = world.run(&["skill", "install", "--all"]);
    output.assert_success();
    assert_eq!(output.stderr, MALFORMED_NOTICE);
}

#[test]
fn json_of_outdated_is_the_same_with_a_malformed_skill_in_the_source() {
    let clean = populated().run_json(&["outdated", "--json"]);
    let world = with_malformed_skill();
    assert_eq!(world.run_json(&["outdated", "--json"]), clean);
    assert_eq!(world.run(&["outdated", "--json"]).stderr, MALFORMED_NOTICE);
}

#[test]
fn a_clean_source_gives_no_notice() {
    let output = populated().run(&["outdated"]);
    output.assert_success();
    assert_eq!(output.stderr, "");
}

/// The set is made from one source. That another one cannot be scanned is worth a
/// notice, and does not turn the success into a failure.
#[test]
fn a_source_that_cannot_be_scanned_does_not_fail_a_command_that_succeeded() {
    let world = populated();
    add_plugin(&world);
    let mut sources: SourcesFile = world.read_json(&world.config_dir.join("sources.json"));
    let mut other = sources.sources["guidelines"].clone();
    other.path = Some(PathBuf::from("/work/other"));
    sources.sources.insert("other".to_string(), other);
    world.write_json(&world.config_dir.join("sources.json"), &sources);
    world.fs.add_file("/work/other/.claude-plugin/marketplace.json", "not JSON");

    let output = world.run(&[
        "set",
        "create",
        "seeded",
        "--from-plugin",
        "guidelines:workbench",
    ]);
    output.assert_success();
    assert!(
        output.stderr.contains("/work/other/.claude-plugin/marketplace.json"),
        "{}",
        output.stderr
    );
}

const EDITED_SKILL_REFUSED: &str = "'focus-skill' has local modifications. Use --force to \
     overwrite, or 'cmx skill diff focus-skill' to review changes first.";

/// Run a command that installs a skill for Claude and Codex, where the source has a newer
/// version and the copy of Claude was edited. It must fail, update the copy of Codex and
/// leave the edit alone. Its stdout is returned.
fn install_refused_for_claude_only(args: &[&str]) -> String {
    let world = World::new();
    let source = world.source_root.join("focus-skill/SKILL.md");
    let claude = world.home.join(".claude/skills/focus-skill/SKILL.md");
    let codex = world.home.join(".agents/skills/focus-skill/SKILL.md");
    world.fs.add_file(&source, versioned_skill("A test skill", "1.0.0"));
    world.register_source("guidelines", &world.source_root);
    world.configure(vec![Platform::Claude, Platform::Codex], vec![]);
    world.run(&["skill", "install", "focus-skill"]).assert_success();
    let member = SetMember {
        kind: ArtifactKind::Skill,
        name: "focus-skill".to_string(),
        source: Some("guidelines".to_string()),
    };
    let focus = SetDef {
        description: None,
        state: SetState::Inactive,
        members: vec![member],
    };
    world.write_json(
        &world.config_dir.join("sets.json"),
        &SetsFile {
            version: 1,
            sets: [("focus".to_string(), focus)].into(),
        },
    );
    let edited = versioned_skill("Claude local edit", "1.0.0");
    let newer = versioned_skill("A test skill", "2.0.0");
    world.fs.add_file(&claude, edited.clone());
    world.fs.add_file(&source, newer.clone());

    let outcome = world.run(args);

    assert!(!outcome.success, "{}", outcome.stdout);
    assert_eq!(world.fs.get_file_content(&claude).unwrap(), edited.as_bytes());
    assert_eq!(world.fs.get_file_content(&codex).unwrap(), newer.as_bytes());
    outcome.stdout
}

#[test]
fn skill_install_names_the_platform_that_refused_and_fails() {
    let stdout = install_refused_for_claude_only(&["skill", "install", "focus-skill"]);
    assert!(stdout.contains("Installed focus-skill v2.0.0 (skill) for codex"), "{stdout}");
    assert!(
        stdout.contains(&format!("Failed: focus-skill for claude — {EDITED_SKILL_REFUSED}\n")),
        "{stdout}"
    );
}

#[test]
fn set_activate_names_the_platform_that_refused_and_fails() {
    let stdout = install_refused_for_claude_only(&["set", "activate", "focus", "--apply"]);
    assert!(stdout.contains("Set 'focus' partially activated:"), "{stdout}");
    assert!(
        stdout.contains(&format!(
            "skill focus-skill: partially installed (failed for claude: {EDITED_SKILL_REFUSED})\n"
        )),
        "{stdout}"
    );
}

#[test]
fn install_all_and_update_all_name_the_one_that_refused_and_do_the_others() {
    for action in ["install", "update"] {
        let world = World::new();
        let release = |version: &str| {
            for name in ["a", "b", "c"] {
                world.fs.add_file(
                    world.source_root.join(name).join("SKILL.md"),
                    versioned_skill("A test skill", version),
                );
            }
        };
        release("1.0.0");
        world.register_source("guidelines", &world.source_root);
        world.run(&["skill", "install", "--all"]).assert_success();
        let edited = world.home.join(".claude/skills/b/SKILL.md");
        world.fs.add_file(&edited, "edited by hand");
        release("2.0.0");

        let outcome = world.run(&["skill", action, "--all"]);

        assert!(!outcome.success, "{}", outcome.stdout);
        let lines: Vec<&str> = outcome.stdout.lines().collect();
        let [a, c, b] = lines.as_slice() else {
            panic!("expected three lines: {}", outcome.stdout);
        };
        assert!(a.starts_with("Installed a v2.0.0 (skill) for claude"), "{a}");
        assert!(c.starts_with("Installed c v2.0.0 (skill) for claude"), "{c}");
        assert!(b.starts_with("Failed: b for claude — 'b' has local modifications."), "{b}");
        assert_eq!(outcome.stderr, "");
        assert_eq!(world.fs.get_file_content(&edited).unwrap(), b"edited by hand");
    }
}

/// A world where the agent and the skill of the source are in the set `work`.
fn with_agent_and_skill_in_a_set() -> World {
    let world = World::new();
    world
        .fs
        .add_file(world.source_root.join("agents/rust-agent.md"), versioned_agent("1.0.0"));
    world.fs.add_file(
        world.source_root.join("focus-skill/SKILL.md"),
        versioned_skill("A test skill", "1.0.0"),
    );
    world.register_source("guidelines", &world.source_root);
    let member = |kind, name: &str| SetMember {
        kind,
        name: name.to_string(),
        source: Some("guidelines".to_string()),
    };
    let work = SetDef {
        description: None,
        state: SetState::Inactive,
        members: vec![
            member(ArtifactKind::Agent, "rust-agent"),
            member(ArtifactKind::Skill, "focus-skill"),
        ],
    };
    let sets = [("work".to_string(), work)].into();
    world.write_json(&world.config_dir.join("sets.json"), &SetsFile { version: 1, sets });
    world
}

fn state_of_work(world: &World) -> SetState {
    let sets: SetsFile = world.read_json(&world.config_dir.join("sets.json"));
    sets.sets["work"].state
}

#[test]
fn uninstall_names_the_one_that_failed_and_removes_the_others() {
    let world = World::new();
    for name in ["a", "b", "c"] {
        world.fs.add_file(
            world.source_root.join(name).join("SKILL.md"),
            versioned_skill("A test skill", "1.0.0"),
        );
    }
    world.register_source("guidelines", &world.source_root);
    world.run(&["skill", "install", "--all"]).assert_success();
    let skills = world.home.join(".claude/skills");
    world.fs.set_fail_on_rename(skills.join(".b.cmx-old"));

    let outcome = world.run(&["skill", "uninstall", "a", "b", "c"]);

    assert!(!outcome.success, "{}", outcome.stdout);
    assert_eq!(outcome.stderr, "");
    assert!(outcome.stdout.contains("Uninstalled a (skill)"), "{}", outcome.stdout);
    assert!(outcome.stdout.contains("Uninstalled c (skill)"), "{}", outcome.stdout);
    assert!(outcome.stdout.contains("\nFailed: b — "), "{}", outcome.stdout);
    assert!(world.exists(&skills.join("b/SKILL.md")));
    assert!(!world.exists(&skills.join("a")) && !world.exists(&skills.join("c")));
}

#[test]
fn set_activate_names_the_member_that_its_source_no_longer_has() {
    let world = with_agent_and_skill_in_a_set();
    world.fs.remove_dir_all(&world.source_root.join("focus-skill")).unwrap();

    let outcome = world.run(&["set", "activate", "work", "--apply"]);

    assert!(!outcome.success, "{}", outcome.stdout);
    assert_eq!(outcome.stderr, "");
    assert!(
        outcome.stdout.starts_with("Set 'work' partially activated:"),
        "{}",
        outcome.stdout
    );
    assert!(
        outcome.stdout.contains("skill focus-skill: unresolvable ("),
        "{}",
        outcome.stdout
    );
    assert!(outcome.stdout.contains("agent rust-agent: installed\n"), "{}", outcome.stdout);
    assert_eq!(state_of_work(&world), SetState::Active);
}

#[test]
fn set_deactivate_and_purge_name_the_member_that_failed() {
    let world = with_agent_and_skill_in_a_set();
    world.run(&["set", "activate", "work", "--apply"]).assert_success();
    let pi_lock = world.config_dir.join("cmx-lock-pi.json");
    world.fs.add_file(&pi_lock, "not JSON");

    let outcome = world.run(&["set", "deactivate", "work", "--apply"]);

    assert!(!outcome.success, "{}", outcome.stdout);
    assert_eq!(outcome.stderr, "");
    let stdout = &outcome.stdout;
    assert!(stdout.starts_with("Set 'work' partially deactivated:"), "{stdout}");
    assert!(stdout.contains("agent rust-agent: uninstalled\n"), "{stdout}");
    assert!(stdout.contains("skill focus-skill: failed ("), "{stdout}");
    assert!(stdout.contains(&pi_lock.display().to_string()), "{stdout}");
    assert_eq!(state_of_work(&world), SetState::Active);

    let purge = world.run(&["set", "delete", "work", "--purge", "--apply"]);

    assert!(!purge.success, "{}", purge.stdout);
    assert!(
        purge.stdout.ends_with(
            "Set 'work' was not deleted because the purge did not uninstall every member.\n"
        ),
        "{}",
        purge.stdout
    );
    assert_eq!(state_of_work(&world), SetState::Active);
}
