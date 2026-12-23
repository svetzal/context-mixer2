//! Lock file read/write behavior.

use cmx::gateway::Filesystem;
use cmx::gateway::fakes::FakeFilesystem;
use cmx::lockfile::{load_from, save_to};
use cmx::types::{ArtifactKind, LockEntry, LockFile, LockSource};
use cmx_core::error::CmxError;
use std::collections::BTreeMap;
use std::path::Path;

fn sample_lock_file() -> LockFile {
    let mut packages = BTreeMap::new();
    packages.insert(
        "rust-craftsperson".to_string(),
        LockEntry {
            artifact_type: ArtifactKind::Agent,
            version: Some("1.0.0".to_string()),
            installed_at: "2024-01-01T00:00:00Z".to_string(),
            source: LockSource {
                repo: "guidelines".to_string(),
                path: "agents/rust-craftsperson.md".to_string(),
            },
            source_checksum: "sha256:abc123".to_string(),
            installed_checksum: "sha256:def456".to_string(),
        },
    );
    LockFile {
        version: 1,
        packages,
    }
}

#[test]
fn save_and_load_round_trips_all_fields() {
    let fs = FakeFilesystem::new();
    let dir = Path::new("/work");
    let path = dir.join("cmx-lock.json");

    let original = sample_lock_file();
    save_to(&original, &path, &fs).unwrap();
    let restored = load_from(&path, &fs).unwrap();

    assert_eq!(restored.version, original.version);
    let entry = restored.packages.get("rust-craftsperson").expect("entry present");
    assert_eq!(entry.version.as_deref(), Some("1.0.0"));
    assert_eq!(entry.source.repo, "guidelines");
    assert_eq!(entry.source.path, "agents/rust-craftsperson.md");
    assert_eq!(entry.source_checksum, "sha256:abc123");
    assert_eq!(entry.installed_checksum, "sha256:def456");
    assert_eq!(entry.artifact_type, ArtifactKind::Agent);
}

#[test]
fn save_creates_parent_directories() {
    let fs = FakeFilesystem::new();
    let dir = Path::new("/work");
    let path = dir.join("nested").join("dir").join("cmx-lock.json");

    let lock = LockFile {
        version: 1,
        packages: BTreeMap::new(),
    };
    save_to(&lock, &path, &fs).unwrap();
    assert!(fs.exists(&path));
}

#[test]
fn load_nonexistent_path_returns_empty_default() {
    let fs = FakeFilesystem::new();
    let dir = Path::new("/work");
    let path = dir.join("does-not-exist.json");

    let lock = load_from(&path, &fs).unwrap();
    assert_eq!(lock.version, 1);
    assert!(lock.packages.is_empty());
}

#[test]
fn load_invalid_json_returns_error() {
    let fs = FakeFilesystem::new();
    let dir = Path::new("/work");
    let path = dir.join("bad.json");
    fs.add_file(&path, b"not valid json");

    let err = load_from(&path, &fs).err().expect("invalid JSON must be rejected");
    assert!(
        matches!(&err, CmxError::Json { path: reported, .. } if *reported == path),
        "expected a JSON error naming {}, got {err:?}",
        path.display()
    );
}

#[test]
fn load_empty_packages_produces_empty_map() {
    let fs = FakeFilesystem::new();
    let dir = Path::new("/work");
    let path = dir.join("cmx-lock.json");

    let empty = LockFile {
        version: 1,
        packages: BTreeMap::new(),
    };
    save_to(&empty, &path, &fs).unwrap();
    let restored = load_from(&path, &fs).unwrap();
    assert!(restored.packages.is_empty());
}
