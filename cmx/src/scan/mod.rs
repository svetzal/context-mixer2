//! Artifact detection: walks source repos, matches agents/skills by
//! frontmatter.

use crate::error::{CliError, Result};
use std::fmt::Display;
use std::path::Path;

use crate::gateway::filesystem::Filesystem;
use crate::scan_marketplace;
use crate::types::{Artifact, ArtifactKind};

mod frontmatter;
pub(crate) mod yaml_repair;
pub(crate) use frontmatter::{
    Frontmatter, FrontmatterProblem, artifact_from_frontmatter, parse_agent_frontmatter_str,
    parse_frontmatter_str,
};
pub use frontmatter::{
    extract_field, extract_metadata_field, extract_version, extract_version_from_content,
    split_frontmatter_and_body,
};

// ---------------------------------------------------------------------------
// Warning types
// ---------------------------------------------------------------------------

/// What a [`ScanWarning`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanWarningKind {
    /// Something in the source cannot be read or is malformed, so an artifact may be
    /// missing from what the source seems to provide.
    Skipped,
    /// The marketplace manifest declares something that is not there, or that cmx does
    /// not support.
    Declaration,
}

/// A non-fatal issue encountered while scanning a source (e.g. a malformed
/// artifact that was skipped rather than aborting the whole scan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanWarning {
    /// What the issue is about.
    pub kind: ScanWarningKind,
    /// Human-readable description of the issue.
    pub message: String,
}

impl ScanWarning {
    pub(crate) fn skipped(message: String) -> Self {
        Self {
            kind: ScanWarningKind::Skipped,
            message,
        }
    }

    pub(crate) fn declaration(message: String) -> Self {
        Self {
            kind: ScanWarningKind::Declaration,
            message,
        }
    }

    /// The warning for a folder whose artifacts are unknown, because of `error`.
    pub(crate) fn skipped_folder(error: &CliError) -> Self {
        Self::skipped(format!("skipped a folder: {error}"))
    }

    /// The warning for the file at `path`, which should define an artifact of `kind`.
    pub(crate) fn skipped_artifact(kind: ArtifactKind, path: &Path, reason: &dyn Display) -> Self {
        Self::skipped(format!("skipped {kind} '{}': {reason}", path.display()))
    }
}

/// Artifacts found in a source repo, plus any non-fatal warnings.
#[derive(Debug)]
pub struct ScanResult {
    /// Agents and skills discovered in the source.
    pub artifacts: Vec<Artifact>,
    /// Non-fatal issues encountered while scanning (skipped/malformed entries).
    pub warnings: Vec<ScanWarning>,
}

// ---------------------------------------------------------------------------
// Testable variant (accepts injected Filesystem)
// ---------------------------------------------------------------------------

/// Scan a source repository rooted at `root` for agents and skills, either as
/// a marketplace-structured plugin repo or a bare directory of artifacts.
///
/// Fails when `root` itself cannot be read. What cannot be read or understood below it
/// is left out, with a warning.
pub fn scan_source(root: &Path, fs: &dyn Filesystem) -> Result<ScanResult> {
    let marketplace = root.join(".claude-plugin").join("marketplace.json");
    let mut warnings = Vec::new();

    let mut artifacts = if fs.exists(&marketplace) {
        scan_marketplace::scan_marketplace_with(root, &marketplace, fs, &mut warnings)?
    } else {
        let mut arts = Vec::new();
        walk_dir_with(root, &mut arts, &mut warnings, fs)?;
        arts
    };

    artifacts.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(ScanResult {
        artifacts,
        warnings,
    })
}

/// What was found at a path where an artifact can be.
#[derive(Debug)]
pub(crate) enum ParseOutcome {
    /// A valid artifact.
    Found(Artifact),
    /// Nothing that claims to be an artifact, such as a README among the agents.
    NotAnArtifact,
    /// Something that claims to be an artifact, and that cannot be used.
    Skipped(ScanWarning),
}

pub(crate) fn try_parse_artifact(
    kind: ArtifactKind,
    path: &Path,
    fs: &dyn Filesystem,
) -> ParseOutcome {
    let content_path = kind.content_path(path);
    if !fs.exists(&content_path) {
        return ParseOutcome::NotAnArtifact;
    }
    match fs.read_to_string(&content_path) {
        Ok(content) => parse_artifact(kind, path, &content),
        // The error names the file and the cause.
        Err(error) => {
            ParseOutcome::Skipped(ScanWarning::skipped(format!("skipped {kind}: {error}")))
        }
    }
}

