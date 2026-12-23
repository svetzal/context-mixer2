//! `cmx diff` orchestration: entry point, gather loop, source lookup,
//! copy-focus selection; public result types (`DiffOutput`, `CopyStatus`,
//! `FileStatus`, `FileChange`, `Reconciliation`, `FocusedComparison`).

use crate::error::{CliError, Result};
use std::path::{Path, PathBuf};

use crate::checksum;
use crate::config;
use crate::context::AppContext;
use crate::gateway::Filesystem;
use crate::platform::Platform;
use crate::source_iter;
use crate::types::ArtifactKind;

#[cfg(feature = "llm")]
mod analyze;
mod discovery;
mod reconcile;
mod structural;

use crate::platform_copies::{nameable, representative_platform};
use discovery::{CopyEval, discover_copies, evaluate_copies};
use reconcile::{CopyRecord, focus_record, reconciliations, untracked_reconciliation};
pub(crate) use structural::file_changes_between;

// ---------------------------------------------------------------------------
// Result types (public surface — unchanged from before)
// ---------------------------------------------------------------------------

/// Full result of comparing an artifact's installed copy (or copies) against
/// its source, ready for display.
#[derive(Debug)]
pub struct DiffOutput {
    /// Name of the artifact being compared.
    pub artifact_name: String,
    /// Whether the artifact is an agent or a skill.
    pub kind: ArtifactKind,
    /// `true` when every installed copy matches the source — nothing to diff.
    pub is_up_to_date: bool,
    /// Where the installed copy lives (the side `+` lines come from).
    pub installed_path: PathBuf,
    /// The version recorded for the installed (focused) copy, if tracked.
    pub installed_version: Option<String>,
    /// `true` when the installed copy was edited after install (its bytes no
    /// longer match the lock's recorded checksum).
    pub installed_locally_edited: bool,
    /// Where the source copy lives (the side `−` lines come from).
    pub source_path: PathBuf,
    /// The version declared by the source artifact, if any.
    pub source_version: Option<String>,
    /// Name of the source the artifact was found in (e.g. `home`, a git source).
    pub source_name: String,
    /// Per-file summary of what differs, so the direction of each change is
    /// legible without reading the whole diff.
    pub file_changes: Vec<FileChange>,
    /// The full unified line-by-line diff text, when computed.
    pub diff_text: Option<String>,
    /// LLM-generated prose summary of the diff, when the `llm` feature produced one.
    pub analysis: Option<String>,
    /// A one-line note shown in place of `analysis` when the LLM summary is
    /// unavailable (gateway not configured, LLM error, or a lean build without
    /// the `llm` feature). Mutually exclusive with `analysis`.
    pub analysis_note: Option<String>,
    /// The reconciliation directions to offer — both ways, since `diff` can't
    /// know which side is authoritative.
    pub reconciliations: Vec<Reconciliation>,
    /// When `true`, render the full line-by-line unified diff; otherwise the
    /// output stays compact (summary + analysis) with a hint to pass `--full`.
    pub show_full: bool,
    /// Every installed copy and how it compares to the source. With more than
    /// one entry the display shows a per-platform matrix; the detailed diff and
    /// analysis below focus the copy flagged `is_focus`.
    pub copies: Vec<CopyStatus>,
    /// Concrete name for the focused (changed) side — the platform whose copy is
    /// being shown, e.g. `codex`. Paired with `source_name` (e.g. `home`) these
    /// are the only two labels the output (and the LLM summary) uses, so the
    /// reader never has to map "installed"/"source" onto a real copy.
    pub changed_label: String,
}

/// One installed copy of the artifact and how it compares to the source.
#[derive(Debug, Clone)]
pub struct CopyStatus {
    /// The platforms to name for this copy: those seen on this machine that read
    /// it (a shared `.agents/skills` copy can list several, or none).
    pub platforms: Vec<Platform>,
    /// Filesystem path of this installed copy.
    pub path: PathBuf,
    /// `true` when this copy is byte-identical to the source.
    pub matches: bool,
    /// Total lines present only in this installed copy, across all files.
    pub added: usize,
    /// Total lines present only in the source copy, across all files.
    pub removed: usize,
    /// `true` for the copy whose detailed diff/analysis is shown below.
    pub is_focus: bool,
}

