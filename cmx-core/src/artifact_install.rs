//! Embeddable plan/apply installation for generated agents and skills.

use std::cmp::Ordering;
use std::path::PathBuf;

use crate::checksum;
use crate::config;
use crate::context::AppContext;
use crate::declared_version;
use crate::error::{CmxError, Result};
use crate::frontmatter;
use crate::lockfile;
use crate::platform::Platform;
use crate::replace::{Existing, Replacements};
use crate::skill_install::{BundledSkill, Scope, SkillInstaller, TargetAction, ToolIdentity};
use crate::targets;
use crate::types::{ArtifactKind, LockEntry, LockSource, SourceEntry, SourceType};

/// Identity recorded for a generated artifact.
#[derive(Debug, Clone)]
pub struct ArtifactIdentity {
    /// Installed artifact name.
    pub name: String,
    /// Semver version recorded in frontmatter and lock files.
    pub version: String,
}

impl ArtifactIdentity {
    /// Construct an artifact identity.
    ///
    /// ```
    /// use cmx_core::artifact_install::{ArtifactIdentity, ArtifactInstaller, BundledArtifact};
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::skill_install::Scope;
    /// use cmx_core::test_support::TestContext;
    /// use std::path::Path;
    ///
    /// let t = TestContext::new();
    /// let agent =
    ///     BundledArtifact::agent("---\ndescription: Reviews code\n---\nReview carefully.\n");
    /// let installer = ArtifactInstaller::new(ArtifactIdentity::new("reviewer", "1.2.0"));
    /// let plan = installer.plan(&agent, Scope::Global, false, &t.ctx())?;
    /// installer.apply(&agent, &plan, &t.ctx())?;
    ///
    /// // The name is the file name, and the version is written into the file.
    /// let installed =
    ///     t.fs.read_to_string(Path::new("/home/testuser/.claude/agents/reviewer.md"))?;
    /// assert!(installed.contains("version: \"1.2.0\""));
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
        }
    }
}

/// In-memory artifact ready for installation.
pub enum BundledArtifact {
    /// Markdown agent source. Codex targets are transformed to TOML at install time.
    Agent(String),
    /// Directory-based skill bundle.
    Skill(BundledSkill),
}

impl BundledArtifact {
    /// Construct a markdown agent bundle.
    ///
    /// ```
    /// use cmx_core::artifact_install::{ArtifactIdentity, ArtifactInstaller, BundledArtifact};
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::platform::Platform;
    /// use cmx_core::skill_install::Scope;
    /// use cmx_core::test_support::TestContext;
    /// use std::path::Path;
    ///
    /// let t = TestContext::new();
    /// let agent =
    ///     BundledArtifact::agent("---\ndescription: Reviews code\n---\nReview carefully.\n");
    /// let installer = ArtifactInstaller::new(ArtifactIdentity::new("reviewer", "1.0.0"));
    /// let codex = Some(Platform::Codex);
    /// let plan = installer.plan_for_platform(&agent, Scope::Global, false, codex, &t.ctx())?;
    /// installer.apply(&agent, &plan, &t.ctx())?;
    ///
    /// // Always give the Markdown: what Codex reads is made from it.
    /// let installed =
    ///     t.fs.read_to_string(Path::new("/home/testuser/.codex/agents/reviewer.toml"))?;
    /// assert!(installed.contains("developer_instructions = \"Review carefully.\""));
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn agent(markdown: impl Into<String>) -> Self {
        Self::Agent(markdown.into())
    }

    /// Construct a single-file skill bundle.
    ///
    /// ```
    /// use cmx_core::artifact_install::{ArtifactIdentity, ArtifactInstaller, BundledArtifact};
    /// use cmx_core::skill_install::Scope;
    /// use cmx_core::test_support::TestContext;
    /// use std::path::Path;
    ///
    /// let t = TestContext::new();
    /// let skill = BundledArtifact::skill_md("---\nname: mytool\n---\n# How to use mytool\n");
    /// let installer = ArtifactInstaller::new(ArtifactIdentity::new("mytool", "1.0.0"));
    /// let plan = installer.plan(&skill, Scope::Global, false, &t.ctx())?;
    /// installer.apply(&skill, &plan, &t.ctx())?;
    ///
    /// // The text becomes the `SKILL.md` of a directory with the name of the artifact.
    /// assert!(t.fs.file_exists(Path::new("/home/testuser/.claude/skills/mytool/SKILL.md")));
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn skill_md(markdown: &str) -> Self {
        Self::Skill(BundledSkill::single_md(markdown))
    }

