//! Agents and skills that another tool generated and installed through cmx-core
//! are ordinary tracked artifacts, even when no source is registered for them.
//!
//! `cmf`, which shipped with cmx up to 3.4.1, left such artifacts on people's
//! machines. The lock files below have the shape it wrote.

use cmx::checksum;
use cmx::gateway::real::RealFilesystem;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

const AGENT: &str = "---\nname: shipping\ndescription: Use when shipping Rust.\nversion: 0.3.0\n---\n\n# Shipping\n";
const SKILL: &str = "---\nname: testable\ndescription: Use when testing Rust.\nmetadata:\n  version: 0.3.0\n---\n\n# Testable\n";

/// A home with a generated global agent, and a project with a generated skill.
struct Machine {
    _temp: TempDir,
    home: PathBuf,
    project: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let temp = TempDir::new().unwrap();
        let home = temp.path().join("home");
        let project = temp.path().join("project");

        let agent = home.join(".claude/agents/shipping.md");
        write(&agent, AGENT);
        let agent_checksum = checksum::checksum_file(&agent, &RealFilesystem).unwrap();
        write_lock(
            &home.join(".config/context-mixer/cmx-lock.json"),
            "shipping",
            "agent",
            "agents/shipping.md",
            &agent_checksum,
        );

        let skill = project.join(".claude/skills/testable");
        write(&skill.join("SKILL.md"), SKILL);
        let skill_checksum = checksum::checksum_dir(&skill, &RealFilesystem).unwrap();
        write_lock(
            &project.join(".context-mixer/cmx-lock.json"),
            "testable",
            "skill",
            "skills/testable",
            &skill_checksum,
        );

        Self {
            _temp: temp,
            home,
            project,
        }
    }

    fn cmx(&self, args: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_cmx"))
            .args(args)
            .current_dir(&self.project)
            .env("HOME", &self.home)
            .env_remove("CMX_PLATFORM")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "cmx {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn cmx_json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.cmx(args)).unwrap()
    }
}

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn write_lock(lock: &Path, name: &str, kind: &str, path: &str, checksum: &str) {
    let content = json!({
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
    });
    write(lock, &content.to_string());
}

#[test]
fn list_shows_generated_artifacts_with_a_missing_source() {
    let listed = Machine::new().cmx_json(&["list", "--json"]);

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
    let survey = Machine::new().cmx_json(&["doctor", "--local", "--json"]);

    assert_eq!(survey["summary"]["tracked"], 2);
    assert_eq!(survey["artifacts"], json!([]), "nothing needs attention");
}

#[test]
fn uninstall_removes_generated_artifacts_and_their_lock_entries() {
    let machine = Machine::new();

    machine.cmx(&["agent", "uninstall", "shipping"]);
    machine.cmx(&["skill", "uninstall", "testable", "--local"]);

    assert!(!machine.home.join(".claude/agents/shipping.md").exists());
    assert!(!machine.project.join(".claude/skills/testable").exists());
    assert_eq!(machine.cmx_json(&["list", "--json"])["artifacts"], json!([]));
}
