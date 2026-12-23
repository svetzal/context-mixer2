//! Artifact scanning.

use cmx::gateway::fakes::FakeFilesystem;
use cmx::scan::scan_source;
use cmx::types::ArtifactKind;
use std::path::Path;

/// The folder that is scanned.
const SOURCE: &str = "/work/source";

/// A computer that has the source, with nothing in it.
fn empty_source() -> FakeFilesystem {
    let fs = FakeFilesystem::new();
    fs.add_dir(SOURCE);
    fs
}

fn agent_frontmatter(name: &str, description: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n---\n\n# {name}\n")
}

fn skill_frontmatter(description: &str) -> String {
    format!("---\ndescription: {description}\n---\n\n# Skill\n")
}

// --- Walk-based scan (no marketplace.json) ---

#[test]
fn scan_empty_directory_returns_empty() {
    let fs = empty_source();
    let dir = Path::new(SOURCE);
    let result = scan_source(dir, &fs).unwrap();
    assert!(result.artifacts.is_empty());
}

#[test]
fn scan_finds_agent_with_valid_frontmatter() {
    let fs = empty_source();
    let dir = Path::new(SOURCE);
    let agents_dir = dir.join("agents");
    fs.add_file(agents_dir.join("my-agent.md"), agent_frontmatter("my-agent", "Does something"));
    let result = scan_source(dir, &fs).unwrap();
    assert_eq!(result.artifacts.len(), 1);
    assert_eq!(result.artifacts[0].name, "my-agent");
    assert_eq!(result.artifacts[0].description, "Does something");
    assert_eq!(result.artifacts[0].kind, ArtifactKind::Agent);
}

#[test]
fn scan_ignores_md_file_without_agent_frontmatter() {
    let fs = empty_source();
    let dir = Path::new(SOURCE);
    // Missing "name:" field — not an agent
    fs.add_file(dir.join("readme.md"), "---\ndescription: Just a readme\n---\n# Readme\n");
    let result = scan_source(dir, &fs).unwrap();
    assert!(result.artifacts.is_empty(), "expected empty, got {:?}", result.artifacts);
}

#[test]
fn scan_ignores_md_file_without_any_frontmatter() {
    let fs = empty_source();
    let dir = Path::new(SOURCE);
    fs.add_file(dir.join("notes.md"), "# Notes\n\nJust notes.\n");
    let result = scan_source(dir, &fs).unwrap();
    assert!(result.artifacts.is_empty());
}

#[test]
fn scan_finds_skill_with_skill_md() {
    let fs = empty_source();
    let dir = Path::new(SOURCE);
    let skill_dir = dir.join("my-skill");
    fs.add_file(skill_dir.join("SKILL.md"), skill_frontmatter("A useful skill"));
    fs.add_file(skill_dir.join("prompt.md"), "# Prompt\n");

    let result = scan_source(dir, &fs).unwrap();
    assert_eq!(result.artifacts.len(), 1);
    assert_eq!(result.artifacts[0].name, "my-skill");
    assert_eq!(result.artifacts[0].description, "A useful skill");
    assert_eq!(result.artifacts[0].kind, ArtifactKind::Skill);
}

#[test]
fn scan_skips_hidden_directories() {
    let fs = empty_source();
    let dir = Path::new(SOURCE);
    let hidden = dir.join(".hidden");
    fs.add_file(hidden.join("secret-agent.md"), agent_frontmatter("secret-agent", "Hidden"));

    let result = scan_source(dir, &fs).unwrap();
    assert!(result.artifacts.is_empty(), "hidden dirs must be skipped");
}

#[test]
fn scan_finds_multiple_agents_sorted_by_name() {
    let fs = empty_source();
    let dir = Path::new(SOURCE);
    let agents_dir = dir.join("agents");
    fs.add_file(agents_dir.join("zebra.md"), agent_frontmatter("zebra", "Last"));
    fs.add_file(agents_dir.join("alpha.md"), agent_frontmatter("alpha", "First"));
    fs.add_file(agents_dir.join("middle.md"), agent_frontmatter("middle", "Middle"));

    let result = scan_source(dir, &fs).unwrap();
    assert_eq!(result.artifacts.len(), 3);
    let names: Vec<_> = result.artifacts.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["alpha", "middle", "zebra"]);
}

#[test]
fn scan_finds_both_agents_and_skills() {
    let fs = empty_source();
    let dir = Path::new(SOURCE);
    let agents_dir = dir.join("agents");
    fs.add_file(agents_dir.join("agent.md"), agent_frontmatter("agent", "An agent"));
    let skill_dir = dir.join("skill");
    fs.add_file(skill_dir.join("SKILL.md"), skill_frontmatter("A skill"));

    let result = scan_source(dir, &fs).unwrap();
    assert_eq!(result.artifacts.len(), 2);
    let kinds: Vec<_> = result.artifacts.iter().map(|a| a.kind).collect();
    assert!(kinds.contains(&ArtifactKind::Agent));
    assert!(kinds.contains(&ArtifactKind::Skill));
}

// --- Marketplace scan (with .claude-plugin/marketplace.json) ---

#[test]
fn scan_marketplace_finds_declared_agents() {
    let fs = empty_source();
    let dir = Path::new(SOURCE);

    // Write an agent file
    fs.add_file(dir.join("my-agent.md"), agent_frontmatter("my-agent", "Marketplace agent"));

    // Write marketplace manifest
    let plugin_dir = dir.join(".claude-plugin");
    let manifest = serde_json::json!({
        "plugins": [{
            "agents": ["my-agent.md"],
            "skills": []
        }]
    });
    fs.add_file(plugin_dir.join("marketplace.json"), manifest.to_string());

    let result = scan_source(dir, &fs).unwrap();
    assert_eq!(result.artifacts.len(), 1);
    assert_eq!(result.artifacts[0].name, "my-agent");
    assert_eq!(result.artifacts[0].kind, ArtifactKind::Agent);
}

#[test]
fn scan_marketplace_finds_declared_skills() {
    let fs = empty_source();
    let dir = Path::new(SOURCE);

    // Write a skill directory
    let skill_dir = dir.join("my-skill");
    fs.add_file(skill_dir.join("SKILL.md"), skill_frontmatter("Marketplace skill"));

    // Write marketplace manifest
    let plugin_dir = dir.join(".claude-plugin");
    let manifest = serde_json::json!({
        "plugins": [{
            "agents": [],
            "skills": ["my-skill"]
        }]
    });
    fs.add_file(plugin_dir.join("marketplace.json"), manifest.to_string());

    let result = scan_source(dir, &fs).unwrap();
    assert_eq!(result.artifacts.len(), 1);
    assert_eq!(result.artifacts[0].name, "my-skill");
    assert_eq!(result.artifacts[0].kind, ArtifactKind::Skill);
}
