//! Target-resolve fixtures: the platforms an install goes to.

use anyhow::Result;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

use super::fixture_tool::{bundled_lock_entry, fixed_time};
use super::output::write_json;
use crate::error::CmxError;
use crate::gateway::Filesystem;
use crate::platform::Platform;
use crate::targets;
use crate::test_support::TestContext;
use crate::types::{ArtifactKind, CmxConfig, InstallScope, LockFile};
use crate::{config, lockfile};

#[derive(Serialize)]
struct TargetResolveManifest {
    schema_version: u32,
    cases: Vec<TargetResolveCase>,
}

#[derive(Serialize)]
struct TargetResolveCase {
    name: String,
    description: String,
    input: TargetResolveInput,
    expected: TargetResolveExpected,
}

#[derive(Serialize)]
struct TargetResolveInput {
    scope: String,
    kind: String,
    selector: Option<String>,
    config_platforms: Vec<String>,
    non_empty_locks: Vec<String>,
}

/// Either the platforms, or the message of the error that refuses the selector.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum TargetResolveExpected {
    ResolvedPlatforms(Vec<String>),
    Error(String),
}

fn observe_target_resolution(
    kind: ArtifactKind,
    selector: Option<Platform>,
    config_platforms: &[Platform],
    non_empty_locks: &[Platform],
) -> Result<TargetResolveExpected> {
    let test = TestContext::at(fixed_time());
    if !config_platforms.is_empty() {
        let cfg = CmxConfig {
            platforms: config_platforms.to_vec(),
            ..Default::default()
        };
        config::save_config(&cfg, &test.fs, &test.paths)?;
    }

    for platform in non_empty_locks {
        let mut packages = BTreeMap::new();
        packages.insert(
            "existing-skill".to_string(),
            bundled_lock_entry(Some("1.0.0"), "sha256:existing"),
        );
        let lock = LockFile {
            version: 1,
            packages,
        };
        let paths = test.paths.with_platform(*platform);
        lockfile::save(&lock, InstallScope::Global, &test.fs, &paths)?;
    }

    match targets::resolve_targets(selector, kind, InstallScope::Global, &test.ctx()) {
        Ok(resolved) => Ok(TargetResolveExpected::ResolvedPlatforms(
            resolved.into_iter().map(|platform| platform.to_string()).collect(),
        )),
        Err(refused @ CmxError::UnsupportedArtifact { .. }) => {
            Ok(TargetResolveExpected::Error(refused.to_string()))
        }
        Err(error) => Err(error.into()),
    }
}

