//! Agents and skills that another tool generated and installed through cmx-core
//! are ordinary tracked artifacts, even when no source is registered for them.
//!
//! `cmf`, which shipped with cmx up to 3.4.1, left such artifacts on people's
//! machines. The lock files below have the shape it wrote.

use crate::world::World;
use cmx::types::ArtifactKind;
use serde_json::json;
use std::path::Path;

const AGENT: &str = "---\nname: shipping\ndescription: Use when shipping Rust.\nversion: 0.3.0\n---\n\n# Shipping\n";
const SKILL: &str = "---\nname: testable\ndescription: Use when testing Rust.\nmetadata:\n  version: 0.3.0\n---\n\n# Testable\n";

/// A home with a generated global agent, and a project with a generated skill.
fn world_with_generated_artifacts() -> World {
    let world = World::new();

    let agent = world.home.join(".claude/agents/shipping.md");
    world.fs.add_file(&agent, AGENT);
    write_lock(
        &world,
        &world.config_dir.join("cmx-lock.json"),
        ("shipping", "agent", "agents/shipping.md"),
        &world.checksum(ArtifactKind::Agent, &agent),
    );

    let skill = world.project.join(".claude/skills/testable");
    world.fs.add_file(skill.join("SKILL.md"), SKILL);
    write_lock(
        &world,
        &world.project.join(".context-mixer/cmx-lock.json"),
        ("testable", "skill", "skills/testable"),
        &world.checksum(ArtifactKind::Skill, &skill),
    );
    world
}

fn write_lock(world: &World, lock: &Path, (name, kind, path): (&str, &str, &str), checksum: &str) {
    world.write_json(
        lock,
        &json!({
            "version": 1,
            "packages": {
                name: {
                    "type": kind,
                    "version": "0.3.0",
                    "installed_at": "2026-12-12T15:38:44.526852+00:00",
                    "source": { "repo": format!("bundled:{name}"), "path": path },
                    "source_checksum": checksum,
                    "installed_checksum": checksum,
                }
            }
        }),
    );
}

#[test]
fn list_shows_generated_artifacts_with_a_missing_source() {
    let listed = world_with_generated_artifacts().run_json(&["list", "--json"]);

    let rows: Vec<_> = listed["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| json!([row["name"], row["scope"], row["source"], row["status"]]))
        .collect();
    assert_eq!(
        rows,
        [
            json!(["shipping", "global", "bundled:shipping", "source_missing"]),
            json!(["testable", "local", "bundled:testable", "source_missing"]),
        ]
    );
}

#[test]
fn doctor_counts_generated_artifacts_as_tracked_without_problems() {
    let survey = world_with_generated_artifacts().run_json(&["doctor", "--local", "--json"]);

    assert_eq!(survey["summary"]["tracked"], 2);
    assert_eq!(survey["artifacts"], json!([]), "nothing needs attention");
}

#[test]
fn uninstall_removes_generated_artifacts_and_their_lock_entries() {
    let world = world_with_generated_artifacts();

    world.run(&["agent", "uninstall", "shipping"]).assert_success();
    world.run(&["skill", "uninstall", "testable", "--local"]).assert_success();

    assert!(!world.exists(&world.home.join(".claude/agents/shipping.md")));
    assert!(!world.exists(&world.project.join(".claude/skills/testable")));
    assert_eq!(world.run_json(&["list", "--json"])["artifacts"], json!([]));
}
