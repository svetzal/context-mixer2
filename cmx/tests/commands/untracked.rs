//! Copies that no lock entry records. `update` and `promote` refuse them, so what the
//! commands advise for one must be something that works.

use crate::world::World;
use cmx::platform::Platform;
use cmx::types::LockFile;
use serde_json::Value;
use std::path::PathBuf;

const SOURCE: &str = "---\nname: helper\ndescription: Helps.\nversion: 2.0.0\n---\n# New\n";
const ON_DISK: &str = "---\nname: helper\ndescription: Helps.\n---\n# Old\n";

/// The source `name` has an agent and a skill `helper`, and nothing is installed.
fn world_with_source(name: &str) -> World {
    let world = World::new();
    world.fs.add_file(world.source_root.join("agents/helper.md"), SOURCE);
    world.fs.add_file(world.source_root.join("helper/SKILL.md"), SOURCE);
    world.register_source(name, &world.source_root);
    world.configure(vec![Platform::Claude, Platform::Codex], vec![]);
    world
}

/// Run the command that the only advice in `diff`'s output gives.
fn follow_the_advice(world: &World, diff: &[&str]) {
    let diff = world.run(diff);
    diff.assert_success();
    let advice: Vec<&str> = diff
        .stdout
        .lines()
        .filter_map(|line| Some(line.split_once("  cmx ")?.1))
        .collect();
    assert_eq!(advice.len(), 1, "{}", diff.stdout);
    assert!(diff.stdout.contains("overwrites any edits"), "{}", diff.stdout);
    let args: Vec<&str> = advice[0].split_whitespace().collect();
    world.run(&args).assert_success();
}

#[test]
fn diff_advises_a_command_that_replaces_and_tracks_the_copy() {
    // `promote` refuses an untracked copy too, so the home is no exception.
    for source in ["guidelines", "home"] {
        for (kind, copy, lock) in [
            ("agent", ".claude/agents/helper.md", "cmx-lock.json"),
            ("skill", ".claude/skills/helper/SKILL.md", "cmx-lock.json"),
            ("skill", ".agents/skills/helper/SKILL.md", "cmx-lock-codex.json"),
        ] {
            let world = world_with_source(source);
            let copy = world.home.join(copy);
            world.fs.add_file(&copy, ON_DISK);

            follow_the_advice(&world, &[kind, "diff", "helper"]);

            assert_eq!(world.fs.get_file_content(&copy).unwrap(), SOURCE.as_bytes());
            let lock: LockFile = world.read_json(&world.config_dir.join(lock));
            assert_eq!(lock.packages["helper"].source.repo, source);
        }
    }
}

#[test]
fn diff_advises_the_scope_of_a_copy_in_the_project() {
    let world = world_with_source("guidelines");
    let copy = world.project.join(".claude/skills/helper/SKILL.md");
    world.fs.add_file(&copy, ON_DISK);

    follow_the_advice(&world, &["skill", "diff", "helper"]);

    assert_eq!(world.fs.get_file_content(&copy).unwrap(), SOURCE.as_bytes());
    assert!(!world.exists(&world.home.join(".claude/skills/helper")));
}

#[test]
fn diff_advises_force_when_a_namesake_has_the_lock_entry() {
    let world = world_with_source("guidelines");
    world.run(&["skill", "install", "helper"]).assert_success();
    let copy: PathBuf = world.home.join(".claude/agents/helper.md");
    world.fs.add_file(&copy, ON_DISK);

    follow_the_advice(&world, &["agent", "diff", "helper"]);

    assert_eq!(world.fs.get_file_content(&copy).unwrap(), SOURCE.as_bytes());
}

const UPDATE: &str = "cmx <kind> update <name>";
const INSTALL: &str = "cmx <kind> install <source>:<name>";

#[test]
fn outdated_advises_install_for_untracked_copies_and_update_for_tracked_ones() {
    let world = world_with_source("guidelines");
    world.fs.add_file(world.home.join(".claude/agents/helper.md"), ON_DISK);

    let untracked = world.run(&["outdated"]).stdout;
    assert!(untracked.contains(INSTALL), "{untracked}");
    assert!(!untracked.contains(UPDATE), "{untracked}");
    assert!(!untracked.contains("--local"), "{untracked}");

    world.run(&["agent", "install", "guidelines:helper"]).assert_success();
    let newer = SOURCE.replace("2.0.0", "3.0.0");
    world.fs.add_file(world.source_root.join("agents/helper.md"), newer);
    let tracked = world.run(&["outdated"]).stdout;
    assert!(tracked.contains(UPDATE), "{tracked}");
    assert!(!tracked.contains(INSTALL), "{tracked}");

    world.fs.add_file(world.project.join(".claude/skills/helper/SKILL.md"), ON_DISK);
    let both = world.run(&["outdated"]).stdout;
    assert!(both.contains(UPDATE) && both.contains(INSTALL), "{both}");
    assert!(both.contains("--local"), "{both}");
}

/// The status says whether a lock entry records the copy, not whether it has a version.
#[test]
fn outdated_calls_a_tracked_copy_without_a_version_outdated() {
    let world = world_with_source("guidelines");
    let source = world.source_root.join("agents/helper.md");
    let status =
        || -> Value { world.run_json(&["outdated", "--json"])["artifacts"][0]["status"].clone() };

    world.fs.add_file(&source, ON_DISK);
    world.fs.add_file(world.home.join(".claude/agents/helper.md"), "# Older\n");
    assert_eq!(status(), "untracked");

    world.run(&["agent", "install", "helper"]).assert_success();
    world.fs.add_file(&source, SOURCE);
    assert_eq!(status(), "outdated");
    world.run(&["agent", "update", "helper"]).assert_success();
}
