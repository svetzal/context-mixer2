//! What to do with a target: the declared-version guard, then the entry of a platform
//! that shares the directory, then the target's own entry, by the decision table of
//! `cmx-core/SPEC.md` §7. Shared by the skill and agent planners.

use std::cmp::Ordering;
use std::path::Path;

use crate::checksum;
use crate::declared_version;
use crate::error::Result;
use crate::gateway::Filesystem;
use crate::skill_install::TargetAction;
use crate::types::{ArtifactKind, LockEntry};

/// The copy on disk, compared with what the bundle would write.
#[derive(Debug, Clone, Copy)]
enum DiskState {
    Missing,
    MatchesSource,
    Drifted,
}

/// The recorded version, compared with the bundled one. The copy on disk matters
/// only when they are equal.
#[derive(Debug, Clone, Copy)]
enum Standing {
    Older,
    Equal(DiskState),
    Newer,
}

/// Compare two semver version strings.
///
/// - `None` installed → `Less` (treat as "not installed").
/// - Both parse → standard semver comparison.
/// - Either parse fails → string equality: `Equal` if equal, else `Less`.
pub(crate) fn compare_versions(installed: Option<&str>, bundled: &str) -> Ordering {
    let Some(inst) = installed else {
        return Ordering::Less;
    };
    match (semver::Version::parse(inst), semver::Version::parse(bundled)) {
        (Ok(a), Ok(b)) => a.cmp(&b),
        _ => {
            if inst == bundled {
                Ordering::Equal
            } else {
                Ordering::Less
            }
        }
    }
}

/// The decision table. `installed` is the recorded version, which the action reports.
fn decide(standing: Standing, installed: Option<&str>, force: bool) -> TargetAction {
    let recorded = || installed.unwrap_or("unknown").to_string();
    let update = || TargetAction::Update {
        from: installed.map(str::to_string),
    };
    match standing {
        Standing::Older => update(),
        Standing::Equal(DiskState::Missing) => TargetAction::Install,
        Standing::Equal(DiskState::MatchesSource) => TargetAction::Skip,
        Standing::Equal(DiskState::Drifted) if force => update(),
        Standing::Equal(DiskState::Drifted) => TargetAction::DriftedSkip {
            installed: recorded(),
        },
        Standing::Newer if force => TargetAction::Downgrade { from: recorded() },
        Standing::Newer => TargetAction::RefuseNewer {
            installed: recorded(),
        },
    }
}

/// The copy that a plan would write for one target.
pub(crate) struct TargetCopy<'a> {
    pub(crate) kind: ArtifactKind,
    /// The installed agent file, or the directory of the installed skill.
    pub(crate) dest: &'a Path,
    pub(crate) bundled_version: &'a str,
    /// Checksum of the copy that the bundle would write.
    pub(crate) expected_checksum: &'a str,
    pub(crate) force: bool,
}

/// Decide what to do with `target`, which the lock entry `own` records.
///
/// `entry_sharing_dir` looks for the entry of another platform that decides for the
/// same copy (SPEC §7.2). It reads other lock files, so it runs only when the version
/// that the installed file declares does not decide.
pub(crate) fn action_for_target(
    target: &TargetCopy<'_>,
    own: Option<&LockEntry>,
    entry_sharing_dir: impl FnOnce() -> Result<Option<LockEntry>>,
    fs: &dyn Filesystem,
) -> Result<TargetAction> {
    let declaring_file = match target.kind {
        ArtifactKind::Agent => target.dest.to_path_buf(),
        ArtifactKind::Skill => target.dest.join("SKILL.md"),
    };
    if let Some(guarded) = declared_version::guard(
        &declaring_file,
        own.and_then(|entry| entry.version.as_deref()),
        target.bundled_version,
        target.force,
        fs,
    ) {
        return Ok(guarded);
    }
    if let Some(sharing) = entry_sharing_dir()? {
        let action = action_for_entry(&sharing, target, fs)?;
        if !matches!(action, TargetAction::Install | TargetAction::Skip) {
            return Ok(action);
        }
    }
    // Without an entry there is nothing on disk, or an untracked copy that is not
    // newer.
    own.map_or(Ok(TargetAction::Install), |entry| action_for_entry(entry, target, fs))
}

