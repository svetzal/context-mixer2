//! A computer in memory that `cmx` commands run on, and the catalogue, lock files and
//! installed artifacts that the tests put on it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use cmx::checksum;
use cmx::cli::Cli;
use cmx::context::AppContext;
use cmx::dispatch::{self, Session};
use cmx::gateway::Filesystem;
use cmx::gateway::fakes::{FakeClock, FakeFilesystem, FakeGitClient};
use cmx::paths::ConfigPaths;
use cmx::platform::Platform;
use cmx::types::{
    ArtifactKind, CmxConfig, LlmConfig, LlmGatewayType, LockEntry, LockFile, LockSource, SetDef,
    SetMember, SetState, SetsFile, SourceEntry, SourceType, SourcesFile,
};
use cmx_core::test_support::fixed_now;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// A computer in memory: its files, and the folders that commands start from.
pub struct World {
    pub fs: FakeFilesystem,
    pub home: PathBuf,
    pub project: PathBuf,
    pub config_dir: PathBuf,
    /// The folder of the source that is named `guidelines`.
    pub source_root: PathBuf,
}

/// What a command left behind on its outputs, and whether it succeeded.
pub struct Outcome {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Outcome {
    /// Panics with everything that was printed when the command failed.
    pub fn assert_success(&self) {
        assert!(self.success, "stdout:\n{}\nstderr:\n{}", self.stdout, self.stderr);
    }
}

impl World {
    /// A home with an empty configuration, and a project to run commands in.
    pub fn new() -> Self {
        Self::with_project("/work/project")
    }

    /// As [`World::new`], with the commands run in the home folder itself.
    pub fn in_home() -> Self {
        Self::with_project("/work/home")
    }

    fn with_project(project: &str) -> Self {
        let home = PathBuf::from("/work/home");
        let world = Self {
            fs: FakeFilesystem::new(),
            project: PathBuf::from(project),
            config_dir: home.join(".config").join("context-mixer"),
            source_root: PathBuf::from("/work/guidelines"),
            home,
        };
        world.fs.add_dir(&world.project);
        world.fs.set_current_dir(&world.project);
        world.write_json(&world.config_dir.join("sources.json"), &SourcesFile::default());
        world.write_json(&world.config_dir.join("config.json"), &CmxConfig::default());
        world.write_json(&world.config_dir.join("cmx-lock.json"), &LockFile::default());
        world.write_json(&world.config_dir.join("sets.json"), &SetsFile::default());
        world
    }

    /// Run `cmx` with `args`. In an `llm` build every request to the provider fails.
    pub fn run(&self, args: &[&str]) -> Outcome {
        self.run_with(
            args,
            #[cfg(feature = "llm")]
            &|_| Ok(crate::llm::failing_connection()),
        )
    }

    /// Run `cmx` with `args`, and with `connect` to get at an LLM.
    ///
    /// The errors end up on stderr in the form that the program gives them.
    pub fn run_with(
        &self,
        args: &[&str],
        #[cfg(feature = "llm")] connect: &dyn Fn(
            LlmConfig,
        )
            -> anyhow::Result<dispatch::LlmConnection>,
    ) -> Outcome {
        let cli = match Cli::try_parse_from(std::iter::once(&"cmx").chain(args)) {
            Ok(cli) => cli,
            Err(refusal) => {
                return Outcome {
                    success: false,
                    stdout: String::new(),
                    stderr: refusal.to_string(),
                };
            }
        };
        let paths = ConfigPaths::for_test_with_platform(
            self.home.clone(),
            self.config_dir.clone(),
            cli.active_platform(),
        );
        let ctx = AppContext {
            fs: &self.fs,
            git: &FakeGitClient::new(),
            clock: &FakeClock::at(fixed_now()),
            paths: &paths,
            llm: None,
        };
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let result = dispatch::run(
            cli,
            &mut Session {
                ctx: &ctx,
                out: &mut stdout,
                err: &mut stderr,
                #[cfg(feature = "llm")]
                connect,
            },
        );
        let success = match result {
            Ok(code) => code == ExitCode::SUCCESS,
            Err(error) => {
                // With RUST_BACKTRACE set there is a stack trace too, which is no part
                // of what the command says.
                let said = format!("{error:?}");
                let said = said.split("\n\nStack backtrace:").next().unwrap_or_default();
                writeln!(stderr, "Error: {said}").unwrap();
                false
            }
        };
        Outcome {
            success,
            stdout: String::from_utf8(stdout).unwrap(),
            stderr: String::from_utf8(stderr).unwrap(),
        }
    }

    /// Run a command that must succeed and print JSON.
    pub fn run_json(&self, args: &[&str]) -> Value {
        let outcome = self.run(args);
        outcome.assert_success();
        serde_json::from_str(&outcome.stdout).unwrap_or_else(|error| {
            panic!("stdout for {args:?} was not valid JSON: {error}\nstdout:\n{}", outcome.stdout)
        })
    }

    pub fn write_json<T: Serialize>(&self, path: &Path, value: &T) {
        self.fs.add_file(path, serde_json::to_vec_pretty(value).unwrap());
    }

    pub fn read_json<T: DeserializeOwned>(&self, path: &Path) -> T {
        serde_json::from_slice(&self.fs.get_file_content(path).unwrap()).unwrap()
    }

    pub fn exists(&self, path: &Path) -> bool {
        self.fs.exists(path)
    }

    pub fn checksum(&self, kind: ArtifactKind, path: &Path) -> String {
        checksum::checksum_artifact(path, kind, &self.fs).unwrap()
    }

