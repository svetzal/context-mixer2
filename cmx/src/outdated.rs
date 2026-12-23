//! `cmx outdated` (compare installed vs source).

use crate::error::Result;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};

use crate::artifact_status::source_outdated;
use crate::config;
use crate::config::InstalledWithSources;
use crate::context::{AppContext, LoadedState};
use crate::local_modification;
use crate::scope_alias;
use crate::source_iter;
use crate::source_iter::{SourceArtifactInfo, SourceArtifacts};
use crate::types::{ArtifactKind, InstallScope, LockEntry, LockFile};

// ---------------------------------------------------------------------------
// Result types
// ---------------------------------------------------------------------------

/// How an installed artifact relates to what's available from its source.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OutdatedStatus {
    /// Installed, but no lock entry records it. `update` leaves it alone.
    Untracked,
    /// The installed version differs from the source's available version.
    Outdated,
    /// The source checksum has moved even though the recorded version matches.
    Changed,
}

impl OutdatedStatus {
    /// Short, stable string label used in table and JSON output.
    pub fn label(self) -> &'static str {
        match self {
            Self::Untracked => "untracked",
            Self::Outdated => "outdated",
            Self::Changed => "changed",
        }
    }
}

/// One installed artifact that is out of date relative to a matching source.
#[derive(Clone, Debug, Serialize)]
pub struct OutdatedRow {
    /// Artifact name.
    pub name: String,
    /// Whether this is an agent or a skill.
    pub kind: ArtifactKind,
    /// Global or local install scope this row was found in.
    pub scope: InstallScope,
    /// Version recorded in the lock file, if any.
    pub installed_version: Option<String>,
    /// Version currently offered by the source, if any.
    pub available_version: Option<String>,
    /// Name of the source that offers the newer copy.
    pub source: String,
    /// Classification of how the installed copy differs from the source.
    pub status: OutdatedStatus,
    /// Whether the installed copy has been hand-edited since installation.
    pub locally_modified: bool,
}

/// The full set of outdated rows produced by [`outdated`].
#[derive(Clone, Debug, Serialize)]
pub struct OutdatedReport(pub Vec<OutdatedRow>);

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Compare every installed agent/skill against its matching source(s) and
/// report which copies are untracked, outdated, or changed.
pub fn outdated(ctx: &AppContext<'_>) -> Result<OutdatedReport> {
    let loaded = LoadedState::load(ctx)?;
    let source_artifacts = source_iter::scan_all_with_checksums(&loaded.sources.sources, ctx.fs)?;

    let mut rows = Vec::new();
    let cwd_is_home = scope_alias::cwd_is_home(ctx.paths, ctx.fs);

    for (scope, lock) in loaded.scopes() {
        for kind in [ArtifactKind::Agent, ArtifactKind::Skill] {
            if scope.is_local()
                && (cwd_is_home
                    || scope_alias::local_install_dir_aliases_global(ctx.paths, kind, ctx.fs))
            {
                continue;
            }
            collect_outdated_for_scope_with(kind, scope, lock, &source_artifacts, &mut rows, ctx)?;
        }
    }

    let mut seen = BTreeSet::new();
    rows.retain(|r| seen.insert((r.name.clone(), r.kind.to_string(), r.source.clone())));

    Ok(OutdatedReport(rows))
}

/// Is the install recorded by `entry` behind its source's current content?
/// The one staleness decision behind `cmx outdated` and `cmx list`.
///
/// This is [`source_outdated`] (no entry → untracked; the recorded
/// `source_checksum` moved; a version newly present in the source) with one
/// exception: an entry whose recorded `installed_checksum` equals the source's
/// current checksum is current. What it installed already *is* the source's
/// current content, so a stale `source_checksum` beside it (written by an older
/// cmx, or by an install that read transient files in the source clone) is
/// bookkeeping, not staleness.
///
/// The exception cannot misfire for Codex agents: their `installed_checksum`
/// is that of the generated TOML projection, which never equals the Markdown
/// source's checksum, so they are always decided by the plain rule.
///
/// `cmx-core`'s `source_outdated` is left as is — it is part of the conformance
/// contract shared with the TypeScript port — and `install --all`/`update
/// --all` keep using it to decide what to reinstall, which repairs such a
/// stale baseline as a side effect.
pub(crate) fn behind_source(
    entry: Option<&LockEntry>,
    source_checksum: &str,
    source_version: Option<&str>,
) -> bool {
    if entry.is_some_and(|entry| entry.installed_checksum == source_checksum) {
        return false;
    }
    source_outdated(entry, source_checksum, source_version)
}

// ---------------------------------------------------------------------------
// Private helpers
// ---------------------------------------------------------------------------

