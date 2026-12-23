//! Per-platform lock-file load/save: the on-disk record of every artifact cmx-core
//! (or another tool sharing the format) has installed, keyed by scope and platform.
//!
//! Built on the generic helpers in [`crate::json_file`]; path/naming resolution
//! (which lockfile belongs to which platform and scope) is [`crate::paths::ConfigPaths`]'s
//! responsibility, not this module's.

use crate::error::Result;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::gateway::filesystem::Filesystem;
use crate::paths::ConfigPaths;
use crate::platform::Platform;
use crate::types::{InstallScope, LockEntry, LockFile};

// ---------------------------------------------------------------------------
// Testable variants (accept injected Filesystem + ConfigPaths)
// ---------------------------------------------------------------------------

/// Load a `LockFile` from an explicit path via the given filesystem.
/// Returns a default (empty) lock file if the path does not exist.
///
/// ```
/// use cmx_core::lockfile::load_from;
/// use cmx_core::test_support::TestContext;
/// use std::path::Path;
///
/// // Read the lock file of a project other than the current one.
/// let t = TestContext::new();
/// let path = Path::new("/work/website/.context-mixer/cmx-lock.json");
/// assert!(load_from(path, &t.fs)?.packages.is_empty());
///
/// t.fs.add_file(path, "not JSON");
/// assert_eq!(load_from(path, &t.fs).err().map(|error| error.code()), Some("json"));
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn load_from(path: &Path, fs: &dyn Filesystem) -> Result<LockFile> {
    crate::json_file::load_json(path, fs)
}

/// Save a `LockFile` to an explicit path via the given filesystem,
/// creating parent directories as needed.
///
/// ```
/// use cmx_core::lockfile::{load_from, save_to};
/// use cmx_core::test_support::{TestContext, sample_lock_file};
/// use std::path::Path;
///
/// let t = TestContext::new();
/// let path = Path::new("/work/website/.context-mixer/cmx-lock.json");
/// save_to(&sample_lock_file(), path, &t.fs)?;
///
/// assert!(load_from(path, &t.fs)?.packages.contains_key("my-agent"));
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn save_to(lock: &LockFile, path: &Path, fs: &dyn Filesystem) -> Result<()> {
    crate::json_file::save_json(lock, path, fs)
}

/// Load the lock file for `scope` at its default location under `paths`.
/// Returns a default (empty) lock file if it does not exist.
///
/// ```
/// use cmx_core::lockfile;
/// use cmx_core::platform::Platform;
/// use cmx_core::test_support::{TestContext, sample_lock_entry, save_lock_with_entry};
/// use cmx_core::types::InstallScope;
///
/// let t = TestContext::new();
/// let global = InstallScope::Global;
/// save_lock_with_entry(&t.fs, &t.paths, "my-agent", sample_lock_entry(), global);
///
/// let lock = lockfile::load(global, &t.fs, &t.paths)?;
/// assert_eq!(lock.packages["my-agent"].version.as_deref(), Some("1.0.0"));
///
/// // Each platform has its own lock file, so the one of Codex is still empty.
/// let codex = t.paths.with_platform(Platform::Codex);
/// assert!(lockfile::load(global, &t.fs, &codex)?.packages.is_empty());
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn load(scope: InstallScope, fs: &dyn Filesystem, paths: &ConfigPaths) -> Result<LockFile> {
    let path = paths.lock_path(scope);
    load_from(&path, fs)
}

/// Save the lock file for `scope` to its default location under `paths`.
///
/// ```
/// use cmx_core::lockfile;
/// use cmx_core::test_support::{TestContext, sample_lock_file};
/// use cmx_core::types::InstallScope;
/// use std::path::Path;
///
/// let t = TestContext::new();
/// lockfile::save(&sample_lock_file(), InstallScope::Global, &t.fs, &t.paths)?;
///
/// let path = Path::new("/home/testuser/.config/context-mixer/cmx-lock.json");
/// assert!(t.fs.file_exists(path));
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn save(
    lock: &LockFile,
    scope: InstallScope,
    fs: &dyn Filesystem,
    paths: &ConfigPaths,
) -> Result<()> {
    let path = paths.lock_path(scope);
    save_to(lock, &path, fs)
}