/// How one file differs between the source and installed copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    /// Present on both sides with differing content.
    Modified,
    /// Present only in the installed copy (added locally).
    OnlyInInstalled,
    /// Present only in the source copy (removed locally).
    OnlyInSource,
}

/// One file's change summary, always read as "going from the `−` side to the
/// `+` side": `added` counts lines gained and `removed` counts lines lost.
///
/// **Which copy is which depends on the producer**, and getting that backwards
/// is how an additive plan came to render as `(+0 -44)`:
///
/// - `structural::diff_artifact` (behind `cmx diff`) describes the change that
///   already happened locally — `−` is the source, `+` is the installed copy.
/// - `structural::file_changes_between` (behind the `promote`/`sync` plans)
///   describes a change that has not happened yet — `−` is the target as it
///   stands, `+` is the target once the plan is applied.
#[derive(Debug, Clone)]
pub struct FileChange {
    /// Path of the file relative to the artifact root.
    pub path: String,
    /// How this file differs between the two copies.
    pub status: FileStatus,
    /// Lines the `+` side gained.
    pub added: usize,
    /// Lines the `+` side lost.
    pub removed: usize,
}

/// One way to reconcile the difference: a human-readable direction plus the
/// exact command, with an optional caveat.
#[derive(Debug, Clone)]
pub struct Reconciliation {
    /// Human-readable description of what this reconciliation direction does.
    pub description: String,
    /// The exact cmx command to run to apply this reconciliation.
    pub command: String,
    /// An optional caveat to display alongside the command.
    pub note: Option<String>,
}

/// Names the two copies being compared by their concrete identities, so every
/// downstream function speaks the same language (never "source"/"installed").
pub(crate) struct FocusedComparison<'a> {
    pub(crate) name: &'a str,
    pub(crate) kind: ArtifactKind,
    pub(crate) source_name: &'a str,
    pub(crate) changed_label: &'a str,
    /// Read only by the LLM prompt (`analyze::analyze_focus`); unused in lean
    /// builds, which never construct a prompt.
    #[cfg_attr(not(feature = "llm"), allow(dead_code))]
    pub(crate) source_version: Option<&'a str>,
    /// Read only by the LLM prompt (`analyze::analyze_focus`); unused in lean
    /// builds, which never construct a prompt.
    #[cfg_attr(not(feature = "llm"), allow(dead_code))]
    pub(crate) changed_version: Option<&'a str>,
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// Compare an artifact's installed copy (or copies) against its source and
/// return the structural (LLM-free) diff result, with `full` controlling
/// whether the display renders the complete unified diff.
pub fn diff(
    name: &str,
    kind: ArtifactKind,
    full: bool,
    ctx: &AppContext<'_>,
) -> Result<DiffOutput> {
    let mut output = gather_diff_with(name, kind, ctx)?;
    output.show_full = full;
    Ok(output)
}

// ---------------------------------------------------------------------------
// Gather (no println!)
// ---------------------------------------------------------------------------