fn outdated_status(
    entry: Option<&LockEntry>,
    installed_v: Option<&str>,
    available_v: Option<&str>,
) -> OutdatedStatus {
    if entry.is_none() {
        return OutdatedStatus::Untracked;
    }
    match (installed_v, available_v) {
        (Some(installed), Some(available)) if installed != available => OutdatedStatus::Outdated,
        (None, _) => OutdatedStatus::Outdated,
        _ => OutdatedStatus::Changed,
    }
}

fn collect_outdated_for_scope_with(
    kind: ArtifactKind,
    scope: InstallScope,
    lock: &LockFile,
    source_artifacts: &SourceArtifacts,
    rows: &mut Vec<OutdatedRow>,
    ctx: &AppContext<'_>,
) -> Result<()> {
    let pairs = config::match_installed_to_sources(
        kind,
        scope,
        lock,
        source_artifacts.of_kind(kind),
        ctx.fs,
        ctx.paths,
    )?;
    let names: Vec<&str> = pairs.iter().map(|(ia, _)| ia.name.as_str()).collect();
    let modifications = compute_modification_status(kind, scope, &names, lock, ctx)?;
    rows.extend(compare_versions(kind, scope, pairs, &modifications));
    Ok(())
}

fn compute_modification_status(
    kind: ArtifactKind,
    scope: InstallScope,
    names: &[&str],
    lock: &LockFile,
    ctx: &AppContext<'_>,
) -> Result<HashMap<String, bool>> {
    names
        .iter()
        .map(|&name| {
            let lock_entry = lock.entry(name, kind);
            let modified =
                local_modification::for_artifact(name, kind, scope, lock_entry, ctx)?.modified;
            Ok((name.to_string(), modified))
        })
        .collect()
}

