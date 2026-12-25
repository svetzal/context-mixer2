//! Scans marketplace-structured plugin repos.

use crate::error::Result;
use cmx_core::error::CmxError;
use std::path::Path;

use crate::gateway::Filesystem;
use crate::plugin_types::{Marketplace, MarketplaceEntry, PluginSource};
use crate::scan::{
    FrontmatterProblem, ParseOutcome, ScanWarning, try_parse_artifact, walk_dir_with,
};
use crate::types::Artifact;
use crate::types::ArtifactKind;

/// Read and parse a marketplace manifest. A malformed one is reported with its
/// path: a scan covers every registered source, so the JSON error alone would
/// not say which source to fix.
fn read_marketplace(marketplace_path: &Path, fs: &dyn Filesystem) -> Result<Marketplace> {
    let content = fs.read_to_string(marketplace_path)?;
    let manifest = serde_json::from_str(&content).map_err(|source| CmxError::Json {
        context: format!("Failed to parse {}", marketplace_path.display()),
        path: marketplace_path.to_path_buf(),
        source,
    })?;
    Ok(manifest)
}

pub(crate) fn scan_marketplace_with(
    root: &Path,
    marketplace_path: &Path,
    fs: &dyn Filesystem,
    warnings: &mut Vec<ScanWarning>,
) -> Result<Vec<Artifact>> {
    let manifest = read_marketplace(marketplace_path, fs)?;

    let mut artifacts = Vec::new();

    for plugin in &manifest.plugins {
        scan_marketplace_entry(root, plugin, &mut artifacts, fs, warnings);
    }

    Ok(artifacts)
}

/// Scans a single marketplace plugin entry, appending its resolved artifacts.
///
/// Shared by [`scan_marketplace_with`] (which flattens every plugin in a
/// marketplace) and [`scan_marketplace_plugin`] (which resolves a single named
/// plugin for set seeding).
fn scan_marketplace_entry(
    root: &Path,
    plugin: &MarketplaceEntry,
    artifacts: &mut Vec<Artifact>,
    fs: &dyn Filesystem,
    warnings: &mut Vec<ScanWarning>,
) {
    // If explicit agents/skills arrays are present, use them directly
    if !plugin.agents.is_empty() || !plugin.skills.is_empty() {
        scan_marketplace_explicit_arrays(root, plugin, artifacts, fs, warnings);
        return;
    }

    // Otherwise, resolve the source field and walk the directory
    match &plugin.source {
        Some(PluginSource::Local(source_path)) => {
            let resolved = root.join(source_path);
            if fs.exists(&resolved) {
                // One plugin that cannot be read does not hide the other plugins.
                if let Err(error) = walk_dir_with(&resolved, artifacts, warnings, fs) {
                    warnings.push(ScanWarning::skipped_folder(&error));
                }
            } else {
                warnings.push(ScanWarning::declaration(format!(
                    "plugin '{}' source path '{}' does not exist",
                    plugin.name, source_path
                )));
            }
        }
        Some(source @ PluginSource::Remote(_)) => {
            let source_type = source.source_type_name();
            warnings.push(ScanWarning::declaration(format!(
                "plugin '{}' uses remote source type '{}' which is not yet supported",
                plugin.name, source_type
            )));
        }
        None => {
            // No source and no explicit arrays — nothing to scan
        }
    }
}

/// Result of resolving a single named plugin from a marketplace, for set seeding.
pub(crate) enum PluginScan {
    /// The plugin was found and its artifacts resolved (possibly empty, if the
    /// declared paths don't exist — see accumulated warnings).
    Found(Vec<Artifact>),
    /// No plugin with the given name exists in the marketplace.
    NotFound,
    /// The plugin has no explicit `agents`/`skills` arrays and its `source` is
    /// a remote source type that cmx cannot yet expand.
    RemoteUnsupported(String),
}