    /// Return this artifact's kind.
    ///
    /// ```
    /// use cmx_core::artifact_install::BundledArtifact;
    ///
    /// let generated = [
    ///     BundledArtifact::agent("Review carefully.\n"),
    ///     BundledArtifact::skill_md("# How to use mytool\n"),
    /// ];
    ///
    /// let kinds: Vec<String> = generated.iter().map(|one| one.kind().to_string()).collect();
    /// assert_eq!(kinds, ["agent", "skill"]);
    /// ```
    pub fn kind(&self) -> ArtifactKind {
        match self {
            Self::Agent(_) => ArtifactKind::Agent,
            Self::Skill(_) => ArtifactKind::Skill,
        }
    }
}

/// Plan for installing a generated artifact.
pub enum ArtifactInstallPlan {
    /// Agent-specific plan.
    Agent(AgentInstallPlan),
    /// Existing cmx-core skill plan.
    Skill(crate::skill_install::InstallPlan),
}

impl ArtifactInstallPlan {
    /// Whether any target is blocked by a version guard.
    ///
    /// ```
    /// use cmx_core::artifact_install::{ArtifactIdentity, ArtifactInstaller, BundledArtifact};
    /// use cmx_core::skill_install::Scope;
    /// use cmx_core::test_support::{TestContext, install_agent_on_disk, versioned_agent_content};
    /// use cmx_core::types::InstallScope;
    ///
    /// let t = TestContext::new();
    /// let newer = versioned_agent_content("reviewer", "Reviews code", "2.0.0");
    /// install_agent_on_disk(&t.fs, &t.paths, "reviewer", &newer, InstallScope::Global);
    ///
    /// let agent = BundledArtifact::agent("---\nname: reviewer\n---\nReview carefully.\n");
    /// let installer = ArtifactInstaller::new(ArtifactIdentity::new("reviewer", "1.0.0"));
    ///
    /// // Ask before `apply`, which refuses a blocked plan.
    /// assert!(installer.plan(&agent, Scope::Global, false, &t.ctx())?.is_blocked());
    ///
    /// let force = true;
    /// assert!(!installer.plan(&agent, Scope::Global, force, &t.ctx())?.is_blocked());
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn is_blocked(&self) -> bool {
        match self {
            Self::Agent(p) => p.targets.iter().any(|t| t.action.is_blocked()),
            Self::Skill(p) => p.is_blocked(),
        }
    }
}

/// Per-platform agent plan.
#[derive(Debug)]
pub struct AgentTargetPlan {
    /// Target platform.
    pub platform: Platform,
    /// Destination file.
    pub dest_path: PathBuf,
    /// Version and drift decision.
    pub action: TargetAction,
    /// Bytes that will be installed on this platform.
    installed_bytes: Vec<u8>,
    /// Checksum of those installed bytes.
    installed_checksum: String,
}

/// Complete agent installation plan.
#[derive(Debug)]
pub struct AgentInstallPlan {
    /// Artifact identity.
    pub artifact: ArtifactIdentity,
    /// Install scope.
    pub scope: crate::types::InstallScope,
    /// Checksum of the reconciled markdown source.
    pub source_checksum: String,
    /// Per-platform plans.
    pub targets: Vec<AgentTargetPlan>,
    /// Whether force was requested.
    pub force: bool,
    /// Whether cmx has an explicit managed platform set.
    pub cmx_managed: bool,
}

/// Apply result for either kind of generated artifact.
pub enum ArtifactInstallReport {
    /// Agent apply result.
    Agent(AgentInstallReport),
    /// Skill apply result.
    Skill(crate::skill_install::Report),
}

/// Result of applying an agent plan.
#[derive(Debug)]
pub struct AgentInstallReport {
    /// Artifact identity.
    pub artifact: ArtifactIdentity,
    /// Per-platform outcomes.
    pub targets: Vec<AgentTargetOutcome>,
    /// Whether a canonical cmx source was registered.
    pub source_registered: bool,
}

