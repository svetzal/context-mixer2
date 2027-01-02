use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::platform::Platform;
use crate::skill_fs::SkillFile;
use crate::types::InstallScope;

// ---------------------------------------------------------------------------
// Public API types
// ---------------------------------------------------------------------------

/// Identity of the embedding tool — name and semver version string.
#[derive(Debug, Clone)]
pub struct ToolIdentity {
    /// The embedding tool's name (used to derive the artifact name).
    pub name: String,
    /// The tool's own semver version — stamped into the installed `SKILL.md`'s
    /// `metadata.version` and recorded in the lock entry.
    pub version: String,
}

impl ToolIdentity {
    /// Construct a tool identity from a name and version string.
    ///
    /// ```
    /// use cmx_core::gateway::Filesystem;
    /// use cmx_core::skill_install::{BundledSkill, Scope, SkillInstaller, ToolIdentity};
    /// use cmx_core::test_support::TestContext;
    /// use std::path::Path;
    ///
    /// let t = TestContext::new();
    /// let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
    /// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.2.0"));
    /// let plan = installer.plan(&skill, Scope::Global, false, &t.ctx())?;
    /// installer.apply(&skill, &plan, &t.ctx())?;
    ///
    /// // The version is said here only, and is written into the installed file.
    /// let installed = Path::new("/home/testuser/.claude/skills/mytool/SKILL.md");
    /// assert!(t.fs.read_to_string(installed)?.contains("version: \"1.2.0\""));
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
        }
    }
}

/// A skill bundled inside a tool binary (via `include_str!` or similar).
pub struct BundledSkill {
    /// The skill's files, each with a path relative to the skill's root directory.
    pub files: Vec<SkillFile>,
}

impl BundledSkill {
    /// Construct from a list of files (e.g. assembled by the embedding tool from
    /// `include_str!` or `include_bytes!` calls).
    ///
    /// ```
    /// use cmx_core::skill_fs::SkillFile;
    /// use cmx_core::skill_install::{BundledSkill, Scope, SkillInstaller, ToolIdentity};
    /// use cmx_core::test_support::TestContext;
    /// use std::path::Path;
    ///
    /// // In your own tool, use `include_str!` for the contents.
    /// let skill = BundledSkill::from_files(vec![
    ///     SkillFile::text("SKILL.md", "---\nname: mytool\n---\n# How to use mytool\n"),
    ///     SkillFile::text("references/workflows.md", "# Workflows\n"),
    /// ]);
    ///
    /// let t = TestContext::new();
    /// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.2.0"));
    /// let plan = installer.plan(&skill, Scope::Global, false, &t.ctx())?;
    /// let second = &plan.targets[0].files[1].dest_path;
    /// assert!(second.ends_with(Path::new("skills/mytool/references/workflows.md")));
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn from_files(files: Vec<SkillFile>) -> Self {
        Self { files }
    }

    /// Convenience constructor for the common single-`SKILL.md` case.
    ///
    /// Builds a bundle containing exactly one file at path `SKILL.md` with the
    /// given content. Use `from_files` when the skill includes additional files.
    ///
    /// ```
    /// use cmx_core::skill_install::BundledSkill;
    /// use std::path::Path;
    ///
    /// // In your own tool: `BundledSkill::single_md(include_str!("../skill/SKILL.md"))`.
    /// let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
    /// assert_eq!(skill.files.len(), 1);
    /// assert_eq!(skill.files[0].rel_path, Path::new("SKILL.md"));
    /// ```
    pub fn single_md(content: &str) -> Self {
        Self {
            files: vec![SkillFile {
                rel_path: PathBuf::from("SKILL.md"),
                bytes: content.as_bytes().to_vec(),
            }],
        }
    }

    /// Returns `true` when the bundle contains a `SKILL.md` at the root level
    /// (i.e. `rel_path == "SKILL.md"`).
    ///
    /// ```
    /// use cmx_core::skill_fs::SkillFile;
    /// use cmx_core::skill_install::BundledSkill;
    ///
    /// // The path of a file starts at the directory of the skill, not above it.
    /// let skill =
    ///     BundledSkill::from_files(vec![SkillFile::text("mytool/SKILL.md", "# mytool\n")]);
    /// assert!(!skill.has_skill_md());
    ///
    /// let skill = BundledSkill::from_files(vec![SkillFile::text("SKILL.md", "# mytool\n")]);
    /// assert!(skill.has_skill_md());
    /// ```
    pub fn has_skill_md(&self) -> bool {
        self.files.iter().any(|f| f.rel_path.as_os_str() == "SKILL.md")
    }
}

