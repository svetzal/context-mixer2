//! Declared-version fixtures: the version that an installed file says it has.

use anyhow::Result;
use serde::Serialize;
use std::path::Path;

use super::output::write_json;
use crate::gateway::Filesystem;
use crate::{agent, declared_version};

#[derive(Serialize)]
struct DeclaredVersionManifest {
    schema_version: u32,
    cases: Vec<DeclaredVersionCase>,
}

#[derive(Serialize)]
struct DeclaredVersionCase {
    name: String,
    description: String,
    input: DeclaredVersionInput,
    expected: DeclaredVersionExpected,
}

#[derive(Serialize)]
struct DeclaredVersionInput {
    document: String,
}

#[derive(Serialize)]
struct DeclaredVersionExpected {
    declared_version: Option<String>,
}

fn declared_version_inputs() -> Vec<(&'static str, &'static str, String)> {
    let cases = [
        (
            "metadata-version",
            "The version cmx-core itself writes.",
            "---\nname: a\nmetadata:\n  author: A\n  version: \"1.2.3\"\n---\n# A\n",
        ),
        (
            "top-level-version",
            "Without metadata.version, the top-level key counts.",
            "---\nname: a\nversion: 1.2.3 # ours\n---\n# A\n",
        ),
        (
            "metadata-wins-over-top-level",
            "metadata.version is read before a top-level version.",
            "---\nversion: 1.0.0\nmetadata:\n    version: '2.0.0'\n---\n# A\n",
        ),
        (
            "empty-metadata-version",
            "An empty metadata.version counts as absent.",
            "---\nversion: 1.0.0\nmetadata:\n  version:\n---\n# A\n",
        ),
        (
            "deeper-version-is-not-metadata-version",
            "Only a direct child of metadata counts.",
            "---\nmetadata:\n  requires:\n    version: 9.0.0\n---\n# A\n",
        ),
        (
            "crlf",
            "CRLF line endings.",
            "---\r\nmetadata:\r\n  version: \"1.2.3\"\r\n---\r\n# A\r\n",
        ),
        (
            "not-semver",
            "The value is returned as written; the version guard decides whether it can compare it.",
            "---\nversion: nightly\n---\n# A\n",
        ),
        (
            "no-version",
            "Frontmatter without a version.",
            "---\nname: a\n---\nversion: 9.0.0\n",
        ),
        ("no-frontmatter", "No frontmatter fence.", "# A\nversion: 9.0.0\n"),
        (
            "unclosed-frontmatter",
            "A frontmatter fence that never closes.",
            "---\nversion: 9.0.0\n# A\n",
        ),
        (
            "flow-metadata",
            "The reader is a YAML subset: a flow mapping is not read.",
            "---\nmetadata: {version: 9.0.0}\n---\n# A\n",
        ),
        (
            "codex-toml-without-preserved-frontmatter",
            "A Codex agent that cmx did not generate declares no version.",
            "name = \"a\"\nversion = \"9.0.0\"\n",
        ),
    ];
    let mut inputs: Vec<_> = cases
        .into_iter()
        .map(|(name, description, document)| (name, description, document.to_string()))
        .collect();
    inputs.push((
        "codex-toml",
        "A generated Codex agent declares the version in its preserved frontmatter.",
        agent::markdown_to_codex_toml(
            "---\nname: a\nmetadata:\n  version: \"1.2.3\"\n---\nHelp.\n",
            "a",
        ),
    ));
    inputs
}

pub(super) fn generate(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;
    let cases = declared_version_inputs()
        .into_iter()
        .map(|(name, description, document)| DeclaredVersionCase {
            name: name.to_string(),
            description: description.to_string(),
            expected: DeclaredVersionExpected {
                declared_version: declared_version::read(&document),
            },
            input: DeclaredVersionInput { document },
        })
        .collect();
    let manifest = DeclaredVersionManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_versions_are_what_each_document_says() {
        let read: Vec<_> = declared_version_inputs()
            .into_iter()
            .map(|(name, _, document)| (name, declared_version::read(&document)))
            .collect();
        let expected = [
            ("metadata-version", Some("1.2.3")),
            ("top-level-version", Some("1.2.3")),
            ("metadata-wins-over-top-level", Some("2.0.0")),
            ("empty-metadata-version", Some("1.0.0")),
            ("deeper-version-is-not-metadata-version", None),
            ("crlf", Some("1.2.3")),
            ("not-semver", Some("nightly")),
            ("no-version", None),
            ("no-frontmatter", None),
            ("unclosed-frontmatter", None),
            ("flow-metadata", None),
            ("codex-toml-without-preserved-frontmatter", None),
            ("codex-toml", Some("1.2.3")),
        ]
        .map(|(name, version)| (name, version.map(str::to_string)));
        assert_eq!(read, expected);
    }
}
