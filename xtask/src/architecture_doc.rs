//! The architecture map in `AGENTS.md` and the sources agree.
//!
//! The map is an index: it names every module, and names no file that is gone. The
//! `//!` header of a module is the authoritative description of what it is for, so
//! every module of `cmx` and `xtask` starts with one (`missing_docs` already asks
//! that of the public modules of `cmx-core`).

use std::collections::BTreeSet;

use crate::tree::{ARCHITECTURE_MAP, SOURCE_DIRS, Tree, is_rust_file};

const MODULE_HEADER_DIRS: [&str; 2] = ["cmx/src", "xtask/src"];

/// Where the map and the sources disagree, and the modules without a header.
pub fn violations(tree: &Tree) -> Vec<String> {
    let map = tree.text(ARCHITECTURE_MAP);
    let gone = documented_paths(map)
        .into_iter()
        .filter(|path| !tree.contains(path))
        .map(|path| {
            format!("{ARCHITECTURE_MAP}: `{path}` does not exist; remove it or name its new place")
        });
    let unnamed = SOURCE_DIRS
        .iter()
        .flat_map(|dir| tree.rust_files(dir))
        .filter(|(path, _)| !map.contains(path))
        .map(|(path, _)| {
            format!("{ARCHITECTURE_MAP}: `{path}` is not in the architecture map; add a bullet")
        });
    let headerless = MODULE_HEADER_DIRS
        .iter()
        .flat_map(|dir| tree.rust_files(dir))
        .filter(|(path, text)| !path.ends_with("/tests.rs") && !starts_with_header(text))
        .map(|(path, _)| format!("{path}:1: no `//!` header that says what the module is for"));
    gone.chain(unnamed).chain(headerless).collect()
}

/// Every token between backticks that has the form of a source path.
fn documented_paths(map: &str) -> BTreeSet<&str> {
    map.split('`')
        .skip(1)
        .step_by(2)
        .filter(|token| is_source_path(token))
        .collect()
}

fn is_source_path(token: &str) -> bool {
    SOURCE_DIRS.iter().any(|dir| token.starts_with(&format!("{dir}/")))
        && is_rust_file(token)
        && token.chars().all(|c| c.is_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'))
}

fn starts_with_header(text: &str) -> bool {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .is_some_and(|line| line.starts_with("//!"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_that_names_every_module_passes() {
        let tree = Tree::from([
            (
                "AGENTS.md",
                "- `cmx/src/list.rs` lists\n- `cmx-core/src/lib.rs`, `cmx/src/sync/tests.rs`",
            ),
            ("cmx/src/list.rs", "\n//! Lists.\n"),
            ("cmx/src/sync/tests.rs", "use super::*;"),
            ("cmx-core/src/lib.rs", "pub mod types;"),
        ]);
        assert_eq!(violations(&tree), Vec::<String>::new());
    }

    #[test]
    fn a_named_file_that_is_gone_is_a_violation() {
        let tree = Tree::from([("AGENTS.md", "- `cmx/src/gone.rs` was here")]);
        let found = violations(&tree);
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("`cmx/src/gone.rs` does not exist"), "{found:?}");
    }

    #[test]
    fn only_tokens_with_the_form_of_a_source_path_must_exist() {
        let map = "`cmx/src/**`, `cmx/src/<command>.rs`, `cmx/tests/program.rs`, `cmx/src/a.md`, \
                   cmx/src/bare.rs, `xtask/src/tree.rs`";
        assert_eq!(documented_paths(map).into_iter().collect::<Vec<_>>(), ["xtask/src/tree.rs"]);
    }

    #[test]
    fn a_module_that_the_map_does_not_name_is_a_violation() {
        for path in ["cmx/src/new.rs", "cmx-core/src/new.rs", "xtask/src/new.rs"] {
            let tree = Tree::from([("AGENTS.md", "nothing"), (path, "//! New.")]);
            let found = violations(&tree);
            assert_eq!(found.len(), 1);
            assert!(found[0].contains(&format!("`{path}` is not in")), "{found:?}");
        }
    }

    #[test]
    fn a_module_must_start_with_its_header() {
        for text in ["", "use std::fs;\n//! Late.", "/// An item.\nstruct A;"] {
            let tree = Tree::from([("AGENTS.md", "`cmx/src/a.rs`"), ("cmx/src/a.rs", text)]);
            let found = violations(&tree);
            assert_eq!(found.len(), 1, "{text:?}");
            assert!(found[0].starts_with("cmx/src/a.rs:1: no `//!` header"), "{found:?}");
        }
    }
}