/// Installation scope — global (user-wide) or local (project-scoped).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Scope {
    /// User-wide install, anchored at the OS home directory.
    #[default]
    Global,
    /// Project-scoped install, anchored at the current project directory.
    Local,
}

impl Scope {
    /// Convert to the crate-wide [`InstallScope`] used by path resolution and lock files.
    ///
    /// ```
    /// use cmx_core::lockfile;
    /// use cmx_core::skill_install::Scope;
    /// use cmx_core::test_support::TestContext;
    ///
    /// // The installers take a `Scope`. The other modules take an `InstallScope`.
    /// let t = TestContext::new();
    /// let lock = lockfile::load(Scope::Local.to_install_scope(), &t.fs, &t.paths)?;
    /// assert!(lock.packages.is_empty());
    /// assert_eq!(Scope::Local.to_install_scope().label(), "local");
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn to_install_scope(self) -> InstallScope {
        match self {
            Scope::Global => InstallScope::Global,
            Scope::Local => InstallScope::Local,
        }
    }
}

// ---------------------------------------------------------------------------
// Plan types
// ---------------------------------------------------------------------------

/// The action to take for a single target platform during an install.
///
/// # Non-exhaustive
///
/// This enum is `#[non_exhaustive]`: new action variants may be added in
/// future minor releases. Embedders should render actions via the `Display`
/// impl on `Report`/`InstallPlan` or match on specific variants they care
/// about with a catch-all `_` arm. The `will_write()` and `is_blocked()`
/// helpers cover the two common branching points without requiring exhaustive
/// matching.
#[non_exhaustive]
#[derive(Debug, Clone)]
pub enum TargetAction {
    /// First-time install (no existing copy).
    Install,
    /// Overwrite an older installed version.
    Update {
        /// The previously installed version string (if known).
        from: Option<String>,
    },
    /// Already installed at the same version and checksum — nothing to do.
    Skip,
    /// Same version but the on-disk content differs from the bundled content,
    /// and `force` was not requested.
    DriftedSkip {
        /// The installed version whose content diverged from the bundle.
        installed: String,
    },
    /// The installed version is newer than the bundled version, and `force` was
    /// not requested.
    RefuseNewer {
        /// The installed version that is newer than the bundled one.
        installed: String,
    },
    /// The installed version is newer, but `force` was requested — downgrade.
    Downgrade {
        /// The installed version being downgraded from.
        from: String,
    },
}

impl TargetAction {
    /// Whether this action will write files to disk.
    ///
    /// ```
    /// use cmx_core::skill_install::TargetAction;
    ///
    /// assert!(TargetAction::Install.will_write());
    /// assert!(
    ///     TargetAction::Downgrade {
    ///         from: "2.0.0".to_string()
    ///     }
    ///     .will_write()
    /// );
    ///
    /// // Edits of the user are kept, so nothing is written.
    /// assert!(
    ///     !TargetAction::DriftedSkip {
    ///         installed: "1.0.0".to_string()
    ///     }
    ///     .will_write()
    /// );
    /// ```
    pub fn will_write(&self) -> bool {
        matches!(self, Self::Install | Self::Update { .. } | Self::Downgrade { .. })
    }

    /// Whether this action blocks the install from proceeding.
    ///
    /// ```
    /// use cmx_core::skill_install::TargetAction;
    ///
    /// let refused = TargetAction::RefuseNewer {
    ///     installed: "2.0.0".to_string(),
    /// };
    /// assert!(refused.is_blocked());
    ///
    /// // A target with nothing to do does not stop the others.
    /// assert!(!TargetAction::Skip.is_blocked());
    /// ```
    pub fn is_blocked(&self) -> bool {
        matches!(self, Self::RefuseNewer { .. })
    }
}

/// A single file to be written, with its relative and absolute destination paths.
#[derive(Debug, Clone)]
pub struct PlannedFile {
    /// Relative path within the skill directory (e.g. `SKILL.md`).
    pub rel_path: PathBuf,
    /// Absolute (or scope-relative) destination path on disk.
    pub dest_path: PathBuf,
}