/// Load, mutate via `f`, and save a `LockFile` in one step.
///
/// The lock file is loaded from the appropriate scope, `f` is called with
/// a mutable reference to the in-memory lock, and the result is written
/// back to disk.  Returns whatever `f` returns.
///
/// ```
/// use cmx_core::lockfile;
/// use cmx_core::test_support::{TestContext, sample_lock_entry, save_lock_with_entry};
/// use cmx_core::types::InstallScope;
///
/// let t = TestContext::new();
/// let global = InstallScope::Global;
/// save_lock_with_entry(&t.fs, &t.paths, "my-agent", sample_lock_entry(), global);
///
/// let was_there = lockfile::mutate(global, &t.fs, &t.paths, |lock| {
///     lock.packages.remove("my-agent").is_some()
/// })?;
/// assert!(was_there);
/// assert!(lockfile::load(global, &t.fs, &t.paths)?.packages.is_empty());
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn mutate<F, T>(
    scope: InstallScope,
    fs: &dyn Filesystem,
    paths: &ConfigPaths,
    f: F,
) -> Result<T>
where
    F: FnOnce(&mut LockFile) -> T,
{
    let mut lock = load(scope, fs, paths)?;
    let result = f(&mut lock);
    save(&lock, scope, fs, paths)?;
    Ok(result)
}

/// Load both the global and local lock files in one call.
///
/// Returns a `BTreeMap` keyed by `InstallScope`.
///
/// ```
/// use cmx_core::lockfile;
/// use cmx_core::test_support::{TestContext, sample_lock_entry, save_lock_with_entry};
/// use cmx_core::types::InstallScope;
///
/// let t = TestContext::new();
/// save_lock_with_entry(&t.fs, &t.paths, "my-agent", sample_lock_entry(), InstallScope::Local);
///
/// let locks = lockfile::load_both(&t.fs, &t.paths)?;
/// assert!(locks[&InstallScope::Global].packages.is_empty());
/// assert!(locks[&InstallScope::Local].packages.contains_key("my-agent"));
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn load_both(
    fs: &dyn Filesystem,
    paths: &ConfigPaths,
) -> Result<BTreeMap<InstallScope, LockFile>> {
    let mut locks = BTreeMap::new();
    for scope in InstallScope::ALL {
        locks.insert(scope, load(scope, fs, paths)?);
    }
    Ok(locks)
}

