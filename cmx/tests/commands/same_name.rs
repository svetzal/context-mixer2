//! An agent and a skill with one name. A lock file has one entry for each name, so it
//! can only track the one that was installed last. The other is untracked, and no
//! command may use the entry of its namesake for it.

use crate::world::World;
use cmx::platform::Platform;
use cmx::types::{ArtifactKind, LockFile, SetDef, SetMember, SetState, SetsFile};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Each kind as the one installed last, with the kind that lost its entry to it.
const LAST_AND_REPLACED: [(ArtifactKind, ArtifactKind); 2] = [
    (ArtifactKind::Skill, ArtifactKind::Agent),
    (ArtifactKind::Agent, ArtifactKind::Skill),
];

fn version(kind: ArtifactKind) -> &'static str {
    match kind {
        ArtifactKind::Agent => "1.0.0",
        ArtifactKind::Skill => "2.0.0",
    }
}

fn content(kind: ArtifactKind, version: &str) -> String {
    format!("---\nname: twin\ndescription: The {kind}.\nversion: {version}\n---\n# The {kind}\n")
}

fn source_file(world: &World, kind: ArtifactKind) -> PathBuf {
    world.source_root.join(match kind {
        ArtifactKind::Agent => "agents/twin.md",
        ArtifactKind::Skill => "twin/SKILL.md",
    })
}

fn installed_file(world: &World, kind: ArtifactKind) -> PathBuf {
    world.home.join(match kind {
        ArtifactKind::Agent => ".claude/agents/twin.md",
        ArtifactKind::Skill => ".claude/skills/twin/SKILL.md",
    })
}

fn read(world: &World, path: &std::path::Path) -> String {
    String::from_utf8(world.fs.get_file_content(path).unwrap()).unwrap()
}

/// The agent `twin` 1.0.0 and the skill `twin` 2.0.0 from one source, both installed,
/// and `last` after the other.
fn twins(last: ArtifactKind, replaced: ArtifactKind) -> World {
    let world = World::new();
    for kind in [last, replaced] {
        world.fs.add_file(source_file(&world, kind), content(kind, version(kind)));
    }
    world.register_source("guidelines", &world.source_root);
    world.configure(vec![Platform::Claude], vec![]);
    for kind in [replaced, last] {
        world.run(&[&kind.to_string(), "install", "twin"]).assert_success();
    }
    let lock: LockFile = world.read_json(&world.config_dir.join("cmx-lock.json"));
    assert_eq!(lock.packages.len(), 1);
    assert_eq!(lock.packages["twin"].artifact_type, last);
    world
}

/// The source gets a newer version of the artifact of `kind`.
fn release(world: &World, kind: ArtifactKind, version: &str) {
    world.fs.add_file(source_file(world, kind), content(kind, version));
}

#[test]
fn info_shows_the_replaced_one_as_untracked_with_its_own_data() {
    for (last, replaced) in LAST_AND_REPLACED {
        let world = twins(last, replaced);

        let info = world.run_json(&[&replaced.to_string(), "info", "twin", "--json"]);
        assert_eq!(info["untracked"], true, "{info}");
        assert_eq!(info["locally_modified"], false, "{info}");
        for field in [
            "version",
            "installed_at",
            "source",
            "source_checksum",
            "installed_checksum",
            "disk_checksum",
        ] {
            assert_eq!(info[field], Value::Null, "{field} in {info}");
        }
        assert_eq!(info["activation_description"], format!("The {replaced}."));
        assert_eq!(info["available_version"], version(replaced));

        let info = world.run_json(&[&last.to_string(), "info", "twin", "--json"]);
        assert_eq!(info["untracked"], false, "{info}");
        assert_eq!(info["version"], version(last));
        assert_eq!(info["available_version"], Value::Null, "{info}");
    }
}

#[test]
fn outdated_lists_only_the_replaced_one_and_as_untracked() {
    for (last, replaced) in LAST_AND_REPLACED {
        let world = twins(last, replaced);
        let outdated = world.run_json(&["outdated", "--json"]);
        assert_eq!(
            outdated["artifacts"],
            json!([{
                "name": "twin",
                "kind": replaced,
                "scope": "global",
                "installed_version": null,
                "available_version": version(replaced),
                "source": "guidelines",
                "status": "untracked",
                "locally_modified": false,
            }])
        );
    }
}

