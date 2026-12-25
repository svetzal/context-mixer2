//! In-memory fakes for every gateway trait ([`Filesystem`], [`GitClient`], [`Clock`],
//! [`LlmClient`]), available without a feature. Command logic written against
//! [`crate::context::AppContext`] runs unchanged against these fakes, so tests
//! never touch the real filesystem, network, or clock. The `test_support` module, behind
//! the `test-support` feature, bundles them into a ready context.

use jiff::Timestamp;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Mutex, MutexGuard};

use super::clock::Clock;
use super::filesystem::{DirEntry, Filesystem};
use super::git::GitClient;
use super::llm::LlmClient;

use crate::error::{CmxError, GitOp, LlmError, Result};

// ---------------------------------------------------------------------------
// FakeFilesystem
// ---------------------------------------------------------------------------

/// In-memory filesystem for tests.
///
/// Files are stored as byte vectors keyed by their (absolute or relative)
/// path.  Directory entries are derived automatically from file paths.  All
/// methods that mutate state accept `&self` via interior mutability
/// (`RefCell`) so that test helpers and trait implementations share the same
/// borrow.
///
/// It answers as the production file system does, also when it refuses: a file
/// cannot be written into a folder that is not there, for example. `add_file`
/// is for a test that sets the scene, and creates the folders above the file.
pub struct FakeFilesystem {
    files: RefCell<BTreeMap<PathBuf, Vec<u8>>>,
    dirs: RefCell<BTreeSet<PathBuf>>,
    aliases: RefCell<BTreeMap<PathBuf, PathBuf>>,
    current_dir: RefCell<Option<PathBuf>>,
    fail_on_read: RefCell<Option<PathBuf>>,
    fail_on_write: RefCell<Option<PathBuf>>,
    fail_on_rename: RefCell<Option<PathBuf>>,
    fail_on_rename_once: RefCell<Option<PathBuf>>,
    fail_on_copy: RefCell<bool>,
}

impl FakeFilesystem {
    /// Create an empty fake filesystem with no files or directories.
    ///
    /// ```
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::gateway::fakes::FakeFilesystem;
    /// use std::path::Path;
    ///
    /// let fs = FakeFilesystem::new();
    /// // It refuses what a disk refuses: the folder is not there yet.
    /// assert!(fs.write(Path::new("/notes/today.md"), "mine").is_err());
    ///
    /// fs.create_dir_all(Path::new("/notes"))?;
    /// fs.write(Path::new("/notes/today.md"), "mine")?;
    /// assert_eq!(fs.read_to_string(Path::new("/notes/today.md"))?, "mine");
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn new() -> Self {
        Self {
            files: RefCell::new(BTreeMap::new()),
            dirs: RefCell::new(BTreeSet::new()),
            aliases: RefCell::new(BTreeMap::new()),
            current_dir: RefCell::new(None),
            fail_on_read: RefCell::new(None),
            fail_on_write: RefCell::new(None),
            fail_on_rename: RefCell::new(None),
            fail_on_rename_once: RefCell::new(None),
            fail_on_copy: RefCell::new(false),
        }
    }

    /// Work from the folder at `path`, as a program started there does: from now on
    /// a relative path means one below it, and [`snapshot_files`](Self::snapshot_files)
    /// gives that file its absolute path. Creates the folder.
    ///
    /// Call this before adding files with relative paths. Until it is called, a
    /// relative path stands for itself.
    ///
    /// ```
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::gateway::fakes::FakeFilesystem;
    /// use std::path::Path;
    ///
    /// let fs = FakeFilesystem::new();
    /// fs.set_current_dir("/work/project");
    /// fs.write(Path::new("notes.md"), "mine")?;
    /// assert_eq!(fs.read_to_string(Path::new("/work/project/notes.md"))?, "mine");
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn set_current_dir(&self, path: impl Into<PathBuf>) {
        let path = path.into();
        self.add_dir_with_parents(&path);
        *self.current_dir.borrow_mut() = Some(path);
    }

    /// The path that `path` stands for in the current folder.
    fn at(&self, path: &Path) -> PathBuf {
        match self.current_dir.borrow().as_deref() {
            // The components leave out each `.` and a separator at the end.
            Some(folder) if path.is_relative() => folder.join(path).components().collect(),
            _ => path.to_path_buf(),
        }
    }

    fn add_dir_with_parents(&self, path: &Path) {
        self.dirs.borrow_mut().extend(
            path.ancestors()
                .filter(|folder| *folder != Path::new(""))
                .map(Path::to_path_buf),
        );
    }

    /// Cause every `read()`, `read_to_string()` and `read_dir()` of the given path to
    /// return an error. The path still exists.
    ///
    /// ```
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::gateway::fakes::FakeFilesystem;
    /// use std::path::Path;
    ///
    /// // Show what your tool does with a file that it has no permission to read.
    /// let fs = FakeFilesystem::new();
    /// fs.add_file("/notes/private.md", "secret");
    /// fs.add_file("/notes/today.md", "mine");
    /// fs.set_fail_on_read("/notes/private.md");
    ///
    /// assert!(fs.exists(Path::new("/notes/private.md")));
    /// assert!(fs.read_to_string(Path::new("/notes/private.md")).is_err());
    /// assert_eq!(fs.read_to_string(Path::new("/notes/today.md"))?, "mine");
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn set_fail_on_read(&self, path: impl Into<PathBuf>) {
        *self.fail_on_read.borrow_mut() = Some(self.at(&path.into()));
    }

