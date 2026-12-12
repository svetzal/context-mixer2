//! Integration tests for the production gateways against the real file system,
//! system clock and `git`.

use cmx_core::error::{CmxError, GitOp};
use cmx_core::gateway::{Clock, Filesystem, GitClient, RealFilesystem, RealGitClient, SystemClock};
use cmx_core::replace::{Existing, Replacements};
use jiff::Timestamp;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

// -----------------------------------------------------------------------
// RealFilesystem
// -----------------------------------------------------------------------

#[test]
fn real_filesystem_write_read_string_roundtrip() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("hello.txt");
    let fs = RealFilesystem;
    fs.write(&path, "hello world").unwrap();
    assert_eq!(fs.read_to_string(&path).unwrap(), "hello world");
}

#[test]
fn real_filesystem_write_bytes_read_roundtrip() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("bytes.bin");
    let fs = RealFilesystem;
    let data = vec![0u8, 1, 2, 255];
    fs.write_bytes(&path, &data).unwrap();
    assert_eq!(fs.read(&path).unwrap(), data);
}

#[test]
fn real_filesystem_create_dir_all_nested() {
    let dir = TempDir::new().unwrap();
    let nested = dir.path().join("a").join("b").join("c");
    let fs = RealFilesystem;
    fs.create_dir_all(&nested).unwrap();
    assert!(nested.is_dir());
}

#[test]
fn real_filesystem_copy_file() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("src.txt");
    let dst = dir.path().join("dst.txt");
    let fs = RealFilesystem;
    fs.write(&src, "copy me").unwrap();
    fs.copy_file(&src, &dst).unwrap();
    assert_eq!(fs.read_to_string(&dst).unwrap(), "copy me");
    // source still exists
    assert!(fs.exists(&src));
}

#[test]
fn real_filesystem_rename() {
    let dir = TempDir::new().unwrap();
    let from = dir.path().join("from.txt");
    let to = dir.path().join("to.txt");
    let fs = RealFilesystem;
    fs.write(&from, "data").unwrap();
    fs.rename(&from, &to).unwrap();
    assert!(!from.exists());
    assert_eq!(fs.read_to_string(&to).unwrap(), "data");
}

#[test]
fn real_filesystem_remove_file() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("tmp.txt");
    let fs = RealFilesystem;
    fs.write(&path, "").unwrap();
    assert!(fs.exists(&path));
    fs.remove_file(&path).unwrap();
    assert!(!fs.exists(&path));
}

#[test]
fn real_filesystem_remove_dir_all() {
    let dir = TempDir::new().unwrap();
    let sub = dir.path().join("sub");
    let file = sub.join("file.txt");
    let fs = RealFilesystem;
    fs.create_dir_all(&sub).unwrap();
    fs.write(&file, "x").unwrap();
    fs.remove_dir_all(&sub).unwrap();
    assert!(!sub.exists());
}

#[test]
fn real_filesystem_read_dir_entries() {
    let dir = TempDir::new().unwrap();
    let fs = RealFilesystem;
    fs.write(&dir.path().join("alpha.txt"), "a").unwrap();
    fs.write(&dir.path().join("beta.txt"), "b").unwrap();
    let entries = fs.read_dir(dir.path()).unwrap();
    let names: std::collections::BTreeSet<_> =
        entries.iter().map(|e| e.file_name.as_str()).collect();
    assert!(names.contains("alpha.txt"));
    assert!(names.contains("beta.txt"));
    // Verify DirEntry fields
    for entry in &entries {
        assert!(!entry.is_dir);
        assert!(entry.path.exists());
    }
}

#[test]
fn real_filesystem_read_dir_contains_subdir_entry() {
    let dir = TempDir::new().unwrap();
    let sub = dir.path().join("subdir");
    let fs = RealFilesystem;
    fs.create_dir_all(&sub).unwrap();
    let entries = fs.read_dir(dir.path()).unwrap();
    let subdir_entry = entries.iter().find(|e| e.file_name == "subdir").unwrap();
    assert!(subdir_entry.is_dir);
}

#[test]
fn real_filesystem_exists_is_dir_is_file() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("f.txt");
    let fs = RealFilesystem;

    assert!(!fs.exists(&path));
    assert!(!fs.is_file(&path));
    assert!(!fs.is_dir(&path));

    fs.write(&path, "").unwrap();
    assert!(fs.exists(&path));
    assert!(fs.is_file(&path));
    assert!(!fs.is_dir(&path));

    assert!(fs.is_dir(dir.path()));
    assert!(!fs.is_file(dir.path()));
}

#[test]
fn real_filesystem_canonicalize() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("c.txt");
    let fs = RealFilesystem;
    fs.write(&path, "").unwrap();
    let canonical = fs.canonicalize(&path).unwrap();
    assert!(canonical.is_absolute());
    assert!(canonical.exists());
}

#[test]
fn real_filesystem_read_to_string_missing_returns_err() {
    let dir = TempDir::new().unwrap();
    let missing = dir.path().join("no_such_file.txt");
    let fs = RealFilesystem;
    let err = fs.read_to_string(&missing).unwrap_err();
    assert!(err.to_string().contains("Failed to read"));
    // Typed: CmxError::Io
    assert!(matches!(err, CmxError::Io { .. }));
}

// -----------------------------------------------------------------------
// SystemClock
// -----------------------------------------------------------------------

