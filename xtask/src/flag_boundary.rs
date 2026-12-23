//! No function of `cmx` takes one of the flags of the command line as a bare `bool`.
//!
//! `clap` gives `--force`, `--purge`, `--apply` and `--local` as `bool`. Past the
//! dispatch boundary each is an enum that says what it means (`Force`, `Purge`,
//! `RunMode`, `InstallScope`, `SurveyScope`; see `cmx/src/flags.rs`), because a
//! reader of `install(name, true)` has to look up what `true` is.
//!
//! Permitted are the structs that `clap` fills (`cmx/src/cli/`), `pub` fields of the
//! results that commands report, and `from_flag` and `scope_from`, which turn a flag
//! into its enum. For another exception, add it by name to [`is_permitted`] with the
//! reason: a wider pattern would let the bare flags back in.

use crate::tree::Tree;

const FLAGS: [&str; 5] = ["force", "purge", "apply", "local", "include_local"];

/// The parameters that are a bare flag.
pub fn violations(tree: &Tree) -> Vec<String> {
    tree.rust_files("cmx/src")
        .filter(|(path, _)| !path.starts_with("cmx/src/cli/"))
        .flat_map(|(path, text)| {
            text.lines().enumerate().filter(|(_, line)| !is_permitted(line)).flat_map(
                move |(index, line)| {
                    bare_flags(line).map(move |flag| {
                        format!(
                            "{path}:{}: bare `{flag}: bool` parameter; use its enum from \
                             cmx/src/flags.rs",
                            index + 1
                        )
                    })
                },
            )
        })
        .collect()
}

fn bare_flags(line: &str) -> impl Iterator<Item = &'static str> {
    FLAGS.into_iter().filter(move |flag| line.contains(&format!("{flag}: bool")))
}

fn is_permitted(line: &str) -> bool {
    let is_report_field = line.trim_start().starts_with("pub ");
    let is_converter = line.contains("fn from_flag(") || line.contains("fn scope_from(");
    is_report_field || is_converter
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enums_and_other_bools_pass() {
        let tree = Tree::from([(
            "cmx/src/install.rs",
            "fn install(force: Force, all: bool, scope: InstallScope) {}",
        )]);
        assert_eq!(violations(&tree), Vec::<String>::new());
    }

    #[test]
    fn every_flag_is_a_violation_as_a_bare_parameter() {
        for flag in FLAGS {
            let text = format!("//! M.\nfn f(\n    {flag}: bool,\n) {{}}");
            let tree: Tree = [("cmx/src/install.rs", text.as_str())].into_iter().collect();
            let found = violations(&tree);
            assert!(
                found.iter().any(|violation| violation.starts_with("cmx/src/install.rs:3: ")
                    && violation.contains(&format!("`{flag}: bool`"))),
                "{found:?}"
            );
        }
    }

    #[test]
    fn dispatch_has_no_exception() {
        let tree = Tree::from([("cmx/src/dispatch/set.rs", "fn activate(apply: bool) {}")]);
        assert_eq!(violations(&tree).len(), 1);
    }

    #[test]
    fn clap_structs_report_fields_and_converters_are_permitted() {
        let tree = Tree::from([
            ("cmx/src/cli/set.rs", "        force: bool,"),
            ("cmx/src/sync.rs", "    pub apply: bool,"),
            ("cmx/src/flags.rs", "    pub(crate) fn from_flag(force: bool) -> Self {"),
            ("cmx/src/dispatch/mod.rs", "fn scope_from(local: bool) -> InstallScope {"),
        ]);
        assert_eq!(violations(&tree), Vec::<String>::new());
    }
}