/// Decide what to do with the copy in `target.dest`, which `entry` records.
///
/// The copy on disk is read only when the versions are equal, so one that cannot be
/// read does not stop an update.
fn action_for_entry(
    entry: &LockEntry,
    target: &TargetCopy<'_>,
    fs: &dyn Filesystem,
) -> Result<TargetAction> {
    let installed = entry.version.as_deref();
    let standing = match compare_versions(installed, target.bundled_version) {
        Ordering::Less => Standing::Older,
        Ordering::Greater => Standing::Newer,
        Ordering::Equal => Standing::Equal(if !fs.exists(target.dest) {
            DiskState::Missing
        } else if checksum::checksum_artifact(target.dest, target.kind, fs)?
            == target.expected_checksum
        {
            DiskState::MatchesSource
        } else {
            DiskState::Drifted
        }),
    };
    Ok(decide(standing, installed, target.force))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::fakes::FakeFilesystem;
    use crate::test_support::make_lock_entry_versioned;

    // -----------------------------------------------------------------------
    // compare_versions
    // -----------------------------------------------------------------------

    #[test]
    fn compare_versions_none_installed_is_less() {
        assert_eq!(compare_versions(None, "1.0.0"), Ordering::Less);
    }

    #[test]
    fn compare_versions_semver_1_10_0_greater_than_1_9_0() {
        assert_eq!(
            compare_versions(Some("1.10.0"), "1.9.0"),
            Ordering::Greater,
            "semver ordering must beat lexicographic ordering"
        );
    }

    #[test]
    fn compare_versions_semver_equal_versions() {
        assert_eq!(compare_versions(Some("1.0.0"), "1.0.0"), Ordering::Equal);
    }

    #[test]
    fn compare_versions_semver_older_installed_is_less() {
        assert_eq!(compare_versions(Some("0.9.0"), "1.0.0"), Ordering::Less);
    }

    #[test]
    fn compare_versions_non_semver_equal_strings_is_equal() {
        assert_eq!(compare_versions(Some("v1-alpha"), "v1-alpha"), Ordering::Equal);
    }

    #[test]
    fn compare_versions_non_semver_different_strings_is_less() {
        assert_eq!(compare_versions(Some("v1-alpha"), "v2-beta"), Ordering::Less);
    }

    // -----------------------------------------------------------------------
    // decide — every row of the table in SPEC §7
    // -----------------------------------------------------------------------

    #[test]
    fn decide_older_is_updated_with_or_without_force() {
        for force in [false, true] {
            let action = decide(Standing::Older, Some("0.9.0"), force);
            assert!(
                matches!(&action, TargetAction::Update { from: Some(from) } if from == "0.9.0"),
                "{action:?}"
            );
        }
    }

    #[test]
    fn decide_no_recorded_version_is_updated_from_none() {
        let action = decide(Standing::Older, None, false);
        assert!(matches!(action, TargetAction::Update { from: None }), "{action:?}");
    }

    #[test]
    fn decide_equal_and_missing_is_installed_with_or_without_force() {
        for force in [false, true] {
            let action = decide(Standing::Equal(DiskState::Missing), Some("1.0.0"), force);
            assert!(matches!(action, TargetAction::Install), "{action:?}");
        }
    }

    #[test]
    fn decide_equal_and_matching_is_skipped_with_or_without_force() {
        for force in [false, true] {
            let action = decide(Standing::Equal(DiskState::MatchesSource), Some("1.0.0"), force);
            assert!(matches!(action, TargetAction::Skip), "{action:?}");
        }
    }

    #[test]
    fn decide_equal_and_drifted_is_kept_without_force() {
        let action = decide(Standing::Equal(DiskState::Drifted), Some("1.0.0"), false);
        assert!(
            matches!(&action, TargetAction::DriftedSkip { installed } if installed == "1.0.0"),
            "{action:?}"
        );
    }

    #[test]
    fn decide_equal_and_drifted_is_updated_with_force() {
        let action = decide(Standing::Equal(DiskState::Drifted), Some("1.0.0"), true);
        assert!(
            matches!(&action, TargetAction::Update { from: Some(from) } if from == "1.0.0"),
            "{action:?}"
        );
    }

    #[test]
    fn decide_newer_is_refused_without_force() {
        let action = decide(Standing::Newer, Some("2.0.0"), false);
        assert!(
            matches!(&action, TargetAction::RefuseNewer { installed } if installed == "2.0.0"),
            "{action:?}"
        );
    }

    #[test]
    fn decide_newer_is_downgraded_with_force() {
        let action = decide(Standing::Newer, Some("2.0.0"), true);
        assert!(
            matches!(&action, TargetAction::Downgrade { from } if from == "2.0.0"),
            "{action:?}"
        );
    }

    // -----------------------------------------------------------------------
    // action_for_entry — what it reads from disk
    // -----------------------------------------------------------------------

    #[test]
    fn a_recorded_copy_that_is_gone_is_installed_again() {
        for kind in [ArtifactKind::Agent, ArtifactKind::Skill] {
            let entry = make_lock_entry_versioned(kind, "1.0.0", "bundled:sample", "sample");
            let fs = FakeFilesystem::new();
            let target = TargetCopy {
                kind,
                dest: Path::new("/installed/sample"),
                bundled_version: "1.0.0",
                expected_checksum: "sha256:abc",
                force: false,
            };
            let action = action_for_entry(&entry, &target, &fs).unwrap();
            assert!(matches!(action, TargetAction::Install), "{kind}: {action:?}");
        }
    }

    // -----------------------------------------------------------------------
    // action_for_target — which lock files it reads
    // -----------------------------------------------------------------------

    #[test]
    fn other_lock_files_are_not_read_when_the_installed_file_decides() {
        let fs = FakeFilesystem::new();
        fs.add_file("/installed/sample/SKILL.md", "---\nversion: 9.0.0\n---\n");
        let target = TargetCopy {
            kind: ArtifactKind::Skill,
            dest: Path::new("/installed/sample"),
            bundled_version: "1.0.0",
            expected_checksum: "sha256:abc",
            force: false,
        };
        let action = action_for_target(
            &target,
            None,
            || unreachable!("the declared version is newer than the bundle"),
            &fs,
        )
        .unwrap();
        assert!(
            matches!(&action, TargetAction::RefuseNewer { installed } if installed == "9.0.0"),
            "{action:?}"
        );
    }
}
