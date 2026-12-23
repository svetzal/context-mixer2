//! The files of the repository that the rules judge, in memory.

use std::collections::BTreeMap;
use std::path::Path;

/// The file with the architecture map.
pub const ARCHITECTURE_MAP: &str = "AGENTS.md";

/// The folders with the sources that the rules are about.
pub const SOURCE_DIRS: [&str; 3] = ["cmx/src", "cmx-core/src", "xtask/src"];

/// Files by their path from the root of the repository, with `/` between folders.
pub struct Tree {
    files: BTreeMap<String, String>,
}

impl<P: Into<String>, T: Into<String>> FromIterator<(P, T)> for Tree {
    fn from_iter<I: IntoIterator<Item = (P, T)>>(files: I) -> Self {
        Self {
            files: files.into_iter().map(|(path, text)| (path.into(), text.into())).collect(),
        }
    }
}

#[cfg(test)]
impl<const N: usize> From<[(&str, &str); N]> for Tree {
    fn from(files: [(&str, &str); N]) -> Self {
        files.into_iter().collect()
    }
}

impl Tree {
    /// Whether there is a file at `path`.
    pub fn contains(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    /// The text of the file at `path`, which is empty when there is no such file.
    pub fn text(&self, path: &str) -> &str {
        self.files.get(path).map_or("", String::as_str)
    }

    /// The Rust files below `dir`: the path of each from the root, and its text.
    pub fn rust_files(&self, dir: &str) -> impl Iterator<Item = (&str, &str)> {
        let folder = format!("{dir}/");
        self.files
            .iter()
            .filter(move |(path, _)| path.starts_with(&folder) && is_rust_file(path))
            .map(|(path, text)| (path.as_str(), text.as_str()))
    }
}

/// Whether `path` has the extension of a Rust source.
pub fn is_rust_file(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|extension| extension == "rs")
}

/// A rule that finds no files has nothing to say, which must not look like a pass.
pub fn missing_sources(tree: &Tree) -> Vec<String> {
    let map = (!tree.contains(ARCHITECTURE_MAP))
        .then(|| format!("there is no {ARCHITECTURE_MAP}, so nothing could be checked against it"));
    let dirs = SOURCE_DIRS
        .iter()
        .filter(|dir| tree.rust_files(dir).next().is_none())
        .map(|dir| format!("there are no Rust files in {dir}, so nothing could be checked there"));
    map.into_iter().chain(dirs).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_found_by_folder_and_extension() {
        let tree = Tree::from([
            ("cmx/src/list.rs", "list"),
            ("cmx/src/diff/mod.rs", "diff"),
            ("cmx/src/notes.md", "notes"),
            ("cmx/src2/other.rs", "other"),
        ]);
        let files: Vec<_> = tree.rust_files("cmx/src").collect();
        assert_eq!(files, [("cmx/src/diff/mod.rs", "diff"), ("cmx/src/list.rs", "list")]);
    }

    #[test]
    fn a_complete_tree_misses_nothing() {
        let tree = Tree::from([
            ("AGENTS.md", ""),
            ("cmx/src/lib.rs", ""),
            ("cmx-core/src/lib.rs", ""),
            ("xtask/src/main.rs", ""),
        ]);
        assert_eq!(missing_sources(&tree), Vec::<String>::new());
    }

    #[test]
    fn a_folder_without_rust_files_is_named() {
        let tree = Tree::from([
            ("AGENTS.md", ""),
            ("cmx/src/lib.rs", ""),
            ("cmx-core/src/notes.md", ""),
            ("xtask/src/main.rs", ""),
        ]);
        let missing = missing_sources(&tree);
        assert_eq!(missing.len(), 1);
        assert!(missing[0].contains("no Rust files in cmx-core/src"), "{missing:?}");
    }

    #[test]
    fn an_empty_tree_fails_for_the_map_and_every_folder() {
        assert_eq!(missing_sources(&Tree::from([])).len(), 1 + SOURCE_DIRS.len());
    }
}
