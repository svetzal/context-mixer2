//! Decisions of `cmx` that have one home stay there.
//!
//! Every rule here follows from a real defect: a copy of the decision was written by
//! hand somewhere else, and disagreed with the original. `cmx skill promote` went
//! over all platforms and not only the managed ones, because it had its own loop.
//! `adopt`, `promote` and `sync` each looked up what comes from the canonical home,
//! and treated a broken lock file in different ways. `doctor`, `info` and the
//! suggestions had their own fallback for an empty list of managed platforms.
//!
//! For that reason each rule looks at every module, and at every spelling. A list of
//! guarded modules, or one spelling, left room for the next copy. Tests are left out:
//! what a test asserts decides nothing. Before you add an exception, make sure that
//! the code takes a different decision, as `ListStatus::Unversioned` does.

use std::borrow::Cow;

use crate::tree::Tree;

/// Text that may be only in the module that decides it.
struct Reserved {
    patterns: &'static [&'static str],
    is_permitted: fn(path: &str, line: &str) -> bool,
    advice: &'static str,
}

const RESERVED: [Reserved; 5] = [
    Reserved {
        patterns: &["\"unversioned\""],
        // The label of a list status is not the fallback for a missing version.
        is_permitted: |path, line| {
            path == "cmx/src/display/util.rs"
                || (path == "cmx/src/list.rs" && line.contains("Self::Unversioned"))
        },
        advice: "call display::util::version_label",
    },
    Reserved {
        patterns: &["Re-run with --apply to make these changes."],
        is_permitted: |path, _| path == "cmx/src/display/util.rs",
        advice: "use display::util::APPLY_HINT",
    },
    Reserved {
        patterns: &["platform_iter::all()", "Platform::ALL"],
        is_permitted: |_, _| false,
        advice: "it ignores which platforms are managed; use config::managed_or_all_platforms",
    },
    Reserved {
        patterns: &["== HOME_SOURCE", "HOME_SOURCE =="],
        is_permitted: |path, _| path == "cmx/src/home_provenance.rs",
        advice: "use home_provenance::home_tracked_entries",
    },
    Reserved {
        patterns: &[".is_file()"],
        is_permitted: |_, _| false,
        advice: "ask the Filesystem gateway: fs.is_file(path)",
    },
];

/// Functions that have one definition, and the module that it is in.
const SINGLE_DEFINITIONS: [(&str, &str); 3] = [
    ("fn write_discarded_paths", "cmx/src/display/util.rs"),
    ("fn representative_platform", "cmx/src/platform_copies.rs"),
    ("fn changed_target_path", "cmx/src/diff/mod.rs"),
];