/// The plan for a single target platform.
#[derive(Debug)]
pub struct TargetPlan {
    /// The target platform this plan applies to.
    pub platform: Platform,
    /// The install scope (global or local).
    pub scope: InstallScope,
    /// The destination directory the skill would be written into.
    pub dest_dir: PathBuf,
    /// The files that would be written, relative and absolute.
    pub files: Vec<PlannedFile>,
    /// The version-guard decision for this platform.
    pub action: TargetAction,
    /// Whether cmx had an explicit managed platform set when the plan was made.
    /// `apply` reads the config again to decide whether to register the source.
    pub cmx_managed: bool,
    /// The platforms to name for the copy in `dest_dir`: this plan's targets that
    /// read it, and the others that read it and were seen on this machine (see
    /// [`crate::sharing::seen_platforms`]).
    pub named_platforms: Vec<Platform>,
}

/// The full installation plan — computed from source metadata, with no writes.
#[derive(Debug)]
pub struct InstallPlan {
    /// The identity of the tool this plan installs the skill for.
    pub tool: ToolIdentity,
    /// The install scope (global or local).
    pub scope: InstallScope,
    /// The checksum of the bundle at plan time, checked again at `apply` time
    /// (the plan/apply parity guard).
    pub source_checksum: String,
    /// Whether there was a trace of cmx on this machine (config or non-empty lock
    /// exists) when the plan was made. `apply` does not use it.
    pub cmx_present: bool,
    /// Whether `force` was requested, allowing `RefuseNewer` targets to downgrade.
    pub force: bool,
    /// The per-platform plans that make up this install.
    pub targets: Vec<TargetPlan>,
}

impl InstallPlan {
    /// Returns `true` if any target action is blocked (e.g. `RefuseNewer`).
    ///
    /// ```
    /// use cmx_core::skill_install::{BundledSkill, Scope, SkillInstaller, ToolIdentity};
    /// use cmx_core::test_support::{TestContext, install_skill_on_disk, versioned_skill_content};
    /// use cmx_core::types::InstallScope;
    ///
    /// let t = TestContext::new();
    /// let newer = versioned_skill_content("How to use mytool", "2.0.0");
    /// install_skill_on_disk(&t.fs, &t.paths, "mytool", &newer, InstallScope::Global);
    ///
    /// let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
    /// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.2.0"));
    ///
    /// // Ask before `apply`, which refuses a blocked plan.
    /// let plan = installer.plan(&skill, Scope::Global, false, &t.ctx())?;
    /// assert!(plan.is_blocked());
    ///
    /// let force = true;
    /// assert!(!installer.plan(&skill, Scope::Global, force, &t.ctx())?.is_blocked());
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn is_blocked(&self) -> bool {
        self.targets.iter().any(|t| t.action.is_blocked())
    }

    /// The number of targets that will write files to disk.
    ///
    /// ```
    /// use cmx_core::skill_install::{BundledSkill, Scope, SkillInstaller, ToolIdentity};
    /// use cmx_core::test_support::TestContext;
    ///
    /// let t = TestContext::new();
    /// let ctx = t.ctx();
    /// let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
    /// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.2.0"));
    /// let plan = installer.plan(&skill, Scope::Global, false, &ctx)?;
    /// assert_eq!(plan.write_count(), 1);
    /// installer.apply(&skill, &plan, &ctx)?;
    ///
    /// // Zero means that you can say "up to date" and stop.
    /// assert_eq!(installer.plan(&skill, Scope::Global, false, &ctx)?.write_count(), 0);
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn write_count(&self) -> usize {
        self.targets.iter().filter(|t| t.action.will_write()).count()
    }

    /// One target for each copy on disk. Platforms that share a directory have
    /// one plan each but read one copy; use this to show or count copies.
    ///
    /// ```
    /// use cmx_core::config::save_config;
    /// use cmx_core::platform::Platform;
    /// use cmx_core::skill_install::{BundledSkill, Scope, SkillInstaller, ToolIdentity};
    /// use cmx_core::test_support::TestContext;
    /// use cmx_core::types::CmxConfig;
    ///
    /// let t = TestContext::new();
    /// let config = CmxConfig {
    ///     platforms: vec![Platform::Claude, Platform::Codex, Platform::Pi],
    ///     ..CmxConfig::default()
    /// };
    /// save_config(&config, &t.fs, &t.paths)?;
    ///
    /// let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
    /// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.2.0"));
    /// let plan = installer.plan(&skill, Scope::Global, false, &t.ctx())?;
    ///
    /// // Codex and Pi read one directory.
    /// assert_eq!(plan.targets.len(), 3);
    /// assert_eq!(plan.copies().len(), 2);
    /// assert_eq!(plan.copies()[1].named_platforms, [Platform::Codex, Platform::Pi]);
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn copies(&self) -> Vec<&TargetPlan> {
        one_per_copy(&self.targets, |target| (&target.dest_dir, &target.action))
    }
}