/// Decide what the artifact file of `path` is, from its content.
///
/// A folder with a `SKILL.md` claims to be a skill, so that file must have frontmatter.
/// A Markdown file among the agents makes no claim until it has some.
fn parse_artifact(kind: ArtifactKind, path: &Path, content: &str) -> ParseOutcome {
    let skipped = |reason: &dyn Display| {
        ParseOutcome::Skipped(ScanWarning::skipped_artifact(kind, &kind.content_path(path), reason))
    };
    let fm = match parse_frontmatter_for_kind(kind, content) {
        Ok(fm) => fm,
        Err(FrontmatterProblem::Absent) if kind == ArtifactKind::Agent => {
            return ParseOutcome::NotAnArtifact;
        }
        Err(problem) => return skipped(&problem),
    };
    match kind.artifact_name_from_path(path) {
        Some(name) => {
            ParseOutcome::Found(artifact_from_frontmatter(kind, name, path.to_path_buf(), fm))
        }
        None => skipped(&"its path does not end in a name"),
    }
}

/// Pure classification of a directory entry before any I/O is performed.
///
/// `Recurse` is returned for non-hidden directories: the walker will first
/// attempt to parse the dir as a skill (requires reading `SKILL.md`) and, if
/// that fails, recurse into it. The pure classifier only sees what the
/// `DirEntry` metadata can tell it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryAction {
    /// Parse the file as an agent `.md`.
    ParseAgent,
    /// Non-hidden directory: walker tries skill parse first, then recurses.
    Recurse,
    /// Skip this entry entirely.
    Skip,
}

/// Classify a single directory entry without performing any I/O.
///
/// Rules encoded here (from `walk_dir_with`):
/// - Hidden entries (name starts with `.`) → `Skip`
/// - Directories → `Recurse` (walker tries skill parse first, then recurses)
/// - `.md` files (not `SKILL.md`) directly inside an `agents/` directory → `ParseAgent`
/// - Everything else → `Skip`
pub(crate) fn classify_entry(entry: &crate::gateway::DirEntry, parent_dir: &Path) -> EntryAction {
    if entry.file_name.starts_with('.') {
        return EntryAction::Skip;
    }
    if entry.is_dir {
        return EntryAction::Recurse;
    }
    if entry.path.extension().is_some_and(|ext| ext == "md")
        && entry.file_name != "SKILL.md"
        && parent_dir.file_name().is_some_and(|d| d == "agents")
    {
        return EntryAction::ParseAgent;
    }
    EntryAction::Skip
}