/// The copies of decisions that have a home, and the homes that are gone.
pub fn violations(tree: &Tree) -> Vec<String> {
    let modules: Vec<(&str, Cow<'_, str>)> = tree
        .rust_files("cmx/src")
        .filter(|(path, _)| !path.ends_with("tests.rs"))
        .map(|(path, text)| (path, without_inline_tests(text)))
        .collect();
    let lines = || {
        modules.iter().flat_map(|(path, text)| {
            text.lines().enumerate().map(move |(index, line)| (*path, index + 1, line))
        })
    };

    let mut found = Vec::new();
    for (path, number, line) in lines() {
        for rule in &RESERVED {
            if (rule.is_permitted)(path, line) {
                continue;
            }
            if let Some(pattern) = rule.patterns.iter().find(|pattern| line.contains(*pattern)) {
                found.push(format!("{path}:{number}: `{pattern}`: {}", rule.advice));
            }
        }
    }
    for (function, home) in SINGLE_DEFINITIONS {
        let definitions: Vec<_> = lines().filter(|(_, _, line)| line.contains(function)).collect();
        if !definitions.iter().any(|(path, _, _)| *path == home) {
            found.push(format!("{home}: there is no `{function}`, which has its one home here"));
        }
        let mut at_home = 0;
        for (path, number, _) in definitions {
            at_home += usize::from(path == home);
            if path != home || at_home > 1 {
                found.push(format!(
                    "{path}:{number}: a second `{function}`; call the one in {home}"
                ));
            }
        }
    }
    found
}

/// `text` without its `#[cfg(test)] mod tests { ... }`, whose lines become blank ones.
///
/// Counts braces and knows nothing about strings, which is enough for these sources.
fn without_inline_tests(text: &str) -> Cow<'_, str> {
    const MARKER: &str = "#[cfg(test)]";
    let block = text.match_indices(MARKER).find_map(|(start, _)| {
        let module = text[start + MARKER.len()..].trim_start();
        module
            .starts_with("mod tests {")
            .then(|| (start, text.len() - module.len() + "mod tests ".len()))
    });
    let Some((start, open)) = block else {
        return Cow::Borrowed(text);
    };
    let mut depth = 0_usize;
    let end = text[open..]
        .char_indices()
        .find_map(|(offset, c)| {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(open + offset + 1)
        })
        .unwrap_or(text.len());
    let blank = "\n".repeat(text[start..end].matches('\n').count());
    Cow::Owned(format!("{}{blank}{}", &text[..start], &text[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOMES: [(&str, &str); 3] = [
        ("cmx/src/display/util.rs", "pub fn write_discarded_paths() {}"),
        ("cmx/src/platform_copies.rs", "pub fn representative_platform() {}"),
        ("cmx/src/diff/mod.rs", "pub fn changed_target_path() {}"),
    ];

    /// The violations of `files`, next to modules that hold every single definition.
    fn violations_with<const N: usize>(files: [(&str, &str); N]) -> Vec<String> {
        violations(&HOMES.into_iter().chain(files).collect())
    }

    fn assert_one(files: [(&str, &str); 1], expected: &str) {
        let found = violations_with(files);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains(expected), "{found:?}");
    }

    #[test]
    fn calls_of_the_helpers_pass() {
        let calls = "version_label(v); APPLY_HINT; managed_or_all_platforms(cfg);\n\
                     fs.is_file(path); write_discarded_paths(f); representative_platform(p);";
        assert_eq!(violations_with([("cmx/src/list.rs", calls)]), Vec::<String>::new());
    }

    #[test]
    fn a_second_unversioned_fallback_is_a_violation() {
        assert_one(
            [("cmx/src/info/mod.rs", "\nv.unwrap_or(\"unversioned\")")],
            "cmx/src/info/mod.rs:2: `\"unversioned\"`: call display::util::version_label",
        );
        assert_one([("cmx/src/list.rs", "v.unwrap_or(\"unversioned\")")], "cmx/src/list.rs:1");
    }

    #[test]
    fn the_unversioned_label_and_fallback_are_permitted() {
        let files = HOMES.into_iter().skip(1).chain([
            (
                "cmx/src/display/util.rs",
                "fn write_discarded_paths() {}\nv.unwrap_or(\"unversioned\")",
            ),
            ("cmx/src/list.rs", "Self::Unversioned => \"unversioned\","),
        ]);
        assert_eq!(violations(&files.collect()), Vec::<String>::new());
    }

    #[test]
    fn a_second_apply_hint_is_a_violation() {
        let hint = "\"Re-run with --apply to make these changes.\"";
        assert_one([("cmx/src/display/sync.rs", hint)], "use display::util::APPLY_HINT");
        let home = format!("fn write_discarded_paths() {{}}\nconst APPLY_HINT: &str = {hint};");
        let files = HOMES.into_iter().skip(1).chain([("cmx/src/display/util.rs", home.as_str())]);
        assert_eq!(violations(&files.collect()), Vec::<String>::new());
    }

    #[test]
    fn both_ways_to_go_over_all_platforms_are_violations_everywhere() {
        for text in ["for p in platform_iter::all() {}", "Platform::ALL.to_vec()"] {
            assert_one([("cmx/src/doctor/survey.rs", text)], "managed_or_all_platforms");
        }
    }

    #[test]
    fn a_home_check_belongs_to_home_provenance() {
        for text in ["repo == HOME_SOURCE", "HOME_SOURCE == repo"] {
            assert_one([("cmx/src/adopt.rs", text)], "home_tracked_entries");
            assert_eq!(
                violations_with([("cmx/src/home_provenance.rs", text)]),
                Vec::<String>::new()
            );
        }
    }

    #[test]
    fn asking_the_disk_what_a_path_is_is_a_violation() {
        assert_one([("cmx/src/copy.rs", "if path.is_file() {}")], "fs.is_file(path)");
    }

    #[test]
    fn a_second_definition_is_a_violation() {
        for (function, home) in SINGLE_DEFINITIONS {
            let text = format!("{function}() {{}}");
            assert_one(
                [("cmx/src/uninstall.rs", text.as_str())],
                "cmx/src/uninstall.rs:1: a second",
            );
            let twice = format!("{text}\n{text}");
            let files = HOMES.into_iter().filter(|(path, _)| *path != home);
            let found = violations(&files.chain([(home, twice.as_str())]).collect());
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].starts_with(&format!("{home}:2: a second")), "{found:?}");
        }
    }

    #[test]
    fn a_definition_that_is_gone_or_moved_is_a_violation() {
        for (function, home) in SINGLE_DEFINITIONS {
            let files = || HOMES.into_iter().filter(|(path, _)| *path != home);
            let gone = violations(&files().collect());
            assert_eq!(gone.len(), 1, "{gone:?}");
            assert!(gone[0].contains(&format!("{home}: there is no `{function}`")), "{gone:?}");

            let text = format!("{function}() {{}}");
            let moved = files().chain([("cmx/src/other.rs", text.as_str())]);
            assert_eq!(violations(&moved.collect()).len(), 2);
        }
    }

    #[test]
    fn tests_may_name_what_they_assert() {
        let inline = "#[cfg(test)]\nmod tests {\n    fn t() { p.is_file(); }\n}\n";
        assert_eq!(
            violations_with([
                ("cmx/src/list.rs", inline),
                ("cmx/src/sync/tests.rs", "Platform::ALL"),
            ]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn code_around_inline_tests_is_checked_at_its_own_line() {
        let text = "#[cfg(test)]\nuse a::b;\nx.is_file();\n\
                    #[cfg(test)]\nmod tests {\n    fn t() { p.is_file(); }\n}\ny.is_file();\n";
        let found = violations_with([("cmx/src/list.rs", text)]);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].starts_with("cmx/src/list.rs:3: "), "{found:?}");
        assert!(found[1].starts_with("cmx/src/list.rs:8: "), "{found:?}");
    }
}
