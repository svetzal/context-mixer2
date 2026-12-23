//! What every file system does, and what the git client and the clock do.
//!
//! Each file system case runs on the one in memory, and on purpose on the disk too,
//! so that what a test finds in memory is what happens on a real machine. Git and
//! the clock have no such pair: their tests run on purpose only.

use cmx_core::error::{CmxError, GitOp, Result};
use cmx_core::gateway::fakes::FakeFilesystem;
use cmx_core::gateway::{Clock, Filesystem, GitClient, RealFilesystem, RealGitClient, SystemClock};
use cmx_core::replace::{Existing, Replacements};
use jiff::Timestamp;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

/// A file system to try, with an empty folder to work in.
struct Bench {
    fs: Box<dyn Filesystem>,
    root: PathBuf,
    /// Keeps the folder on disk until the end of the test.
    _folder: Option<TempDir>,
}

impl Bench {
    fn in_memory() -> Self {
        let fs = FakeFilesystem::new();
        fs.add_dir("/bench");
        Self {
            fs: Box::new(fs),
            root: "/bench".into(),
            _folder: None,
        }
    }

    fn on_disk() -> Self {
        let folder = TempDir::new().unwrap();
        Self {
            fs: Box::new(RealFilesystem),
            root: folder.path().canonicalize().unwrap(),
            _folder: Some(folder),
        }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    /// Write a file, with the folders above it.
    fn put(&self, path: &str, content: &str) -> PathBuf {
        let path = self.at(path);
        self.fs.create_dir_all(path.parent().unwrap()).unwrap();
        self.fs.write(&path, content).unwrap();
        path
    }

    fn read(&self, path: &str) -> String {
        self.fs.read_to_string(&self.at(path)).unwrap()
    }

    /// The names in a folder, in order. A folder has a `/` at its end.
    fn names_in(&self, folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = self
            .fs
            .read_dir(folder)
            .unwrap()
            .into_iter()
            .map(|entry| {
                assert_eq!(entry.path, folder.join(&entry.file_name));
                assert!(self.fs.exists(&entry.path));
                assert_eq!(self.fs.is_dir(&entry.path), entry.is_dir);
                assert_eq!(self.fs.is_file(&entry.path), !entry.is_dir);
                entry.file_name + if entry.is_dir { "/" } else { "" }
            })
            .collect();
        names.sort();
        names
    }
}

/// Check that an operation failed on `path`, for this reason, and says so in words
/// that start this way.
#[track_caller]
fn assert_refused<T>(result: Result<T>, words: &str, path: &Path, reason: ErrorKind) {
    let error = result.err().expect("the operation must be refused");
    assert!(
        matches!(
            &error,
            CmxError::Io { path: reported, source, .. }
                if reported == path && source.kind() == reason
        ),
        "expected {reason:?} for {}, got {error:?}",
        path.display()
    );
    assert!(error.to_string().starts_with(words), "{error}");
}

/// Run each case on both file systems.
macro_rules! cases {
    ($($name:ident),* $(,)?) => {
        mod in_memory {
            $(#[test]
            fn $name() {
                super::$name(&super::Bench::in_memory());
            })*
        }

        mod on_disk {
            $(#[test]
            #[ignore = "integration: the file system"]
            fn $name() {
                super::$name(&super::Bench::on_disk());
            })*
        }
    };
}

cases![
    text_that_is_written_can_be_read,
    bytes_that_are_written_can_be_read,
    a_path_is_a_file_or_a_folder_or_nothing,
    a_folder_is_made_with_the_ones_above_it,
    a_copy_has_the_content_and_leaves_the_file,
    a_file_that_is_renamed_leaves_its_old_place,
    a_folder_is_renamed_with_its_content,
    a_file_can_be_removed,
    a_folder_is_removed_with_its_content,
    a_folder_lists_what_is_directly_in_it,
    a_path_is_made_absolute,
    what_is_missing_is_refused,
    a_file_cannot_go_in_a_folder_that_is_missing,
    a_file_is_not_a_folder_and_a_folder_is_not_a_file,
    text_must_be_utf_8,
    a_replaced_folder_is_swapped_or_put_back,
];

fn text_that_is_written_can_be_read(bench: &Bench) {
    let path = bench.at("hello.txt");
    bench.fs.write(&path, "hello world").unwrap();
    assert_eq!(bench.read("hello.txt"), "hello world");
    bench.fs.write(&path, "bye").unwrap();
    assert_eq!(bench.read("hello.txt"), "bye");
}

fn bytes_that_are_written_can_be_read(bench: &Bench) {
    let path = bench.at("bytes.bin");
    let bytes = [0, 1, 2, 3, 255];
    bench.fs.write_bytes(&path, &bytes).unwrap();
    assert_eq!(bench.fs.read(&path).unwrap(), bytes);
}

fn a_path_is_a_file_or_a_folder_or_nothing(bench: &Bench) {
    let is = |path: &Path| (bench.fs.exists(path), bench.fs.is_file(path), bench.fs.is_dir(path));
    assert_eq!(is(&bench.at("a.txt")), (false, false, false));
    let file = bench.put("a.txt", "");
    assert_eq!(is(&file), (true, true, false));
    assert_eq!(is(&bench.root), (true, false, true));
}

fn a_folder_is_made_with_the_ones_above_it(bench: &Bench) {
    bench.fs.create_dir_all(&bench.at("a/b/c")).unwrap();
    for folder in ["a", "a/b", "a/b/c"] {
        assert!(bench.fs.is_dir(&bench.at(folder)), "{folder}");
    }
    bench.fs.create_dir_all(&bench.at("a/b")).unwrap();
    assert!(bench.fs.is_dir(&bench.at("a/b/c")), "making it again changes nothing");
}

fn a_copy_has_the_content_and_leaves_the_file(bench: &Bench) {
    let from = bench.put("from.txt", "copy me");
    let to = bench.put("to.txt", "old");
    bench.fs.copy_file(&from, &to).unwrap();
    assert_eq!(bench.read("to.txt"), "copy me");
    assert_eq!(bench.read("from.txt"), "copy me");
}

fn a_file_that_is_renamed_leaves_its_old_place(bench: &Bench) {
    let from = bench.put("from.txt", "data");
    let to = bench.put("to.txt", "old");
    bench.fs.rename(&from, &to).unwrap();
    assert!(!bench.fs.exists(&from));
    assert_eq!(bench.read("to.txt"), "data");
}

fn a_folder_is_renamed_with_its_content(bench: &Bench) {
    bench.put("a/one.txt", "1");
    bench.put("a/sub/two.txt", "2");
    bench.put("full/three.txt", "3");
    let (from, to, full) = (bench.at("a"), bench.at("b"), bench.at("full"));
    assert_refused(
        bench.fs.rename(&from, &full),
        "Failed to rename ",
        &full,
        ErrorKind::DirectoryNotEmpty,
    );
    bench.fs.rename(&from, &to).unwrap();
    assert!(!bench.fs.exists(&from));
    assert_eq!(bench.names_in(&to), ["one.txt", "sub/"]);
    assert_eq!(bench.read("b/sub/two.txt"), "2");
}

fn a_file_can_be_removed(bench: &Bench) {
    let path = bench.put("a.txt", "");
    assert!(bench.fs.exists(&path));
    bench.fs.remove_file(&path).unwrap();
    assert!(!bench.fs.exists(&path));
}

fn a_folder_is_removed_with_its_content(bench: &Bench) {
    let file = bench.put("sub/deep/file.txt", "x");
    bench.put("subject.txt", "stays");
    bench.fs.remove_dir_all(&bench.at("sub")).unwrap();
    assert!(!bench.fs.exists(&file));
    assert_eq!(bench.names_in(&bench.root), ["subject.txt"]);
}

fn a_folder_lists_what_is_directly_in_it(bench: &Bench) {
    assert_eq!(bench.names_in(&bench.root), [""; 0]);
    bench.put("alpha.md", "a");
    bench.put("beta.md", "b");
    bench.put("sub/deeper/gamma.md", "c");
    assert_eq!(bench.names_in(&bench.root), ["alpha.md", "beta.md", "sub/"]);
}

fn a_path_is_made_absolute(bench: &Bench) {
    let path = bench.put("sub/file.txt", "");
    let absolute = bench.fs.canonicalize(&path).unwrap();
    assert!(absolute.is_absolute());
    assert_eq!(absolute, path);
}

fn what_is_missing_is_refused(bench: &Bench) {
    let (gone, new) = (bench.at("gone"), bench.at("new"));
    let refused = |result: Result<()>, words: &str, path: &Path| {
        assert_refused(result, words, path, ErrorKind::NotFound);
    };
    refused(bench.fs.read_to_string(&gone).map(drop), "Failed to read ", &gone);
    refused(bench.fs.read(&gone).map(drop), "Failed to read ", &gone);
    refused(bench.fs.read_dir(&gone).map(drop), "Failed to read directory ", &gone);
    refused(bench.fs.canonicalize(&gone).map(drop), "Failed to canonicalize ", &gone);
    refused(bench.fs.remove_file(&gone), "Failed to remove file ", &gone);
    refused(bench.fs.remove_dir_all(&gone), "Failed to remove directory ", &gone);
    refused(bench.fs.copy_file(&gone, &new), "Failed to copy ", &new);
    refused(bench.fs.rename(&gone, &new), "Failed to rename ", &new);
    assert_eq!(bench.names_in(&bench.root), [""; 0]);
}

fn a_file_cannot_go_in_a_folder_that_is_missing(bench: &Bench) {
    let (file, new) = (bench.put("a.txt", "a"), bench.at("gone/b.txt"));
    let refused = |result: Result<()>, words: &str| {
        assert_refused(result, words, &new, ErrorKind::NotFound);
    };
    refused(bench.fs.write(&new, ""), "Failed to write ");
    refused(bench.fs.write_bytes(&new, b""), "Failed to write ");
    refused(bench.fs.copy_file(&file, &new), "Failed to copy ");
    refused(bench.fs.rename(&file, &new), "Failed to rename ");
    assert_eq!(bench.names_in(&bench.root), ["a.txt"]);
}

fn a_file_is_not_a_folder_and_a_folder_is_not_a_file(bench: &Bench) {
    let file = bench.put("a.txt", "a");
    let folder = bench.at("sub");
    bench.fs.create_dir_all(&folder).unwrap();
    assert_refused(
        bench.fs.read_dir(&file),
        "Failed to read directory ",
        &file,
        ErrorKind::NotADirectory,
    );
    for result in [
        bench.fs.read_to_string(&folder).map(drop),
        bench.fs.write(&folder, ""),
        bench.fs.rename(&file, &folder),
    ] {
        assert!(
            matches!(&result, Err(CmxError::Io { path, source, .. })
                if *path == folder && source.kind() == ErrorKind::IsADirectory),
            "{result:?}"
        );
    }
    bench.fs.create_dir_all(&file.join("sub")).unwrap_err();
    assert_eq!(bench.names_in(&bench.root), ["a.txt", "sub/"]);
    assert_eq!(bench.read("a.txt"), "a");
}

fn text_must_be_utf_8(bench: &Bench) {
    let path = bench.at("odd.txt");
    bench.fs.write_bytes(&path, &[b'a', 0xff]).unwrap();
    assert_refused(
        bench.fs.read_to_string(&path),
        "Failed to read ",
        &path,
        ErrorKind::InvalidData,
    );
}

/// Replace the skill at `live` with a copy that has only `SKILL.md` ("new"),
/// failing after the swap when `commit` is false.
fn replace_skill(fs: &dyn Filesystem, live: &Path, existing: Existing, commit: bool) {
    let mut copies = Replacements::new(fs);
    copies
        .replace(live, existing, |staging| {
            fs.create_dir_all(staging)?;
            fs.write(&staging.join("SKILL.md"), "new")
        })
        .unwrap();
    if commit {
        copies.commit();
    }
}

fn a_replaced_folder_is_swapped_or_put_back(bench: &Bench) {
    let live = bench.at("foo");
    bench.put("foo/SKILL.md", "old");
    bench.put("foo/notes.md", "mine");

    replace_skill(&*bench.fs, &live, Existing::Discard, false);
    assert_eq!(bench.names_in(&live), ["SKILL.md", "notes.md"], "rolled back");
    assert_eq!(bench.read("foo/SKILL.md"), "old");

    replace_skill(&*bench.fs, &live, Existing::Keep, true);
    assert_eq!(bench.names_in(&live), ["SKILL.md", "notes.md"], "laid over");
    assert_eq!(bench.read("foo/SKILL.md"), "new");

    replace_skill(&*bench.fs, &live, Existing::Discard, true);
    assert_eq!(bench.names_in(&live), ["SKILL.md"], "replaced whole");
    assert_eq!(bench.names_in(&bench.root), ["foo/"], "no siblings left");
}

/// The file system in memory has no links, so this has no case there.
#[cfg(unix)]
#[test]
#[ignore = "integration: links in the file system"]
fn replacing_a_linked_skill_touches_the_link_or_its_target_but_never_both() {
    let bench = Bench::on_disk();
    let (checkout, live) = (bench.at("checkout/foo"), bench.at("skills/foo"));
    bench.put("checkout/foo/SKILL.md", "old");
    bench.put("checkout/foo/notes.md", "mine");
    bench.fs.create_dir_all(&bench.at("skills")).unwrap();
    std::os::unix::fs::symlink(&checkout, &live).unwrap();

    replace_skill(&*bench.fs, &live, Existing::Discard, false);
    assert!(live.is_symlink(), "a rollback puts the link back");

    replace_skill(&*bench.fs, &live, Existing::Keep, true);
    assert!(live.is_symlink(), "laying over follows the link");
    assert_eq!(bench.read("checkout/foo/SKILL.md"), "new");
    assert_eq!(bench.names_in(&checkout), ["SKILL.md", "notes.md"]);

    replace_skill(&*bench.fs, &live, Existing::Discard, true);
    assert!(!live.is_symlink(), "replacing whole takes the place of the link");
    assert_eq!(bench.names_in(&live), ["SKILL.md"]);
    assert_eq!(bench.names_in(&checkout), ["SKILL.md", "notes.md"], "the target is not touched");
    assert_eq!(bench.names_in(&bench.at("skills")), ["foo/"]);
    assert_eq!(bench.names_in(&bench.at("checkout")), ["foo/"]);
}

#[test]
#[ignore = "integration: the system clock"]
fn the_system_clock_tells_the_time() {
    let before = Timestamp::now();
    let told = SystemClock.now();
    assert!(before <= told && told <= Timestamp::now());
}

/// Run git without the settings of whoever runs the tests.
fn git(folder: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-C",
        ])
        .arg(folder)
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "integration: git"]
fn a_repository_is_cloned_and_its_new_commits_are_pulled() {
    let bench = Bench::on_disk();
    let (source, clone) = (bench.at("source"), bench.at("clone"));
    let commit = |file: &str| {
        bench.put(file, "hello");
        git(&source, &["add", "."]);
        git(&source, &["commit", "--quiet", "--message", "Change"]);
    };
    bench.fs.create_dir_all(&source).unwrap();
    git(&source, &["init", "--quiet", "--initial-branch=main"]);
    commit("source/README.md");

    RealGitClient.clone_repo(&source.display().to_string(), &clone).unwrap();
    assert_eq!(bench.read("clone/README.md"), "hello");

    RealGitClient.pull(&clone).unwrap();
    assert_eq!(bench.names_in(&clone), [".git/", "README.md"], "nothing to pull");

    commit("source/later.md");
    RealGitClient.pull(&clone).unwrap();
    assert_eq!(bench.read("clone/later.md"), "hello");
}

/// Check that git itself failed, and that the error has its explanation.
fn assert_git_failed(result: Result<()>, expected: GitOp, words: &str) {
    let error = result.unwrap_err();
    assert!(
        matches!(&error, CmxError::Git { operation, stderr }
            if *operation == expected && !stderr.trim().is_empty()),
        "{error:?}"
    );
    assert!(error.to_string().contains(words), "{error}");
}

#[test]
#[ignore = "integration: git"]
fn a_repository_that_is_not_there_cannot_be_cloned() {
    let bench = Bench::on_disk();
    let source = bench.at("nowhere").display().to_string();
    let result = RealGitClient.clone_repo(&source, &bench.at("clone"));
    assert_git_failed(result, GitOp::Clone, "git clone failed");
}

#[test]
#[ignore = "integration: git"]
fn a_folder_that_is_not_in_git_cannot_be_pulled() {
    let bench = Bench::on_disk();
    assert_git_failed(RealGitClient.pull(&bench.root), GitOp::Pull, "git pull failed");
}