/// Result for one agent target.
#[derive(Debug)]
pub struct AgentTargetOutcome {
    /// Target platform.
    pub platform: Platform,
    /// Destination file.
    pub dest_path: PathBuf,
    /// Applied decision.
    pub action: TargetAction,
}

/// Installer for generated agent or skill artifacts.
pub struct ArtifactInstaller {
    artifact: ArtifactIdentity,
}

impl ArtifactInstaller {
    /// Construct an installer.
    ///
    /// ```
    /// use cmx_core::artifact_install::{ArtifactIdentity, ArtifactInstaller, BundledArtifact};
    /// use cmx_core::skill_install::Scope;
    /// use cmx_core::test_support::TestContext;
    ///
    /// let t = TestContext::new();
    /// let agent =
    ///     BundledArtifact::agent("---\ndescription: Reviews code\n---\nReview carefully.\n");
    ///
    /// // One installer is for one artifact at one version.
    /// let installer = ArtifactInstaller::new(ArtifactIdentity::new("reviewer", "1.0.0"));
    /// let plan = installer.plan(&agent, Scope::Global, false, &t.ctx())?;
    /// assert!(plan.to_string().starts_with("Install plan for reviewer v1.0.0"));
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn new(artifact: ArtifactIdentity) -> Self {
        Self { artifact }
    }

    /// Compute a dry-run plan without writing files.
    ///
    /// ```
    /// use cmx_core::artifact_install::{ArtifactIdentity, ArtifactInstaller, BundledArtifact};
    /// use cmx_core::skill_install::Scope;
    /// use cmx_core::test_support::TestContext;
    ///
    /// let t = TestContext::new();
    /// let agent =
    ///     BundledArtifact::agent("---\ndescription: Reviews code\n---\nReview carefully.\n");
    /// let installer = ArtifactInstaller::new(ArtifactIdentity::new("reviewer", "1.0.0"));
    ///
    /// // Show the plan to the user before anything is written.
    /// let plan = installer.plan(&agent, Scope::Global, false, &t.ctx())?;
    /// assert!(
    ///     plan.to_string()
    ///         .contains("claude → /home/testuser/.claude/agents/reviewer.md (install)")
    /// );
    /// assert!(t.fs.snapshot_files().is_empty());
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn plan(
        &self,
        bundle: &BundledArtifact,
        scope: Scope,
        force: bool,
        ctx: &AppContext<'_>,
    ) -> Result<ArtifactInstallPlan> {
        self.plan_for_platform(bundle, scope, force, None, ctx)
    }

    /// Compute a dry-run plan for one platform, or use configured targets
    /// when `platform` is `None`.
    ///
    /// ```
    /// use cmx_core::artifact_install::{ArtifactIdentity, ArtifactInstaller, BundledArtifact};
    /// use cmx_core::platform::Platform;
    /// use cmx_core::skill_install::Scope;
    /// use cmx_core::test_support::TestContext;
    ///
    /// let t = TestContext::new();
    /// let agent =
    ///     BundledArtifact::agent("---\ndescription: Reviews code\n---\nReview carefully.\n");
    /// let installer = ArtifactInstaller::new(ArtifactIdentity::new("reviewer", "1.0.0"));
    /// let plan_for = |platform| {
    ///     installer.plan_for_platform(&agent, Scope::Global, false, Some(platform), &t.ctx())
    /// };
    ///
    /// assert!(plan_for(Platform::Cursor)?.to_string().contains("/.cursor/agents/reviewer.md"));
    ///
    /// // Pi has skills only, so an agent cannot go there.
    /// let refused = plan_for(Platform::Pi).err().map(|error| error.code());
    /// assert_eq!(refused, Some("unsupported-artifact"));
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn plan_for_platform(
        &self,
        bundle: &BundledArtifact,
        scope: Scope,
        force: bool,
        platform: Option<Platform>,
        ctx: &AppContext<'_>,
    ) -> Result<ArtifactInstallPlan> {
        match bundle {
            BundledArtifact::Skill(skill) => {
                SkillInstaller::new(ToolIdentity::new(&self.artifact.name, &self.artifact.version))
                    .plan_for_platform(skill, scope, force, platform, ctx)
                    .map(ArtifactInstallPlan::Skill)
            }
            BundledArtifact::Agent(markdown) => self
                .plan_agent(markdown, scope, force, platform, ctx)
                .map(ArtifactInstallPlan::Agent),
        }
    }