// ---------------------------------------------------------------------------
// Apply result types
// ---------------------------------------------------------------------------

/// The outcome for a single target platform after `apply`.
///
/// Both written and skipped targets appear in `Report::targets`; the `action`
/// field distinguishes them. Use `Report::applied()` / `Report::skipped()` for
/// filtered views.
#[derive(Debug)]
pub struct TargetOutcome {
    /// The target platform this outcome applies to.
    pub platform: Platform,
    /// The destination directory the skill was (or would have been) written into.
    pub dest_dir: PathBuf,
    /// The version-guard decision that was carried out.
    pub action: TargetAction,
    /// Number of files written to disk (0 for skipped targets).
    pub files_written: usize,
    /// Checksum recorded in the lock file. `Some` for written targets, `None`
    /// for skipped targets (no lock entry was touched).
    pub installed_checksum: Option<String>,
    /// Concrete target files whose local changes were discarded by `--force`.
    pub discarded_paths: Vec<PathBuf>,
    /// The platforms to name for this copy (see [`TargetPlan::named_platforms`]).
    pub named_platforms: Vec<Platform>,
}

/// The full report returned by [`crate::skill_install::SkillInstaller::apply`].
///
/// All targets — both written and skipped — are captured in `targets` so that
/// skipped targets retain their `dest_dir` and the `action` discriminant
/// distinguishes an ordinary up-to-date skip from a `DriftedSkip` (local edits
/// preserved). Use the `applied()` and `skipped()` iterators for filtered views.
#[derive(Debug)]
pub struct Report {
    /// The identity of the tool this report covers.
    pub tool: ToolIdentity,
    /// The install scope (global or local).
    pub scope: InstallScope,
    /// Every platform that was considered, written or not.
    pub targets: Vec<TargetOutcome>,
    /// Whether a source entry was registered in sources.json.
    pub source_registered: bool,
}

impl Report {
    /// Targets where files were written to disk (Install / Update / Downgrade).
    ///
    /// ```
    /// use cmx_core::skill_install::{BundledSkill, Scope, SkillInstaller, ToolIdentity};
    /// use cmx_core::test_support::TestContext;
    ///
    /// let t = TestContext::new();
    /// let ctx = t.ctx();
    /// let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
    /// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.2.0"));
    /// let plan = installer.plan(&skill, Scope::Global, false, &ctx)?;
    /// let report = installer.apply(&skill, &plan, &ctx)?;
    ///
    /// let lines: Vec<String> = report
    ///     .applied()
    ///     .map(|done| format!("{}: {} file(s)", done.platform, done.files_written))
    ///     .collect();
    /// assert_eq!(lines, ["claude: 1 file(s)"]);
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn applied(&self) -> impl Iterator<Item = &TargetOutcome> {
        self.targets.iter().filter(|o| o.action.will_write())
    }

    /// Targets where no files were written (`Skip` / `DriftedSkip` / `RefuseNewer`).
    ///
    /// ```
    /// use cmx_core::skill_install::{
    ///     BundledSkill, Scope, SkillInstaller, TargetAction, ToolIdentity,
    /// };
    /// use cmx_core::test_support::TestContext;
    ///
    /// let t = TestContext::new();
    /// let ctx = t.ctx();
    /// let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
    /// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.2.0"));
    /// let install =
    ///     || installer.apply(&skill, &installer.plan(&skill, Scope::Global, false, &ctx)?, &ctx);
    /// assert_eq!(install()?.skipped().count(), 0);
    ///
    /// // Tell a user who edited the skill that a new install kept those edits.
    /// t.fs.add_file("/home/testuser/.claude/skills/mytool/SKILL.md", "My own words.\n");
    /// let report = install()?;
    /// let kept = report.skipped().next().expect("the edited copy was not written");
    /// assert!(matches!(kept.action, TargetAction::DriftedSkip { .. }));
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn skipped(&self) -> impl Iterator<Item = &TargetOutcome> {
        self.targets.iter().filter(|o| !o.action.will_write())
    }

