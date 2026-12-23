//! SHA-256 checksums over a skill's canonical files, on disk or in memory.
//!
//! This is the highest-stakes parity surface between cmx-core and its TypeScript twin
//! (see `cmx-core/SPEC.md` §5): the algorithm normalizes relative paths to `/`, filters
//! out dotfiles/transient directories/`.pyc` files, sorts by path, and hashes
//! `rel_path` bytes followed by content bytes for each file in order. [`crate::fs_util`]
//! supplies the underlying file walk; [`crate::skill_install`] relies on this module to
//! detect drift between a bundle and what is installed on disk.

use crate::error::Result;
use sha2::{Digest, Sha256};
use std::path::Path;

use crate::fs_util;
use crate::gateway::filesystem::Filesystem;
use crate::types::{ArtifactKind, LockEntry};

// ---------------------------------------------------------------------------
// Testable variants (accept injected Filesystem)
// ---------------------------------------------------------------------------

/// Compute SHA-256 checksum for an agent (single .md file) via the given filesystem.
///
/// ```
/// use cmx_core::checksum::{checksum_bytes, checksum_file};
/// use cmx_core::gateway::fakes::FakeFilesystem;
/// use std::path::Path;
///
/// let fs = FakeFilesystem::new();
/// fs.add_file("/repo/agents/reviewer.md", "Review carefully.\n");
///
/// // Only the content counts, so a copy with another name has the same checksum.
/// let checksum = checksum_file(Path::new("/repo/agents/reviewer.md"), &fs)?;
/// assert_eq!(checksum, checksum_bytes(b"Review carefully.\n"));
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn checksum_file(path: &Path, fs: &dyn Filesystem) -> Result<String> {
    let content = fs.read(path)?;
    Ok(checksum_bytes(&content))
}

/// Compute the canonical checksum for one in-memory file.
///
/// ```
/// use cmx_core::checksum::checksum_bytes;
///
/// assert_eq!(
///     checksum_bytes(b"hello"),
///     "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
/// );
/// ```
pub fn checksum_bytes(content: &[u8]) -> String {
    let hash = Sha256::digest(content);
    format!("sha256:{}", hex_encode(&hash))
}

/// Compute SHA-256 checksum for a skill (directory) via the given filesystem.
/// Hashes all files in sorted order for determinism.
///
/// ```
/// use cmx_core::checksum::checksum_dir;
/// use cmx_core::gateway::fakes::FakeFilesystem;
/// use std::path::Path;
///
/// let fs = FakeFilesystem::new();
/// let skill = Path::new("/repo/reviewer");
/// fs.add_file("/repo/reviewer/SKILL.md", "# Reviewer\n");
/// let before = checksum_dir(skill, &fs)?;
///
/// // Installed dependencies are not a change of the skill.
/// fs.add_file("/repo/reviewer/node_modules/left-pad/index.js", "module.exports = 1;\n");
/// assert_eq!(checksum_dir(skill, &fs)?, before);
///
/// // A new file is, and so is another name for the same file.
/// fs.add_file("/repo/reviewer/notes.md", "Look at the tests first.\n");
/// assert_ne!(checksum_dir(skill, &fs)?, before);
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn checksum_dir(path: &Path, fs: &dyn Filesystem) -> Result<String> {
    let files = fs_util::collect_files_recursive(path, fs)?;

    let mut entries: Vec<(std::path::PathBuf, Vec<u8>)> = files
        .iter()
        .map(|file| {
            let relative = file.strip_prefix(path).unwrap_or(file).to_path_buf();
            let content = fs.read(file)?;
            Ok((relative, content))
        })
        .collect::<Result<_>>()?;

    // Order by the `/`-joined relative-path string (SPEC §5.1 / §11.4), *not*
    // component-wise `Path` order, which diverges at the `.`-vs-`/` boundary
    // (e.g. `a.b` vs `a/b`). Keying on the same string as the in-memory bundle
    // keeps `checksum_dir` and `checksum_bundled` in agreement.
    entries.sort_by_key(|(rel, _)| rel_path_key(rel));

    Ok(checksum_in_memory(
        entries.iter().map(|(rel, content)| (rel.as_path(), content.as_slice())),
    ))
}

