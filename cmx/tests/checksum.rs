//! Artifact and file checksumming.

use cmx::checksum::{checksum_artifact, checksum_dir, checksum_file};
use cmx::gateway::fakes::FakeFilesystem;
use cmx::types::ArtifactKind;
use std::path::Path;

const DIR: &str = "/work/artifact";

// --- File checksum ---

#[test]
fn checksum_file_produces_sha256_prefix() {
    let fs = FakeFilesystem::new();
    let dir = Path::new(DIR);
    let path = dir.join("file.md");
    fs.add_file(&path, b"hello world");
    let cs = checksum_file(&path, &fs).unwrap();
    assert!(cs.starts_with("sha256:"), "expected sha256: prefix, got: {cs}");
}

#[test]
fn checksum_file_is_deterministic() {
    let fs = FakeFilesystem::new();
    let dir = Path::new(DIR);
    let path = dir.join("file.md");
    fs.add_file(&path, b"deterministic content");
    let cs1 = checksum_file(&path, &fs).unwrap();
    let cs2 = checksum_file(&path, &fs).unwrap();
    assert_eq!(cs1, cs2);
}

#[test]
fn checksum_file_differs_for_different_content() {
    let fs = FakeFilesystem::new();
    let dir = Path::new(DIR);
    let path_a = dir.join("a.md");
    let path_b = dir.join("b.md");
    fs.add_file(&path_a, b"content A");
    fs.add_file(&path_b, b"content B");
    let cs_a = checksum_file(&path_a, &fs).unwrap();
    let cs_b = checksum_file(&path_b, &fs).unwrap();
    assert_ne!(cs_a, cs_b);
}

#[test]
fn checksum_file_same_content_same_checksum() {
    let fs = FakeFilesystem::new();
    let dir = Path::new(DIR);
    let path_a = dir.join("a.md");
    let path_b = dir.join("b.md");
    let content = b"identical content";
    fs.add_file(&path_a, content);
    fs.add_file(&path_b, content);
    let cs_a = checksum_file(&path_a, &fs).unwrap();
    let cs_b = checksum_file(&path_b, &fs).unwrap();
    assert_eq!(cs_a, cs_b);
}

// --- Directory checksum ---

#[test]
fn checksum_dir_is_deterministic() {
    let fs = FakeFilesystem::new();
    let dir = Path::new(DIR);
    fs.add_file(dir.join("SKILL.md"), b"# Skill\n");
    fs.add_file(dir.join("prompt.md"), b"# Prompt\n");

    let cs1 = checksum_dir(dir, &fs).unwrap();
    let cs2 = checksum_dir(dir, &fs).unwrap();
    assert_eq!(cs1, cs2);
}

#[test]
fn checksum_dir_changes_when_file_content_changes() {
    let fs = FakeFilesystem::new();
    let dir = Path::new(DIR);
    let file = dir.join("SKILL.md");
    fs.add_file(&file, b"# Original\n");

    let cs_before = checksum_dir(dir, &fs).unwrap();
    fs.add_file(&file, b"# Modified\n");
    let cs_after = checksum_dir(dir, &fs).unwrap();

    assert_ne!(cs_before, cs_after);
}

#[test]
fn checksum_dir_excludes_dotfiles() {
    let fs = FakeFilesystem::new();
    let dir = Path::new(DIR);
    fs.add_file(dir.join("SKILL.md"), b"# Skill\n");

    let cs_without = checksum_dir(dir, &fs).unwrap();

    // Add a dotfile — checksum must not change
    fs.add_file(dir.join(".DS_Store"), b"mac metadata");
    let cs_with = checksum_dir(dir, &fs).unwrap();

    assert_eq!(cs_without, cs_with, "dotfiles must not affect the directory checksum");
}

#[test]
fn checksum_dir_changes_when_new_file_added() {
    let fs = FakeFilesystem::new();
    let dir = Path::new(DIR);
    fs.add_file(dir.join("SKILL.md"), b"# Skill\n");

    let cs_before = checksum_dir(dir, &fs).unwrap();
    fs.add_file(dir.join("extra.md"), b"# Extra\n");
    let cs_after = checksum_dir(dir, &fs).unwrap();

    assert_ne!(cs_before, cs_after);
}

// --- checksum_artifact dispatch ---

#[test]
fn checksum_artifact_agent_dispatches_to_checksum_file() {
    let fs = FakeFilesystem::new();
    let dir = Path::new(DIR);
    let path = dir.join("my-agent.md");
    fs.add_file(&path, b"# Agent\n");

    let via_artifact = checksum_artifact(&path, ArtifactKind::Agent, &fs).unwrap();
    let via_file = checksum_file(&path, &fs).unwrap();

    assert_eq!(via_artifact, via_file, "checksum_artifact(Agent) must match checksum_file");
}

#[test]
fn checksum_artifact_skill_dispatches_to_checksum_dir() {
    let fs = FakeFilesystem::new();
    let dir = Path::new(DIR);
    fs.add_file(dir.join("SKILL.md"), b"# Skill\n");
    fs.add_file(dir.join("prompt.md"), b"# Prompt\n");

    let via_artifact = checksum_artifact(dir, ArtifactKind::Skill, &fs).unwrap();
    let via_dir = checksum_dir(dir, &fs).unwrap();

    assert_eq!(via_artifact, via_dir, "checksum_artifact(Skill) must match checksum_dir");
}
