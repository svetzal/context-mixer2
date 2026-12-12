//! Drift guard for the committed conformance fixtures: regenerates the whole tree
//! from the `test-support` oracle and compares it with `cmx-core/conformance/` on
//! disk.

use anyhow::{Context, Result, ensure};
use cmx_core::conformance::generate_conformance_fixtures;
use cmx_core::gateway::RealFilesystem;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[test]
fn committed_conformance_fixtures_match_regeneration() {
    let tmp = tempfile::tempdir().unwrap();
    let regenerated = tmp.path().join("conformance");
    generate_conformance_fixtures(&regenerated, &RealFilesystem).unwrap();

    let committed = Path::new(env!("CARGO_MANIFEST_DIR")).join("conformance");
    assert_fixture_tree_matches(&committed, &regenerated).unwrap();
}

struct DiskTree {
    files: BTreeMap<PathBuf, Vec<u8>>,
}

fn collect_disk_tree(root: &Path) -> Result<DiskTree> {
    let mut tree = DiskTree {
        files: BTreeMap::new(),
    };
    collect_disk_tree_recursive(root, root, &mut tree)?;
    Ok(tree)
}

// Records files only — empty directories are intentionally ignored (see
// `assert_fixture_tree_matches`: git cannot track them, so they are not part of
// the fixture contract).
fn collect_disk_tree_recursive(root: &Path, current: &Path, tree: &mut DiskTree) -> Result<()> {
    for entry in fs::read_dir(current).with_context(|| format!("read {}", current.display()))? {
        let entry = entry?;
        let path = entry.path();
        let rel = path
            .strip_prefix(root)
            .with_context(|| format!("strip {} from {}", root.display(), path.display()))?
            .to_path_buf();

        if entry.file_type()?.is_dir() {
            collect_disk_tree_recursive(root, &path, tree)?;
        } else {
            let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
            tree.files.insert(rel, bytes);
        }
    }
    Ok(())
}

fn assert_fixture_tree_matches(expected_root: &Path, actual_root: &Path) -> Result<()> {
    let expected = collect_disk_tree(expected_root)?;
    let actual = collect_disk_tree(actual_root)?;

    // Deliberately do NOT compare the empty-directory set. Git cannot track
    // empty directories, so any purely-empty scaffold dir the generator emits
    // (e.g. a fresh-install case's empty `pre/tree/...`) survives in a freshly
    // regenerated tree but vanishes from the committed tree — making a strict
    // `dirs ==` check pass only in the dirty worktree that just generated them
    // and fail from every clean checkout. The contract is the set of files and
    // their contents; the file checks below are authoritative and catch any
    // meaningful drift (a non-empty dir necessarily shows up as a file path).
    ensure!(
        expected.files.keys().collect::<Vec<_>>() == actual.files.keys().collect::<Vec<_>>(),
        "file set drift:\nexpected: {:?}\nactual: {:?}",
        expected.files.keys().collect::<Vec<_>>(),
        actual.files.keys().collect::<Vec<_>>()
    );

    for (rel_path, expected_bytes) in expected.files {
        let actual_bytes = actual
            .files
            .get(&rel_path)
            .with_context(|| format!("missing generated file {}", rel_path.display()))?;
        if rel_path.extension().is_some_and(|ext| ext == "json") {
            let expected_value = serde_json::from_slice::<Value>(&expected_bytes)
                .with_context(|| format!("parse committed JSON {}", rel_path.display()))?;
            let actual_value = serde_json::from_slice::<Value>(actual_bytes)
                .with_context(|| format!("parse regenerated JSON {}", rel_path.display()))?;
            ensure!(expected_value == actual_value, "JSON drift in {}", rel_path.display());
        } else {
            ensure!(expected_bytes == *actual_bytes, "byte drift in {}", rel_path.display());
        }
    }

    Ok(())
}