    /// Register `path` as a local source with the given name, in place of all others.
    pub fn register_source(&self, name: &str, path: &Path) {
        self.write_json(
            &self.config_dir.join("sources.json"),
            &SourcesFile {
                version: 1,
                sources: [(
                    name.to_string(),
                    SourceEntry {
                        source_type: SourceType::Local,
                        path: Some(path.to_path_buf()),
                        url: None,
                        local_clone: None,
                        branch: None,
                        last_updated: Some("2026-07-05T00:00:00Z".to_string()),
                    },
                )]
                .into(),
            },
        );
    }

    pub fn configure(&self, platforms: Vec<Platform>, external: Vec<String>) {
        self.write_json(
            &self.config_dir.join("config.json"),
            &CmxConfig {
                version: 1,
                llm: LlmConfig {
                    gateway: LlmGatewayType::OpenAI,
                    model: "gpt-5.4".to_string(),
                },
                home: None,
                external,
                platforms,
            },
        );
    }

    /// Write a lock file with one entry.
    pub fn write_lock(&self, path: &Path, name: &str, entry: LockEntry) {
        self.write_json(
            path,
            &LockFile {
                version: 1,
                packages: [(name.to_string(), entry)].into(),
            },
        );
    }
}

/// A source with an agent and a skill, both installed for Claude and in the set
/// `daily`. The source has a newer version of the agent.
pub fn populated() -> World {
    populate(World::new())
}

/// As [`populated`], with the commands run in the home folder itself.
pub fn populated_in_home() -> World {
    populate(World::in_home())
}

fn populate(world: World) -> World {
    let skill = concat!(
        "---\n",
        "description: Use this skill when you need sustained focus during deep work sessions while triaging multiple threads calmly and deliberately.\n",
        "version: 1.5.0\n",
        "---\n",
        "# focus-skill\n"
    );
    let installed_agent = world.home.join(".claude/agents/rust-agent.md");
    let installed_skill = world.home.join(".claude/skills/focus-skill");
    world
        .fs
        .add_file(world.source_root.join("agents/rust-agent.md"), versioned_agent("2.0.0"));
    world.fs.add_file(&installed_agent, versioned_agent("1.0.0"));
    for skill_dir in [&world.source_root.join("focus-skill"), &installed_skill] {
        world.fs.add_file(skill_dir.join("SKILL.md"), skill);
        world.fs.add_file(skill_dir.join("notes.md"), "# Notes\n");
    }

    world.register_source("guidelines", &world.source_root);
    world.configure(vec![Platform::Claude, Platform::Codex], vec!["~/.hermes/skills".to_string()]);
    let agent_checksum = world.checksum(ArtifactKind::Agent, &installed_agent);
    let skill_checksum = world.checksum(ArtifactKind::Skill, &installed_skill);
    world.write_json(
        &world.config_dir.join("cmx-lock.json"),
        &LockFile {
            version: 1,
            packages: [
                (
                    "rust-agent".to_string(),
                    LockEntry {
                        artifact_type: ArtifactKind::Agent,
                        version: Some("1.0.0".to_string()),
                        installed_at: "2026-07-01T10:00:00Z".to_string(),
                        source: LockSource {
                            repo: "guidelines".to_string(),
                            path: "agents/rust-agent.md".to_string(),
                        },
                        source_checksum: agent_checksum.clone(),
                        installed_checksum: agent_checksum,
                    },
                ),
                (
                    "focus-skill".to_string(),
                    LockEntry {
                        artifact_type: ArtifactKind::Skill,
                        version: Some("1.5.0".to_string()),
                        installed_at: "2026-07-02T11:00:00Z".to_string(),
                        source: LockSource {
                            repo: "guidelines".to_string(),
                            path: "focus-skill".to_string(),
                        },
                        source_checksum: skill_checksum.clone(),
                        installed_checksum: skill_checksum,
                    },
                ),
            ]
            .into(),
        },
    );
    world.write_json(
        &world.config_dir.join("sets.json"),
        &SetsFile {
            version: 1,
            sets: [(
                "daily".to_string(),
                SetDef {
                    description: Some("Daily tools".to_string()),
                    state: SetState::Active,
                    members: vec![
                        SetMember {
                            kind: ArtifactKind::Agent,
                            name: "rust-agent".to_string(),
                            source: Some("guidelines".to_string()),
                        },
                        SetMember {
                            kind: ArtifactKind::Skill,
                            name: "focus-skill".to_string(),
                            source: Some("guidelines".to_string()),
                        },
                    ],
                },
            )]
            .into(),
        },
    );
    world
}

pub fn versioned_skill(desc: &str, version: &str) -> String {
    format!("---\ndescription: {desc}\nversion: {version}\n---\n# focus-skill\n")
}

pub fn versioned_agent(version: &str) -> String {
    format!(
        "---\nname: rust-agent\ndescription: A Rust craftsperson agent.\nversion: {version}\n---\n# rust-agent\n"
    )
}

pub fn tracked_lock_entry(
    artifact_type: ArtifactKind,
    source_path: &str,
    source_checksum: String,
    installed_checksum: String,
) -> LockEntry {
    LockEntry {
        artifact_type,
        version: Some("1.0.0".to_string()),
        installed_at: "2026-07-01T10:00:00Z".to_string(),
        source: LockSource {
            repo: "guidelines".to_string(),
            path: source_path.to_string(),
        },
        source_checksum,
        installed_checksum,
    }
}