/// Collect the artifacts below `dir`.
///
/// Fails when `dir` itself cannot be listed. A folder below it that cannot be listed,
/// and an artifact that cannot be used, each give a warning, and the walk goes on.
pub(crate) fn walk_dir_with(
    dir: &Path,
    artifacts: &mut Vec<Artifact>,
    warnings: &mut Vec<ScanWarning>,
    fs: &dyn Filesystem,
) -> Result<()> {
    for entry in fs.read_dir(dir)? {
        match classify_entry(&entry, dir) {
            EntryAction::Recurse => {
                match try_parse_artifact(ArtifactKind::Skill, &entry.path, fs) {
                    ParseOutcome::Found(artifact) => {
                        artifacts.push(artifact);
                        // Don't recurse into skill directories — .md files inside
                        // are reference material, not agents
                        continue;
                    }
                    ParseOutcome::NotAnArtifact => {}
                    ParseOutcome::Skipped(warning) => warnings.push(warning),
                }
                if let Err(error) = walk_dir_with(&entry.path, artifacts, warnings, fs) {
                    warnings.push(ScanWarning::skipped_folder(&error));
                }
            }
            EntryAction::ParseAgent => {
                match try_parse_artifact(ArtifactKind::Agent, &entry.path, fs) {
                    ParseOutcome::Found(artifact) => artifacts.push(artifact),
                    ParseOutcome::NotAnArtifact => {}
                    ParseOutcome::Skipped(warning) => warnings.push(warning),
                }
            }
            EntryAction::Skip => {}
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// ArtifactKind frontmatter parsing (scan-local, depends on local parsers)
// ---------------------------------------------------------------------------

/// Parse frontmatter from content using the appropriate strategy for the given
/// artifact kind.  Agents require `name` and `description` fields; skills only
/// require the standard frontmatter block.
pub(crate) fn parse_frontmatter_for_kind(
    kind: ArtifactKind,
    content: &str,
) -> std::result::Result<Frontmatter, FrontmatterProblem> {
    match kind {
        ArtifactKind::Agent => parse_agent_frontmatter_str(content),
        ArtifactKind::Skill => parse_frontmatter_str(content),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::DirEntry;
    use crate::gateway::fakes::FakeFilesystem;
    use crate::test_support::{
        agent_content, metadata_versioned_agent_content, metadata_versioned_skill_content,
        skill_content,
    };
    use std::path::PathBuf;

    fn make_entry(path: &str, file_name: &str, is_dir: bool) -> DirEntry {
        DirEntry {
            path: PathBuf::from(path),
            file_name: file_name.to_string(),
            is_dir,
        }
    }

    // --- classify_entry (pure, no FakeFilesystem) ---

    #[test]
    fn classify_entry_hidden_dir_is_skip() {
        let entry = make_entry("/repo/.hidden", ".hidden", true);
        assert_eq!(classify_entry(&entry, Path::new("/repo")), EntryAction::Skip);
    }

    #[test]
    fn classify_entry_plain_subdir_is_recurse() {
        let entry = make_entry("/repo/subdir", "subdir", true);
        assert_eq!(classify_entry(&entry, Path::new("/repo")), EntryAction::Recurse);
    }

    #[test]
    fn classify_entry_md_in_agents_is_parse_agent() {
        let entry = make_entry("/repo/agents/my-agent.md", "my-agent.md", false);
        assert_eq!(classify_entry(&entry, Path::new("/repo/agents")), EntryAction::ParseAgent);
    }

    #[test]
    fn classify_entry_skill_md_is_not_parse_agent() {
        let entry = make_entry("/repo/my-skill/SKILL.md", "SKILL.md", false);
        assert_eq!(classify_entry(&entry, Path::new("/repo/my-skill")), EntryAction::Skip);
    }

    #[test]
    fn classify_entry_md_outside_agents_dir_is_skip() {
        let entry = make_entry("/repo/docs/readme.md", "readme.md", false);
        assert_eq!(classify_entry(&entry, Path::new("/repo/docs")), EntryAction::Skip);
    }

    #[test]
    fn classify_entry_non_md_file_is_skip() {
        let entry = make_entry("/repo/agents/script.py", "script.py", false);
        assert_eq!(classify_entry(&entry, Path::new("/repo/agents")), EntryAction::Skip);
    }

    // --- parse_artifact (pure) and try_parse_artifact ---

    fn skipped_because(outcome: ParseOutcome) -> String {
        match outcome {
            ParseOutcome::Skipped(warning) => {
                assert_eq!(warning.kind, ScanWarningKind::Skipped);
                warning.message
            }
            other => panic!("expected Skipped, got {other:?}"),
        }
    }

    fn agent_from(content: &str) -> ParseOutcome {
        parse_artifact(ArtifactKind::Agent, Path::new("/repo/agents/a.md"), content)
    }

    fn skill_from(content: &str) -> ParseOutcome {
        parse_artifact(ArtifactKind::Skill, Path::new("/repo/s"), content)
    }

    #[test]
    fn valid_files_are_found() {
        for (outcome, name) in [
            (agent_from(&agent_content("a", "An agent")), "a"),
            (skill_from(&skill_content("A skill")), "s"),
        ] {
            assert!(
                matches!(&outcome, ParseOutcome::Found(artifact) if artifact.name == name),
                "{outcome:?}"
            );
        }
    }

    #[test]
    fn folder_without_skill_md_is_not_an_artifact() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/docs/guide.md", "# Guide");
        let outcome = try_parse_artifact(ArtifactKind::Skill, Path::new("/repo/docs"), &fs);
        assert!(matches!(outcome, ParseOutcome::NotAnArtifact), "{outcome:?}");
    }

    #[test]
    fn agents_file_without_frontmatter_is_not_an_artifact() {
        let outcome = agent_from("# Our agents\n");
        assert!(matches!(outcome, ParseOutcome::NotAnArtifact), "{outcome:?}");
    }

    #[test]
    fn skill_md_without_frontmatter_is_skipped() {
        assert_eq!(
            skipped_because(skill_from("# My skill\n")),
            "skipped skill '/repo/s/SKILL.md': it has no frontmatter"
        );
    }

    #[test]
    fn malformed_frontmatter_is_skipped_and_the_problem_named() {
        for (content, problem) in [
            ("---\nname: a\n", "no second '---' line closes its frontmatter"),
            ("---\n  prose, no keys\n---\n", "its frontmatter is not valid YAML"),
            ("---\ndescription: d\n---\n", "its frontmatter has no 'name' field"),
            ("---\nname: a\n---\n", "its frontmatter has no 'description' field"),
        ] {
            assert_eq!(
                skipped_because(agent_from(content)),
                format!("skipped agent '/repo/agents/a.md': {problem}")
            );
        }
    }

    #[test]
    fn unreadable_file_is_skipped_with_path_and_cause() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/s/SKILL.md", skill_content("A skill"));
        fs.set_fail_on_read("/repo/s/SKILL.md");
        assert_eq!(
            skipped_because(try_parse_artifact(ArtifactKind::Skill, Path::new("/repo/s"), &fs)),
            "skipped skill: Failed to read /repo/s/SKILL.md: injected read failure"
        );
    }

    #[test]
    fn file_that_is_not_utf8_is_skipped_with_path_and_cause() {
        let fs = FakeFilesystem::new();
        let path = Path::new("/repo/agents/a.md");
        fs.add_file(path, [0xff, 0xfe]);
        let message = skipped_because(try_parse_artifact(ArtifactKind::Agent, path, &fs));
        assert!(message.contains("/repo/agents/a.md"), "{message}");
        assert!(message.contains("invalid utf-8"), "{message}");
    }

    // --- warnings of a whole scan ---

    #[test]
    fn unreadable_nested_folder_warns_and_its_siblings_are_found() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/a/one/SKILL.md", skill_content("One"));
        fs.add_file("/repo/b/two/SKILL.md", skill_content("Two"));
        fs.add_file("/repo/c/three/SKILL.md", skill_content("Three"));
        fs.set_fail_on_read("/repo/b");

        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        let names: Vec<_> = result.artifacts.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["one", "three"]);
        assert_eq!(
            result.warnings,
            [ScanWarning::skipped(
                "skipped a folder: Failed to read directory /repo/b: injected read failure"
                    .to_string()
            )]
        );
    }

    #[test]
    fn unreadable_root_is_an_error() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/one/SKILL.md", skill_content("One"));
        fs.set_fail_on_read("/repo");
        let error = scan_source(Path::new("/repo"), &fs).unwrap_err();
        assert!(error.to_string().contains("Failed to read directory /repo"), "{error}");
    }

    #[test]
    fn malformed_artifacts_warn_and_the_walk_still_goes_into_a_skipped_skill() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/agents/README.md", "# Our agents\n");
        fs.add_file("/repo/agents/broken.md", "---\nname: broken\n");
        fs.add_file("/repo/bundle/SKILL.md", "# No frontmatter\n");
        fs.add_file("/repo/bundle/agents/inner.md", agent_content("inner", "Found"));

        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 1);
        assert_eq!(result.artifacts[0].name, "inner");
        let messages: Vec<_> = result.warnings.iter().map(|w| w.message.as_str()).collect();
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(messages[0].contains("/repo/agents/broken.md"), "{messages:?}");
        assert!(messages[1].contains("/repo/bundle/SKILL.md"), "{messages:?}");
    }

    // ---------------------------------------------------------------------------
    // scan_source_with tests using FakeFilesystem
    // ---------------------------------------------------------------------------

    #[test]
    fn scan_empty_directory_returns_empty() {
        let fs = FakeFilesystem::new();
        fs.add_dir("/repo");
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert!(result.artifacts.is_empty());
    }

    #[test]
    fn scan_ignores_md_file_without_any_frontmatter() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/plain.md", "# No frontmatter here");
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert!(result.artifacts.is_empty());
    }

    #[test]
    fn scan_ignores_md_file_without_agent_frontmatter() {
        let fs = FakeFilesystem::new();
        // Has frontmatter but no 'name:' field — not an agent
        fs.add_file("/repo/agents/not-agent.md", "---\ndescription: only desc\n---\n");
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert!(result.artifacts.is_empty());
    }

    #[test]
    fn scan_ignores_agent_frontmatter_outside_agents_dir() {
        let fs = FakeFilesystem::new();
        // Valid agent frontmatter but not in an agents/ directory
        fs.add_file("/repo/docs/my-agent.md", agent_content("my-agent", "Does things"));
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert!(result.artifacts.is_empty());
    }

    #[test]
    fn scan_finds_agent_with_valid_frontmatter() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/agents/my-agent.md", agent_content("my-agent", "Does things"));
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 1);
        assert_eq!(result.artifacts[0].name, "my-agent");
        assert_eq!(result.artifacts[0].kind, ArtifactKind::Agent);
        assert_eq!(result.artifacts[0].description, "Does things");
        assert_eq!(result.artifacts[0].path, PathBuf::from("/repo/agents/my-agent.md"));
    }

    #[test]
    fn scan_finds_agent_with_metadata_version() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/agents/my-agent.md",
            metadata_versioned_agent_content("my-agent", "Does things", "1.3.2"),
        );
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 1);
        assert_eq!(result.artifacts[0].version.as_deref(), Some("1.3.2"));
    }

    #[test]
    fn scan_finds_skill_with_metadata_version() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/my-skill/SKILL.md",
            metadata_versioned_skill_content("A skill", "2.1.0"),
        );
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 1);
        assert_eq!(result.artifacts[0].version.as_deref(), Some("2.1.0"));
    }

    #[test]
    fn scan_skips_hidden_directories() {
        let fs = FakeFilesystem::new();
        // File inside a hidden dir — should be ignored even if parent is named agents
        fs.add_file("/repo/.hidden/agents/secret.md", agent_content("secret", "Hidden"));
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert!(result.artifacts.is_empty());
    }

    #[test]
    fn scan_finds_multiple_agents_sorted_by_name() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/agents/zebra.md", agent_content("zebra", "Z agent"));
        fs.add_file("/repo/agents/alpha.md", agent_content("alpha", "A agent"));
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 2);
        assert_eq!(result.artifacts[0].name, "alpha");
        assert_eq!(result.artifacts[1].name, "zebra");
    }

    #[test]
    fn scan_finds_skill_with_skill_md() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/my-skill/SKILL.md", skill_content("A skill"));
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 1);
        assert_eq!(result.artifacts[0].name, "my-skill");
        assert_eq!(result.artifacts[0].kind, ArtifactKind::Skill);
    }

    #[test]
    fn scan_does_not_recurse_into_skill_directories() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/my-skill/SKILL.md", skill_content("A skill"));
        // Reference .md files inside the skill dir should NOT be detected as agents
        fs.add_file(
            "/repo/my-skill/references/some-feature.md",
            agent_content("some-feature", "A reference doc"),
        );
        fs.add_file(
            "/repo/my-skill/references/another-feature.md",
            agent_content("another-feature", "Another reference doc"),
        );
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 1);
        assert_eq!(result.artifacts[0].name, "my-skill");
        assert_eq!(result.artifacts[0].kind, ArtifactKind::Skill);
    }

    #[test]
    fn scan_finds_both_agents_and_skills() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/agents/alpha.md", agent_content("alpha", "An agent"));
        fs.add_file("/repo/my-skill/SKILL.md", skill_content("A skill"));
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 2);
        let kinds: Vec<_> = result.artifacts.iter().map(|a| a.kind).collect();
        assert!(kinds.contains(&ArtifactKind::Agent));
        assert!(kinds.contains(&ArtifactKind::Skill));
    }

    // ---------------------------------------------------------------------------
    // Marketplace: source-path fallback (no explicit agents/skills arrays)
    // ---------------------------------------------------------------------------

    fn marketplace_json(plugins_json: &str) -> String {
        format!(
            r#"{{
  "name": "test-marketplace",
  "owner": {{ "name": "Test" }},
  "plugins": [{plugins_json}]
}}"#
        )
    }

    #[test]
    fn marketplace_source_path_walks_directory_for_agents() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(r#"{ "name": "my-plugin", "source": "./plugins/my-plugin" }"#),
        );
        fs.add_file(
            "/repo/plugins/my-plugin/agents/reviewer.md",
            agent_content("reviewer", "Reviews code"),
        );
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 1);
        assert_eq!(result.artifacts[0].name, "reviewer");
        assert_eq!(result.artifacts[0].kind, ArtifactKind::Agent);
    }

    #[test]
    fn marketplace_source_path_walks_directory_for_skills() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(r#"{ "name": "my-plugin", "source": "./plugins/my-plugin" }"#),
        );
        fs.add_file(
            "/repo/plugins/my-plugin/my-skill/SKILL.md",
            skill_content("A discovered skill"),
        );
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 1);
        assert_eq!(result.artifacts[0].name, "my-skill");
        assert_eq!(result.artifacts[0].kind, ArtifactKind::Skill);
    }

    #[test]
    fn marketplace_source_path_finds_mixed_artifacts() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(r#"{ "name": "my-plugin", "source": "./plugins/my-plugin" }"#),
        );
        fs.add_file(
            "/repo/plugins/my-plugin/agents/checker.md",
            agent_content("checker", "Checks things"),
        );
        fs.add_file("/repo/plugins/my-plugin/pdf/SKILL.md", skill_content("PDF processing"));
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 2);
        let names: Vec<_> = result.artifacts.iter().map(|a| a.name.as_str()).collect();
        assert!(names.contains(&"checker"));
        assert!(names.contains(&"pdf"));
    }

    #[test]
    fn marketplace_explicit_arrays_take_precedence_over_source_walk() {
        let fs = FakeFilesystem::new();
        // Plugin has both source AND explicit skills array — should use explicit only
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(
                r#"{
                    "name": "doc-skills",
                    "source": "./",
                    "strict": false,
                    "skills": ["./skills/pdf"]
                }"#,
            ),
        );
        fs.add_file("/repo/skills/pdf/SKILL.md", skill_content("PDF skill"));
        // This agent exists in the repo but isn't in the explicit arrays
        fs.add_file("/repo/agents/extra-agent.md", agent_content("extra", "Should not appear"));
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 1);
        assert_eq!(result.artifacts[0].name, "pdf");
        assert_eq!(result.artifacts[0].kind, ArtifactKind::Skill);
    }

    #[test]
    fn marketplace_multiple_source_plugins_all_walked() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(
                r#"{ "name": "plugin-a", "source": "./plugins/a" },
                   { "name": "plugin-b", "source": "./plugins/b" }"#,
            ),
        );
        fs.add_file("/repo/plugins/a/agents/agent-a.md", agent_content("agent-a", "From plugin A"));
        fs.add_file("/repo/plugins/b/agents/agent-b.md", agent_content("agent-b", "From plugin B"));
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert_eq!(result.artifacts.len(), 2);
        let names: Vec<_> = result.artifacts.iter().map(|a| a.name.as_str()).collect();
        assert!(names.contains(&"agent-a"));
        assert!(names.contains(&"agent-b"));
    }

    #[test]
    fn marketplace_missing_source_path_warns_and_continues() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(r#"{ "name": "ghost", "source": "./nonexistent" }"#),
        );
        // Should not error, just warn and return a warning
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert!(result.artifacts.is_empty());
        assert_eq!(result.warnings.len(), 1);
        assert!(
            result.warnings[0].message.contains("does not exist"),
            "unexpected warning: {}",
            result.warnings[0].message
        );
    }

    #[test]
    fn marketplace_object_source_warns_and_continues() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo/.claude-plugin/marketplace.json",
            marketplace_json(
                r#"{ "name": "remote-plugin", "source": { "source": "url", "url": "https://github.com/example/plugin.git" } }"#,
            ),
        );
        // Remote sources are not supported — should warn and return empty
        let result = scan_source(Path::new("/repo"), &fs).unwrap();
        assert!(result.artifacts.is_empty());
        assert_eq!(result.warnings.len(), 1);
        assert!(
            result.warnings[0].message.contains("remote source type"),
            "unexpected warning: {}",
            result.warnings[0].message
        );
    }
}
