//! Sharing fixtures: platforms that read the same skills directory.

use anyhow::Result;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

use super::fixture_tool::{
    FIXTURE_TOOL_NAME, FIXTURE_VERSION, bundle, bundled_lock_entry, fixed_time, installer,
};
use super::output::{normalized_path_string, platform_names, write_json};
use super::paths::PathInput;
use crate::error::CmxError;
use crate::gateway::Filesystem;
use crate::platform::Platform;
use crate::skill_install::Scope;
use crate::test_support::TestContext;
use crate::types::{ArtifactKind, CmxConfig, InstallScope, LockFile};
use crate::{config, lockfile, sharing, skill_fs};

#[derive(Serialize)]
struct SharingManifest {
    schema_version: u32,
    groups: Vec<GroupCase>,
    seen: Vec<SeenCase>,
    install: Vec<SharedInstallCase>,
    remove: Vec<RemoveCase>,
}

#[derive(Serialize)]
struct SharedInstallCase {
    name: String,
    description: String,
    selector: String,
    input: MachineInput,
    expected: SharedInstallExpected,
}

#[derive(Serialize)]
struct SharedInstallExpected {
    named_platforms: Vec<String>,
    recorded_versions: BTreeMap<String, Option<String>>,
}

#[derive(Serialize)]
struct GroupCase {
    name: String,
    input: PathInput,
    expected: GroupExpected,
}

#[derive(Serialize)]
struct GroupExpected {
    platforms: Vec<String>,
}

#[derive(Serialize)]
struct SeenCase {
    name: String,
    description: String,
    input: MachineInput,
    expected: SeenExpected,
}

#[derive(Serialize)]
struct SeenExpected {
    seen_platforms: Vec<String>,
}

#[derive(Serialize)]
struct RemoveCase {
    name: String,
    description: String,
    selector: Option<String>,
    input: MachineInput,
    expected: RemoveExpected,
}

/// Either what the remove did, or the message of the error that stopped it.
#[derive(Serialize)]
#[serde(untagged)]
enum RemoveExpected {
    Removed(RemovedExpected),
    Refused { error: String },
}

#[derive(Serialize)]
struct RemovedExpected {
    removed_dirs: Vec<String>,
    platforms_cleared: Vec<String>,
    removed_for: Vec<String>,
    remaining_records: Vec<String>,
}

/// What a machine looks like before the behavior under test runs.
#[derive(Serialize)]
struct MachineInput {
    config_platforms: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sources_json: Option<String>,
    home_dirs: Vec<String>,
    skill_dirs: Vec<String>,
    records: Vec<RecordInput>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unparseable_locks: Vec<String>,
}

#[derive(Serialize)]
struct RecordInput {
    platform: String,
    kind: String,
    scope: String,
}

struct Machine {
    managed: &'static [Platform],
    /// The text of `sources.json`, or `None` when there is no such file.
    sources_json: Option<&'static str>,
    home_dirs: &'static [&'static str],
    skill_dirs: &'static [&'static str],
    records: &'static [(Platform, ArtifactKind, InstallScope)],
    /// The platforms whose global lock file is not JSON.
    unparseable_locks: &'static [Platform],
}

impl Machine {
    fn input(&self) -> MachineInput {
        let strings = |dirs: &[&str]| dirs.iter().map(ToString::to_string).collect();
        MachineInput {
            config_platforms: platform_names(self.managed),
            sources_json: self.sources_json.map(ToString::to_string),
            home_dirs: strings(self.home_dirs),
            skill_dirs: strings(self.skill_dirs),
            records: self
                .records
                .iter()
                .map(|(platform, kind, scope)| RecordInput {
                    platform: platform.to_string(),
                    kind: kind.to_string(),
                    scope: scope.label().to_string(),
                })
                .collect(),
            unparseable_locks: platform_names(self.unparseable_locks),
        }
    }

    fn build(&self) -> Result<TestContext> {
        let test = TestContext::at(fixed_time());
        if !self.managed.is_empty() {
            let cfg = CmxConfig {
                platforms: self.managed.to_vec(),
                ..Default::default()
            };
            config::save_config(&cfg, &test.fs, &test.paths)?;
        }
        if let Some(text) = self.sources_json {
            test.fs.add_file(test.paths.sources_path(), text);
        }
        for dir in self.home_dirs {
            test.fs.create_dir_all(&test.paths.home_dir.join(dir))?;
        }
        for dir in self.skill_dirs {
            let copy = test.paths.home_dir.join(dir).join(FIXTURE_TOOL_NAME);
            skill_fs::write_skill_files(&copy, &bundle().files, &test.fs)?;
        }
        for &(platform, kind, scope) in self.records {
            let mut entry = bundled_lock_entry(Some("1.0.0"), "sha256:existing");
            entry.artifact_type = kind;
            let lock = LockFile {
                version: 1,
                packages: BTreeMap::from([(FIXTURE_TOOL_NAME.to_string(), entry)]),
            };
            lockfile::save(&lock, scope, &test.fs, &test.paths.with_platform(platform))?;
        }
        for &platform in self.unparseable_locks {
            let lock_path = test.paths.with_platform(platform).lock_path(InstallScope::Global);
            test.fs.add_file(lock_path, "not JSON");
        }
        Ok(test)
    }
}