#[test]
fn system_clock_returns_current_wall_time() {
    let before = Timestamp::now();
    let clock = SystemClock;
    let result = clock.now();
    let after = Timestamp::now();
    assert!(result >= before, "clock result should be >= before");
    assert!(result <= after, "clock result should be <= after");
}

// -----------------------------------------------------------------------
// RealGitClient
// -----------------------------------------------------------------------

fn git_available() -> bool {
    Command::new("git").arg("--version").output().is_ok()
}

#[test]
fn real_git_client_clone_and_pull() {
    if !git_available() {
        eprintln!("git not found on PATH — skipping RealGitClient tests");
        return;
    }

    let source_dir = TempDir::new().unwrap();
    // Init a bare-ish source repo with one commit
    Command::new("git")
        .args(["init", "-b", "main"])
        .current_dir(source_dir.path())
        .output()
        .unwrap();
    Command::new("git")
        .args(["config", "user.email", "test@example.com"])
        .current_dir(source_dir.path())
        .output()
        .unwrap();
    Command::new("git")
        .args(["config", "user.name", "Test"])
        .current_dir(source_dir.path())
        .output()
        .unwrap();
    std::fs::write(source_dir.path().join("README.md"), "hello").unwrap();
    Command::new("git")
        .args(["add", "."])
        .current_dir(source_dir.path())
        .output()
        .unwrap();
    Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(source_dir.path())
        .output()
        .unwrap();

    let clone_dir = TempDir::new().unwrap();
    let dest = clone_dir.path().join("repo");
    let client = RealGitClient;

    client.clone_repo(&source_dir.path().display().to_string(), &dest).unwrap();
    assert!(dest.join("README.md").exists());

    // pull should succeed on an up-to-date clone
    client.pull(&dest).unwrap();
}

#[test]
fn real_git_client_clone_nonexistent_returns_err() {
    if !git_available() {
        eprintln!("git not found on PATH — skipping RealGitClient error test");
        return;
    }
    let dest = TempDir::new().unwrap();
    let client = RealGitClient;
    let err = client
        .clone_repo("/nonexistent/path/that/does/not/exist", dest.path())
        .unwrap_err();
    assert!(err.to_string().contains("git clone failed"));
    // Typed: CmxError::Git
    assert!(matches!(
        err,
        CmxError::Git {
            operation: GitOp::Clone,
            ..
        }
    ));
}

// -----------------------------------------------------------------------
// Replacements on the real file system
// -----------------------------------------------------------------------

/// Replace the skill at `live` with a copy that has only `SKILL.md` ("new"),
/// failing after the swap when `commit` is false.
fn replace_skill(live: &Path, existing: Existing, commit: bool) {
    let fs = RealFilesystem;
    let mut copies = Replacements::new(&fs);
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

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = RealFilesystem
        .read_dir(dir)
        .unwrap()
        .into_iter()
        .map(|entry| entry.file_name)
        .collect();
    names.sort();
    names
}

fn skill_on_disk(dir: &Path) {
    RealFilesystem.create_dir_all(dir).unwrap();
    RealFilesystem.write(&dir.join("SKILL.md"), "old").unwrap();
    RealFilesystem.write(&dir.join("notes.md"), "mine").unwrap();
}

#[test]
fn replacing_a_real_directory_swaps_it_and_rolls_back() {
    let dir = TempDir::new().unwrap();
    let live = dir.path().join("foo");
    skill_on_disk(&live);

    replace_skill(&live, Existing::Discard, false);
    assert_eq!(names_in(&live), ["SKILL.md", "notes.md"], "rolled back");
    assert_eq!(std::fs::read_to_string(live.join("SKILL.md")).unwrap(), "old");

    replace_skill(&live, Existing::Keep, true);
    assert_eq!(names_in(&live), ["SKILL.md", "notes.md"], "laid over");
    assert_eq!(std::fs::read_to_string(live.join("SKILL.md")).unwrap(), "new");

    replace_skill(&live, Existing::Discard, true);
    assert_eq!(names_in(&live), ["SKILL.md"], "replaced whole");
    assert_eq!(names_in(dir.path()), ["foo"], "no siblings left");
}

#[cfg(unix)]
#[test]
fn replacing_a_linked_skill_touches_the_link_or_its_target_but_never_both() {
    let dir = TempDir::new().unwrap();
    let checkout = dir.path().join("checkout/foo");
    let live = dir.path().join("skills/foo");
    skill_on_disk(&checkout);
    RealFilesystem.create_dir_all(live.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&checkout, &live).unwrap();

    replace_skill(&live, Existing::Discard, false);
    assert!(live.is_symlink(), "a rollback puts the link back");

    replace_skill(&live, Existing::Keep, true);
    assert!(live.is_symlink(), "laying over follows the link");
    assert_eq!(std::fs::read_to_string(checkout.join("SKILL.md")).unwrap(), "new");
    assert_eq!(names_in(&checkout), ["SKILL.md", "notes.md"]);

    replace_skill(&live, Existing::Discard, true);
    assert!(!live.is_symlink(), "replacing whole takes the place of the link");
    assert_eq!(names_in(&live), ["SKILL.md"]);
    assert_eq!(names_in(&checkout), ["SKILL.md", "notes.md"], "the target is not touched");
    assert_eq!(names_in(live.parent().unwrap()), ["foo"]);
    assert_eq!(names_in(checkout.parent().unwrap()), ["foo"]);
}
