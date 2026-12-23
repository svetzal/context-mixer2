//! Checks of this repository that no compiler or linter makes. Run them with
//! `cargo run -p xtask -- check`: it prints every violation, and exits with 1 when
//! there is one.
//!
//! This file reads the repository. The rules judge what was read, in memory.

mod architecture_doc;
mod canonical_helpers;
mod core_errors;
mod flag_boundary;
mod tree;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs, io};

use tree::Tree;

/// A rule names everything in the repository that breaks it.
type Rule = fn(&Tree) -> Vec<String>;

const RULES: [Rule; 5] = [
    tree::missing_sources,
    architecture_doc::violations,
    core_errors::violations,
    flag_boundary::violations,
    canonical_helpers::violations,
];

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    if arguments != ["check"] {
        eprintln!("usage: cargo run -p xtask -- check");
        return ExitCode::from(2);
    }
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the manifest is in a folder of the repository");
    let tree = match read_repository(repository) {
        Ok(tree) => tree,
        Err(error) => {
            eprintln!("cannot read the repository: {error}");
            return ExitCode::FAILURE;
        }
    };

    let violations = violations(&tree);
    for violation in &violations {
        eprintln!("{violation}");
    }
    if violations.is_empty() {
        println!("The sources keep the rules of this repository.");
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn violations(tree: &Tree) -> Vec<String> {
    RULES.iter().flat_map(|rule| rule(tree)).collect()
}

/// Read the architecture map and every Rust file that a rule is about.
fn read_repository(repository: &Path) -> io::Result<Tree> {
    let mut paths = vec![PathBuf::from(tree::ARCHITECTURE_MAP)];
    for dir in tree::SOURCE_DIRS {
        find_rust_files(repository, Path::new(dir), &mut paths)?;
    }
    paths
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(repository.join(&path)).map_err(|error| {
                io::Error::new(error.kind(), format!("{}: {error}", path.display()))
            })?;
            Ok((path.to_string_lossy().replace('\\', "/"), text))
        })
        .collect()
}

fn find_rust_files(repository: &Path, dir: &Path, found: &mut Vec<PathBuf>) -> io::Result<()> {
    let entries = fs::read_dir(repository.join(dir))
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", dir.display())))?;
    for entry in entries {
        let entry = entry?;
        let path = dir.join(entry.file_name());
        if entry.path().is_dir() {
            find_rust_files(repository, &path, found)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_is_applied() {
        let tree = Tree::from([
            (
                "AGENTS.md",
                "`cmx/src/list.rs`, `cmx/src/display/util.rs`, `cmx/src/platform_copies.rs`, \
                 `cmx/src/diff/mod.rs`, `cmx-core/src/lib.rs`, `xtask/src/main.rs`, \
                 `cmx/src/gone.rs`",
            ),
            (
                "cmx/src/list.rs",
                "//! List.\nuse anyhow::Result;\nfn list(force: bool) { x.is_file(); }",
            ),
            ("cmx/src/display/util.rs", "//! U.\nfn write_discarded_paths() {}"),
            ("cmx/src/platform_copies.rs", "//! P.\nfn representative_platform() {}"),
            ("cmx/src/diff/mod.rs", "//! D.\nfn changed_target_path() {}"),
            ("cmx-core/src/lib.rs", "//! Core."),
        ]);

        let violations = violations(&tree);

        let expected = [
            "no Rust files in xtask/src",
            "`cmx/src/gone.rs`",
            "`xtask/src/main.rs`",
            "anyhow",
            "force: bool",
            ".is_file()",
        ];
        assert_eq!(violations.len(), expected.len(), "{violations:#?}");
        for part in expected {
            assert!(violations.iter().any(|v| v.contains(part)), "{part}: {violations:#?}");
        }
    }
}