fn seen_inputs() -> Vec<(&'static str, &'static str, Machine)> {
    vec![
        (
            "config-folders",
            "A tool's own configuration folder is a trace of it.",
            Machine {
                managed: &[],
                sources_json: None,
                home_dirs: &[".codex", ".local/share/opencode", ".config/devin"],
                skill_dirs: &[],
                records: &[],
                unparseable_locks: &[],
            },
        ),
        (
            "managed-and-recorded",
            "The managed list and a lock entry at either scope are traces too.",
            Machine {
                managed: &[Platform::Zed],
                sources_json: None,
                home_dirs: &[],
                skill_dirs: &[],
                records: &[
                    (Platform::Pi, ArtifactKind::Skill, InstallScope::Global),
                    (Platform::Crush, ArtifactKind::Skill, InstallScope::Local),
                ],
                unparseable_locks: &[],
            },
        ),
        (
            "shared-folders-are-no-trace",
            "A folder that several tools read does not say which of them is present.",
            Machine {
                managed: &[],
                sources_json: None,
                home_dirs: &[],
                skill_dirs: &[".agents/skills", ".config/agents/skills"],
                records: &[],
                unparseable_locks: &[],
            },
        ),
    ]
}

fn remove_inputs() -> Vec<(&'static str, &'static str, Option<Platform>, Machine)> {
    vec![
        (
            "every-reader-loses-its-entry",
            "Only Pi is managed, but Codex reads the same copy and recorded it.",
            None,
            Machine {
                managed: &[Platform::Pi],
                sources_json: None,
                home_dirs: &[".config/zed"],
                skill_dirs: &[".agents/skills", ".claude/skills"],
                records: &[
                    (Platform::Codex, ArtifactKind::Skill, InstallScope::Global),
                    (Platform::Claude, ArtifactKind::Skill, InstallScope::Global),
                ],
                unparseable_locks: &[],
            },
        ),
        (
            "an-agent-of-the-same-name-stays-recorded",
            "The opencode entry is for an agent, so removing the skill leaves it.",
            None,
            Machine {
                managed: &[Platform::Codex],
                sources_json: None,
                home_dirs: &[],
                skill_dirs: &[".agents/skills"],
                records: &[
                    (Platform::Opencode, ArtifactKind::Agent, InstallScope::Global),
                    (Platform::Codex, ArtifactKind::Skill, InstallScope::Global),
                ],
                unparseable_locks: &[],
            },
        ),
        (
            "a-selector-leaves-the-other-directories",
            "Pi is asked for, so Codex loses the copy it shares. Claude keeps its own.",
            Some(Platform::Pi),
            Machine {
                managed: &[Platform::Claude],
                sources_json: None,
                home_dirs: &[],
                skill_dirs: &[".agents/skills", ".claude/skills"],
                records: &[
                    (Platform::Codex, ArtifactKind::Skill, InstallScope::Global),
                    (Platform::Claude, ArtifactKind::Skill, InstallScope::Global),
                ],
                unparseable_locks: &[],
            },
        ),
        (
            "an-unparseable-sources-file-stops-it",
            "Whether the bundled source is registered is unknown, so nothing is deleted.",
            Some(Platform::Claude),
            Machine {
                managed: &[],
                sources_json: Some("not JSON"),
                home_dirs: &[],
                skill_dirs: &[".claude/skills"],
                records: &[(Platform::Claude, ArtifactKind::Skill, InstallScope::Global)],
                unparseable_locks: &[],
            },
        ),
        (
            "an-unparseable-lock-file-stops-it",
            "Whether Codex recorded the skill is unknown, so Claude keeps its copy and entry too.",
            None,
            Machine {
                managed: &[],
                sources_json: None,
                home_dirs: &[],
                skill_dirs: &[".agents/skills", ".claude/skills"],
                records: &[(Platform::Claude, ArtifactKind::Skill, InstallScope::Global)],
                unparseable_locks: &[Platform::Codex],
            },
        ),
    ]
}

