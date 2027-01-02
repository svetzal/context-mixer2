//! Source-registration fixtures: what `apply` writes in `sources.json`.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

use super::fixture_tool::{FIXTURE_TOOL_NAME, FIXTURE_VERSION, fixed_time};
use super::output::write_json;
use crate::artifact_install::{
    ArtifactIdentity, ArtifactInstallReport, ArtifactInstaller, BundledArtifact,
};
use crate::config;
use crate::gateway::Filesystem;
use crate::platform::Platform;
use crate::skill_install::Scope;
use crate::test_support::TestContext;
use crate::types::{ArtifactKind, CmxConfig};

const MARKDOWN: &str =
    "---\nname: fixture-tool\ndescription: Fixture artifact\n---\n# Fixture artifact\n";

#[derive(Serialize, Deserialize)]
struct SourceRegistrationManifest {
    schema_version: u32,
    cases: Vec<SourceRegistrationCase>,
}

#[derive(Serialize, Deserialize)]
struct SourceRegistrationCase {
    name: String,
    description: String,
    input: SourceRegistrationInput,
    expected: SourceRegistrationExpected,
}

#[derive(Serialize, Deserialize)]
struct SourceRegistrationInput {
    kind: ArtifactKind,
    artifact_name: String,
    version: String,
    markdown: String,
    config_platforms: Vec<Platform>,
    home: Option<PathBuf>,
    sources: Option<Value>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct SourceRegistrationExpected {
    source_registered: bool,
    sources: Option<Value>,
}

/// Install the artifact of `input` on a machine in that state.
fn observe(input: &SourceRegistrationInput) -> Result<SourceRegistrationExpected> {
    let test = TestContext::at(fixed_time());
    let cfg = CmxConfig {
        platforms: input.config_platforms.clone(),
        home: input.home.clone(),
        ..Default::default()
    };
    config::save_config(&cfg, &test.fs, &test.paths)?;
    let sources_path = test.paths.sources_path();
    if let Some(sources) = &input.sources {
        test.fs.add_file(&sources_path, serde_json::to_string(sources)?);
    }

    let bundle = match input.kind {
        ArtifactKind::Agent => BundledArtifact::agent(&input.markdown),
        ArtifactKind::Skill => BundledArtifact::skill_md(&input.markdown),
    };
    let installer =
        ArtifactInstaller::new(ArtifactIdentity::new(&input.artifact_name, &input.version));
    let plan = installer.plan(&bundle, Scope::Global, false, &test.ctx())?;
    let source_registered = match installer.apply(&bundle, &plan, &test.ctx())? {
        ArtifactInstallReport::Agent(report) => report.source_registered,
        ArtifactInstallReport::Skill(report) => report.source_registered,
    };

    let sources = test
        .fs
        .get_file_content(&sources_path)
        .map(|bytes| serde_json::from_slice::<Value>(&bytes))
        .transpose()?;
    if source_registered {
        let entry = format!("bundled:{}", input.artifact_name);
        let path = sources
            .as_ref()
            .and_then(|sources| sources["sources"][&entry]["path"].as_str())
            .context("a registered source has an entry with a path")?;
        anyhow::ensure!(test.fs.exists(Path::new(path)), "no home copy at {path}");
    }
    Ok(SourceRegistrationExpected {
        source_registered,
        sources,
    })
}

/// The name, description and input of each case for `kind`.
fn cases_of(kind: ArtifactKind) -> [(&'static str, &'static str, SourceRegistrationInput); 3] {
    let input = |config_platforms, home, sources| SourceRegistrationInput {
        kind,
        artifact_name: FIXTURE_TOOL_NAME.to_string(),
        version: FIXTURE_VERSION.to_string(),
        markdown: MARKDOWN.to_string(),
        config_platforms,
        home,
        sources,
    };
    let old_path = match kind {
        ArtifactKind::Agent => "/home/testuser/old-home/agents/fixture-tool.md",
        ArtifactKind::Skill => "/home/testuser/old-home/skills/fixture-tool",
    };
    let old_entry = json!({
        "version": 1,
        "sources": {
            "bundled:fixture-tool": {
                "type": "local",
                "path": old_path,
                "last_updated": "2026-01-01T00:00:00+00:00",
            },
        },
    });
    [
        (
            "unmanaged",
            "Without a managed platform set, no source is registered.",
            input(vec![], None, None),
        ),
        (
            "managed-first-time",
            "On a managed machine, the home copy and its source entry are written.",
            input(vec![Platform::Claude], None, None),
        ),
        (
            "managed-entry-at-an-old-home",
            "The entry follows the home copy to the home that is configured now.",
            input(
                vec![Platform::Claude],
                Some(PathBuf::from("/home/testuser/new-home")),
                Some(old_entry),
            ),
        ),
    ]
}

pub(super) fn generate(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;
    let mut cases = Vec::new();
    for kind in [ArtifactKind::Agent, ArtifactKind::Skill] {
        for (name, description, input) in cases_of(kind) {
            cases.push(SourceRegistrationCase {
                name: format!("{kind}-{name}"),
                description: description.to_string(),
                expected: observe(&input)?,
                input,
            });
        }
    }
    let manifest = SourceRegistrationManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_kinds_replay_shared_fixtures() {
        let manifest: SourceRegistrationManifest = serde_json::from_str(include_str!(
            "../../conformance/source-registration/manifest.json"
        ))
        .unwrap();
        assert_eq!(manifest.cases.len(), 6);
        let differing: Vec<_> = manifest
            .cases
            .iter()
            .map(|case| (&case.name, observe(&case.input).unwrap(), &case.expected))
            .filter(|(_, observed, expected)| observed != *expected)
            .collect();
        assert!(differing.is_empty(), "{differing:#?}");
    }
}