    fn fails_on_read(&self, path: &Path) -> bool {
        self.fail_on_read.borrow().as_ref() == Some(&self.at(path))
    }

    /// Cause every `write()` and `write_bytes()` to the given path to return an error.
    ///
    /// ```
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::gateway::fakes::FakeFilesystem;
    /// use std::path::Path;
    ///
    /// // Show what your tool does when the disk is full or a file is read-only.
    /// let fs = FakeFilesystem::new();
    /// fs.add_file("/notes/today.md", "the old text");
    /// fs.set_fail_on_write("/notes/today.md");
    ///
    /// assert!(fs.write(Path::new("/notes/today.md"), "the new text").is_err());
    /// assert_eq!(fs.read_to_string(Path::new("/notes/today.md"))?, "the old text");
    /// assert!(fs.write(Path::new("/notes/other.md"), "another file").is_ok());
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn set_fail_on_write(&self, path: impl Into<PathBuf>) {
        *self.fail_on_write.borrow_mut() = Some(self.at(&path.into()));
    }

    /// Cause `rename()` targeting the given destination path to return an error.
    ///
    /// ```
    /// use cmx_core::gateway::fakes::FakeFilesystem;
    /// use cmx_core::json_file::save_json;
    /// use std::path::Path;
    ///
    /// let fs = FakeFilesystem::new();
    /// let settings = Path::new("/notes/settings.json");
    /// fs.add_file(settings, "[1]");
    /// fs.set_fail_on_rename(settings);
    ///
    /// // `save_json` ends with a rename, so the old file is still whole.
    /// assert!(save_json(&[1, 2], settings, &fs).is_err());
    /// assert_eq!(fs.get_file_content(settings).as_deref(), Some(b"[1]".as_slice()));
    /// ```
    pub fn set_fail_on_rename(&self, path: impl Into<PathBuf>) {
        *self.fail_on_rename.borrow_mut() = Some(self.at(&path.into()));
    }

    /// Cause the next `rename()` targeting the given destination path to return an
    /// error, and later ones to succeed.
    ///
    /// ```
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::gateway::fakes::FakeFilesystem;
    /// use std::path::Path;
    ///
    /// let fs = FakeFilesystem::new();
    /// let (draft, page) = (Path::new("/notes/draft.md"), Path::new("/notes/page.md"));
    /// fs.add_file(draft, "text");
    /// fs.set_fail_on_rename_once(page);
    ///
    /// // For a tool that puts things back, or tries again, after a failure.
    /// assert!(fs.rename(draft, page).is_err());
    /// assert!(fs.rename(draft, page).is_ok());
    /// ```
    pub fn set_fail_on_rename_once(&self, path: impl Into<PathBuf>) {
        *self.fail_on_rename_once.borrow_mut() = Some(self.at(&path.into()));
    }

    /// Cause all `copy_file()` calls to return an error.
    ///
    /// ```
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::gateway::fakes::FakeFilesystem;
    /// use std::path::Path;
    ///
    /// let fs = FakeFilesystem::new();
    /// let (page, copy) = (Path::new("/notes/page.md"), Path::new("/notes/copy.md"));
    /// fs.add_file(page, "text");
    ///
    /// fs.set_fail_on_copy(true);
    /// assert!(fs.copy_file(page, copy).is_err());
    /// assert!(!fs.exists(copy));
    ///
    /// fs.set_fail_on_copy(false);
    /// assert!(fs.copy_file(page, copy).is_ok());
    /// ```
    pub fn set_fail_on_copy(&self, fail: bool) {
        *self.fail_on_copy.borrow_mut() = fail;
    }

    /// Insert a file with the given content, automatically registering all
    /// ancestor directories.
    ///
    /// ```
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::gateway::fakes::FakeFilesystem;
    /// use std::path::Path;
    ///
    /// // Set the scene: the folders are made, and `set_fail_on_write` does not apply.
    /// let fs = FakeFilesystem::new();
    /// fs.add_file("/repo/skills/reviewer/SKILL.md", "# Reviewer\n");
    ///
    /// let entries = fs.read_dir(Path::new("/repo/skills"))?;
    /// assert_eq!(entries[0].file_name, "reviewer");
    /// assert!(entries[0].is_dir);
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn add_file(&self, path: impl Into<PathBuf>, content: impl Into<Vec<u8>>) {
        let path = self.at(&path.into());
        if let Some(parent) = path.parent() {
            self.add_dir_with_parents(parent);
        }
        self.files.borrow_mut().insert(path, content.into());
    }

    /// Explicitly register a directory path.
    ///
    /// ```
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::gateway::fakes::FakeFilesystem;
    /// use std::path::Path;
    ///
    /// let fs = FakeFilesystem::new();
    /// fs.add_dir("/repo/skills");
    /// assert!(fs.read_dir(Path::new("/repo/skills"))?.is_empty());
    ///
    /// // Only this folder is made, not the ones above it.
    /// assert!(!fs.exists(Path::new("/repo")));
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn add_dir(&self, path: impl Into<PathBuf>) {
        self.dirs.borrow_mut().insert(self.at(&path.into()));
    }

