//! Iterator over configured sources.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::error::{CliError, Result};

use crate::checksum;
use crate::config;
use crate::context::AppContext;
use crate::gateway::filesystem::Filesystem;
use crate::scan::{self, ScanResult, ScanWarning, ScanWarningKind};
use crate::types::{Artifact, ArtifactKind, SourceEntry};

/// Checksum and metadata for a source artifact, used for update/outdated comparisons.
pub struct SourceArtifactInfo {
    pub source_name: String,
    pub version: Option<String>,
    pub checksum: String,
    pub deprecated: bool,
}

/// What the registered sources provide: for each kind, the sources that provide an
/// artifact, by its name.
///
/// An agent and a skill can have the same name, so there is no lookup without the kind.
#[derive(Default)]
pub struct SourceArtifacts {
    agents: BTreeMap<String, Vec<SourceArtifactInfo>>,
    skills: BTreeMap<String, Vec<SourceArtifactInfo>>,
}

impl SourceArtifacts {
    /// Everything of `kind`, by name.
    pub fn of_kind(&self, kind: ArtifactKind) -> &BTreeMap<String, Vec<SourceArtifactInfo>> {
        match kind {
            ArtifactKind::Agent => &self.agents,
            ArtifactKind::Skill => &self.skills,
        }
    }

    /// The sources that provide the artifact of `kind` named `name`.
    pub fn get(&self, name: &str, kind: ArtifactKind) -> Option<&Vec<SourceArtifactInfo>> {
        self.of_kind(kind).get(name)
    }

    fn add(&mut self, name: String, kind: ArtifactKind, info: SourceArtifactInfo) {
        let of_kind = match kind {
            ArtifactKind::Agent => &mut self.agents,
            ArtifactKind::Skill => &mut self.skills,
        };
        of_kind.entry(name).or_default().push(info);
    }
}

/// Scan all registered sources for all artifact kinds, computing a checksum for
/// each.
pub fn scan_all_with_checksums(
    sources: &BTreeMap<String, SourceEntry>,
    fs: &dyn Filesystem,
) -> Result<SourceArtifacts> {
    let mut result = SourceArtifacts::default();

    for sa in each_source_artifact(sources, fs)? {
        let cs = checksum::checksum_artifact(&sa.artifact.path, sa.artifact.kind, fs)?;
        let deprecated = sa.artifact.is_deprecated();
        result.add(
            sa.artifact.name,
            sa.artifact.kind,
            SourceArtifactInfo {
                source_name: sa.source_name,
                version: sa.artifact.version,
                checksum: cs,
                deprecated,
            },
        );
    }

    Ok(result)
}

/// An artifact discovered during source scanning, with its source context.
pub struct SourceArtifact {
    pub source_name: String,
    pub source_root: PathBuf,
    pub artifact: Artifact,
}

/// Iterate over all artifacts across a set of registered sources via the given filesystem.
///
/// Resolves local paths, scans each source, and returns every artifact found
/// with its source context. Silently skips sources whose local paths do not
/// exist (sources may not yet be cloned). Propagates errors from sources that
/// exist but fail to scan. What a scan skips is in [`skipped_artifacts`].
pub fn each_source_artifact(
    sources: &BTreeMap<String, SourceEntry>,
    fs: &dyn Filesystem,
) -> Result<Vec<SourceArtifact>> {
    Ok(scan_each(sources, fs)?
        .into_iter()
        .flat_map(|scanned| {
            scanned.result.artifacts.into_iter().map(move |artifact| SourceArtifact {
                source_name: scanned.source_name.clone(),
                source_root: scanned.source_root.clone(),
                artifact,
            })
        })
        .collect())
}

/// One source that is on disk, and what the scan of it gave.
struct ScannedSource {
    source_name: String,
    source_root: PathBuf,
    result: ScanResult,
}

/// Scan every source whose local path exists.
fn scan_each(
    sources: &BTreeMap<String, SourceEntry>,
    fs: &dyn Filesystem,
) -> Result<Vec<ScannedSource>> {
    let mut scanned = Vec::new();
    for (source_name, entry) in sources {
        let source_root = config::resolve_local_path(entry)?;
        if fs.exists(&source_root) {
            scanned.push(ScannedSource {
                source_name: source_name.clone(),
                result: scan::scan_source(&source_root, fs)?,
                source_root,
            });
        }
    }
    Ok(scanned)
}

/// Something in a registered source that cannot be read or is malformed, so that the
/// source provides less than its author intended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedArtifact {
    /// The registered name of the source.
    pub source_name: String,
    /// What was skipped, and why.
    pub warning: ScanWarning,
}