#[test]
fn outdated_lists_both_when_both_are_behind_one_source() {
    for (last, replaced) in LAST_AND_REPLACED {
        let world = twins(last, replaced);
        release(&world, last, "3.0.0");

        let outdated = world.run_json(&["outdated", "--json"]);
        let mut rows: Vec<(String, String)> = outdated["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["kind"].as_str().unwrap().to_string(),
                    row["available_version"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        let mut expected = [
            (last.to_string(), "3.0.0".to_string()),
            (replaced.to_string(), version(replaced).to_string()),
        ];
        rows.sort();
        expected.sort();
        assert_eq!(rows, expected);
    }
}

#[test]
fn list_compares_each_with_the_source_artifact_of_its_own_kind() {
    for (last, replaced) in LAST_AND_REPLACED {
        let world = twins(last, replaced);
        let list = world.run_json(&["list", "--json"]);
        let row = |kind: ArtifactKind| {
            let mut rows = list["artifacts"].as_array().unwrap().iter();
            rows.find(|row| row["kind"] == kind.to_string()).unwrap()
        };

        assert_eq!(row(last)["installed_version"], version(last), "{list}");
        assert_eq!(row(last)["available_version"], version(last), "{list}");
        assert_eq!(row(last)["status"], "ok", "{list}");
        assert_eq!(row(replaced)["available_version"], version(replaced), "{list}");
        assert_eq!(row(replaced)["status"], "outdated", "{list}");
    }
}

#[test]
fn update_all_does_not_take_the_namesake_in_the_source_for_a_change() {
    for (last, replaced) in LAST_AND_REPLACED {
        let world = twins(last, replaced);
        for kind in [last, replaced] {
            let updated = world.run(&[&kind.to_string(), "update", "--all"]);
            updated.assert_success();
            assert_eq!(updated.stdout, format!("All tracked {kind}s are up to date.\n"));
        }
    }
}

#[test]
fn update_all_updates_the_tracked_one_and_leaves_the_replaced_one() {
    for (last, replaced) in LAST_AND_REPLACED {
        let world = twins(last, replaced);
        release(&world, last, "3.0.0");
        release(&world, replaced, "4.0.0");
        for kind in [last, replaced] {
            world.run(&[&kind.to_string(), "update", "--all"]).assert_success();
        }
        assert_eq!(read(&world, &installed_file(&world, last)), content(last, "3.0.0"));
        assert_eq!(
            read(&world, &installed_file(&world, replaced)),
            content(replaced, version(replaced))
        );
    }
}

#[test]
fn update_by_name_refuses_the_replaced_one_as_it_does_any_untracked_copy() {
    for (last, replaced) in LAST_AND_REPLACED {
        let world = twins(last, replaced);
        release(&world, replaced, "4.0.0");
        let before = world.fs.snapshot_files();
        let refused = world.run(&[&replaced.to_string(), "update", "twin"]);
        assert!(!refused.success, "{}", refused.stdout);
        assert_eq!(world.fs.snapshot_files(), before);
    }
}

#[test]
fn diff_does_not_give_the_replaced_one_the_version_of_its_namesake() {
    for (last, replaced) in LAST_AND_REPLACED {
        let world = twins(last, replaced);
        for kind in [last, replaced] {
            release(&world, kind, "3.0.0");
        }

        let diff = world.run(&[&replaced.to_string(), "diff", "twin"]);
        diff.assert_success();
        assert!(diff.stdout.contains("(unversioned)"), "{}", diff.stdout);
        assert!(!diff.stdout.contains("edited locally"), "{}", diff.stdout);

        let diff = world.run(&[&last.to_string(), "diff", "twin"]);
        diff.assert_success();
        assert!(diff.stdout.contains(&format!("({})", version(last))), "{}", diff.stdout);
        assert!(!diff.stdout.contains("edited locally"), "{}", diff.stdout);
    }
}

#[test]
fn install_tracks_an_unchanged_replaced_one_again() {
    for (last, replaced) in LAST_AND_REPLACED {
        let world = twins(last, replaced);
        world.run(&[&replaced.to_string(), "install", "twin"]).assert_success();
        let lock: LockFile = world.read_json(&world.config_dir.join("cmx-lock.json"));
        assert_eq!(lock.packages["twin"].artifact_type, replaced);
    }
}

/// The record that could prove a copy unedited is gone, so a copy that is not what the
/// source has may hold somebody's work.
#[test]
fn install_does_not_overwrite_edits_of_the_replaced_one_without_force() {
    for (last, replaced) in LAST_AND_REPLACED {
        let world = twins(last, replaced);
        let edited = format!("{}My own words.\n", content(replaced, version(replaced)));
        world.fs.add_file(installed_file(&world, replaced), edited.as_str());
        let before = world.fs.snapshot_files();

        for args in [["install", "twin"], ["install", "--all"]] {
            let refused = world.run(&[&replaced.to_string(), args[0], args[1]]);
            assert!(!refused.success, "{}", refused.stdout);
            let said = refused.stdout + &refused.stderr;
            assert!(said.contains("'twin' has local modifications. Use --force"), "{said}");
            assert_eq!(world.fs.snapshot_files(), before);
        }

        world
            .run(&[&replaced.to_string(), "install", "twin", "--force"])
            .assert_success();
        assert_eq!(
            read(&world, &installed_file(&world, replaced)),
            content(replaced, version(replaced))
        );
    }
}

#[test]
fn deactivating_a_set_does_not_remove_edits_of_the_replaced_one_without_force() {
    for (last, replaced) in LAST_AND_REPLACED {
        let world = twins(last, replaced);
        let member = SetMember {
            kind: replaced,
            name: "twin".to_string(),
            source: Some("guidelines".to_string()),
        };
        world.write_json(
            &world.config_dir.join("sets.json"),
            &SetsFile {
                version: 1,
                sets: [(
                    "daily".to_string(),
                    SetDef {
                        description: None,
                        state: SetState::Active,
                        members: vec![member],
                    },
                )]
                .into(),
            },
        );
        let edited = format!("{}My own words.\n", content(replaced, version(replaced)));
        world.fs.add_file(installed_file(&world, replaced), edited.as_str());
        let before = world.fs.snapshot_files();

        let refused = world.run(&["set", "deactivate", "daily", "--apply"]);
        assert!(!refused.success, "{}", refused.stdout);
        assert_eq!(world.fs.snapshot_files(), before);
    }
}