    /// One outcome for each copy on disk (see [`InstallPlan::copies`]).
    ///
    /// ```
    /// use cmx_core::config::save_config;
    /// use cmx_core::platform::Platform;
    /// use cmx_core::skill_install::{BundledSkill, Scope, SkillInstaller, ToolIdentity};
    /// use cmx_core::test_support::TestContext;
    /// use cmx_core::types::CmxConfig;
    /// use std::path::Path;
    ///
    /// let t = TestContext::new();
    /// let ctx = t.ctx();
    /// let config = CmxConfig {
    ///     platforms: vec![Platform::Codex, Platform::Pi],
    ///     ..CmxConfig::default()
    /// };
    /// save_config(&config, &t.fs, &t.paths)?;
    ///
    /// let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
    /// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.2.0"));
    /// let plan = installer.plan(&skill, Scope::Global, false, &ctx)?;
    /// let report = installer.apply(&skill, &plan, &ctx)?;
    ///
    /// // Both platforms have an outcome, and there is one copy on disk.
    /// assert_eq!(report.targets.len(), 2);
    /// assert_eq!(report.copies().len(), 1);
    /// assert_eq!(report.copies()[0].dest_dir, Path::new("/home/testuser/.agents/skills/mytool"));
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn copies(&self) -> Vec<&TargetOutcome> {
        one_per_copy(&self.targets, |target| (&target.dest_dir, &target.action))
    }
}

/// The target that speaks for each distinct directory, in target order.
///
/// Targets that share a directory can differ in their action, because one of them
/// may only need its lock entry written. The action that says most about the copy
/// wins: a refusal, then a write, then kept local edits.
fn one_per_copy<T>(targets: &[T], describe: impl Fn(&T) -> (&PathBuf, &TargetAction)) -> Vec<&T> {
    let weight = |action: &TargetAction| match action {
        TargetAction::RefuseNewer { .. } => 3,
        TargetAction::Install | TargetAction::Update { .. } | TargetAction::Downgrade { .. } => 2,
        TargetAction::DriftedSkip { .. } => 1,
        TargetAction::Skip => 0,
    };
    let mut copies: Vec<&T> = Vec::new();
    for target in targets {
        let (dir, action) = describe(target);
        match copies.iter_mut().find(|kept| describe(kept).0 == dir) {
            None => copies.push(target),
            Some(kept) if weight(action) > weight(describe(kept).1) => *kept = target,
            Some(_) => {}
        }
    }
    copies
}

/// Internal helper: tracks which dirs need writing and which of them are
/// replaced whole instead of written over.
pub(in crate::skill_install) struct PreparedWrites {
    pub(in crate::skill_install) dirs_to_write: BTreeSet<PathBuf>,
    pub(in crate::skill_install) dirs_to_replace: BTreeSet<PathBuf>,
    pub(in crate::skill_install) discarded_paths_by_dir: BTreeMap<PathBuf, Vec<PathBuf>>,
}

// ---------------------------------------------------------------------------
// Status types
// ---------------------------------------------------------------------------

/// Status of a skill on a single platform.
#[derive(Debug)]
pub struct TargetStatus {
    /// The platform this status applies to.
    pub platform: Platform,
    /// Whether the skill is installed for this platform.
    pub installed: bool,
    /// The version in the lock entry, if any. `plan` also reads the version the
    /// installed file declares, so it can refuse a copy newer than this one.
    pub installed_version: Option<String>,
    /// Whether the installed content diverges from what the lock entry's
    /// checksum expects.
    pub drifted: bool,
    /// Whether a lock entry records the skill for this platform: its own, or that
    /// of a platform reading the same directory.
    pub tracked: bool,
}

/// Status of a skill across all relevant platforms.
#[derive(Debug)]
pub struct Status {
    /// The tool (artifact) name this status is for.
    pub tool_name: String,
    /// The install scope (global or local) this status was queried for.
    pub scope: InstallScope,
    /// Per-platform status.
    pub targets: Vec<TargetStatus>,
}

// ---------------------------------------------------------------------------
// Remove result types
// ---------------------------------------------------------------------------

/// The result of removing a skill.
#[derive(Debug)]
pub struct RemoveReport {
    /// The tool (artifact) name that was removed.
    pub tool_name: String,
    /// The install scope (global or local) the removal was performed for.
    pub scope: InstallScope,
    /// The distinct directories that were deleted from disk.
    pub removed_dirs: Vec<PathBuf>,
    /// The platforms whose lock entry for this artifact was cleared.
    pub platforms_cleared: Vec<Platform>,
    /// The platforms to name as no longer having the skill: those whose lock entry
    /// was cleared, and those that read a deleted copy and were seen on this
    /// machine.
    pub removed_for: Vec<Platform>,
    /// Whether the `bundled:<name>` source (and its materialized home copy) was
    /// unregistered.
    pub source_unregistered: bool,
    /// Whether the skill was found on disk before removal.
    pub was_on_disk: bool,
    /// Whether the skill had at least one lock entry before removal.
    pub was_tracked: bool,
}