/// Everything that the scan of the registered sources skips.
///
/// What a marketplace manifest declares and cmx does not support is not in it: `cmx
/// source add` and `cmx source update` report that.
pub fn skipped_artifacts(ctx: &AppContext<'_>) -> Result<Vec<SkippedArtifact>> {
    let sources = config::load_sources(ctx.fs, ctx.paths)?;
    Ok(scan_each(&sources.sources, ctx.fs)?
        .into_iter()
        .flat_map(|scanned| {
            scanned
                .result
                .warnings
                .into_iter()
                .filter(|warning| warning.kind == ScanWarningKind::Skipped)
                .map(move |warning| SkippedArtifact {
                    source_name: scanned.source_name.clone(),
                    warning,
                })
        })
        .collect())
}

/// Load all source artifacts across every registered source via the given `AppContext`.
///
/// Convenience wrapper around `config::load_sources_with` + `each_source_artifact_with`.
pub fn all_artifacts(ctx: &AppContext<'_>) -> Result<Vec<SourceArtifact>> {
    let sources = config::load_sources(ctx.fs, ctx.paths)?;
    each_source_artifact(&sources.sources, ctx.fs)
}

/// Scan all registered sources and compute checksums for every artifact.
///
/// Convenience wrapper around `config::load_sources_with` + `scan_all_with_checksums`.
pub fn all_with_checksums(ctx: &AppContext<'_>) -> Result<SourceArtifacts> {
    let sources = config::load_sources(ctx.fs, ctx.paths)?;
    scan_all_with_checksums(&sources.sources, ctx.fs)
}

/// Return all source artifacts matching the given name and kind across all registered sources.
pub fn find_by_name_and_kind(
    name: &str,
    kind: ArtifactKind,
    ctx: &AppContext<'_>,
) -> Result<Vec<SourceArtifact>> {
    Ok(all_artifacts(ctx)?
        .into_iter()
        .filter(|sa| sa.artifact.name == name && sa.artifact.kind == kind)
        .collect())
}

