//! Agent-transform fixtures: a Markdown agent as Codex TOML.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

use super::fixture_tool::FIXTURE_VERSION;
use super::output::write_json;
use crate::gateway::Filesystem;
use crate::{agent, checksum, frontmatter};

#[derive(Serialize, Deserialize)]
struct AgentTransformManifest {
    schema_version: u32,
    cases: Vec<AgentTransformCase>,
}

#[derive(Serialize, Deserialize)]
struct AgentTransformCase {
    name: String,
    description: String,
    input: AgentTransformInput,
    expected: AgentTransformExpected,
}

#[derive(Serialize, Deserialize)]
struct AgentTransformInput {
    artifact_name: String,
    version: String,
    markdown: String,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
struct AgentTransformExpected {
    reconciled_markdown: String,
    codex_toml: String,
    source_checksum: String,
    codex_checksum: String,
    /// `agent::preserved_frontmatter(codex_toml)`: the YAML the Codex document
    /// carries in its comment block, or `null` when it carries none.
    preserved_frontmatter: Option<String>,
}

/// The two inputs the agent-transform fixtures pin: a block-scalar description
/// beside an existing `metadata:` block, and a plain description whose only
/// preserved frontmatter is the reconciled version.
fn agent_transform_inputs() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        (
            "block-description-with-metadata",
            "A literal-block description (with a blank line and quotes) becomes one TOML string; the metadata block, with the reconciled version added, is preserved as comments.",
            "---\nname: fixture-agent\ndescription: |\n  Reviews code.\n\n  Use when a \"why\" is needed.\nmodel: gpt-5\nmetadata:\n  author: Fixture Author\n---\nReview carefully.\nReport \"why\".\n",
        ),
        (
            "plain-description-version-only",
            "A plain single-line description; the only preserved frontmatter is the metadata block reconciliation appends.",
            "---\nname: fixture-agent\ndescription: Reviews code\n---\nReview carefully.\n",
        ),
    ]
}

/// Run the agent-transform pipeline for one fixture input: reconcile the
/// version, convert to Codex TOML, checksum both, and read the preserved
/// frontmatter back.
fn observe_agent_transform(input: &AgentTransformInput) -> AgentTransformExpected {
    let reconciled = frontmatter::reconcile_document_version(&input.markdown, &input.version);
    let codex = agent::markdown_to_codex_toml(&reconciled, &input.artifact_name);
    AgentTransformExpected {
        source_checksum: checksum::checksum_bytes(reconciled.as_bytes()),
        codex_checksum: checksum::checksum_bytes(codex.as_bytes()),
        preserved_frontmatter: agent::preserved_frontmatter(&codex),
        reconciled_markdown: reconciled,
        codex_toml: codex,
    }
}

pub(super) fn generate(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;
    let cases = agent_transform_inputs()
        .into_iter()
        .map(|(name, description, markdown)| {
            let input = AgentTransformInput {
                artifact_name: "fixture-agent".to_string(),
                version: FIXTURE_VERSION.to_string(),
                markdown: markdown.to_string(),
            };
            AgentTransformCase {
                name: name.to_string(),
                description: description.to_string(),
                expected: observe_agent_transform(&input),
                input,
            }
        })
        .collect();
    let manifest = AgentTransformManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_transform_cases_replay_against_the_committed_manifest() {
        let manifest: AgentTransformManifest =
            serde_json::from_str(include_str!("../../conformance/agent-transform/manifest.json"))
                .unwrap();
        assert_eq!(manifest.schema_version, 1);
        assert_eq!(manifest.cases.len(), 2, "both fixture inputs are pinned");
        for case in &manifest.cases {
            assert_eq!(
                observe_agent_transform(&case.input),
                case.expected,
                "case `{}` drifted from the committed expectation",
                case.name
            );
        }
    }
}