/// Search both scopes (global first, then local) for a lock entry by name.
/// Returns the entry and the scope it was found in, or `None` if not found.
///
/// The entry can be of either kind, because an agent and a skill with one name share
/// an entry. Compare its `artifact_type`, or use [`LockFile::entry`] when you know which
/// kind you want.
///
/// ```
/// use cmx_core::lockfile::find_entry;
/// use cmx_core::test_support::{TestContext, sample_lock_entry, save_lock_with_entry};
/// use cmx_core::types::InstallScope;
///
/// let t = TestContext::new();
/// save_lock_with_entry(&t.fs, &t.paths, "my-agent", sample_lock_entry(), InstallScope::Local);
///
/// let (entry, scope) = find_entry("my-agent", &t.fs, &t.paths)?.expect("it was saved above");
/// assert_eq!(entry.source.repo, "guidelines");
/// assert_eq!(scope, InstallScope::Local);
///
/// assert!(find_entry("unknown", &t.fs, &t.paths)?.is_none());
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn find_entry(
    name: &str,
    fs: &dyn Filesystem,
    paths: &ConfigPaths,
) -> Result<Option<(LockEntry, InstallScope)>> {
    for scope in InstallScope::ALL {
        let lock = load(scope, fs, paths)?;
        if let Some(entry) = lock.packages.get(name) {
            return Ok(Some((entry.clone(), scope)));
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// Undo
// ---------------------------------------------------------------------------

/// The lock files of some platforms as they were, put back on drop unless
/// [`keep`](Self::keep) is called.
///
/// An operation that writes more than one lock file can fail between two of
/// them. Together with [`crate::replace::Replacements`], which does the same
/// for the installed copies, this keeps disk and lock files in step.
#[must_use = "dropping the guard without `keep` puts the previous lock files back"]
pub struct LockRollback<'a> {
    fs: &'a dyn Filesystem,
    before: BTreeMap<PathBuf, Option<String>>,
}

impl<'a> LockRollback<'a> {
    /// Remember the lock file of every platform in `platforms` at `scope`.
    ///
    /// A lock file that exists but cannot be read is left out: nothing can
    /// change it either, because [`mutate`] reads it first.
    ///
    /// ```
    /// use cmx_core::lockfile::{self, LockRollback};
    /// use cmx_core::platform::Platform;
    /// use cmx_core::test_support::{TestContext, sample_lock_file};
    /// use cmx_core::types::InstallScope;
    ///
    /// let t = TestContext::new();
    /// let global = InstallScope::Global;
    ///
    /// let rollback = LockRollback::capture(global, [Platform::Claude], &t.fs, &t.paths);
    /// lockfile::save(&sample_lock_file(), global, &t.fs, &t.paths)?;
    ///
    /// // A later step fails and its `?` leaves the function, which drops the guard.
    /// drop(rollback);
    /// assert!(!t.fs.file_exists(&t.paths.lock_path(global)));
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn capture(
        scope: InstallScope,
        platforms: impl IntoIterator<Item = Platform>,
        fs: &'a dyn Filesystem,
        paths: &ConfigPaths,
    ) -> Self {
        let before = platforms
            .into_iter()
            .map(|platform| paths.with_platform(platform).lock_path(scope))
            .filter_map(|path| {
                if fs.exists(&path) {
                    fs.read_to_string(&path).ok().map(|content| (path, Some(content)))
                } else {
                    Some((path, None))
                }
            })
            .collect();
        Self { fs, before }
    }

    /// Keep the lock files as they are now.
    ///
    /// ```
    /// use cmx_core::lockfile::{self, LockRollback};
    /// use cmx_core::platform::Platform;
    /// use cmx_core::test_support::{TestContext, sample_lock_file};
    /// use cmx_core::types::InstallScope;
    ///
    /// let t = TestContext::new();
    /// let global = InstallScope::Global;
    ///
    /// let rollback = LockRollback::capture(global, [Platform::Claude], &t.fs, &t.paths);
    /// lockfile::save(&sample_lock_file(), global, &t.fs, &t.paths)?;
    ///
    /// // Every step is done.
    /// rollback.keep();
    /// assert!(lockfile::load(global, &t.fs, &t.paths)?.packages.contains_key("my-agent"));
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn keep(mut self) {
        self.before.clear();
    }
}

impl Drop for LockRollback<'_> {
    /// Runs while another error is on its way to the caller, so a lock file
    /// that cannot be put back is not reported.
    fn drop(&mut self) {
        for (path, before) in &self.before {
            let now = self.fs.read_to_string(path).ok();
            let _ = match before {
                Some(content) if now.as_ref() != Some(content) => {
                    crate::json_file::write_atomically(path, content, self.fs)
                }
                None if now.is_some() => self.fs.remove_file(path),
                _ => Ok(()),
            };
        }
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CmxError;
    use crate::gateway::fakes::FakeFilesystem;
    use crate::test_support::{sample_lock_entry, sample_lock_file, test_paths};
    use std::path::PathBuf;

    // --- load_from_with ---

    #[test]
    fn load_from_returns_empty_when_path_absent() {
        let fs = FakeFilesystem::new();
        let lock = load_from(Path::new("/nonexistent/cmx-lock.json"), &fs).unwrap();
        assert!(lock.packages.is_empty());
        assert_eq!(lock.version, 1);
    }

    #[test]
    fn load_from_parses_valid_json() {
        let fs = FakeFilesystem::new();
        let path = PathBuf::from("/config/cmx-lock.json");
        let json = serde_json::to_string(&sample_lock_file()).unwrap();
        fs.add_file(path.clone(), json);
        let lock = load_from(&path, &fs).unwrap();
        assert!(lock.packages.contains_key("my-agent"));
    }

    #[test]
    fn load_from_returns_error_on_malformed_json() {
        let fs = FakeFilesystem::new();
        let path = PathBuf::from("/config/cmx-lock.json");
        fs.add_file(path.clone(), "not json");
        let err = load_from(&path, &fs).err().expect("malformed JSON must be rejected");
        assert!(
            matches!(&err, CmxError::Json { path: reported, .. } if *reported == path),
            "expected a JSON error naming the lock file, got {err:?}"
        );
    }

    // --- save_to_with ---

    #[test]
    fn save_to_creates_parent_dirs_and_writes() {
        let fs = FakeFilesystem::new();
        let path = PathBuf::from("/config/context-mixer/cmx-lock.json");
        save_to(&sample_lock_file(), &path, &fs).unwrap();
        assert!(fs.file_exists(&path));
    }

    // --- find_entry_with ---

    #[test]
    fn find_entry_returns_none_when_absent_in_both_scopes() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let result = find_entry("missing", &fs, &paths).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn find_entry_finds_entry_in_global_scope() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let lock = sample_lock_file();
        save(&lock, InstallScope::Global, &fs, &paths).unwrap();

        let result = find_entry("my-agent", &fs, &paths).unwrap();
        assert!(result.is_some());
        let (_, scope) = result.unwrap();
        assert_eq!(scope, InstallScope::Global, "expected global scope");
    }

    #[test]
    fn find_entry_finds_entry_in_local_scope() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let lock = sample_lock_file();
        save(&lock, InstallScope::Local, &fs, &paths).unwrap();

        let result = find_entry("my-agent", &fs, &paths).unwrap();
        assert!(result.is_some());
        let (_, scope) = result.unwrap();
        assert_eq!(scope, InstallScope::Local, "expected local scope");
    }

    #[test]
    fn find_entry_prefers_global_when_present_in_both_scopes() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let lock = sample_lock_file();
        save(&lock, InstallScope::Global, &fs, &paths).unwrap();
        save(&lock, InstallScope::Local, &fs, &paths).unwrap();

        let result = find_entry("my-agent", &fs, &paths).unwrap();
        let (_, scope) = result.unwrap();
        assert_eq!(scope, InstallScope::Global, "expected global to be preferred over local");
    }

    // --- mutate_with ---

    #[test]
    fn mutate_with_loads_applies_and_saves() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();

        mutate(InstallScope::Global, &fs, &paths, |lock| {
            lock.packages.insert("test-agent".to_string(), sample_lock_entry());
        })
        .unwrap();

        let loaded = load(InstallScope::Global, &fs, &paths).unwrap();
        assert!(loaded.packages.contains_key("test-agent"));
    }

    #[test]
    fn mutate_with_returns_closure_value() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let lock = sample_lock_file();
        save(&lock, InstallScope::Global, &fs, &paths).unwrap();

        let was_removed = mutate(InstallScope::Global, &fs, &paths, |lock| {
            lock.packages.remove("my-agent").is_some()
        })
        .unwrap();

        assert!(was_removed, "expected closure return value to be propagated");
        let loaded = load(InstallScope::Global, &fs, &paths).unwrap();
        assert!(!loaded.packages.contains_key("my-agent"));
    }

    // --- round-trip via load_with / save_with ---

    #[test]
    fn save_and_load_with_round_trip() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let lock = sample_lock_file();
        save(&lock, InstallScope::Global, &fs, &paths).unwrap();
        let loaded = load(InstallScope::Global, &fs, &paths).unwrap();
        assert_eq!(loaded.packages.len(), 1);
        let entry = loaded.packages.get("my-agent").unwrap();
        assert_eq!(entry.version.as_deref(), Some("1.0.0"));
        assert_eq!(entry.source_checksum, "sha256:abc123");
    }

    // --- failure-path tests ---

    #[test]
    fn save_lock_returns_error_with_context_when_write_fails() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let lock_path = paths.lock_path(InstallScope::Global);

        // save_json writes to a sibling .tmp file first — fail that write
        fs.set_fail_on_write(crate::json_file::tmp_path(&lock_path));

        let lock = sample_lock_file();
        let result = save(&lock, InstallScope::Global, &fs, &paths);
        assert!(result.is_err(), "expected Err when lock file write fails");

        let msg = result.unwrap_err().to_string();
        assert!(msg.contains("Failed to write"), "expected 'Failed to write' in error: {msg}");
    }

    // --- LockRollback ---

    #[test]
    fn dropping_a_lock_rollback_restores_changed_and_removes_new_lock_files() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let codex = paths.with_platform(Platform::Codex);
        save(&sample_lock_file(), InstallScope::Global, &fs, &paths).unwrap();
        let before = fs.snapshot_files();
        let change = || {
            for paths in [&paths, &codex] {
                mutate(InstallScope::Global, &fs, paths, |lock| {
                    lock.packages.insert("other".to_string(), sample_lock_entry());
                })
                .unwrap();
            }
        };
        let both = [Platform::Claude, Platform::Codex];

        let rollback = LockRollback::capture(InstallScope::Global, both, &fs, &paths);
        change();
        drop(rollback);
        assert_eq!(fs.snapshot_files(), before);

        let rollback = LockRollback::capture(InstallScope::Global, both, &fs, &paths);
        change();
        let changed = fs.snapshot_files();
        rollback.keep();
        assert_eq!(fs.snapshot_files(), changed);
    }
}