    /// Apply a previously computed plan.
    ///
    /// ```
    /// use cmx_core::artifact_install::{ArtifactIdentity, ArtifactInstaller, BundledArtifact};
    /// use cmx_core::skill_install::Scope;
    /// use cmx_core::test_support::TestContext;
    /// use std::path::Path;
    ///
    /// let t = TestContext::new();
    /// let agent =
    ///     BundledArtifact::agent("---\ndescription: Reviews code\n---\nReview carefully.\n");
    /// let installer = ArtifactInstaller::new(ArtifactIdentity::new("reviewer", "1.0.0"));
    /// let plan = installer.plan(&agent, Scope::Global, false, &t.ctx())?;
    ///
    /// // The plan is only for the artifact that it was made from.
    /// let other = BundledArtifact::agent("Something else.\n");
    /// assert!(installer.apply(&other, &plan, &t.ctx()).is_err());
    /// assert!(t.fs.snapshot_files().is_empty());
    ///
    /// installer.apply(&agent, &plan, &t.ctx())?;
    /// assert!(t.fs.file_exists(Path::new("/home/testuser/.claude/agents/reviewer.md")));
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn apply(
        &self,
        bundle: &BundledArtifact,
        plan: &ArtifactInstallPlan,
        ctx: &AppContext<'_>,
    ) -> anyhow::Result<ArtifactInstallReport> {
        match (bundle, plan) {
            (BundledArtifact::Skill(skill), ArtifactInstallPlan::Skill(plan)) => {
                SkillInstaller::new(ToolIdentity::new(&self.artifact.name, &self.artifact.version))
                    .apply(skill, plan, ctx)
                    .map(ArtifactInstallReport::Skill)
            }
            (BundledArtifact::Agent(markdown), ArtifactInstallPlan::Agent(plan)) => self
                .apply_agent(markdown, plan, ctx)
                .map(ArtifactInstallReport::Agent)
                .map_err(Into::into),
            _ => Err(anyhow::anyhow!("artifact kind does not match install plan")),
        }
    }

    fn plan_agent(
        &self,
        markdown: &str,
        scope: Scope,
        force: bool,
        platform: Option<Platform>,
        ctx: &AppContext<'_>,
    ) -> Result<AgentInstallPlan> {
        let source = frontmatter::reconcile_document_version(markdown, &self.artifact.version);
        let source_checksum = checksum::checksum_bytes(source.as_bytes());
        let install_scope = scope.to_install_scope();
        let platforms =
            targets::resolve_targets(platform, ArtifactKind::Agent, install_scope, ctx)?;
        let cmx_managed = config::managed_platforms(ctx.fs, ctx.paths)?.is_some();
        let mut target_plans = Vec::new();

        for platform in platforms {
            let pv = ctx.paths.with_platform(platform);
            let dest_path = pv.require_installed_artifact_path(
                ArtifactKind::Agent,
                &self.artifact.name,
                install_scope,
            )?;
            let installed = if platform.transforms_agent_to_toml() {
                crate::agent::markdown_to_codex_toml(&source, &self.artifact.name).into_bytes()
            } else {
                source.as_bytes().to_vec()
            };
            let installed_checksum = checksum::checksum_bytes(&installed);
            let lock = lockfile::load(install_scope, ctx.fs, &pv)?;
            let entry = lock.entry(&self.artifact.name, ArtifactKind::Agent);
            let action = if let Some(guarded) = declared_version::guard(
                &dest_path,
                entry.and_then(|entry| entry.version.as_deref()),
                &self.artifact.version,
                force,
                ctx.fs,
            ) {
                guarded
            } else if let Some(entry) = entry {
                decide_agent_action(
                    entry,
                    &self.artifact.version,
                    &installed_checksum,
                    force,
                    &dest_path,
                    ctx,
                )?
            } else {
                TargetAction::Install
            };
            target_plans.push(AgentTargetPlan {
                platform,
                dest_path,
                action,
                installed_bytes: installed,
                installed_checksum,
            });
        }

        Ok(AgentInstallPlan {
            artifact: self.artifact.clone(),
            scope: install_scope,
            source_checksum,
            targets: target_plans,
            force,
            cmx_managed,
        })
    }