pub(crate) fn gather_diff_with(
    name: &str,
    kind: ArtifactKind,
    ctx: &AppContext<'_>,
) -> Result<DiffOutput> {
    // Find the source artifact by scanning all sources
    let (source_path, source_name, source_version) = find_in_sources_with(name, kind, ctx)?;
    let source_checksum = checksum::checksum_artifact(&source_path, kind, ctx.fs)?;

    // Discover every installed copy (skills can live on several platforms; a copy
    // matching source on one platform says nothing about the others).
    let (raw_copies, scope) = discover_copies(name, kind, ctx)?;
    if raw_copies.is_empty() {
        return Err(CliError::ArtifactNotInstalledOnDisk {
            kind,
            name: name.to_string(),
            hint: crate::suggestions::installed_artifact_hint(
                name,
                Some(kind),
                crate::suggestions::SearchedScope::Both,
                ctx,
            ),
        });
    }

    // Compare each copy to the source; build the per-copy diff for differing ones.
    let evals =
        evaluate_copies(raw_copies, kind, &source_checksum, &source_path, &source_name, ctx)?;

    let active = ctx.paths.platform;
    let focus = select_focus(&evals, active);
    let copies = build_copy_statuses(&evals, focus);

    // Every copy matches the source — nothing to reconcile anywhere.
    let Some(focus_idx) = focus else {
        return Ok(DiffOutput {
            artifact_name: name.to_string(),
            kind,
            is_up_to_date: true,
            installed_path: evals[0].copy.path.clone(),
            installed_version: None,
            installed_locally_edited: false,
            source_path,
            source_version,
            source_name,
            file_changes: Vec::new(),
            diff_text: None,
            analysis: None,
            analysis_note: None,
            reconciliations: Vec::new(),
            show_full: false,
            copies,
            changed_label: String::new(),
        });
    };

    let multi = copies.len() > 1;
    let managed = config::managed_platforms(ctx.fs, ctx.paths)?;
    let focus_names = nameable(&evals[focus_idx].copy.readers, &evals[focus_idx].copy.named);
    let focus_platform =
        representative_platform(focus_names, active, managed.as_deref()).unwrap_or(active);
    // The two labels the whole output uses: `home`/<repo> on the `−` side, the
    // platform name on the `+` side.
    let changed_label = focus_platform.to_string();

    // Version + "locally edited" come from the focus copy's lock baseline.
    let record = focus_record(name, kind, &evals[focus_idx].copy, scope, ctx)?;
    let (installed_version, locally_modified) = match &record {
        CopyRecord::Tracked { version, edited } => (version.clone(), *edited),
        CopyRecord::Untracked { .. } => (None, false),
    };

    let cmp = FocusedComparison {
        name,
        kind,
        source_name: &source_name,
        changed_label: &changed_label,
        source_version: source_version.as_deref(),
        changed_version: installed_version.as_deref(),
    };

    let reconciliations = match record {
        CopyRecord::Tracked { edited, .. } => {
            reconciliations(&cmp, edited, multi.then_some(focus_platform))
        }
        CopyRecord::Untracked { entry_taken } => {
            vec![untracked_reconciliation(
                &cmp,
                entry_taken,
                focus_platform,
                scope,
            )]
        }
    };

    let focus = &evals[focus_idx];
    Ok(DiffOutput {
        artifact_name: name.to_string(),
        kind,
        is_up_to_date: false,
        installed_path: focus.copy.path.clone(),
        installed_version,
        installed_locally_edited: locally_modified,
        source_path,
        source_version,
        source_name,
        file_changes: focus.dir_diff.changes.clone(),
        diff_text: Some(focus.dir_diff.unified.clone()),
        analysis: None,
        analysis_note: None,
        reconciliations,
        show_full: false,
        copies,
        changed_label,
    })
}

/// Select which copy index to focus: prefer the active platform's differing
/// copy, then fall back to the first differing copy across all platforms.
fn select_focus(evals: &[CopyEval], active: Platform) -> Option<usize> {
    evals
        .iter()
        .position(|e| !e.matches && e.copy.readers.contains(&active))
        .or_else(|| evals.iter().position(|e| !e.matches))
}