/// Resolves a single named plugin from a marketplace file, for `cmx set create --from-plugin`.
///
/// Unlike [`scan_marketplace_with`], which flattens every plugin in the
/// marketplace, this looks up one [`MarketplaceEntry`] by name so a set can be
/// seeded from it without requiring the artifacts to already be installed.
pub(crate) fn scan_marketplace_plugin(
    root: &Path,
    marketplace_path: &Path,
    plugin_name: &str,
    fs: &dyn Filesystem,
    warnings: &mut Vec<ScanWarning>,
) -> Result<PluginScan> {
    let manifest = read_marketplace(marketplace_path, fs)?;

    let Some(plugin) = manifest.plugins.iter().find(|p| p.name == plugin_name) else {
        return Ok(PluginScan::NotFound);
    };

    if plugin.agents.is_empty() && plugin.skills.is_empty() {
        if let Some(source @ PluginSource::Remote(_)) = &plugin.source {
            let source_type = source.source_type_name();
            return Ok(PluginScan::RemoteUnsupported(source_type.to_string()));
        }
    }

    let mut artifacts = Vec::new();
    scan_marketplace_entry(root, plugin, &mut artifacts, fs, warnings);
    Ok(PluginScan::Found(artifacts))
}

fn scan_marketplace_explicit_arrays(
    root: &Path,
    plugin: &MarketplaceEntry,
    artifacts: &mut Vec<Artifact>,
    fs: &dyn Filesystem,
    warnings: &mut Vec<ScanWarning>,
) {
    for path_str in &plugin.agents {
        let full_path = root.join(path_str);
        if !fs.exists(&full_path) {
            warnings.push(ScanWarning::declaration(format!(
                "marketplace declares agent '{path_str}' but path does not exist"
            )));
            continue;
        }
        add_declared(ArtifactKind::Agent, &full_path, artifacts, fs, warnings);
    }

    for path_str in &plugin.skills {
        let full_path = root.join(path_str);
        if !fs.exists(&full_path) {
            warnings.push(ScanWarning::declaration(format!(
                "marketplace declares skill '{path_str}' but path does not exist"
            )));
            continue;
        }
        let skill_md = full_path.join("SKILL.md");
        if !fs.exists(&skill_md) {
            warnings.push(ScanWarning::declaration(format!(
                "marketplace declares skill '{path_str}' but SKILL.md is missing"
            )));
            continue;
        }
        add_declared(ArtifactKind::Skill, &full_path, artifacts, fs, warnings);
    }
}