fn compare_versions(
    kind: ArtifactKind,
    scope: InstallScope,
    pairs: Vec<InstalledWithSources<'_, SourceArtifactInfo>>,
    modifications: &HashMap<String, bool>,
) -> Vec<OutdatedRow> {
    let mut rows = Vec::new();

    for (ia, source_infos) in pairs {
        let Some(source_infos) = source_infos else {
            continue;
        };

        let installed_v = ia.installed_version.clone();
        let locally_modified = modifications.get(&ia.name).copied().unwrap_or(false);

        for source_info in source_infos {
            let available_v = source_info.version.clone();

            if !behind_source(ia.lock_entry, &source_info.checksum, source_info.version.as_deref())
            {
                continue;
            }

            rows.push(OutdatedRow {
                name: ia.name.clone(),
                kind,
                scope,
                installed_version: installed_v.clone(),
                available_version: available_v.clone(),
                source: source_info.source_name.clone(),
                status: outdated_status(
                    ia.lock_entry,
                    installed_v.as_deref(),
                    available_v.as_deref(),
                ),
                locally_modified,
            });
        }
    }

    rows
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lockfile;
    use crate::test_support::{
        TestContext, agent_content, install_agent_on_disk, make_lock_entry_with_checksum,
        save_lock_with_entry, setup_empty_sources, setup_source_with_versioned_agent,
        setup_sources, versioned_agent_content,
    };
    use crate::types::{ArtifactKind, InstallScope, InstalledArtifact, LockEntry, LockFile};
    use std::collections::{BTreeMap, HashMap};

    // --- behind_source ---

    fn entry(source_checksum: &str, installed_checksum: &str, version: Option<&str>) -> LockEntry {
        let mut entry = make_lock_entry_with_checksum(
            ArtifactKind::Skill,
            version,
            "guidelines",
            "voice",
            source_checksum,
        );
        entry.installed_checksum = installed_checksum.to_string();
        entry
    }

    #[test]
    fn behind_source_untracked_is_behind() {
        assert!(behind_source(None, "sha256:now", Some("1.0.0")));
    }

    #[test]
    fn behind_source_matching_baseline_is_current() {
        let e = entry("sha256:now", "sha256:now", Some("1.0.0"));
        assert!(!behind_source(Some(&e), "sha256:now", Some("1.0.0")));
    }

    #[test]
    fn behind_source_source_edited_without_version_bump_is_behind() {
        let e = entry("sha256:then", "sha256:then", Some("1.0.0"));
        assert!(behind_source(Some(&e), "sha256:now", Some("1.0.0")));
    }

    #[test]
    fn behind_source_stale_source_baseline_over_current_content_is_current() {
        let e = entry("sha256:stale", "sha256:now", Some("1.3.0"));
        assert!(!behind_source(Some(&e), "sha256:now", Some("1.3.0")));
    }

    #[test]
    fn behind_source_version_newly_in_source_is_behind_unless_content_is_current() {
        let old = entry("sha256:now", "sha256:then", None);
        assert!(behind_source(Some(&old), "sha256:now", Some("1.0.0")));
        let current = entry("sha256:now", "sha256:now", None);
        assert!(!behind_source(Some(&current), "sha256:now", Some("1.0.0")));
    }

    #[test]
    fn compare_versions_emits_outdated_row_when_checksum_differs() {
        let mut packages = BTreeMap::new();
        packages.insert(
            "my-agent".to_string(),
            make_lock_entry_with_checksum(
                ArtifactKind::Agent,
                Some("1.0.0"),
                "guidelines",
                "agents/my-agent.md",
                "sha256:old",
            ),
        );
        let lock = LockFile {
            version: 1,
            packages,
        };

        let ia = InstalledArtifact {
            name: "my-agent".to_string(),
            lock_entry: lock.packages.get("my-agent"),
            installed_version: Some("1.0.0".to_string()),
        };
        let source_infos = vec![crate::source_iter::SourceArtifactInfo {
            source_name: "guidelines".to_string(),
            version: Some("2.0.0".to_string()),
            checksum: "sha256:new".to_string(),
            deprecated: false,
        }];
        let pairs = vec![(ia, Some(&source_infos))];
        let modifications = HashMap::from([("my-agent".to_string(), false)]);

        let rows =
            compare_versions(ArtifactKind::Agent, InstallScope::Global, pairs, &modifications);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "my-agent");
        assert_eq!(rows[0].scope, InstallScope::Global);
        assert_eq!(rows[0].available_version.as_deref(), Some("2.0.0"));
        assert_eq!(rows[0].status, OutdatedStatus::Outdated);
        assert!(!rows[0].locally_modified);
    }

    #[test]
    fn compare_versions_carries_locally_modified_as_separate_state() {
        let mut packages = BTreeMap::new();
        packages.insert(
            "my-agent".to_string(),
            make_lock_entry_with_checksum(
                ArtifactKind::Agent,
                Some("1.0.0"),
                "guidelines",
                "agents/my-agent.md",
                "sha256:old",
            ),
        );
        let lock = LockFile {
            version: 1,
            packages,
        };

        let ia = InstalledArtifact {
            name: "my-agent".to_string(),
            lock_entry: lock.packages.get("my-agent"),
            installed_version: Some("1.0.0".to_string()),
        };
        let source_infos = vec![crate::source_iter::SourceArtifactInfo {
            source_name: "guidelines".to_string(),
            version: Some("2.0.0".to_string()),
            checksum: "sha256:new".to_string(),
            deprecated: false,
        }];
        let pairs = vec![(ia, Some(&source_infos))];
        let modifications = HashMap::from([("my-agent".to_string(), true)]);

        let rows =
            compare_versions(ArtifactKind::Agent, InstallScope::Global, pairs, &modifications);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].locally_modified);
        assert_eq!(rows[0].status, OutdatedStatus::Outdated);
    }

    #[test]
    fn compare_versions_skips_pairs_without_source_infos() {
        let ia = InstalledArtifact {
            name: "orphan".to_string(),
            lock_entry: None,
            installed_version: None,
        };
        let pairs: Vec<_> = vec![(ia, None)];
        let modifications = HashMap::new();

        let rows =
            compare_versions(ArtifactKind::Agent, InstallScope::Global, pairs, &modifications);
        assert!(rows.is_empty(), "orphan with no source should produce no rows");
    }

    #[test]
    fn outdated_status_distinguishes_untracked_outdated_and_changed() {
        for available in [None, Some("1.0.0")] {
            assert_eq!(outdated_status(None, None, available), OutdatedStatus::Untracked);
        }

        let entry = entry("sha256:a", "sha256:b", None);
        let tracked = |installed, available| outdated_status(Some(&entry), installed, available);
        assert_eq!(tracked(None, None), OutdatedStatus::Outdated);
        assert_eq!(tracked(None, Some("1.0.0")), OutdatedStatus::Outdated);
        assert_eq!(tracked(Some("1.0.0"), Some("2.0.0")), OutdatedStatus::Outdated);
        assert_eq!(tracked(Some("1.0.0"), Some("1.0.0")), OutdatedStatus::Changed);
    }

    #[test]
    fn gather_outdated_outdated_artifact_appears_in_rows() {
        let t = TestContext::new();

        setup_source_with_versioned_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/sources/guidelines",
            "my-agent",
            "2.0.0",
        );

        install_agent_on_disk(
            &t.fs,
            &t.paths,
            "my-agent",
            &agent_content("my-agent", "A test agent"),
            InstallScope::Global,
        );
        save_lock_with_entry(
            &t.fs,
            &t.paths,
            "my-agent",
            make_lock_entry_with_checksum(
                ArtifactKind::Agent,
                Some("1.0.0"),
                "guidelines",
                "my-agent.md",
                "sha256:old",
            ),
            InstallScope::Global,
        );

        let report = outdated(&t.ctx()).unwrap();

        assert_eq!(report.0.len(), 1, "expected one outdated artifact");
        assert_eq!(report.0[0].name, "my-agent");
        assert_eq!(report.0[0].installed_version.as_deref(), Some("1.0.0"));
        assert_eq!(report.0[0].available_version.as_deref(), Some("2.0.0"));
        assert_eq!(report.0[0].source, "guidelines");
        assert_eq!(report.0[0].status, OutdatedStatus::Outdated);
    }

    #[test]
    fn gather_outdated_up_to_date_returns_empty() {
        let t = TestContext::new();
        setup_empty_sources(&t.fs, &t.paths);

        let report = outdated(&t.ctx()).unwrap();

        assert!(report.0.is_empty(), "expected no rows when everything is up to date");
    }

    #[test]
    fn gather_outdated_untracked_artifact_uses_null_installed_version_semantics() {
        let t = TestContext::new();

        setup_source_with_versioned_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/sources/guidelines",
            "my-agent",
            "1.0.0",
        );

        install_agent_on_disk(
            &t.fs,
            &t.paths,
            "my-agent",
            &agent_content("my-agent", "A test agent"),
            InstallScope::Global,
        );
        lockfile::save(
            &LockFile {
                version: 1,
                packages: BTreeMap::new(),
            },
            InstallScope::Global,
            &t.fs,
            &t.paths,
        )
        .unwrap();

        let report = outdated(&t.ctx()).unwrap();

        assert_eq!(report.0.len(), 1, "untracked artifact should appear");
        assert_eq!(report.0[0].name, "my-agent");
        assert_eq!(report.0[0].installed_version, None);
        assert_eq!(report.0[0].status, OutdatedStatus::Untracked);
        assert!(!report.0[0].locally_modified);
    }

    #[test]
    fn gather_outdated_locally_modified_sets_flag() {
        let t = TestContext::new();

        setup_source_with_versioned_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/sources/guidelines",
            "my-agent",
            "2.0.0",
        );

        install_agent_on_disk(
            &t.fs,
            &t.paths,
            "my-agent",
            &agent_content("my-agent", "A test agent"),
            InstallScope::Global,
        );

        let mut entry = make_lock_entry_with_checksum(
            ArtifactKind::Agent,
            Some("1.0.0"),
            "guidelines",
            "my-agent.md",
            "sha256:old",
        );
        entry.installed_checksum = "sha256:different".to_string();
        save_lock_with_entry(&t.fs, &t.paths, "my-agent", entry, InstallScope::Global);

        let report = outdated(&t.ctx()).unwrap();

        assert_eq!(report.0.len(), 1);
        assert!(report.0[0].locally_modified);
    }

    #[test]
    fn outdated_shows_rows_from_both_sources_when_artifact_in_two() {
        let t = TestContext::new();

        setup_sources(
            &t.fs,
            &t.paths,
            &[
                ("guidelines", "/sources/guidelines"),
                ("marketplace", "/sources/marketplace"),
            ],
        );
        t.fs.add_file(
            "/sources/guidelines/agents/my-agent.md",
            versioned_agent_content("my-agent", "A test agent", "2.0.0"),
        );
        t.fs.add_file(
            "/sources/marketplace/agents/my-agent.md",
            versioned_agent_content("my-agent", "A test agent", "3.0.0"),
        );

        install_agent_on_disk(
            &t.fs,
            &t.paths,
            "my-agent",
            &agent_content("my-agent", "A test agent"),
            InstallScope::Global,
        );
        save_lock_with_entry(
            &t.fs,
            &t.paths,
            "my-agent",
            make_lock_entry_with_checksum(
                ArtifactKind::Agent,
                Some("1.0.0"),
                "guidelines",
                "my-agent.md",
                "sha256:old",
            ),
            InstallScope::Global,
        );

        let report = outdated(&t.ctx()).unwrap();

        assert_eq!(report.0.len(), 2, "should show outdated row for each source");

        let source_names: Vec<&str> = report.0.iter().map(|r| r.source.as_str()).collect();
        assert!(source_names.contains(&"guidelines"));
        assert!(source_names.contains(&"marketplace"));

        let guidelines_row = report.0.iter().find(|r| r.source == "guidelines").unwrap();
        let marketplace_row = report.0.iter().find(|r| r.source == "marketplace").unwrap();
        assert_eq!(guidelines_row.available_version.as_deref(), Some("2.0.0"));
        assert_eq!(marketplace_row.available_version.as_deref(), Some("3.0.0"));
    }
}