    /// Register `path` as a directory that `canonicalize` resolves to `target`,
    /// the way a symlink does, or `.` when `target` is the current directory.
    ///
    /// Only `canonicalize` follows the alias: files added below `target` are not
    /// visible below `path`.
    ///
    /// ```
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::gateway::fakes::FakeFilesystem;
    /// use std::path::Path;
    ///
    /// // Two tools whose skills are in one folder, because one of them is a link.
    /// let fs = FakeFilesystem::new();
    /// fs.add_dir("/home/alice/.agents/skills");
    /// fs.add_dir_alias("/home/alice/.claude/skills", "/home/alice/.agents/skills");
    ///
    /// let resolved = fs.canonicalize(Path::new("/home/alice/.claude/skills"))?;
    /// assert_eq!(resolved, Path::new("/home/alice/.agents/skills"));
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn add_dir_alias(&self, path: impl Into<PathBuf>, target: impl Into<PathBuf>) {
        let path = self.at(&path.into());
        self.add_dir(path.clone());
        self.aliases.borrow_mut().insert(path, target.into());
    }

    /// Return the stored content for a path, or `None` if absent.
    ///
    /// ```
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::gateway::fakes::FakeFilesystem;
    /// use std::path::Path;
    ///
    /// let fs = FakeFilesystem::new();
    /// fs.add_dir("/notes");
    /// fs.write(Path::new("/notes/today.md"), "mine")?;
    ///
    /// // Look at what your tool wrote, byte for byte.
    /// assert_eq!(fs.get_file_content(Path::new("/notes/today.md")), Some(b"mine".to_vec()));
    /// assert_eq!(fs.get_file_content(Path::new("/notes")), None);
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn get_file_content(&self, path: &Path) -> Option<Vec<u8>> {
        self.files.borrow().get(&self.at(path)).cloned()
    }

    /// Return true if the path has been added as a file.
    ///
    /// ```
    /// use cmx_core::gateway::fakes::FakeFilesystem;
    /// use std::path::Path;
    ///
    /// let fs = FakeFilesystem::new();
    /// fs.add_file("/notes/today.md", "mine");
    ///
    /// assert!(fs.file_exists(Path::new("/notes/today.md")));
    /// // A folder is not a file. `exists` is true for both.
    /// assert!(!fs.file_exists(Path::new("/notes")));
    /// ```
    pub fn file_exists(&self, path: &Path) -> bool {
        self.files.borrow().contains_key(&self.at(path))
    }

    /// Whether a file can be written at `path`: it is not a folder, and the folder
    /// that it goes in is there.
    fn place_for(&self, path: &Path) -> std::io::Result<()> {
        if self.is_dir(path) {
            return Err(ErrorKind::IsADirectory.into());
        }
        match self.at(path).parent() {
            Some(folder) if folder != Path::new("") && !self.is_dir(folder) => {
                Err(self.why_not_a_dir(folder))
            }
            _ => Ok(()),
        }
    }

    fn why_not_a_file(&self, path: &Path) -> std::io::Error {
        let kind = if self.is_dir(path) {
            ErrorKind::IsADirectory
        } else {
            ErrorKind::NotFound
        };
        kind.into()
    }

    fn why_not_a_dir(&self, path: &Path) -> std::io::Error {
        let kind = if self.is_file(path) {
            ErrorKind::NotADirectory
        } else {
            ErrorKind::NotFound
        };
        kind.into()
    }

    /// Move a directory and everything below it, failing like the real file
    /// system when `to` is a file or a directory that is not empty.
    fn rename_dir(&self, from: &Path, to: &Path) -> Result<()> {
        let blocked_by = if self.is_file(to) {
            Some(ErrorKind::NotADirectory)
        } else if self.is_dir(to) && !self.read_dir(to)?.is_empty() {
            Some(ErrorKind::DirectoryNotEmpty)
        } else {
            None
        };
        if let Some(kind) = blocked_by {
            return Err(CmxError::Io {
                context: format!("Failed to rename {} to {}", from.display(), to.display()),
                path: to.to_path_buf(),
                source: kind.into(),
            });
        }

        let (from, to) = (self.at(from), self.at(to));
        let moved = |path: &Path| match path.strip_prefix(&from) {
            // Joining an empty rest would add a trailing slash to the path.
            Ok(rest) if rest == Path::new("") => Some(to.clone()),
            Ok(rest) => Some(to.join(rest)),
            Err(_) => None,
        };
        let mut files = self.files.borrow_mut();
        *files = std::mem::take(&mut *files)
            .into_iter()
            .map(|(path, content)| (moved(&path).unwrap_or(path), content))
            .collect();
        let mut dirs = self.dirs.borrow_mut();
        *dirs = std::mem::take(&mut *dirs)
            .into_iter()
            .map(|path| moved(&path).unwrap_or(path))
            .collect();
        Ok(())
    }

    /// Return a sorted snapshot of every file currently stored in the fake filesystem.
    ///
    /// ```
    /// use cmx_core::skill_install::{BundledSkill, Scope, SkillInstaller, ToolIdentity};
    /// use cmx_core::test_support::TestContext;
    ///
    /// let t = TestContext::new();
    /// let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
    /// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.0.0"));
    ///
    /// // Prove that a dry run writes nothing at all.
    /// let before = t.fs.snapshot_files();
    /// installer.plan(&skill, Scope::Global, false, &t.ctx())?;
    /// assert_eq!(t.fs.snapshot_files(), before);
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn snapshot_files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        self.files.borrow().clone()
    }
}