/// Locate exactly one artifact by name and kind across registered sources.
///
/// If `source` is `Some`, only that source is searched.  Bails with a
/// descriptive error when zero or more than one match is found.
pub fn find_unique(
    name: &str,
    kind: ArtifactKind,
    source: Option<&str>,
    ctx: &AppContext<'_>,
) -> Result<SourceArtifact> {
    let sources = config::load_sources(ctx.fs, ctx.paths)?;

    if sources.sources.is_empty() {
        return Err(CliError::NoSourcesRegistered);
    }

    let search_sources: BTreeMap<_, _> = if let Some(src) = source {
        let entry = sources.get_source(src)?;
        std::iter::once((src.to_string(), entry.clone())).collect()
    } else {
        sources.sources.clone()
    };

    let mut found: Vec<SourceArtifact> = each_source_artifact(&search_sources, ctx.fs)?
        .into_iter()
        .filter(|sa| sa.artifact.name == name && sa.artifact.kind == kind)
        .collect();

    if found.is_empty() {
        return Err(CliError::ArtifactNotInSources {
            kind,
            name: name.to_string(),
        });
    }

    if found.len() > 1 {
        let source_names: Vec<_> = found.iter().map(|sa| sa.source_name.as_str()).collect();
        return Err(CliError::AmbiguousArtifact {
            name: name.to_string(),
            sources: source_names.join(", "),
        });
    }

    Ok(found.remove(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::fakes::FakeFilesystem;
    use crate::test_support::{
        TestContext, agent_content, make_local_entry, setup_sources_from_entries,
        versioned_agent_content,
    };
    use crate::types::ArtifactKind;
    use cmx_core::error::CmxError;
    use std::collections::BTreeMap;
    use std::path::Path;

    #[test]
    fn each_source_artifact_skips_missing_paths() {
        let fs = FakeFilesystem::new();
        let mut sources = BTreeMap::new();
        sources.insert(
            "missing".to_string(),
            make_local_entry("/nonexistent/path/that/does/not/exist", None),
        );

        let results = each_source_artifact(&sources, &fs).unwrap();
        assert!(results.is_empty(), "should yield no results for a missing path");
    }

    #[test]
    fn each_source_artifact_finds_artifacts() {
        let fs = FakeFilesystem::new();
        fs.add_file("/test-repo/agents/my-agent.md", agent_content("my-agent", "Test agent"));

        let mut sources = BTreeMap::new();
        sources.insert("test-source".to_string(), make_local_entry("/test-repo", None));

        let results = each_source_artifact(&sources, &fs).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].source_name, "test-source");
        assert_eq!(results[0].artifact.name, "my-agent");
        assert_eq!(results[0].artifact.kind, ArtifactKind::Agent);
    }

    #[test]
    fn scan_all_with_checksums_preserves_all_sources_for_same_artifact() {
        let fs = FakeFilesystem::new();
        fs.add_file(
            "/repo-a/agents/my-agent.md",
            versioned_agent_content("my-agent", "Agent from A", "1.0.0"),
        );
        fs.add_file(
            "/repo-b/agents/my-agent.md",
            versioned_agent_content("my-agent", "Agent from B", "2.0.0"),
        );

        let mut sources = BTreeMap::new();
        sources.insert("source-a".to_string(), make_local_entry("/repo-a", None));
        sources.insert("source-b".to_string(), make_local_entry("/repo-b", None));

        let result = scan_all_with_checksums(&sources, &fs).unwrap();

        let infos = result.get("my-agent", ArtifactKind::Agent).expect("should have my-agent");
        assert_eq!(infos.len(), 2, "should have entries from both sources");

        let source_names: Vec<&str> = infos.iter().map(|i| i.source_name.as_str()).collect();
        assert!(source_names.contains(&"source-a"));
        assert!(source_names.contains(&"source-b"));
    }

    #[test]
    fn scan_all_with_checksums_keeps_an_agent_and_a_skill_of_one_name_apart() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/agents/twin.md", versioned_agent_content("twin", "Agent", "1.0.0"));
        fs.add_file("/repo/twin/SKILL.md", versioned_agent_content("twin", "Skill", "2.0.0"));
        let sources = BTreeMap::from([("repo".to_string(), make_local_entry("/repo", None))]);

        let result = scan_all_with_checksums(&sources, &fs).unwrap();

        for (kind, version) in [
            (ArtifactKind::Agent, "1.0.0"),
            (ArtifactKind::Skill, "2.0.0"),
        ] {
            let infos = result.get("twin", kind).expect("the source has it");
            let versions: Vec<_> = infos.iter().map(|info| info.version.as_deref()).collect();
            assert_eq!(versions, [Some(version)]);
        }
    }

    #[test]
    fn each_source_artifact_propagates_scan_error_for_existing_but_unscannable_source() {
        let fs = FakeFilesystem::new();
        // Create a source directory that exists but contains a malformed marketplace.json
        // so that scan_source_with returns an error.
        fs.add_file("/bad-repo/.claude-plugin/marketplace.json", "not valid json{{{{");

        let mut sources = BTreeMap::new();
        sources.insert("bad-source".to_string(), make_local_entry("/bad-repo", None));

        let err = each_source_artifact(&sources, &fs)
            .err()
            .expect("a source that exists but cannot be scanned must be reported");
        assert!(
            matches!(
                &err,
                CliError::Core(CmxError::Json { path, .. })
                    if path == Path::new("/bad-repo/.claude-plugin/marketplace.json")
            ),
            "expected the malformed marketplace.json to be named, got {err:?}"
        );
    }

    #[test]
    fn each_source_artifact_propagates_a_root_that_cannot_be_read() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo/agents/a.md", agent_content("a", "An agent"));
        fs.set_fail_on_read("/repo");
        let sources = BTreeMap::from([("repo".to_string(), make_local_entry("/repo", None))]);

        let err = each_source_artifact(&sources, &fs).err().expect("the source cannot be read");
        assert!(
            matches!(&err, CliError::Core(CmxError::Io { path, .. }) if path == Path::new("/repo")),
            "{err:?}"
        );
    }

    #[test]
    fn skipped_artifacts_names_the_source_and_leaves_declarations_out() {
        let t = TestContext::new();
        setup_sources_from_entries(
            &t.fs,
            &t.paths,
            &[
                ("walked", make_local_entry("/walked", None)),
                ("market", make_local_entry("/market", None)),
                ("gone", make_local_entry("/gone", None)),
            ],
        );
        t.fs.add_file("/walked/broken/SKILL.md", "# No frontmatter\n");
        t.fs.add_file("/walked/agents/good.md", agent_content("good", "Works"));
        t.fs.add_file(
            "/market/.claude-plugin/marketplace.json",
            r#"{"name":"m","plugins":[{"name":"p","source":{"source":"url","url":"https://example.com"}}]}"#,
        );

        let skipped = skipped_artifacts(&t.ctx()).unwrap();
        assert_eq!(skipped.len(), 1, "{skipped:?}");
        assert_eq!(skipped[0].source_name, "walked");
        assert!(skipped[0].warning.message.contains("/walked/broken/SKILL.md"), "{skipped:?}");
    }

    #[test]
    fn each_source_artifact_returns_both_when_same_name_in_two_sources() {
        let fs = FakeFilesystem::new();
        fs.add_file("/repo-a/agents/my-agent.md", agent_content("my-agent", "Agent from A"));
        fs.add_file("/repo-b/agents/my-agent.md", agent_content("my-agent", "Agent from B"));

        let mut sources = BTreeMap::new();
        sources.insert("source-a".to_string(), make_local_entry("/repo-a", None));
        sources.insert("source-b".to_string(), make_local_entry("/repo-b", None));

        let results = each_source_artifact(&sources, &fs).unwrap();
        assert_eq!(results.len(), 2, "should return artifact from both sources");

        let source_names: Vec<&str> = results.iter().map(|r| r.source_name.as_str()).collect();
        assert!(source_names.contains(&"source-a"));
        assert!(source_names.contains(&"source-b"));
    }
}