    fn apply_agent(
        &self,
        markdown: &str,
        plan: &AgentInstallPlan,
        ctx: &AppContext<'_>,
    ) -> Result<AgentInstallReport> {
        if plan.targets.iter().any(|target| target.action.is_blocked()) {
            return Err(CmxError::VersionGuard {
                tool: self.artifact.name.clone(),
            });
        }
        let source = frontmatter::reconcile_document_version(markdown, &self.artifact.version);
        if checksum::checksum_bytes(source.as_bytes()) != plan.source_checksum {
            return Err(CmxError::Drift {
                tool: self.artifact.name.clone(),
            });
        }

        let installed_at = crate::timestamp::to_rfc3339(ctx.clock.now());
        // Both guards undo their part if any later step fails.
        let locks = lockfile::LockRollback::capture(
            plan.scope,
            plan.targets.iter().map(|target| target.platform),
            ctx.fs,
            ctx.paths,
        );
        let mut copies = Replacements::new(ctx.fs);
        let mut outcomes = Vec::new();
        for target in &plan.targets {
            if target.action.will_write() {
                copies.replace(&target.dest_path, Existing::Keep, |staging| {
                    ctx.fs.write_bytes(staging, &target.installed_bytes)
                })?;
                let pv = ctx.paths.with_platform(target.platform);
                lockfile::mutate(plan.scope, ctx.fs, &pv, |lock| {
                    lock.packages.insert(
                        self.artifact.name.clone(),
                        LockEntry::new(
                            ArtifactKind::Agent,
                            Some(self.artifact.version.clone()),
                            LockSource::new(
                                format!("bundled:{}", self.artifact.name),
                                format!("agents/{}.md", self.artifact.name),
                            ),
                            plan.source_checksum.clone(),
                            target.installed_checksum.clone(),
                            installed_at.clone(),
                        ),
                    );
                })?;
            }
            outcomes.push(AgentTargetOutcome {
                platform: target.platform,
                dest_path: target.dest_path.clone(),
                action: target.action.clone(),
            });
        }

        let source_registered = if plan.cmx_managed {
            let home =
                config::resolve_artifact_home(&config::load_config(ctx.fs, ctx.paths)?, ctx.paths);
            let materialized = home.join("agents").join(format!("{}.md", self.artifact.name));
            copies
                .replace(&materialized, Existing::Keep, |staging| ctx.fs.write(staging, &source))?;
            let source_name = format!("bundled:{}", self.artifact.name);
            config::mutate_sources(ctx.fs, ctx.paths, |sources| -> Result<()> {
                sources.sources.insert(
                    source_name,
                    SourceEntry {
                        source_type: SourceType::Local,
                        path: Some(materialized),
                        url: None,
                        local_clone: None,
                        branch: None,
                        last_updated: Some(installed_at),
                    },
                );
                Ok(())
            })?;
            true
        } else {
            false
        };
        locks.keep();
        copies.commit();

        Ok(AgentInstallReport {
            artifact: self.artifact.clone(),
            targets: outcomes,
            source_registered,
        })
    }
}

fn decide_agent_action(
    entry: &LockEntry,
    bundled_version: &str,
    installed_checksum: &str,
    force: bool,
    dest: &std::path::Path,
    ctx: &AppContext<'_>,
) -> Result<TargetAction> {
    let comparison = match entry.version.as_deref() {
        None => Ordering::Less,
        Some(installed) => {
            match (semver::Version::parse(installed), semver::Version::parse(bundled_version)) {
                (Ok(a), Ok(b)) => a.cmp(&b),
                _ if installed == bundled_version => Ordering::Equal,
                _ => Ordering::Less,
            }
        }
    };
    match comparison {
        Ordering::Less => Ok(TargetAction::Update {
            from: entry.version.clone(),
        }),
        Ordering::Greater if force => Ok(TargetAction::Downgrade {
            from: entry.version.clone().unwrap_or_else(|| "unknown".to_string()),
        }),
        Ordering::Greater => Ok(TargetAction::RefuseNewer {
            installed: entry.version.clone().unwrap_or_else(|| "unknown".to_string()),
        }),
        Ordering::Equal if !ctx.fs.exists(dest) => Ok(TargetAction::Install),
        Ordering::Equal => {
            let current = checksum::checksum_file(dest, ctx.fs)?;
            if current == installed_checksum {
                Ok(TargetAction::Skip)
            } else if force {
                Ok(TargetAction::Update {
                    from: entry.version.clone(),
                })
            } else {
                Ok(TargetAction::DriftedSkip {
                    installed: entry.version.clone().unwrap_or_else(|| "unknown".to_string()),
                })
            }
        }
    }
}

