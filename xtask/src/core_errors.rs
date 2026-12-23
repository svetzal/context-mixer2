//! `cmx` uses `anyhow` only at its edge.
//!
//! `main.rs`, `dispatch/` and `error.rs`, which bridges the two, may use it. All
//! other modules return `crate::error::Result` with the typed `CliError`.

use crate::tree::Tree;

const PATTERNS: [&str; 4] = [
    "anyhow::",
    "use anyhow",
    "bail!",
    "#[macro_use] extern crate anyhow",
];

/// The core modules that use `anyhow`.
pub fn violations(tree: &Tree) -> Vec<String> {
    tree.rust_files("cmx/src")
        .filter(|(path, _)| !is_permitted(path))
        .filter_map(|(path, text)| {
            // One violation for each file is enough to find them all.
            let pattern = PATTERNS.iter().find(|pattern| text.contains(*pattern))?;
            Some(format!(
                "{path}: `{pattern}`: anyhow is only for main.rs, dispatch/ and error.rs; use \
                 crate::error::Result"
            ))
        })
        .collect()
}

fn is_permitted(path: &str) -> bool {
    matches!(path, "cmx/src/main.rs" | "cmx/src/error.rs") || path.starts_with("cmx/src/dispatch/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_errors_pass() {
        let tree = Tree::from([("cmx/src/list.rs", "use crate::error::Result;")]);
        assert_eq!(violations(&tree), Vec::<String>::new());
    }

    #[test]
    fn the_edge_may_use_anyhow() {
        let tree = Tree::from([
            ("cmx/src/main.rs", "use anyhow::Result;"),
            ("cmx/src/error.rs", "anyhow::Error"),
            ("cmx/src/dispatch/info.rs", "bail!(\"no\")"),
            ("cmx-core/src/bin/generate.rs", "use anyhow::Result;"),
        ]);
        assert_eq!(violations(&tree), Vec::<String>::new());
    }

    #[test]
    fn every_way_to_use_anyhow_in_a_core_module_is_a_violation() {
        for text in [
            "anyhow::anyhow!(\"no\")",
            "use anyhow as a;",
            "bail!(\"no\")",
            "#[macro_use] extern crate anyhow;",
        ] {
            for path in [
                "cmx/src/list.rs",
                "cmx/src/doctor/error.rs",
                "cmx/src/dispatch.rs",
            ] {
                let found = violations(&Tree::from([(path, text)]));
                assert_eq!(found.len(), 1, "{path}: {text}");
                assert!(found[0].starts_with(path), "{found:?}");
            }
        }
    }
}