impl Default for FakeFilesystem {
    fn default() -> Self {
        Self::new()
    }
}

/// The error of the production file system for an operation on one path.
fn failed(operation: &str, path: &Path, source: std::io::Error) -> CmxError {
    CmxError::Io {
        context: format!("Failed to {operation} {}", path.display()),
        path: path.to_path_buf(),
        source,
    }
}

/// The failure that a test asked for.
fn injected(operation: &str) -> std::io::Error {
    std::io::Error::new(ErrorKind::PermissionDenied, format!("injected {operation} failure"))
}

impl Filesystem for FakeFilesystem {
    fn exists(&self, path: &Path) -> bool {
        self.is_file(path) || self.is_dir(path)
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.dirs.borrow().contains(&self.at(path))
    }

    fn is_file(&self, path: &Path) -> bool {
        self.file_exists(path)
    }

    fn read_to_string(&self, path: &Path) -> Result<String> {
        String::from_utf8(self.read(path)?)
            .map_err(|e| failed("read", path, std::io::Error::new(ErrorKind::InvalidData, e)))
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>> {
        if self.fails_on_read(path) {
            return Err(failed("read", path, injected("read")));
        }
        self.get_file_content(path)
            .ok_or_else(|| failed("read", path, self.why_not_a_file(path)))
    }

    fn write(&self, path: &Path, contents: &str) -> Result<()> {
        self.write_bytes(path, contents.as_bytes())
    }

    fn write_bytes(&self, path: &Path, contents: &[u8]) -> Result<()> {
        if self.fail_on_write.borrow().as_ref() == Some(&self.at(path)) {
            return Err(failed("write", path, injected("write")));
        }
        self.place_for(path).map_err(|e| failed("write", path, e))?;
        self.add_file(path, contents);
        Ok(())
    }

    fn create_dir_all(&self, path: &Path) -> Result<()> {
        if path.ancestors().any(|folder| self.is_file(folder)) {
            return Err(failed("create directory", path, ErrorKind::NotADirectory.into()));
        }
        self.add_dir_with_parents(&self.at(path));
        Ok(())
    }

    fn copy_file(&self, src: &Path, dest: &Path) -> Result<()> {
        let failed = |source| CmxError::Io {
            context: format!("Failed to copy {} to {}", src.display(), dest.display()),
            path: dest.to_path_buf(),
            source,
        };
        if *self.fail_on_copy.borrow() {
            return Err(failed(injected("copy")));
        }
        let bytes = self.get_file_content(src).ok_or_else(|| failed(ErrorKind::NotFound.into()))?;
        self.place_for(dest).map_err(failed)?;
        self.add_file(dest, bytes);
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        let failed = |source| CmxError::Io {
            context: format!("Failed to rename {} to {}", from.display(), to.display()),
            path: to.to_path_buf(),
            source,
        };
        let target = self.at(to);
        let fails_once =
            self.fail_on_rename_once.borrow_mut().take_if(|path| *path == target).is_some();
        if fails_once || self.fail_on_rename.borrow().as_ref() == Some(&target) {
            return Err(failed(injected("rename")));
        }
        if self.is_dir(from) {
            return self.rename_dir(from, to);
        }
        let bytes =
            self.get_file_content(from).ok_or_else(|| failed(ErrorKind::NotFound.into()))?;
        self.place_for(to).map_err(failed)?;
        self.files.borrow_mut().remove(&self.at(from));
        self.add_file(to, bytes);
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> Result<()> {
        match self.files.borrow_mut().remove(&self.at(path)) {
            Some(_) => Ok(()),
            None => Err(failed("remove file", path, ErrorKind::NotFound.into())),
        }
    }

    fn remove_dir_all(&self, path: &Path) -> Result<()> {
        if !self.is_dir(path) {
            return Err(failed("remove directory", path, self.why_not_a_dir(path)));
        }
        let gone = self.at(path);
        self.files.borrow_mut().retain(|file, _| !file.starts_with(&gone));
        self.dirs.borrow_mut().retain(|dir| !dir.starts_with(&gone));
        Ok(())
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<DirEntry>> {
        if self.fails_on_read(path) {
            return Err(failed("read directory", path, injected("read")));
        }
        if !self.is_dir(path) {
            return Err(failed("read directory", path, self.why_not_a_dir(path)));
        }
        let folder = self.at(path);
        let (files, dirs) = (self.files.borrow(), self.dirs.borrow());
        let entries =
            files.keys().map(|file| (file, false)).chain(dirs.iter().map(|dir| (dir, true)));
        Ok(entries
            .filter(|(entry, _)| entry.parent() == Some(&folder))
            .filter_map(|(entry, is_dir)| Some((entry.file_name()?, is_dir)))
            .map(|(name, is_dir)| DirEntry {
                path: path.join(name),
                file_name: name.to_string_lossy().into_owned(),
                is_dir,
            })
            .collect())
    }

    fn canonicalize(&self, path: &Path) -> Result<PathBuf> {
        if !self.exists(path) {
            return Err(failed("canonicalize", path, ErrorKind::NotFound.into()));
        }
        // Every path is already canonical unless a test registered an alias for it
        let path = self.at(path);
        Ok(self.aliases.borrow().get(&path).cloned().unwrap_or(path))
    }
}

// ---------------------------------------------------------------------------
// FakeGitClient
// ---------------------------------------------------------------------------

/// Records git operations without executing them.
pub struct FakeGitClient {
    /// Every `(url, dest)` pair passed to `clone_repo`, in call order.
    pub cloned: RefCell<Vec<(String, PathBuf)>>,
    /// Every repo path passed to `pull`, in call order.
    pub pulled: RefCell<Vec<PathBuf>>,
    /// When `true`, every operation returns a `CmxError::Git` error instead of succeeding.
    pub should_fail: bool,
}

impl FakeGitClient {
    /// Create a fake git client with no recorded calls, configured to succeed.
    ///
    /// ```
    /// use cmx_core::gateway::GitClient;
    /// use cmx_core::gateway::fakes::FakeGitClient;
    /// use std::path::{Path, PathBuf};
    ///
    /// let mut git = FakeGitClient::new();
    /// git.clone_repo("https://example.com/team.git", Path::new("/clones/team"))?;
    /// let clone = ("https://example.com/team.git".to_string(), PathBuf::from("/clones/team"));
    /// assert_eq!(*git.cloned.borrow(), [clone]);
    ///
    /// // The same for a day without a network.
    /// git.should_fail = true;
    /// assert!(git.pull(Path::new("/clones/team")).is_err());
    /// assert!(git.pulled.borrow().is_empty());
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn new() -> Self {
        Self {
            cloned: RefCell::new(Vec::new()),
            pulled: RefCell::new(Vec::new()),
            should_fail: false,
        }
    }
}

impl Default for FakeGitClient {
    fn default() -> Self {
        Self::new()
    }
}

impl GitClient for FakeGitClient {
    fn clone_repo(&self, url: &str, dest: &Path) -> Result<()> {
        if self.should_fail {
            return Err(CmxError::Git {
                operation: GitOp::Clone,
                stderr: "FakeGitClient: clone_repo configured to fail".to_string(),
            });
        }
        self.cloned.borrow_mut().push((url.to_string(), dest.to_path_buf()));
        Ok(())
    }

    fn pull(&self, repo_path: &Path) -> Result<()> {
        if self.should_fail {
            return Err(CmxError::Git {
                operation: GitOp::Pull,
                stderr: "FakeGitClient: pull configured to fail".to_string(),
            });
        }
        self.pulled.borrow_mut().push(repo_path.to_path_buf());
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// FakeClock
// ---------------------------------------------------------------------------

/// Always returns the same instant.
pub struct FakeClock {
    /// The fixed instant `now()` always returns.
    pub now: Timestamp,
}

impl FakeClock {
    /// Create a fake clock fixed at `now`.
    ///
    /// ```
    /// use cmx_core::gateway::Clock;
    /// use cmx_core::gateway::fakes::FakeClock;
    /// use cmx_core::timestamp::to_rfc3339;
    ///
    /// let mut clock = FakeClock::at("2026-07-05T12:00:00Z".parse()?);
    /// assert_eq!(to_rfc3339(clock.now()), "2026-07-05T12:00:00+00:00");
    ///
    /// // Time passes only when you say so.
    /// clock.now = "2026-07-06T12:00:00Z".parse()?;
    /// assert_eq!(to_rfc3339(clock.now()), "2026-07-06T12:00:00+00:00");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn at(now: Timestamp) -> Self {
        Self { now }
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Timestamp {
        self.now
    }
}

// ---------------------------------------------------------------------------
// FakeLlmClient
// ---------------------------------------------------------------------------

/// Returns a canned response string, or fails if `should_fail` is set.
/// Also records every `(system_prompt, user_prompt)` pair passed to `analyze`.
pub struct FakeLlmClient {
    /// The canned string `analyze` returns when `should_fail` is `false`.
    pub response: String,
    /// When `true`, `analyze` returns an error instead of `response`.
    pub should_fail: bool,
    /// Every `(system_prompt, user_prompt)` pair passed to `analyze`, in call order.
    pub calls: Mutex<Vec<(String, String)>>,
}

impl FakeLlmClient {
    /// Create a fake LLM client that succeeds with the given canned `response`.
    ///
    /// ```
    /// use cmx_core::gateway::LlmClient;
    /// use cmx_core::gateway::fakes::FakeLlmClient;
    ///
    /// let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    /// let mut llm = FakeLlmClient::new("The new version is shorter.");
    /// let answer = runtime.block_on(llm.analyze("Compare the two.", "old text, new text"))?;
    /// assert_eq!(answer, "The new version is shorter.");
    ///
    /// // The same for a provider that cannot be reached.
    /// llm.should_fail = true;
    /// let failed = runtime.block_on(llm.analyze("Compare the two.", "old text, new text"));
    /// assert_eq!(failed.unwrap_err().code(), "llm");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn new(response: impl Into<String>) -> Self {
        Self {
            response: response.into(),
            should_fail: false,
            calls: Mutex::new(Vec::new()),
        }
    }

    fn recorded_calls(&self) -> MutexGuard<'_, Vec<(String, String)>> {
        self.calls
            .lock()
            .expect("the lock is only held to push or clone a call, neither of which panics")
    }

    /// Return the most recent `(system_prompt, user_prompt)` pair, if any.
    ///
    /// ```
    /// use cmx_core::gateway::LlmClient;
    /// use cmx_core::gateway::fakes::FakeLlmClient;
    ///
    /// let llm = FakeLlmClient::new("Fine.");
    /// assert_eq!(llm.last_call(), None);
    ///
    /// # let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    /// runtime.block_on(llm.analyze("Compare the two.", "old text, new text"))?;
    ///
    /// // Look at what your tool asked for.
    /// let (system_prompt, user_prompt) = llm.last_call().expect("one call was made above");
    /// assert_eq!(system_prompt, "Compare the two.");
    /// assert!(user_prompt.contains("new text"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn last_call(&self) -> Option<(String, String)> {
        self.recorded_calls().last().cloned()
    }

    /// Return all recorded `(system_prompt, user_prompt)` pairs in call order.
    ///
    /// ```
    /// use cmx_core::gateway::LlmClient;
    /// use cmx_core::gateway::fakes::FakeLlmClient;
    ///
    /// let llm = FakeLlmClient::new("Fine.");
    /// # let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    /// for file in ["SKILL.md", "notes.md"] {
    ///     runtime.block_on(llm.analyze("Summarize this file.", file))?;
    /// }
    ///
    /// let asked_about: Vec<String> = llm.all_calls().into_iter().map(|(_, user)| user).collect();
    /// assert_eq!(asked_about, ["SKILL.md", "notes.md"]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn all_calls(&self) -> Vec<(String, String)> {
        self.recorded_calls().clone()
    }
}

impl LlmClient for FakeLlmClient {
    fn analyze(
        &self,
        system_prompt: &str,
        user_prompt: &str,
    ) -> Pin<Box<dyn Future<Output = Result<String>> + Send + '_>> {
        self.recorded_calls().push((system_prompt.to_string(), user_prompt.to_string()));
        let should_fail = self.should_fail;
        let response = self.response.clone();
        Box::pin(async move {
            if should_fail {
                return Err(CmxError::Llm(LlmError::Other(
                    "FakeLlmClient: analyze configured to fail".to_string(),
                )));
            }
            Ok(response)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_filesystem_add_file_and_exists() {
        let fs = FakeFilesystem::new();
        let path = PathBuf::from("/home/user/test.txt");
        fs.add_file(path.clone(), b"hello".to_vec());
        assert!(fs.exists(&path));
        assert!(fs.is_file(&path));
        assert!(!fs.is_dir(&path));
    }

    #[test]
    fn fake_filesystem_add_file_registers_parent_dirs() {
        let fs = FakeFilesystem::new();
        fs.add_file("/home/user/subdir/file.txt", "content");
        assert!(fs.is_dir(&PathBuf::from("/home/user/subdir")));
        assert!(fs.is_dir(&PathBuf::from("/home/user")));
        assert!(fs.is_dir(&PathBuf::from("/home")));
    }

    #[test]
    fn fake_filesystem_read_to_string_returns_content() {
        let fs = FakeFilesystem::new();
        fs.add_file("/tmp/a.txt", "hello world");
        let content = fs.read_to_string(Path::new("/tmp/a.txt")).unwrap();
        assert_eq!(content, "hello world");
    }

    #[test]
    fn fake_filesystem_read_missing_file_errors() {
        let fs = FakeFilesystem::new();
        let err = fs.read_to_string(Path::new("/nonexistent.txt")).unwrap_err();
        assert!(matches!(err, CmxError::Io { .. }));
    }

    #[test]
    fn fake_filesystem_write_then_read() {
        let fs = FakeFilesystem::new();
        let path = PathBuf::from("/tmp/out.txt");
        fs.add_dir("/tmp");
        fs.write(&path, "written content").unwrap();
        assert_eq!(fs.read_to_string(&path).unwrap(), "written content");
    }

    #[test]
    fn fake_filesystem_remove_file() {
        let fs = FakeFilesystem::new();
        let path = PathBuf::from("/tmp/to_remove.txt");
        fs.add_file(path.clone(), "data");
        fs.remove_file(&path).unwrap();
        assert!(!fs.exists(&path));
    }

    #[test]
    fn fake_filesystem_remove_dir_all_removes_children() {
        let fs = FakeFilesystem::new();
        fs.add_file("/skills/my-skill/SKILL.md", "---\n---\n");
        fs.add_file("/skills/my-skill/tool.py", "code");
        fs.remove_dir_all(Path::new("/skills/my-skill")).unwrap();
        assert!(!fs.exists(Path::new("/skills/my-skill/SKILL.md")));
        assert!(!fs.exists(Path::new("/skills/my-skill/tool.py")));
    }

    #[test]
    fn fake_filesystem_read_dir_lists_children() {
        let fs = FakeFilesystem::new();
        fs.add_file("/agents/alpha.md", "# agent");
        fs.add_file("/agents/beta.md", "# agent");
        let entries = fs.read_dir(Path::new("/agents")).unwrap();
        let names: BTreeSet<_> = entries.iter().map(|e| e.file_name.as_str()).collect();
        assert!(names.contains("alpha.md"));
        assert!(names.contains("beta.md"));
    }

    #[test]
    fn fake_git_client_records_clone() {
        let git = FakeGitClient::new();
        git.clone_repo("https://example.com/repo.git", Path::new("/tmp/repo")).unwrap();
        let cloned = git.cloned.borrow();
        assert_eq!(cloned.len(), 1);
        assert_eq!(cloned[0].0, "https://example.com/repo.git");
    }

    #[test]
    fn fake_git_client_records_pull() {
        let git = FakeGitClient::new();
        git.pull(Path::new("/tmp/repo")).unwrap();
        let pulled = git.pulled.borrow();
        assert_eq!(pulled.len(), 1);
        assert_eq!(pulled[0], PathBuf::from("/tmp/repo"));
    }

    #[test]
    fn fake_git_client_clone_fail_returns_typed_git_error() {
        let git = FakeGitClient {
            should_fail: true,
            ..FakeGitClient::new()
        };
        let err = git.clone_repo("url", Path::new("/tmp")).unwrap_err();
        assert!(
            matches!(
                err,
                CmxError::Git {
                    operation: GitOp::Clone,
                    ..
                }
            ),
            "expected Git(Clone), got {err:?}"
        );
    }

    #[test]
    fn fake_git_client_pull_fail_returns_typed_git_error() {
        let git = FakeGitClient {
            should_fail: true,
            ..FakeGitClient::new()
        };
        let err = git.pull(Path::new("/tmp/repo")).unwrap_err();
        assert!(
            matches!(
                err,
                CmxError::Git {
                    operation: GitOp::Pull,
                    ..
                }
            ),
            "expected Git(Pull), got {err:?}"
        );
    }

    #[test]
    fn fake_clock_returns_fixed_time() {
        let fixed: Timestamp = "2024-06-01T12:00:00Z".parse().unwrap();
        let clock = FakeClock::at(fixed);
        assert_eq!(clock.now(), fixed);
    }

    #[tokio::test]
    async fn fake_llm_client_returns_canned_response() {
        let client = FakeLlmClient::new("This is the analysis.");
        let result = client.analyze("system", "user").await.unwrap();
        assert_eq!(result, "This is the analysis.");
    }

    #[tokio::test]
    async fn fake_llm_client_captures_prompts() {
        let client = FakeLlmClient::new("result");
        assert!(client.last_call().is_none(), "no calls yet");
        client.analyze("sys", "usr").await.unwrap();
        assert_eq!(
            client.last_call(),
            Some(("sys".to_string(), "usr".to_string())),
            "captures the (system, user) pair"
        );
        client.analyze("sys2", "usr2").await.unwrap();
        assert_eq!(client.all_calls().len(), 2, "accumulates calls");
        assert_eq!(
            client.last_call(),
            Some(("sys2".to_string(), "usr2".to_string())),
            "last_call returns the most recent"
        );
    }

    #[test]
    fn fake_filesystem_reads_fail_on_the_configured_path_only() {
        let fs = FakeFilesystem::new();
        let (file, folder) = (Path::new("/repo/a.md"), Path::new("/repo/sub"));
        fs.add_file(file, "text");
        fs.add_file("/repo/sub/b.md", "text");
        let is_injected = |error: CmxError, path: &Path| {
            matches!(error, CmxError::Io { path: named, source, .. }
                if named == path && source.kind() == ErrorKind::PermissionDenied)
        };

        fs.set_fail_on_read(file);
        assert!(is_injected(fs.read(file).unwrap_err(), file));
        assert!(is_injected(fs.read_to_string(file).unwrap_err(), file));
        assert_eq!(fs.read_dir(folder).unwrap().len(), 1);

        fs.set_fail_on_read(folder);
        assert!(is_injected(fs.read_dir(folder).err().unwrap(), folder));
        assert_eq!(fs.read(file).unwrap(), b"text");
        assert_eq!(fs.read_to_string(Path::new("/repo/sub/b.md")).unwrap(), "text");
        assert_eq!(fs.read_dir(Path::new("/repo")).unwrap().len(), 2);
    }

    #[test]
    fn fake_filesystem_write_fails_on_configured_path() {
        let fs = FakeFilesystem::new();
        let fail_path = PathBuf::from("/config/restricted.json");
        let other_path = PathBuf::from("/config/allowed.json");

        fs.add_dir("/config");
        fs.set_fail_on_write(fail_path.clone());

        // Write to the configured fail path returns a typed Io error
        let err = fs.write(&fail_path, "data").unwrap_err();
        assert!(matches!(err, CmxError::Io { .. }));

        // Write to a different path still succeeds
        assert!(fs.write(&other_path, "data").is_ok());
        assert_eq!(fs.read_to_string(&other_path).unwrap(), "data");
    }

    #[test]
    fn fake_filesystem_copy_fails_when_configured() {
        let fs = FakeFilesystem::new();
        let src = PathBuf::from("/src/file.txt");
        let dest = PathBuf::from("/dest/file.txt");
        fs.add_file(src.clone(), "content");

        fs.set_fail_on_copy(true);

        let err = fs.copy_file(&src, &dest).unwrap_err();
        assert!(matches!(err, CmxError::Io { .. }));
        // Verify nothing was copied
        assert!(!fs.file_exists(&dest));
    }

    #[tokio::test]
    async fn fake_llm_client_fails_when_configured() {
        let client = FakeLlmClient {
            response: "unreachable".to_string(),
            should_fail: true,
            calls: Mutex::new(Vec::new()),
        };
        let result = client.analyze("system", "user").await;
        assert!(result.is_err());
        let err = result.unwrap_err();
        // Typed: CmxError::Llm(LlmError::Other(_))
        assert!(
            matches!(err, CmxError::Llm(LlmError::Other(_))),
            "expected Llm(Other), got {err:?}"
        );
        let msg = err.to_string();
        assert!(msg.contains("configured to fail"), "unexpected: {msg}");
    }

    #[test]
    fn fake_filesystem_rename_moves_file_and_removes_source() {
        let fs = FakeFilesystem::new();
        let from = PathBuf::from("/tmp/source.txt");
        let to = PathBuf::from("/tmp/dest.txt");
        fs.add_file(from.clone(), "content");

        fs.rename(&from, &to).unwrap();

        assert!(!fs.file_exists(&from), "source should be removed after rename");
        assert!(fs.file_exists(&to), "destination should exist after rename");
        assert_eq!(fs.read_to_string(&to).unwrap(), "content");
    }

    #[test]
    fn fake_filesystem_rename_moves_a_directory_with_its_content() {
        let fs = FakeFilesystem::new();
        fs.add_file("/a/one.txt", "1");
        fs.add_file("/a/sub/two.txt", "2");
        fs.add_file("/ab/other.txt", "stays");

        fs.rename(Path::new("/a"), Path::new("/b")).unwrap();

        assert!(!fs.exists(Path::new("/a")) && !fs.exists(Path::new("/a/sub")));
        assert_eq!(fs.read_to_string(Path::new("/b/one.txt")).unwrap(), "1");
        assert_eq!(fs.read_to_string(Path::new("/b/sub/two.txt")).unwrap(), "2");
        assert!(fs.is_dir(Path::new("/b/sub")));
        assert!(fs.file_exists(Path::new("/ab/other.txt")));
    }

    #[test]
    fn fake_filesystem_rename_refuses_to_replace_a_directory_that_has_content() {
        let fs = FakeFilesystem::new();
        fs.add_file("/a/one.txt", "1");
        fs.add_file("/b/two.txt", "2");
        let before = fs.snapshot_files();

        let err = fs.rename(Path::new("/a"), Path::new("/b")).unwrap_err();

        assert!(
            matches!(&err, CmxError::Io { source, .. }
                if source.kind() == ErrorKind::DirectoryNotEmpty),
            "{err:?}"
        );
        assert_eq!(fs.snapshot_files(), before);
    }

    #[test]
    fn fake_filesystem_rename_replaces_existing_destination() {
        let fs = FakeFilesystem::new();
        let from = PathBuf::from("/tmp/source.txt");
        let to = PathBuf::from("/tmp/dest.txt");
        fs.add_file(from.clone(), "new content");
        fs.add_file(to.clone(), "old content");

        fs.rename(&from, &to).unwrap();

        assert!(!fs.file_exists(&from));
        assert_eq!(fs.read_to_string(&to).unwrap(), "new content");
    }

    #[test]
    fn fake_filesystem_rename_fails_on_configured_destination() {
        let fs = FakeFilesystem::new();
        let from = PathBuf::from("/tmp/source.txt");
        let to = PathBuf::from("/tmp/restricted.txt");
        fs.add_file(from.clone(), "content");
        fs.set_fail_on_rename(to.clone());

        let err = fs.rename(&from, &to).unwrap_err();
        assert!(matches!(err, CmxError::Io { .. }));
        // Source file should be untouched after failed rename
        assert!(fs.file_exists(&from), "source should remain after failed rename");
    }

    #[test]
    fn fake_filesystem_rename_errors_when_source_absent() {
        let fs = FakeFilesystem::new();
        let from = PathBuf::from("/tmp/nonexistent.txt");
        let to = PathBuf::from("/tmp/dest.txt");

        let result = fs.rename(&from, &to);
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(msg.contains("nonexistent.txt"), "unexpected: {msg}");
    }

    #[test]
    fn a_relative_path_means_one_below_the_current_folder() {
        let fs = FakeFilesystem::new();
        fs.set_current_dir("/work/project");
        fs.add_file("src/main.rs", "fn main() {}");
        fs.create_dir_all(Path::new("docs/guide")).unwrap();
        fs.write(Path::new("./docs/index.md"), "# Docs").unwrap();

        assert!(fs.is_dir(Path::new(".")) && fs.is_dir(Path::new("/work")));
        assert!(fs.is_dir(Path::new("/work/project/docs/guide")));
        assert_eq!(
            fs.snapshot_files().into_keys().collect::<Vec<_>>(),
            ["/work/project/docs/index.md", "/work/project/src/main.rs"].map(PathBuf::from)
        );
        assert_eq!(
            fs.canonicalize(Path::new("src/main.rs")).unwrap(),
            Path::new("/work/project/src/main.rs")
        );

        let listed: Vec<_> =
            fs.read_dir(Path::new("docs")).unwrap().into_iter().map(|e| e.path).collect();
        assert_eq!(listed, ["docs/index.md", "docs/guide"].map(PathBuf::from));

        fs.rename(Path::new("docs"), Path::new("/work/other")).unwrap();
        assert!(!fs.exists(Path::new("docs")));
        assert!(fs.is_file(Path::new("/work/other/index.md")));

        fs.set_fail_on_write("notes.md");
        fs.write(Path::new("/work/project/notes.md"), "").unwrap_err();
    }

    #[test]
    fn a_relative_path_stands_for_itself_until_there_is_a_current_folder() {
        let fs = FakeFilesystem::new();
        fs.write(Path::new("notes.md"), "mine").unwrap();
        assert_eq!(
            fs.snapshot_files(),
            BTreeMap::from([(PathBuf::from("notes.md"), b"mine".to_vec())])
        );
    }
}