/// Compute a SHA-256 checksum over an in-memory set of `(relative_path, bytes)` pairs.
///
/// Each entry contributes its relative path (as UTF-8 bytes) then its content to
/// the hash stream. The result is prefixed with `sha256:`.
///
/// The caller is responsible for providing entries in a stable (sorted) order.
///
/// ```
/// use cmx_core::checksum::{checksum_dir, checksum_in_memory};
/// use cmx_core::gateway::fakes::FakeFilesystem;
/// use std::path::Path;
///
/// let fs = FakeFilesystem::new();
/// fs.add_file("/repo/reviewer/SKILL.md", "# Reviewer\n");
/// fs.add_file("/repo/reviewer/notes.md", "Tests first.\n");
///
/// // The checksum of a directory, known before the files are written to it.
/// let files: [(&Path, &[u8]); 2] = [
///     (Path::new("SKILL.md"), b"# Reviewer\n"),
///     (Path::new("notes.md"), b"Tests first.\n"),
/// ];
/// assert_eq!(checksum_in_memory(files), checksum_dir(Path::new("/repo/reviewer"), &fs)?);
///
/// // The order is part of the result. `skill_fs::checksum_bundled` sorts for you.
/// let [first, second] = files;
/// assert_ne!(checksum_in_memory([second, first]), checksum_in_memory(files));
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn checksum_in_memory<'a>(
    entries: impl IntoIterator<Item = (&'a std::path::Path, &'a [u8])>,
) -> String {
    let mut hasher = Sha256::new();
    for (rel, content) in entries {
        hasher.update(rel_path_key(rel).as_bytes());
        hasher.update(content);
    }
    let hash = hasher.finalize();
    format!("sha256:{}", hex_encode(&hash))
}