/// Build the per-platform `CopyStatus` list from the evaluated copies,
/// marking the focused copy with `is_focus`.
fn build_copy_statuses(evals: &[CopyEval], focus: Option<usize>) -> Vec<CopyStatus> {
    evals
        .iter()
        .enumerate()
        .map(|(i, e)| CopyStatus {
            platforms: e.copy.named.clone(),
            path: e.copy.path.clone(),
            matches: e.matches,
            added: e.added,
            removed: e.removed,
            is_focus: Some(i) == focus,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// LLM-backed analysis (optional, `llm`-feature only) — layered on top of the
// synchronous, LLM-free structural diff above.
// ---------------------------------------------------------------------------

/// Rebuild the [`FocusedComparison`] the diverged `output` was computed from
/// and ask the LLM to summarize its unified diff.
#[cfg(feature = "llm")]
async fn analyze(output: &DiffOutput, ctx: &AppContext<'_>) -> Result<String> {
    let cmp = FocusedComparison {
        name: &output.artifact_name,
        kind: output.kind,
        source_name: &output.source_name,
        changed_label: &output.changed_label,
        source_version: output.source_version.as_deref(),
        changed_version: output.installed_version.as_deref(),
    };
    analyze::analyze_focus(&cmp, output.diff_text.as_deref().unwrap_or(""), ctx).await
}

/// Like [`diff`], but also attempts an LLM summary of a diverged, compact-mode
/// diff. LLM failures degrade to [`DiffOutput::analysis_note`] rather than
/// failing the command — only a genuine diff-compute error propagates.
#[cfg(feature = "llm")]
pub async fn diff_with_analysis(
    name: &str,
    kind: ArtifactKind,
    full: bool,
    ctx: &AppContext<'_>,
) -> Result<DiffOutput> {
    let mut output = diff(name, kind, full, ctx)?;
    if !output.show_full && !output.is_up_to_date {
        match analyze(&output, ctx).await {
            Ok(prose) => output.analysis = Some(prose),
            Err(e) => {
                output.analysis_note = Some(format!(
                    "note: LLM summary unavailable ({e}). Fix the gateway (`cmx config gateway`, \
                     `cmx config model`, or set OPENAI_API_KEY), or use --full for the plain diff."
                ));
            }
        }
    }
    Ok(output)
}

/// One-line note shown in place of the analysis in a lean build (no `llm`
/// feature), so compact mode never claims LLM analysis it can't perform.
pub fn llm_lean_note() -> String {
    "note: LLM summary unavailable — this build lacks the llm feature. Use --full for the plain \
     line-by-line diff."
        .to_string()
}

/// The on-disk path a `change` (from [`file_changes_between`]) actually
/// touches: `installed_path` itself for a single-file artifact (an agent), or
/// `installed_path.join(change.path)` for a directory artifact (a skill).
///
/// Both `install.rs` (discarding local edits on update) and `sets/activation.rs`
/// (reporting what a set deactivation would discard) need this — see
/// `crate::home_provenance` for why letting a decision like this drift into two
/// copies is dangerous. Uses the [`Filesystem`] gateway (never
/// `std::path::Path::is_file` directly) so it stays testable against the fake
/// filesystem like every other path-kind check in this codebase.
pub(crate) fn changed_target_path(
    installed_path: &Path,
    change: &FileChange,
    fs: &dyn Filesystem,
) -> PathBuf {
    if fs.is_file(installed_path) {
        installed_path.to_path_buf()
    } else {
        installed_path.join(&change.path)
    }
}

fn find_in_sources_with(
    name: &str,
    kind: ArtifactKind,
    ctx: &AppContext<'_>,
) -> Result<(PathBuf, String, Option<String>)> {
    if let Some(sa) = source_iter::find_by_name_and_kind(name, kind, ctx)?.into_iter().next() {
        return Ok((sa.artifact.path, sa.source_name, sa.artifact.version));
    }
    Err(CliError::ArtifactNotInAnySources {
        kind,
        name: name.to_string(),
        hint: crate::suggestions::source_artifact_hint(name, kind, ctx),
    })
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::AppContext;
    use crate::gateway::fakes::{FakeClock, FakeFilesystem, FakeGitClient};
    use crate::test_support::{
        TestContext, agent_content, fixed_now, install_agent_on_disk, make_lock_entry_versioned,
        save_lock_with_entry, setup_source_with_agent, test_paths,
    };
    use crate::types::{ArtifactKind, InstallScope};

    // --- select_focus ---

    #[test]
    fn select_focus_prefers_active_platform_then_first_differing() {
        use super::discovery::InstalledCopy;
        use super::structural::ArtifactDiff;
        use std::path::PathBuf;

        fn make_eval(platforms: Vec<Platform>, matches: bool) -> CopyEval {
            CopyEval {
                copy: InstalledCopy {
                    named: platforms.clone(),
                    readers: platforms,
                    path: PathBuf::from("/test"),
                    checksum: "sha256:test".to_string(),
                },
                matches,
                dir_diff: ArtifactDiff {
                    changes: Vec::new(),
                    unified: String::new(),
                },
                added: 0,
                removed: 0,
            }
        }

        // Case 1: active platform has a differing copy → it's selected (index 1)
        let evals = vec![
            make_eval(vec![Platform::Codex], false),
            make_eval(vec![Platform::Claude], false),
        ];
        assert_eq!(
            select_focus(&evals, Platform::Claude),
            Some(1),
            "active platform's differing copy preferred"
        );

        // Case 2: active platform matches; first differing copy selected (index 0)
        let evals = vec![
            make_eval(vec![Platform::Codex], false),
            make_eval(vec![Platform::Claude], true),
        ];
        assert_eq!(
            select_focus(&evals, Platform::Claude),
            Some(0),
            "first differing copy when active matches"
        );

        // Case 3: all copies match → no focus
        let evals = vec![
            make_eval(vec![Platform::Claude], true),
            make_eval(vec![Platform::Codex], true),
        ];
        assert_eq!(select_focus(&evals, Platform::Claude), None, "None when all match");
    }

    // --- changed_target_path ---

    #[test]
    fn changed_target_path_single_file_artifact_returns_the_path_itself() {
        let t = TestContext::new();
        t.fs.add_file("/installed/my-agent.md", "content");
        let installed_path = PathBuf::from("/installed/my-agent.md");
        let change = FileChange {
            path: "irrelevant.md".to_string(),
            status: FileStatus::Modified,
            added: 1,
            removed: 1,
        };

        let result = changed_target_path(&installed_path, &change, &t.fs);
        assert_eq!(result, installed_path, "single-file artifact: the path itself");
    }

    #[test]
    fn changed_target_path_directory_artifact_joins_the_change_path() {
        let t = TestContext::new();
        t.fs.add_file("/installed/my-skill/SKILL.md", "content");
        t.fs.add_file("/installed/my-skill/extra.md", "content");
        let installed_path = PathBuf::from("/installed/my-skill");
        let change = FileChange {
            path: "extra.md".to_string(),
            status: FileStatus::OnlyInInstalled,
            added: 1,
            removed: 0,
        };

        let result = changed_target_path(&installed_path, &change, &t.fs);
        assert_eq!(result, installed_path.join("extra.md"), "directory artifact: joined path");
    }

    // --- find_in_sources_with ---

    #[test]
    fn find_in_sources_locates_agent() {
        let t = TestContext::new();
        setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");

        let ctx = t.ctx();
        let result = find_in_sources_with("my-agent", ArtifactKind::Agent, &ctx);
        assert!(result.is_ok(), "expected Ok: {:?}", result.err());
    }

    #[test]
    fn find_in_sources_errors_when_not_found() {
        let t = TestContext::new();
        setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "other-agent");

        let ctx = t.ctx();
        let err = find_in_sources_with("my-agent", ArtifactKind::Agent, &ctx).unwrap_err();
        assert!(
            matches!(
                &err,
                CliError::ArtifactNotInAnySources { kind: ArtifactKind::Agent, name, .. }
                    if name == "my-agent"
            ),
            "expected ArtifactNotInAnySources for my-agent, got {err:?}"
        );
    }

    // --- diff (top-level, synchronous, LLM-free) ---

    #[test]
    fn diff_with_reports_up_to_date_when_checksums_match() {
        let t = TestContext::new();
        let content = agent_content("my-agent", "A test agent");
        setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");
        t.fs.add_file("/sources/my-source/agents/my-agent.md", content.clone());
        install_agent_on_disk(&t.fs, &t.paths, "my-agent", &content, InstallScope::Global);
        save_lock_with_entry(
            &t.fs,
            &t.paths,
            "my-agent",
            make_lock_entry_versioned(ArtifactKind::Agent, "1.0.0", "my-source", "my-agent.md"),
            InstallScope::Global,
        );

        let ctx = t.ctx();
        let output = diff("my-agent", ArtifactKind::Agent, false, &ctx).unwrap();
        assert!(output.is_up_to_date);
        assert!(output.reconciliations.is_empty(), "nothing to reconcile when in sync");
    }

    #[test]
    fn diff_succeeds_without_llm_when_checksums_differ() {
        let t = TestContext::new();
        setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");
        install_agent_on_disk(
            &t.fs,
            &t.paths,
            "my-agent",
            "different installed content",
            InstallScope::Global,
        );
        save_lock_with_entry(
            &t.fs,
            &t.paths,
            "my-agent",
            make_lock_entry_versioned(ArtifactKind::Agent, "1.0.0", "my-source", "my-agent.md"),
            InstallScope::Global,
        );

        // `t.ctx()` carries `llm: None` — the plain, LLM-free diff must still
        // succeed and simply leave the analysis unset.
        let ctx = t.ctx();
        let result = diff("my-agent", ArtifactKind::Agent, false, &ctx);
        let output = result.expect("structural diff must not require an LLM");
        assert!(!output.is_up_to_date);
        assert!(output.analysis.is_none(), "plain diff() never attempts LLM analysis");
        assert!(output.analysis_note.is_none(), "plain diff() never sets a note either");
        assert!(output.diff_text.is_some(), "unified diff present");
        assert!(!output.file_changes.is_empty(), "file change recorded");
    }

    #[test]
    fn gather_diff_populates_paths_changes_and_reconciliations() {
        let fs = FakeFilesystem::new();
        let git = FakeGitClient::new();
        let clock = FakeClock::at(fixed_now());
        let paths = test_paths();

        setup_source_with_agent(&fs, &paths, "my-source", "/sources/my-source", "my-agent");
        install_agent_on_disk(
            &fs,
            &paths,
            "my-agent",
            "different installed content",
            InstallScope::Global,
        );
        save_lock_with_entry(
            &fs,
            &paths,
            "my-agent",
            make_lock_entry_versioned(ArtifactKind::Agent, "1.0.0", "my-source", "my-agent.md"),
            InstallScope::Global,
        );

        let ctx = AppContext {
            fs: &fs,
            git: &git,
            clock: &clock,
            paths: &paths,
            llm: None,
        };
        let output = gather_diff_with("my-agent", ArtifactKind::Agent, &ctx).unwrap();

        assert!(!output.is_up_to_date);
        assert!(output.analysis.is_none(), "gather never invokes the LLM itself");
        assert!(!output.file_changes.is_empty(), "file change recorded");
        assert!(output.diff_text.is_some(), "unified diff present");
        assert!(output.installed_path.ends_with("my-agent.md"), "installed path set");
        assert!(!output.reconciliations.is_empty(), "reconciliation directions offered");
        assert!(output.installed_locally_edited, "edited after install (checksum mismatch)");
    }

    #[test]
    fn gather_diff_skill_focuses_the_differing_platform() {
        use crate::test_support::{
            make_lock_entry_builder, save_lock_with_entry, setup_source, skill_content,
        };

        let fs = FakeFilesystem::new();
        let git = FakeGitClient::new();
        let clock = FakeClock::at(fixed_now());
        let paths = test_paths();

        // Source is the home; the Claude copy matches it, the Codex copy differs.
        let source = skill_content("the canonical skill");
        setup_source(&fs, &paths, "home", "/home-src");
        fs.add_file("/home-src/pf/SKILL.md", source.clone());
        let claude = paths.with_platform(crate::platform::Platform::Claude);
        fs.add_file(
            claude
                .install_dir(ArtifactKind::Skill, InstallScope::Global)
                .unwrap()
                .join("pf/SKILL.md"),
            source,
        );
        let codex = paths.with_platform(crate::platform::Platform::Codex);
        fs.add_file(
            codex
                .install_dir(ArtifactKind::Skill, InstallScope::Global)
                .unwrap()
                .join("pf/SKILL.md"),
            skill_content("the codex edits"),
        );
        save_lock_with_entry(
            &fs,
            &codex,
            "pf",
            make_lock_entry_builder(ArtifactKind::Skill, "home", "pf"),
            InstallScope::Global,
        );
        // Scope the survey + suggestions to the two managed platforms.
        let config = crate::types::CmxConfig {
            platforms: vec![
                crate::platform::Platform::Claude,
                crate::platform::Platform::Codex,
            ],
            ..Default::default()
        };
        crate::config::save_config(&config, &fs, &paths).unwrap();

        let ctx = AppContext {
            fs: &fs,
            git: &git,
            clock: &clock,
            paths: &paths,
            llm: None,
        };
        // Active platform is Claude (the matching copy), yet diff must surface the
        // Codex divergence rather than report "matches".
        let output = gather_diff_with("pf", ArtifactKind::Skill, &ctx).unwrap();

        assert!(!output.is_up_to_date, "must not claim up-to-date while a copy differs");
        assert_eq!(output.copies.len(), 2, "both platform copies surveyed");
        let focus = output.copies.iter().find(|c| c.is_focus).expect("a focus copy");
        assert!(focus.platforms.contains(&crate::platform::Platform::Codex), "focuses Codex");
        assert!(!focus.matches, "the focused copy differs");
        assert!(
            output
                .copies
                .iter()
                .any(|c| c.platforms.contains(&crate::platform::Platform::Claude) && c.matches),
            "the Claude copy is reported as matching"
        );
        assert!(
            output.reconciliations[0].command.contains("--from codex"),
            "reconcile qualified to the diverging platform: {:?}",
            output.reconciliations[0]
        );
    }

    // --- diff_with_analysis (llm-feature only) ---

    #[cfg(feature = "llm")]
    #[tokio::test]
    async fn full_mode_never_invokes_llm() {
        use crate::gateway::fakes::FakeLlmClient;

        let t = TestContext::new();
        setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");
        install_agent_on_disk(
            &t.fs,
            &t.paths,
            "my-agent",
            "different installed content",
            InstallScope::Global,
        );
        save_lock_with_entry(
            &t.fs,
            &t.paths,
            "my-agent",
            make_lock_entry_versioned(ArtifactKind::Agent, "1.0.0", "my-source", "my-agent.md"),
            InstallScope::Global,
        );

        let llm = FakeLlmClient::new("x");
        let ctx = t.ctx().with_llm(&llm);
        let output = diff_with_analysis("my-agent", ArtifactKind::Agent, true, &ctx)
            .await
            .expect("full diff must succeed");

        assert!(llm.all_calls().is_empty(), "--full must never touch the LLM");
        assert!(output.analysis.is_none());
        assert!(output.analysis_note.is_none());
    }

    #[cfg(feature = "llm")]
    #[tokio::test]
    async fn failing_llm_degrades_to_note_not_error() {
        use crate::gateway::fakes::FakeLlmClient;

        let t = TestContext::new();
        setup_source_with_agent(&t.fs, &t.paths, "my-source", "/sources/my-source", "my-agent");
        install_agent_on_disk(
            &t.fs,
            &t.paths,
            "my-agent",
            "different installed content",
            InstallScope::Global,
        );
        save_lock_with_entry(
            &t.fs,
            &t.paths,
            "my-agent",
            make_lock_entry_versioned(ArtifactKind::Agent, "1.0.0", "my-source", "my-agent.md"),
            InstallScope::Global,
        );

        let mut llm = FakeLlmClient::new("x");
        llm.should_fail = true;
        let ctx = t.ctx().with_llm(&llm);
        let output = diff_with_analysis("my-agent", ArtifactKind::Agent, false, &ctx)
            .await
            .expect("a failing LLM must not fail the command");

        assert!(output.analysis.is_none());
        let note = output.analysis_note.expect("a note must be set when the LLM fails");
        assert!(note.contains("LLM summary unavailable"), "{note}");
        assert!(note.contains("--full"), "{note}");
        assert!(note.contains("configured to fail"), "condensed reason present: {note}");
        assert!(!note.contains('\n'), "no raw multi-line error body: {note}");
    }

    #[test]
    fn diff_hint_for_an_agent_on_another_platform_names_only_the_platform() {
        // Agent diff looks at both scopes of the active platform, so a local
        // copy on claude needs only `--platform claude` from codex.
        let t = crate::test_support::TestContext::new();
        crate::test_support::setup_source_with_agent(&t.fs, &t.paths, "src", "/src", "reviewer");
        crate::install::install(
            "reviewer",
            ArtifactKind::Agent,
            InstallScope::Local,
            crate::flags::Force::No,
            &t.ctx(),
        )
        .unwrap();

        let codex = t.paths.with_platform(Platform::Codex);
        let err = gather_diff_with("reviewer", ArtifactKind::Agent, &t.ctx().with_paths(&codex))
            .unwrap_err()
            .to_string();

        assert!(
            err.ends_with("It is installed for claude. Re-run with '--platform claude'."),
            "{err}"
        );
    }
}
