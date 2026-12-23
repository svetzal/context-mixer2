//! Pure decision logic for comparing an installed artifact against its source.
//!
//! These helpers implement the version-guard comparisons (see `cmx-core/SPEC.md` §7)
//! shared by `cmx skill install`/`cmx agent install` (in the `cmx` crate) and by
//! [`crate::skill_install`]'s planning step: is the installed copy outdated relative to
//! the source, and is a newer-than-source installed version a guard violation.

use crate::types::LockEntry;

/// Returns `true` if an installed artifact is considered outdated relative to
/// the source.  Pure function — no I/O.
///
/// The three rules:
/// - No lock entry → outdated (artifact is untracked)
/// - `source_checksum` differs from lock's `source_checksum` → outdated (content changed in source)
/// - Version newly present in source (source has a version, lock entry has none) → outdated
///
/// ```
/// use cmx_core::artifact_status::source_outdated;
/// use cmx_core::test_support::make_lock_entry_with_checksum;
/// use cmx_core::types::ArtifactKind;
///
/// let installed = make_lock_entry_with_checksum(
///     ArtifactKind::Agent,
///     Some("1.0.0"),
///     "guidelines",
///     "agents/reviewer.md",
///     "sha256:aaa",
/// );
///
/// assert!(!source_outdated(Some(&installed), "sha256:aaa", Some("1.0.0")));
/// // The content decides, also when the source kept its version number.
/// assert!(source_outdated(Some(&installed), "sha256:bbb", Some("1.0.0")));
/// // What nothing recorded counts as outdated.
/// assert!(source_outdated(None, "sha256:aaa", Some("1.0.0")));
/// ```
pub fn source_outdated(
    lock_entry: Option<&LockEntry>,
    source_checksum: &str,
    source_version: Option<&str>,
) -> bool {
    match lock_entry {
        Some(entry) => {
            // Checksum changed
            if entry.source_checksum != source_checksum {
                return true;
            }
            // Installed without a version but source now has one
            if entry.version.is_none() && source_version.is_some() {
                return true;
            }
            false
        }
        // No lock entry — untracked
        None => true,
    }
}

/// Returns `true` when the installed artifact's version is **strictly newer**
/// than the source's version, using semver ordering.
///
/// Only fires when both versions are present and parseable as valid semver —
/// for non-semver strings or a missing version on either side the function
/// returns `false` (cannot determine ordering, so do not refuse).
///
/// Used by `cmx install` to refuse downgrading a newer-installed copy.
///
/// ```
/// use cmx_core::artifact_status::installed_is_newer;
///
/// // Versions are compared as versions, not as text.
/// assert!(installed_is_newer(Some("1.10.0"), Some("1.9.0")));
/// assert!(!installed_is_newer(Some("1.9.0"), Some("1.9.0")));
///
/// // No order can be told here, so the caller has no reason to refuse.
/// assert!(!installed_is_newer(Some("newest"), Some("1.9.0")));
/// assert!(!installed_is_newer(None, Some("1.9.0")));
/// ```
pub fn installed_is_newer(installed: Option<&str>, source: Option<&str>) -> bool {
    match (installed, source) {
        (Some(inst), Some(src)) => {
            match (semver::Version::parse(inst), semver::Version::parse(src)) {
                (Ok(a), Ok(b)) => a > b,
                _ => false,
            }
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::make_lock_entry_with_checksum;
    use crate::types::ArtifactKind;

    fn make_lock_entry(source_checksum: &str, version: Option<&str>) -> LockEntry {
        make_lock_entry_with_checksum(
            ArtifactKind::Agent,
            version,
            "guidelines",
            "agents/my-agent.md",
            source_checksum,
        )
    }

    #[test]
    fn source_outdated_matching_checksum_not_outdated() {
        let entry = make_lock_entry("sha256:abc", Some("1.0.0"));
        assert!(!source_outdated(Some(&entry), "sha256:abc", Some("1.0.0")));
    }

    #[test]
    fn source_outdated_changed_checksum_is_outdated() {
        let entry = make_lock_entry("sha256:abc", Some("1.0.0"));
        assert!(source_outdated(Some(&entry), "sha256:xyz", Some("1.0.0")));
    }

    #[test]
    fn source_outdated_no_lock_entry_is_outdated() {
        assert!(source_outdated(None, "sha256:abc", Some("1.0.0")));
    }

    #[test]
    fn source_outdated_version_appeared_in_source_is_outdated() {
        // Installed without a version; source now carries one
        let entry = make_lock_entry("sha256:abc", None);
        assert!(source_outdated(Some(&entry), "sha256:abc", Some("1.0.0")));
    }

    #[test]
    fn source_outdated_both_unversioned_same_checksum_not_outdated() {
        let entry = make_lock_entry("sha256:abc", None);
        assert!(!source_outdated(Some(&entry), "sha256:abc", None));
    }
}