/// Add the artifact at `path`, or a warning. The manifest says that there is one, so
/// a file that makes no claim to be an artifact needs a warning too.
fn add_declared(
    kind: ArtifactKind,
    path: &Path,
    artifacts: &mut Vec<Artifact>,
    fs: &dyn Filesystem,
    warnings: &mut Vec<ScanWarning>,
) {
    match try_parse_artifact(kind, path, fs) {
        ParseOutcome::Found(artifact) => artifacts.push(artifact),
        ParseOutcome::Skipped(warning) => warnings.push(warning),
        ParseOutcome::NotAnArtifact => {
            warnings.push(ScanWarning::skipped_artifact(kind, path, &FrontmatterProblem::Absent));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::fakes::FakeFilesystem;
    use crate::scan::ScanWarningKind;
    use crate::test_support::{agent_content, skill_content};

    fn marketplace_json(plugins_json: &str) -> String {
        format!(r#"{{"name":"test","plugins":[{plugins_json}]}}"#)
    }

    fn run(
        fs: &FakeFilesystem,
        root: &str,
        marketplace: &str,
    ) -> (Vec<Artifact>, Vec<ScanWarning>) {
        let mut warnings = Vec::new();
        let artifacts =
            scan_marketplace_with(Path::new(root), Path::new(marketplace), fs, &mut warnings)
                .unwrap();
        (artifacts, warnings)
    }

    #[test]
    fn empty_plugins_array_returns_no_artifacts_and_no_warnings() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/.claude-plugin/marketplace.json", r#"{"name":"test","plugins":[]}"#);
        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert!(artifacts.is_empty());
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn no_plugins_key_returns_no_artifacts_and_no_warnings() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/.claude-plugin/marketplace.json", r#"{"name":"test"}"#);
        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert!(artifacts.is_empty());
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn plugin_with_relative_source_path_walks_directory() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(r#"{"name":"my-plugin","source":"./plugins/my-plugin"}"#),
        );
        fs.add_file(
            "/repo/plugins/my-plugin/agents/reviewer.md",
            agent_content("reviewer", "Reviews code"),
        );
        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0].name, "reviewer");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn plugin_with_non_existent_source_path_produces_warning() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(r#"{"name":"ghost-plugin","source":"./nonexistent"}"#),
        );
        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert!(artifacts.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].message.contains("ghost-plugin"),
            "unexpected: {}",
            warnings[0].message
        );
        assert!(
            warnings[0].message.contains("does not exist"),
            "unexpected: {}",
            warnings[0].message
        );
    }

    #[test]
    fn plugin_with_object_source_produces_not_yet_supported_warning() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(
                r#"{"name":"remote-plugin","source":{"source":"url","url":"https://example.com"}}"#,
            ),
        );
        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert!(artifacts.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].message.contains("not yet supported"),
            "unexpected: {}",
            warnings[0].message
        );
    }

    #[test]
    fn plugin_with_explicit_agents_array_returns_agent_artifacts() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(r#"{"name":"my-plugin","agents":["./agents/my-agent.md"]}"#),
        );
        fs.add_file("/repo/agents/my-agent.md", agent_content("my-agent", "Does things"));
        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0].name, "my-agent");
        assert_eq!(artifacts[0].kind, ArtifactKind::Agent);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn plugin_with_explicit_skills_array_returns_skill_artifacts() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(r#"{"name":"my-plugin","skills":["./skills/my-skill"]}"#),
        );
        fs.add_file("/repo/skills/my-skill/SKILL.md", skill_content("A skill"));
        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0].name, "my-skill");
        assert_eq!(artifacts[0].kind, ArtifactKind::Skill);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn missing_agent_path_in_explicit_array_produces_warning_and_continues() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(
                r#"{"name":"my-plugin","agents":["./agents/missing.md","./agents/present.md"]}"#,
            ),
        );
        fs.add_file("/repo/agents/present.md", agent_content("present", "Present agent"));
        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0].name, "present");
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].message.contains("missing.md"),
            "unexpected: {}",
            warnings[0].message
        );
    }

    #[test]
    fn missing_skill_path_in_explicit_array_produces_warning_and_skips() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(r#"{"name":"my-plugin","skills":["./skills/ghost"]}"#),
        );
        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert!(artifacts.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].message.contains("ghost"), "unexpected: {}", warnings[0].message);
    }

    #[test]
    fn skill_path_exists_but_skill_md_missing_produces_warning() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(r#"{"name":"my-plugin","skills":["./skills/my-skill"]}"#),
        );
        fs.add_file("/repo/skills/my-skill/tool.py", "code");
        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert!(artifacts.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].message.contains("SKILL.md is missing"),
            "unexpected: {}",
            warnings[0].message
        );
    }

    #[test]
    fn declared_artifacts_that_cannot_be_used_each_give_a_warning() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(
                r#"{"name":"my-plugin","agents":["./agents/plain.md","./agents/open.md","./agents/good.md"],"skills":["./skills/bare"]}"#,
            ),
        );
        fs.add_file("/repo/agents/plain.md", "# No frontmatter\n");
        fs.add_file("/repo/agents/open.md", "---\nname: open\n");
        fs.add_file("/repo/agents/good.md", agent_content("good", "Works"));
        fs.add_file("/repo/skills/bare/SKILL.md", "# No frontmatter\n");

        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0].name, "good");
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        for (warning, file) in warnings.iter().zip(["plain.md", "open.md", "bare/SKILL.md"]) {
            assert_eq!(warning.kind, ScanWarningKind::Skipped);
            assert!(warning.message.contains(file), "{}", warning.message);
        }
    }

    #[test]
    fn plugin_folder_that_cannot_be_read_does_not_hide_the_other_plugins() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(
                r#"{"name":"locked","source":"./locked"},{"name":"open","source":"./open"}"#,
            ),
        );
        fs.add_file("/repo/locked/agents/hidden.md", agent_content("hidden", "Hidden"));
        fs.add_file("/repo/open/agents/good.md", agent_content("good", "Works"));
        fs.set_fail_on_read("/repo/locked");

        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0].name, "good");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0].kind, ScanWarningKind::Skipped);
        assert!(warnings[0].message.contains("locked"), "{}", warnings[0].message);
    }

    #[test]
    fn plugin_with_both_agents_and_skills_returns_both_kinds() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(
                r#"{"name":"my-plugin","agents":["./agents/my-agent.md"],"skills":["./skills/my-skill"]}"#,
            ),
        );
        fs.add_file("/repo/agents/my-agent.md", agent_content("my-agent", "An agent"));
        fs.add_file("/repo/skills/my-skill/SKILL.md", skill_content("A skill"));
        let (artifacts, warnings) = run(&fs, "/repo", "/repo/.claude-plugin/marketplace.json");
        assert_eq!(artifacts.len(), 2);
        assert!(warnings.is_empty(), "{warnings:?}");
        let kinds: Vec<_> = artifacts.iter().map(|a| a.kind).collect();
        assert!(kinds.contains(&ArtifactKind::Agent));
        assert!(kinds.contains(&ArtifactKind::Skill));
    }

    fn run_plugin(
        fs: &FakeFilesystem,
        root: &str,
        marketplace: &str,
        plugin_name: &str,
    ) -> (PluginScan, Vec<ScanWarning>) {
        let mut warnings = Vec::new();
        let scan = scan_marketplace_plugin(
            Path::new(root),
            Path::new(marketplace),
            plugin_name,
            fs,
            &mut warnings,
        )
        .unwrap();
        (scan, warnings)
    }

    #[test]
    fn scan_marketplace_plugin_finds_named_plugin_with_agent_and_skill() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(
                r#"{"name":"my-plugin","agents":["./agents/my-agent.md"],"skills":["./skills/my-skill"]}"#,
            ),
        );
        fs.add_file("/repo/agents/my-agent.md", agent_content("my-agent", "An agent"));
        fs.add_file("/repo/skills/my-skill/SKILL.md", skill_content("A skill"));
        let (scan, warnings) =
            run_plugin(&fs, "/repo", "/repo/.claude-plugin/marketplace.json", "my-plugin");
        let PluginScan::Found(artifacts) = scan else {
            panic!("expected Found");
        };
        assert_eq!(artifacts.len(), 2);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn scan_marketplace_plugin_returns_not_found_for_unknown_name() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(r#"{"name":"my-plugin","agents":["./agents/my-agent.md"]}"#),
        );
        let (scan, _warnings) =
            run_plugin(&fs, "/repo", "/repo/.claude-plugin/marketplace.json", "ghost-plugin");
        assert!(matches!(scan, PluginScan::NotFound));
    }

    #[test]
    fn scan_marketplace_plugin_reports_remote_source_as_unsupported() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(
                r#"{"name":"remote-plugin","source":{"source":"url","url":"https://example.com"}}"#,
            ),
        );
        let (scan, _warnings) =
            run_plugin(&fs, "/repo", "/repo/.claude-plugin/marketplace.json", "remote-plugin");
        match scan {
            PluginScan::RemoteUnsupported(t) => assert_eq!(t, "url"),
            _ => panic!("expected RemoteUnsupported"),
        }
    }
}