pub(super) fn generate(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;

    let fixtures = vec![
        (
            "fresh-machine",
            "With no managed set and no non-empty locks, installs target Claude only.",
            vec![],
            vec![],
            ArtifactKind::Skill,
            None,
        ),
        (
            "explicit-config-set",
            "A non-empty managed config set overrides inferred locks.",
            vec![Platform::Codex, Platform::Gemini],
            vec![Platform::Claude, Platform::Hermes],
            ArtifactKind::Skill,
            None,
        ),
        (
            "unmanaged-nonempty-lock-inference",
            "Without a managed config, installs target every platform whose lockfile is already non-empty.",
            vec![],
            vec![Platform::Codex, Platform::Hermes],
            ArtifactKind::Skill,
            None,
        ),
        (
            "explicit-codex-agent",
            "Explicit Codex agent target overrides a managed Claude set.",
            vec![Platform::Claude],
            vec![],
            ArtifactKind::Agent,
            Some(Platform::Codex),
        ),
        (
            "explicit-codex-skill",
            "Explicit Codex skill target overrides a managed Claude set.",
            vec![Platform::Claude],
            vec![],
            ArtifactKind::Skill,
            Some(Platform::Codex),
        ),
        (
            "explicit-platform-without-agents",
            "An explicit target that does not support the kind is an error; the managed set does not replace it.",
            vec![Platform::Claude],
            vec![],
            ArtifactKind::Agent,
            Some(Platform::Pi),
        ),
        (
            "implicit-agent-keeps-config",
            "Without a selector, agent installation retains managed Claude resolution.",
            vec![Platform::Claude],
            vec![],
            ArtifactKind::Agent,
            None,
        ),
        (
            "implicit-skill-keeps-config",
            "Without a selector, skill installation retains managed Claude resolution.",
            vec![Platform::Claude],
            vec![],
            ArtifactKind::Skill,
            None,
        ),
    ];

    let mut cases = Vec::new();
    for (name, description, config_platforms, non_empty_locks, kind, selector) in fixtures {
        let expected =
            observe_target_resolution(kind, selector, &config_platforms, &non_empty_locks)?;
        cases.push(TargetResolveCase {
            name: name.to_string(),
            description: description.to_string(),
            input: TargetResolveInput {
                scope: InstallScope::Global.label().to_string(),
                kind: kind.to_string(),
                selector: selector.map(|platform| platform.to_string()),
                config_platforms: config_platforms
                    .into_iter()
                    .map(|platform| platform.to_string())
                    .collect(),
                non_empty_locks: non_empty_locks
                    .into_iter()
                    .map(|platform| platform.to_string())
                    .collect(),
            },
            expected,
        });
    }

    let manifest = TargetResolveManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifact_install::{
        ArtifactIdentity, ArtifactInstallPlan, ArtifactInstaller, BundledArtifact,
    };
    use crate::skill_install::Scope;
    use serde_json::Value;

    #[test]
    fn a_refused_target_replays_shared_fixtures() {
        let manifest: Value =
            serde_json::from_str(include_str!("../../conformance/target-resolve/manifest.json"))
                .unwrap();
        let mut replayed = 0;
        for case in manifest["cases"].as_array().unwrap() {
            let Some(expected) = case["expected"]["error"].as_str() else {
                continue;
            };
            let name = case["name"].as_str().unwrap();
            assert_eq!(case["input"]["kind"], "agent", "{name}");
            let selector = case["input"]["selector"].as_str().unwrap();
            let selector = Platform::ALL.into_iter().find(|p| p.slug() == selector).unwrap();
            let refused = ArtifactInstaller::new(ArtifactIdentity::new("helper", "1.0.0"))
                .plan_for_platform(
                    &BundledArtifact::agent("---\ndescription: Helps\n---\nBe helpful.\n"),
                    Scope::Global,
                    false,
                    Some(selector),
                    &TestContext::at(fixed_time()).ctx(),
                )
                .err()
                .unwrap();
            assert_eq!(refused.to_string(), expected, "{name}");
            replayed += 1;
        }
        assert_eq!(replayed, 1);
    }

    #[test]
    fn explicit_and_implicit_installer_targets_replay_shared_fixtures() {
        let manifest: Value =
            serde_json::from_str(include_str!("../../conformance/target-resolve/manifest.json"))
                .unwrap();
        for case in manifest["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            if !name.starts_with("explicit-codex-") && !name.starts_with("implicit-") {
                continue;
            }
            let test = TestContext::at(fixed_time());
            config::save_config(
                &CmxConfig {
                    platforms: vec![Platform::Claude],
                    ..Default::default()
                },
                &test.fs,
                &test.paths,
            )
            .unwrap();
            let kind = case["input"]["kind"].as_str().unwrap();
            let selector = case["input"]["selector"].as_str().map(|_| Platform::Codex);
            let bundle = if kind == "agent" {
                BundledArtifact::agent("---\nname: helper\ndescription: Helps\n---\nBe helpful.\n")
            } else {
                BundledArtifact::skill_md("---\nname: helper\ndescription: Helps\n---\n# Helper\n")
            };
            let installer = ArtifactInstaller::new(ArtifactIdentity::new("helper", "1.0.0"));
            let plan = installer
                .plan_for_platform(&bundle, Scope::Global, false, selector, &test.ctx())
                .unwrap();
            let platforms: Vec<String> = match &plan {
                ArtifactInstallPlan::Agent(plan) => {
                    plan.targets.iter().map(|t| t.platform.to_string()).collect()
                }
                ArtifactInstallPlan::Skill(plan) => {
                    plan.targets.iter().map(|t| t.platform.to_string()).collect()
                }
            };
            assert_eq!(
                platforms,
                vec![case["expected"]["resolved_platforms"][0].as_str().unwrap()],
                "{name}"
            );
            installer.apply(&bundle, &plan, &test.ctx()).unwrap();
            let platform = selector.unwrap_or(Platform::Claude);
            let kind = if kind == "agent" {
                ArtifactKind::Agent
            } else {
                ArtifactKind::Skill
            };
            let dest = test
                .paths
                .with_platform(platform)
                .require_installed_artifact_path(kind, "helper", InstallScope::Global)
                .unwrap();
            assert!(test.fs.exists(&dest), "{name}");
            if kind == ArtifactKind::Agent && platform == Platform::Codex {
                assert!(
                    test.fs
                        .read_to_string(&dest)
                        .unwrap()
                        .contains("developer_instructions = \"Be helpful.\"")
                );
            }
            let lock =
                lockfile::load(InstallScope::Global, &test.fs, &test.paths.with_platform(platform))
                    .unwrap();
            assert!(lock.packages.contains_key("helper"), "{name}");
        }
    }
}
