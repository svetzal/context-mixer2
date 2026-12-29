//! Checksum fixtures: the digest of a file or a skill directory.

use anyhow::{Result, ensure};
use serde::Serialize;
use std::path::Path;

use super::output::{normalized_path_string, write_json};
use crate::gateway::Filesystem;
use crate::skill_fs::{self, SkillFile};

#[derive(Serialize)]
struct ChecksumManifest {
    schema_version: u32,
    cases: Vec<ChecksumCase>,
}

#[derive(Serialize)]
struct ChecksumCase {
    name: String,
    description: String,
    input: InlineFilesInput,
    expected: ChecksumExpected,
}

#[derive(Serialize)]
struct InlineFilesInput {
    files: Vec<TextFixtureFile>,
}

#[derive(Serialize)]
struct TextFixtureFile {
    path: String,
    content_utf8: String,
}

#[derive(Serialize)]
struct ChecksumExpected {
    sha256: String,
    canonical_order: Vec<String>,
    canonical_included_paths: Vec<String>,
}

fn checksum_case(name: &str, description: &str, files: Vec<(&str, &str)>) -> ChecksumCase {
    let skill_files = files
        .iter()
        .map(|(path, content)| SkillFile::text(path, content))
        .collect::<Vec<_>>();
    let canonical = skill_fs::canonical_files(&skill_files);
    let canonical_order = canonical
        .iter()
        .map(|file| normalized_path_string(&file.rel_path))
        .collect::<Vec<_>>();
    let checksum = skill_fs::checksum_bundled(&skill_files);

    ChecksumCase {
        name: name.to_string(),
        description: description.to_string(),
        input: InlineFilesInput {
            files: files
                .into_iter()
                .map(|(path, content)| TextFixtureFile {
                    path: path.to_string(),
                    content_utf8: content.to_string(),
                })
                .collect(),
        },
        expected: ChecksumExpected {
            sha256: checksum,
            canonical_order: canonical_order.clone(),
            canonical_included_paths: canonical_order,
        },
    }
}

pub(super) fn generate(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;

    let string_sort = checksum_case(
        "string-sort-a-dot-slash",
        "Pins SPEC §11.4 string sorting for `a`, `a.b`, and `a/b` using an inline file set that cannot exist on disk.",
        vec![("a/b", "nested\n"), ("a.b", "dotted\n"), ("a", "bare\n")],
    );
    ensure!(
        string_sort.expected.canonical_order == vec!["a", "a.b", "a/b"],
        "checksum oracle no longer sorts `a`, `a.b`, `a/b` as SPEC §11.4 requires"
    );

    let filter = checksum_case(
        "canonical-filter",
        "Exercises dotfile, dotdir, transient-name, and `.pyc` filtering while leaving canonical files intact.",
        vec![
            ("SKILL.md", "# skill\n"),
            ("scripts/tool.py", "print('ok')\n"),
            (".hidden", "secret\n"),
            ("scripts/.env", "TOKEN=1\n"),
            ("node_modules/pkg/index.js", "vendored\n"),
            ("scripts/node_modules/pkg/index.js", "nested vendored\n"),
            ("__pycache__/tool.cpython-313.pyc", "compiled\n"),
            ("scripts/tool.pyc", "compiled\n"),
            (".DS_Store", "mac metadata\n"),
            ("nested/.git/config", "[core]\n"),
        ],
    );

    let manifest = ChecksumManifest {
        schema_version: 1,
        cases: vec![string_sort, filter],
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}
