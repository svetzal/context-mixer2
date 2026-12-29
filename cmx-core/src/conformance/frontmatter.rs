//! Frontmatter fixtures: the version stamped into a `SKILL.md`, byte for byte.

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::path::{Path, PathBuf};

use super::fixture_tool::FIXTURE_VERSION;
use super::output::{write_bytes, write_json};
use crate::frontmatter;
use crate::gateway::Filesystem;
use crate::skill_fs::SkillFile;

#[derive(Serialize)]
struct FrontmatterManifest {
    schema_version: u32,
    cases: Vec<FrontmatterCase>,
}

#[derive(Serialize)]
struct FrontmatterCase {
    name: String,
    description: String,
    input: FrontmatterInput,
    expected: FrontmatterExpected,
}

#[derive(Serialize)]
struct FrontmatterInput {
    version: String,
    skill_md_path: String,
}

#[derive(Serialize)]
struct FrontmatterExpected {
    skill_md_path: String,
    byte_exact: bool,
    idempotent_second_pass: bool,
}

struct FrontmatterFixture<'a> {
    name: &'a str,
    description: &'a str,
    version: &'a str,
    input: Vec<u8>,
    idempotent_second_pass: bool,
}

fn reconcile_skill_md_bytes(input: &[u8], version: &str) -> Result<Vec<u8>> {
    let files = vec![SkillFile {
        rel_path: PathBuf::from("SKILL.md"),
        bytes: input.to_vec(),
    }];
    let reconciled = frontmatter::reconcile_skill_version(&files, version);
    reconciled
        .into_iter()
        .find(|file| file.rel_path == Path::new("SKILL.md"))
        .map(|file| file.bytes)
        .context("reconciled bundle still contains SKILL.md")
}

pub(super) fn generate(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;

    let fixtures = vec![
        FrontmatterFixture {
            name: "no-fence",
            description: "Leaves SKILL.md unchanged when no leading frontmatter fence exists.",
            version: FIXTURE_VERSION,
            input: b"# No frontmatter\n\nBody only.\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "empty-metadata-block",
            description: "Adds `metadata.version` using the default two-space indent when the metadata block is empty.",
            version: FIXTURE_VERSION,
            input: b"---\nname: Empty metadata\nmetadata:\n---\n# Body\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "existing-metadata-version",
            description: "Replaces an existing `metadata.version` value in place.",
            version: FIXTURE_VERSION,
            input: b"---\nname: Existing\nmetadata:\n  version: \"0.0.0\"\n  author: Test\n---\n# Body\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "shadowing-top-level-version",
            description: "Removes a shadowing top-level `version:` key and writes `metadata.version` instead.",
            version: FIXTURE_VERSION,
            input: b"---\nname: Shadow\nversion: 9.9.9\nmetadata:\n  author: Test\n---\n# Body\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "crlf-line-endings",
            description: "Captures the reference output for CRLF frontmatter input exactly as emitted by the Rust oracle.",
            version: FIXTURE_VERSION,
            input: b"---\r\nname: CrLf\r\nmetadata:\r\n  version: \"0.0.0\"\r\n---\r\n# Body\r\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "metadata-indent-four-spaces",
            description: "Inserts `metadata.version` using the indentation of the metadata block's first child.",
            version: FIXTURE_VERSION,
            input: b"---\nmetadata:\n    author: Test\n---\n# Body\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "folded-description-before-version",
            description: "Updates `metadata.version` without disturbing a folded `description:` block above it.",
            version: FIXTURE_VERSION,
            input: b"---\nmetadata:\n  description: >\n    line one\n    line two\n  version: \"0.0.0\"\n---\n# Body\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "idempotent-already-reconciled",
            description: "Re-running reconciliation against already-correct bytes yields the same byte stream.",
            version: FIXTURE_VERSION,
            input: format!(
                "---\nmetadata:\n  version: \"{FIXTURE_VERSION}\"\n  author: Test\n---\n# Body\n"
            )
            .into_bytes(),
            idempotent_second_pass: true,
        },
    ];

    let mut manifest_cases = Vec::new();
    for fixture in fixtures {
        let case_dir = out.join(fixture.name);
        let input_path = case_dir.join("input").join("SKILL.md");
        let expected_path = case_dir.join("expected").join("SKILL.md");
        let expected_bytes = reconcile_skill_md_bytes(&fixture.input, fixture.version)?;

        write_bytes(&input_path, &fixture.input, fs)?;
        write_bytes(&expected_path, &expected_bytes, fs)?;

        if fixture.idempotent_second_pass {
            let second_pass = reconcile_skill_md_bytes(&expected_bytes, fixture.version)?;
            ensure!(
                second_pass == expected_bytes,
                "frontmatter idempotency fixture `{}` no longer round-trips byte-for-byte",
                fixture.name
            );
        }

        manifest_cases.push(FrontmatterCase {
            name: fixture.name.to_string(),
            description: fixture.description.to_string(),
            input: FrontmatterInput {
                version: fixture.version.to_string(),
                skill_md_path: format!("{}/input/SKILL.md", fixture.name),
            },
            expected: FrontmatterExpected {
                skill_md_path: format!("{}/expected/SKILL.md", fixture.name),
                byte_exact: true,
                idempotent_second_pass: fixture.idempotent_second_pass,
            },
        });
    }

    let manifest = FrontmatterManifest {
        schema_version: 1,
        cases: manifest_cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}
