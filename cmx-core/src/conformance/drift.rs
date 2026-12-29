//! Compares the committed fixtures with the ones the generator writes now.

use anyhow::Result;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::generate_conformance_fixtures;
use crate::gateway::Filesystem;
use crate::gateway::fakes::FakeFilesystem;

/// The files of a tree and their content, by path relative to its root.
type FileTree = BTreeMap<PathBuf, Vec<u8>>;

/// Say how the fixtures committed under `committed` in `fs` differ from what
/// [`generate_conformance_fixtures`] writes now, with one line for each file.
///
/// The new ones are generated in memory, so `fs` is only read. No lines means that
/// the committed fixtures are up to date.
///
/// ```
/// use cmx_core::conformance::{conformance_drift, generate_conformance_fixtures};
/// use cmx_core::gateway::{Filesystem, fakes::FakeFilesystem};
/// use std::path::Path;
///
/// let (fs, committed) = (FakeFilesystem::new(), Path::new("/repo/conformance"));
/// generate_conformance_fixtures(committed, &fs)?;
/// assert!(conformance_drift(committed, &fs)?.is_empty());
///
/// fs.remove_file(&committed.join("README.md"))?;
/// assert_eq!(conformance_drift(committed, &fs)?, ["README.md is missing"]);
/// # Ok::<(), anyhow::Error>(())
/// ```
pub fn conformance_drift(committed: &Path, fs: &dyn Filesystem) -> Result<Vec<String>> {
    let (memory, out) = (FakeFilesystem::new(), Path::new("/conformance"));
    generate_conformance_fixtures(out, &memory)?;
    Ok(drift(&read_tree(committed, fs)?, &read_tree(out, &memory)?))
}

/// Read every file below `root`. A folder without files is not in the result: git
/// cannot track one, so it is in a tree that was just generated and not in a checkout.
fn read_tree(root: &Path, fs: &dyn Filesystem) -> Result<FileTree> {
    let mut files = FileTree::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs.read_dir(&folder)? {
            if entry.is_dir {
                folders.push(entry.path);
            } else {
                let content = fs.read(&entry.path)?;
                files.insert(entry.path.strip_prefix(root)?.to_path_buf(), content);
            }
        }
    }
    Ok(files)
}

/// Compare two trees of fixtures. JSON files are compared by value, because ports
/// read them that way, and every other file by its bytes.
fn drift(committed: &FileTree, generated: &FileTree) -> Vec<String> {
    let paths: BTreeSet<_> = committed.keys().chain(generated.keys()).collect();
    paths
        .into_iter()
        .filter_map(|path| {
            let what = match (committed.get(path), generated.get(path)) {
                (None, _) => "is missing",
                (_, None) => "is not generated any more",
                (Some(old), Some(new)) if path.extension().is_some_and(|ext| ext == "json") => {
                    json_drift(old, new)?
                }
                (Some(old), Some(new)) => (old != new).then_some("has different bytes")?,
            };
            Some(format!("{} {what}", path.display()))
        })
        .collect()
}

fn json_drift(committed: &[u8], generated: &[u8]) -> Option<&'static str> {
    let value = |bytes| serde_json::from_slice::<Value>(bytes).ok();
    match (value(committed), value(generated)) {
        (None, _) => Some("is not valid JSON"),
        (old, new) => (old != new).then_some("has a different JSON value"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_tree(files: &[(&str, &str)]) -> FileTree {
        files
            .iter()
            .map(|(path, content)| (PathBuf::from(path), content.as_bytes().to_vec()))
            .collect()
    }

    #[test]
    fn equal_trees_have_no_drift() {
        let tree = file_tree(&[("a/case.json", "{\"a\": 1}"), ("README.md", "# Cases\n")]);
        assert_eq!(drift(&tree, &tree), Vec::<String>::new());
    }

    #[test]
    fn a_file_that_only_one_tree_has_is_drift() {
        let (one, both) =
            (file_tree(&[("a.md", "")]), file_tree(&[("a.md", ""), ("cases/b.md", "")]));
        assert_eq!(drift(&one, &both), ["cases/b.md is missing"]);
        assert_eq!(drift(&both, &one), ["cases/b.md is not generated any more"]);
    }

    #[test]
    fn json_is_compared_by_value() {
        let generated = file_tree(&[("case.json", "{\"a\": 1, \"b\": [2]}")]);
        let against = |text| drift(&file_tree(&[("case.json", text)]), &generated);
        assert_eq!(against("{\n  \"b\": [2],\n  \"a\": 1\n}\n"), Vec::<String>::new());
        assert_eq!(against("{\"a\": 1, \"b\": []}"), ["case.json has a different JSON value"]);
        assert_eq!(against("{\"a\": 1"), ["case.json is not valid JSON"]);
    }

    #[test]
    fn other_files_are_compared_by_their_bytes() {
        let (unix, dos) = (file_tree(&[("SKILL.md", "a\n")]), file_tree(&[("SKILL.md", "a\r\n")]));
        assert_eq!(drift(&unix, &dos), ["SKILL.md has different bytes"]);
    }

    #[test]
    fn the_committed_tree_is_compared_with_a_new_one_and_left_alone() {
        let (fs, committed) = (FakeFilesystem::new(), Path::new("/repo/conformance"));
        generate_conformance_fixtures(committed, &fs).unwrap();
        fs.remove_dir_all(&committed.join("checksum")).unwrap();
        fs.add_file(committed.join("install-e2e/old/case.json"), "{}");
        fs.add_file(committed.join("paths/manifest.json"), "{}");
        fs.add_dir(committed.join("empty"));
        let before = fs.snapshot_files();

        assert_eq!(
            conformance_drift(committed, &fs).unwrap(),
            [
                "checksum/manifest.json is missing",
                "install-e2e/old/case.json is not generated any more",
                "paths/manifest.json has a different JSON value",
            ]
        );
        assert_eq!(fs.snapshot_files(), before);
    }

    #[test]
    fn committed_fixtures_that_cannot_be_found_are_an_error_or_drift() {
        let fs = FakeFilesystem::new();
        conformance_drift(Path::new("/nowhere"), &fs).unwrap_err();
        fs.add_dir("/empty");
        let drift = conformance_drift(Path::new("/empty"), &fs).unwrap();
        assert!(drift.contains(&"README.md is missing".to_string()), "{drift:?}");
    }
}