fn shared_install_inputs() -> Vec<(&'static str, &'static str, Platform, Machine)> {
    vec![
        (
            "other-reader-with-an-entry-gets-the-new-one",
            "Pi recorded the older copy that Codex's install replaces. Zed only reads it.",
            Platform::Codex,
            Machine {
                managed: &[],
                sources_json: None,
                home_dirs: &[".config/zed"],
                skill_dirs: &[".agents/skills"],
                records: &[(Platform::Pi, ArtifactKind::Skill, InstallScope::Global)],
                unparseable_locks: &[],
            },
        ),
        (
            "an-agent-entry-of-the-same-name-is-kept",
            "The opencode entry is for an agent, so installing the skill leaves it.",
            Platform::Codex,
            Machine {
                managed: &[],
                sources_json: None,
                home_dirs: &[],
                skill_dirs: &[],
                records: &[(Platform::Opencode, ArtifactKind::Agent, InstallScope::Global)],
                unparseable_locks: &[],
            },
        ),
    ]
}

fn observe_shared_install(selector: Platform, machine: &Machine) -> Result<SharedInstallExpected> {
    let test = machine.build()?;
    let (skill, installer, ctx) = (bundle(), installer(FIXTURE_VERSION), test.ctx());
    let plan = installer.plan_for_platform(&skill, Scope::Global, false, Some(selector), &ctx)?;
    installer.apply(&skill, &plan, &ctx)?;
    let mut recorded_versions = BTreeMap::new();
    for platform in Platform::ALL {
        let paths = test.paths.with_platform(platform);
        let mut lock = lockfile::load(InstallScope::Global, &test.fs, &paths)?;
        if let Some(entry) = lock.packages.remove(FIXTURE_TOOL_NAME) {
            recorded_versions.insert(platform.to_string(), entry.version);
        }
    }
    Ok(SharedInstallExpected {
        named_platforms: platform_names(&plan.targets[0].named_platforms),
        recorded_versions,
    })
}

fn observe_remove(selector: Option<Platform>, machine: &Machine) -> Result<RemoveExpected> {
    let test = machine.build()?;
    let tool = installer(FIXTURE_VERSION);
    let report = match tool.remove_for_platform(Scope::Global, selector, &test.ctx()) {
        Ok(report) => report,
        // What a JSON parser says about the fault differs between the ports.
        Err(CmxError::Json { context, .. }) => {
            return Ok(RemoveExpected::Refused { error: context });
        }
        Err(error) => return Err(error.into()),
    };
    let mut remaining = Vec::new();
    for platform in Platform::ALL {
        let paths = test.paths.with_platform(platform);
        let lock = lockfile::load(InstallScope::Global, &test.fs, &paths)?;
        if lock.packages.contains_key(FIXTURE_TOOL_NAME) {
            remaining.push(platform);
        }
    }
    Ok(RemoveExpected::Removed(RemovedExpected {
        removed_dirs: report.removed_dirs.iter().map(|dir| normalized_path_string(dir)).collect(),
        platforms_cleared: platform_names(&report.platforms_cleared),
        removed_for: platform_names(&report.removed_for),
        remaining_records: platform_names(&remaining),
    }))
}

pub(super) fn generate(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;

    let mut groups = Vec::new();
    for kind in [ArtifactKind::Agent, ArtifactKind::Skill] {
        for scope in InstallScope::ALL {
            for platform in Platform::ALL {
                groups.push(GroupCase {
                    name: format!("{platform}-{kind}-{}", scope.label()),
                    input: PathInput {
                        platform: platform.to_string(),
                        kind: kind.to_string(),
                        scope: scope.label().to_string(),
                    },
                    expected: GroupExpected {
                        platforms: platform_names(&sharing::sharing(platform, kind, scope)),
                    },
                });
            }
        }
    }

    let mut seen = Vec::new();
    for (name, description, machine) in seen_inputs() {
        let test = machine.build()?;
        seen.push(SeenCase {
            name: name.to_string(),
            description: description.to_string(),
            input: machine.input(),
            expected: SeenExpected {
                seen_platforms: platform_names(&sharing::seen_platforms(&test.ctx())),
            },
        });
    }

    let mut install = Vec::new();
    for (name, description, selector, machine) in shared_install_inputs() {
        install.push(SharedInstallCase {
            name: name.to_string(),
            description: description.to_string(),
            selector: selector.to_string(),
            input: machine.input(),
            expected: observe_shared_install(selector, &machine)?,
        });
    }

    let mut remove = Vec::new();
    for (name, description, selector, machine) in remove_inputs() {
        remove.push(RemoveCase {
            name: name.to_string(),
            description: description.to_string(),
            selector: selector.map(|platform| platform.to_string()),
            input: machine.input(),
            expected: observe_remove(selector, &machine)?,
        });
    }

    let manifest = SharingManifest {
        schema_version: 1,
        groups,
        seen,
        install,
        remove,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}