/// The canonical hash/sort key for a relative artifact path: its components
/// joined with `/`, independent of the OS path separator (SPEC §5.1).
///
/// Both the checksum stream and the file ordering key on this, so a skill's
/// in-memory checksum and its on-disk checksum agree, and ordering stays stable
/// across platforms. On macOS/Linux this equals the plain path string for normal
/// relative paths, so it does not change existing checksums; it fixes the
/// `.`-vs-`/` ordering divergence (SPEC §11.4) and normalizes `\`-separated
/// paths a Windows port might produce (SPEC §11.3).
pub(crate) fn rel_path_key(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Compute the checksum for an artifact, dispatching to the correct strategy
/// based on its kind: file checksum for agents, directory checksum for skills.
///
/// ```
/// use cmx_core::checksum::{checksum_artifact, checksum_bytes};
/// use cmx_core::gateway::fakes::FakeFilesystem;
/// use cmx_core::types::ArtifactKind;
/// use std::path::Path;
///
/// let fs = FakeFilesystem::new();
/// fs.add_file("/repo/agents/reviewer.md", "Review carefully.\n");
/// fs.add_file("/repo/skills/reviewer/SKILL.md", "Review carefully.\n");
///
/// let agent = Path::new("/repo/agents/reviewer.md");
/// let skill = Path::new("/repo/skills/reviewer");
/// let agent_checksum = checksum_artifact(agent, ArtifactKind::Agent, &fs)?;
/// assert_eq!(agent_checksum, checksum_bytes(b"Review carefully.\n"));
///
/// // A skill is its directory, and the names of its files count too.
/// assert_ne!(checksum_artifact(skill, ArtifactKind::Skill, &fs)?, agent_checksum);
/// assert!(checksum_artifact(skill, ArtifactKind::Agent, &fs).is_err());
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn checksum_artifact(path: &Path, kind: ArtifactKind, fs: &dyn Filesystem) -> Result<String> {
    match kind {
        ArtifactKind::Agent => checksum_file(path, fs),
        ArtifactKind::Skill => checksum_dir(path, fs),
    }
}

/// Returns `true` if the artifact on disk differs from the checksum recorded in
/// the lock entry when it was installed.
///
/// ```
/// use cmx_core::checksum::{checksum_bytes, is_locally_modified};
/// use cmx_core::gateway::fakes::FakeFilesystem;
/// use cmx_core::test_support::sample_lock_entry;
/// use cmx_core::types::ArtifactKind;
/// use std::path::Path;
///
/// let fs = FakeFilesystem::new();
/// let agent = Path::new("/home/testuser/.claude/agents/reviewer.md");
/// fs.add_file(agent, "Review carefully.\n");
/// let mut entry = sample_lock_entry();
/// entry.installed_checksum = checksum_bytes(b"Review carefully.\n");
/// assert!(!is_locally_modified(agent, ArtifactKind::Agent, &entry, &fs)?);
///
/// // Somebody edits the installed copy: an update would lose that work.
/// fs.add_file(agent, "Review carefully, and be kind.\n");
/// assert!(is_locally_modified(agent, ArtifactKind::Agent, &entry, &fs)?);
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn is_locally_modified(
    path: &Path,
    kind: ArtifactKind,
    lock_entry: &LockEntry,
    fs: &dyn Filesystem,
) -> Result<bool> {
    let current = checksum_artifact(path, kind, fs)?;
    Ok(current != lock_entry.installed_checksum)
}

/// Compute the current on-disk checksum and compare it to the lock entry.
/// Returns `(modified, Some(current_checksum))` when the file has been locally
/// modified, or `(false, None)` when it matches the recorded checksum.
///
/// ```
/// use cmx_core::checksum::{checksum_bytes, current_checksum_if_modified};
/// use cmx_core::gateway::fakes::FakeFilesystem;
/// use cmx_core::test_support::sample_lock_entry;
/// use cmx_core::types::ArtifactKind;
/// use std::path::Path;
///
/// let fs = FakeFilesystem::new();
/// let agent = Path::new("/home/testuser/.claude/agents/reviewer.md");
/// fs.add_file(agent, "My own words.\n");
/// let mut entry = sample_lock_entry();
/// entry.installed_checksum = checksum_bytes(b"Review carefully.\n");
///
/// // The new checksum comes with the answer, so the file is read only once.
/// let edited = current_checksum_if_modified(agent, ArtifactKind::Agent, &entry, &fs)?;
/// assert_eq!(edited, (true, Some(checksum_bytes(b"My own words.\n"))));
///
/// entry.installed_checksum = checksum_bytes(b"My own words.\n");
/// let recorded = current_checksum_if_modified(agent, ArtifactKind::Agent, &entry, &fs)?;
/// assert_eq!(recorded, (false, None));
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn current_checksum_if_modified(
    path: &Path,
    kind: ArtifactKind,
    lock_entry: &LockEntry,
    fs: &dyn Filesystem,
) -> Result<(bool, Option<String>)> {
    let current = checksum_artifact(path, kind, fs)?;
    if current == lock_entry.installed_checksum {
        Ok((false, None))
    } else {
        Ok((true, Some(current)))
    }
}

/// Encode a byte slice as a lowercase hex string.
fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut acc, b| {
        use std::fmt::Write;
        let _ = write!(acc, "{b:02x}");
        acc
    })
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::fakes::FakeFilesystem;
    use crate::test_support::{make_lock_entry_with_checksum, test_paths};
    use crate::types::{ArtifactKind, InstallScope};

    fn agent_path(paths: &crate::paths::ConfigPaths) -> std::path::PathBuf {
        ArtifactKind::Agent.installed_path(
            "my-agent",
            &paths.install_dir(ArtifactKind::Agent, InstallScope::Global).unwrap(),
            ArtifactKind::HOME_AGENT_EXT,
        )
    }

    #[test]
    fn is_locally_modified_returns_false_when_checksum_matches() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();

        let content = "---\nname: my-agent\ndescription: test\n---\n";
        let path = agent_path(&paths);
        fs.add_file(path.clone(), content);

        // Compute the real checksum
        let cs = checksum_file(&path, &fs).unwrap();
        let mut entry = make_lock_entry_with_checksum(
            ArtifactKind::Agent,
            Some("1.0.0"),
            "source",
            "my-agent.md",
            &cs,
        );
        // Override installed_checksum to match current disk content
        entry.installed_checksum = cs;

        let modified = is_locally_modified(&path, ArtifactKind::Agent, &entry, &fs).unwrap();
        assert!(!modified, "expected not modified when checksum matches");
    }

    #[test]
    fn is_locally_modified_returns_true_when_checksum_differs() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();

        let path = agent_path(&paths);
        fs.add_file(path.clone(), "current content on disk");

        let mut entry = make_lock_entry_with_checksum(
            ArtifactKind::Agent,
            Some("1.0.0"),
            "source",
            "my-agent.md",
            "sha256:placeholder",
        );
        entry.installed_checksum = "sha256:different_from_disk".to_string();

        let modified = is_locally_modified(&path, ArtifactKind::Agent, &entry, &fs).unwrap();
        assert!(modified, "expected modified when checksum differs");
    }

    #[test]
    fn current_checksum_if_modified_returns_none_when_unchanged() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();

        let content = "---\nname: my-agent\ndescription: test\n---\n";
        let path = agent_path(&paths);
        fs.add_file(path.clone(), content);

        let cs = checksum_file(&path, &fs).unwrap();
        let mut entry = make_lock_entry_with_checksum(
            ArtifactKind::Agent,
            Some("1.0.0"),
            "source",
            "my-agent.md",
            &cs,
        );
        entry.installed_checksum = cs;

        let (modified, disk_cs) =
            current_checksum_if_modified(&path, ArtifactKind::Agent, &entry, &fs).unwrap();
        assert!(!modified, "expected not modified");
        assert!(disk_cs.is_none(), "expected no disk checksum when unchanged");
    }

    #[test]
    fn current_checksum_if_modified_returns_some_when_changed() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();

        let path = agent_path(&paths);
        fs.add_file(path.clone(), "modified content");

        let mut entry = make_lock_entry_with_checksum(
            ArtifactKind::Agent,
            Some("1.0.0"),
            "source",
            "my-agent.md",
            "sha256:placeholder",
        );
        entry.installed_checksum = "sha256:original_recorded_checksum".to_string();

        let (modified, disk_cs) =
            current_checksum_if_modified(&path, ArtifactKind::Agent, &entry, &fs).unwrap();
        assert!(modified, "expected modified");
        assert!(disk_cs.is_some(), "expected disk checksum to be present");
        assert!(
            disk_cs.unwrap().starts_with("sha256:"),
            "disk checksum should be a sha256 value"
        );
    }
}