impl std::fmt::Display for ArtifactInstallPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Skill(plan) => plan.fmt(f),
            Self::Agent(plan) => {
                writeln!(f, "Install plan for {} v{}", plan.artifact.name, plan.artifact.version)?;
                for target in &plan.targets {
                    writeln!(
                        f,
                        "  {} → {} ({})",
                        target.platform,
                        target.dest_path.display(),
                        action_label(&target.action)
                    )?;
                }
                Ok(())
            }
        }
    }
}

impl std::fmt::Display for ArtifactInstallReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Skill(report) => report.fmt(f),
            Self::Agent(report) => {
                writeln!(f, "Installed {} v{}", report.artifact.name, report.artifact.version)?;
                for target in &report.targets {
                    writeln!(
                        f,
                        "  {} → {} ({})",
                        target.platform,
                        target.dest_path.display(),
                        action_label(&target.action)
                    )?;
                }
                Ok(())
            }
        }
    }
}

fn action_label(action: &TargetAction) -> String {
    match action {
        TargetAction::Install => "install".to_string(),
        TargetAction::Update { from } => format!("update from {}", from.as_deref().unwrap_or("?")),
        TargetAction::Skip => "skip (up to date)".to_string(),
        TargetAction::DriftedSkip { installed } => format!("skip (drifted from {installed})"),
        TargetAction::RefuseNewer { installed } => {
            format!("refuse (installed {installed} is newer)")
        }
        TargetAction::Downgrade { from } => format!("downgrade from {from}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::gateway::Filesystem;
    use crate::platform::Platform;
    use crate::test_support::{TestContext, make_lock_entry_versioned, save_lock_with_entry};
    use crate::types::{CmxConfig, InstallScope};

    #[test]
    fn agent_plan_and_apply_write_markdown_and_lock() {
        let t = TestContext::new();
        let ctx = t.ctx();
        let bundle =
            BundledArtifact::agent("---\nname: helper\ndescription: Helps\n---\nBe helpful.\n");
        let installer = ArtifactInstaller::new(ArtifactIdentity::new("helper", "1.0.0"));
        let plan = installer.plan(&bundle, Scope::Global, false, &ctx).unwrap();
        installer.apply(&bundle, &plan, &ctx).unwrap();
        let path = t
            .paths
            .require_installed_artifact_path(ArtifactKind::Agent, "helper", InstallScope::Global)
            .unwrap();
        assert!(t.fs.file_exists(&path));
        assert!(
            lockfile::load(InstallScope::Global, &t.fs, &t.paths)
                .unwrap()
                .packages
                .contains_key("helper")
        );
    }

    #[test]
    fn codex_agent_target_writes_toml() {
        let t = TestContext::new();
        config::save_config(
            &CmxConfig {
                platforms: vec![Platform::Codex],
                ..Default::default()
            },
            &t.fs,
            &t.paths,
        )
        .unwrap();
        let ctx = t.ctx();
        let bundle =
            BundledArtifact::agent("---\nname: helper\ndescription: Helps\n---\nBe helpful.\n");
        let installer = ArtifactInstaller::new(ArtifactIdentity::new("helper", "1.0.0"));
        let plan = installer.plan(&bundle, Scope::Global, false, &ctx).unwrap();
        installer.apply(&bundle, &plan, &ctx).unwrap();

        let codex = t.paths.with_platform(Platform::Codex);
        let path = codex
            .require_installed_artifact_path(ArtifactKind::Agent, "helper", InstallScope::Global)
            .unwrap();
        let contents = t.fs.read_to_string(&path).unwrap();
        assert!(path.ends_with("helper.toml"));
        assert!(contents.contains("developer_instructions = \"Be helpful.\""));
    }

    #[test]
    fn the_entry_of_the_other_kind_with_the_same_name_does_not_decide() {
        let markdown = "---\nname: helper\ndescription: Helps\n---\nBe helpful.\n";
        for (bundle, other) in [
            (BundledArtifact::agent(markdown), BundledArtifact::skill_md(markdown)),
            (BundledArtifact::skill_md(markdown), BundledArtifact::agent(markdown)),
        ] {
            let t = TestContext::new();
            let newer = ArtifactInstaller::new(ArtifactIdentity::new("helper", "5.0.0"));
            let plan = newer.plan(&other, Scope::Global, false, &t.ctx()).unwrap();
            newer.apply(&other, &plan, &t.ctx()).unwrap();

            let plan = ArtifactInstaller::new(ArtifactIdentity::new("helper", "1.0.0"))
                .plan(&bundle, Scope::Global, false, &t.ctx())
                .unwrap();
            let action = match &plan {
                ArtifactInstallPlan::Agent(plan) => &plan.targets[0].action,
                ArtifactInstallPlan::Skill(plan) => &plan.targets[0].action,
            };
            assert!(matches!(action, TargetAction::Install), "{action:?}");
        }
    }

    #[test]
    fn explicit_codex_preserves_preview_drift_and_version_guards() {
        for kind in [ArtifactKind::Agent, ArtifactKind::Skill] {
            let t = TestContext::new();
            config::save_config(
                &CmxConfig {
                    platforms: vec![Platform::Claude],
                    ..Default::default()
                },
                &t.fs,
                &t.paths,
            )
            .unwrap();
            let bundle = if kind == ArtifactKind::Agent {
                BundledArtifact::agent("---\nname: helper\ndescription: Helps\n---\nBe helpful.\n")
            } else {
                BundledArtifact::skill_md("---\nname: helper\ndescription: Helps\n---\n# Helper\n")
            };
            let newer = ArtifactInstaller::new(ArtifactIdentity::new("helper", "2.0.0"));
            let first = newer
                .plan_for_platform(&bundle, Scope::Global, false, Some(Platform::Codex), &t.ctx())
                .unwrap();
            let codex = t.paths.with_platform(Platform::Codex);
            let dest = codex
                .require_installed_artifact_path(kind, "helper", InstallScope::Global)
                .unwrap();
            assert!(!t.fs.exists(&dest));
            let changed = if kind == ArtifactKind::Agent {
                BundledArtifact::agent("---\nname: helper\ndescription: Helps\n---\nChanged.\n")
            } else {
                BundledArtifact::skill_md("---\nname: helper\ndescription: Helps\n---\n# Changed\n")
            };
            let err = newer.apply(&changed, &first, &t.ctx()).err().unwrap();
            assert!(
                matches!(err.downcast_ref(), Some(CmxError::Drift { tool }) if tool == "helper"),
                "expected Drift for a {kind} changed since plan(), got {err:?}"
            );
            assert!(!t.fs.exists(&dest));
            newer.apply(&bundle, &first, &t.ctx()).unwrap();
            let current = newer
                .plan_for_platform(&bundle, Scope::Global, false, Some(Platform::Codex), &t.ctx())
                .unwrap();
            match &current {
                ArtifactInstallPlan::Agent(plan) => {
                    assert!(matches!(plan.targets[0].action, TargetAction::Skip));
                }
                ArtifactInstallPlan::Skill(plan) => {
                    assert!(matches!(plan.targets[0].action, TargetAction::Skip));
                }
            }
            let older = ArtifactInstaller::new(ArtifactIdentity::new("helper", "1.0.0"));
            let blocked = older
                .plan_for_platform(&bundle, Scope::Global, false, Some(Platform::Codex), &t.ctx())
                .unwrap();
            assert!(blocked.is_blocked());
            let err = older.apply(&bundle, &blocked, &t.ctx()).err().unwrap();
            assert!(
                matches!(err.downcast_ref(), Some(CmxError::VersionGuard { tool }) if tool == "helper"),
                "expected VersionGuard for a {kind} downgrade, got {err:?}"
            );
            let file = if kind == ArtifactKind::Agent {
                dest
            } else {
                dest.join("SKILL.md")
            };
            t.fs.write(&file, "edited locally").unwrap();
            let drifted = newer
                .plan_for_platform(&bundle, Scope::Global, false, Some(Platform::Codex), &t.ctx())
                .unwrap();
            match &drifted {
                ArtifactInstallPlan::Agent(plan) => {
                    assert!(matches!(plan.targets[0].action, TargetAction::DriftedSkip { .. }));
                }
                ArtifactInstallPlan::Skill(plan) => {
                    assert!(matches!(plan.targets[0].action, TargetAction::DriftedSkip { .. }));
                }
            }
            newer.apply(&bundle, &drifted, &t.ctx()).unwrap();
            assert_eq!(t.fs.read_to_string(&file).unwrap(), "edited locally");
        }
    }

    #[test]
    fn agent_file_that_declares_a_newer_version_is_guarded_on_every_platform() {
        let markdown = "---\nname: helper\ndescription: Helps\n---\nBe helpful.\n";
        let bundle = BundledArtifact::agent(markdown);
        let installer = ArtifactInstaller::new(ArtifactIdentity::new("helper", "2.0.0"));
        for platform in [Platform::Claude, Platform::Codex] {
            for locked in [None, Some("1.0.0")] {
                for (declared, force, expected) in [
                    ("3.0.0", false, "refuse (installed 3.0.0 is newer)"),
                    ("3.0.0", true, "downgrade from 3.0.0"),
                    (
                        "1.5.0",
                        false,
                        if locked.is_some() {
                            "update from 1.0.0"
                        } else {
                            "install"
                        },
                    ),
                ] {
                    let t = TestContext::new();
                    let paths = t.paths.with_platform(platform);
                    let dest = paths
                        .require_installed_artifact_path(
                            ArtifactKind::Agent,
                            "helper",
                            InstallScope::Global,
                        )
                        .unwrap();
                    let source = frontmatter::reconcile_document_version(markdown, declared);
                    let on_disk = if platform == Platform::Codex {
                        crate::agent::markdown_to_codex_toml(&source, "helper")
                    } else {
                        source
                    };
                    t.fs.add_file(&dest, on_disk.as_str());
                    if let Some(version) = locked {
                        let entry = make_lock_entry_versioned(
                            ArtifactKind::Agent,
                            version,
                            "bundled:helper",
                            "agents/helper.md",
                        );
                        save_lock_with_entry(&t.fs, &paths, "helper", entry, InstallScope::Global);
                    }

                    let plan = installer
                        .plan_for_platform(&bundle, Scope::Global, force, Some(platform), &t.ctx())
                        .unwrap();
                    let ArtifactInstallPlan::Agent(agent_plan) = &plan else {
                        unreachable!("an agent bundle gives an agent plan")
                    };
                    assert_eq!(
                        action_label(&agent_plan.targets[0].action),
                        expected,
                        "{platform}, lock {locked:?}, file {declared}"
                    );
                    let applied = installer.apply(&bundle, &plan, &t.ctx());
                    assert_eq!(applied.is_err(), plan.is_blocked());
                    if plan.is_blocked() {
                        assert_eq!(t.fs.read_to_string(&dest).unwrap(), on_disk);
                    }
                }
            }
        }
    }

    #[test]
    fn failed_agent_apply_leaves_every_platform_as_it_was() {
        let t = TestContext::new();
        config::save_config(
            &CmxConfig {
                platforms: vec![Platform::Claude, Platform::Codex],
                ..Default::default()
            },
            &t.fs,
            &t.paths,
        )
        .unwrap();
        let ctx = t.ctx();
        let first = BundledArtifact::agent("---\nname: helper\ndescription: Helps\n---\nOne.\n");
        let installer = ArtifactInstaller::new(ArtifactIdentity::new("helper", "1.0.0"));
        let plan = installer.plan(&first, Scope::Global, false, &ctx).unwrap();
        installer.apply(&first, &plan, &ctx).unwrap();
        let before = t.fs.snapshot_files();

        let second = BundledArtifact::agent("---\nname: helper\ndescription: Helps\n---\nTwo.\n");
        let installer = ArtifactInstaller::new(ArtifactIdentity::new("helper", "2.0.0"));
        let plan = installer.plan(&second, Scope::Global, false, &ctx).unwrap();
        let codex_lock = t.paths.with_platform(Platform::Codex).lock_path(InstallScope::Global);
        t.fs.set_fail_on_write(crate::json_file::tmp_path(&codex_lock));
        let err = installer.apply(&second, &plan, &ctx).err().expect("the lock write fails");
        assert!(err.to_string().contains("injected write failure"), "unexpected: {err}");

        assert_eq!(t.fs.snapshot_files(), before);
    }
}
