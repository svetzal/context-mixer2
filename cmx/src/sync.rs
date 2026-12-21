//! `cmx skill sync` — reconcile a skill that has **diverged across platforms**.
//!
//! Unlike [`crate::install::update`], which re-installs from a registered
//! *source*, `sync` reconciles **between install locations**: it picks one
//! copy as the winner and overwrites the others so every platform carries the
//! same content. That makes it the only reconciliation that works for skills
//! with no source — including `external` ones (e.g. a skill another tool
//! installs into several places at different versions).
//!
//! Skills only. Agents are reformatted per platform (e.g. Codex TOML), so a
//! cross-platform agent copy is not a byte-for-byte operation and is rejected
//! at the command layer.

use crate::error::{CliError, Result};
use std::cmp::Ordering;
use std::fmt::Write as _;
use std::path::PathBuf;

use crate::checksum;
use crate::context::AppContext;
use crate::copy;
use crate::diff::{FileChange, file_changes_between};
use crate::display::util::names_or;
use crate::flags::RunMode;
use crate::home_provenance;
use crate::lockfile::LockRollback;
use crate::platform::Platform;
use crate::replace::{Existing, Replacements};
use crate::types::{ArtifactKind, InstallScope};

// ---------------------------------------------------------------------------
// Result types
// ---------------------------------------------------------------------------

/// One install location to be brought into line with the winner.
#[derive(Debug)]
pub struct SyncTarget {
    /// The platforms to name for this location: those seen that read it.
    pub platforms: Vec<Platform>,
    /// Directory this install location resolves to on disk.
    pub location: PathBuf,
    /// Path to the artifact's file(s) within `location`.
    pub artifact_path: PathBuf,
    /// The version this copy carried before the sync.
    pub from_version: Option<String>,
    /// Per-file changes this target will receive (or received).
    pub file_changes: Vec<FileChange>,
}

/// Outcome of syncing one skill's diverged copies to a single winner.
#[derive(Debug)]
pub struct SyncResult {
    /// Name of the skill that was synced.
    pub name: String,
    /// `true` if changes were written; `false` if this was a dry-run plan.
    pub apply: bool,
    /// `true` when at least one copy matched an `external` config rule.
    pub external: bool,
    /// The platforms to name for the winning copy: those seen that read it.
    pub winner_platforms: Vec<Platform>,
    /// Path to the winning copy that other locations were synced from.
    pub winner_path: PathBuf,
    /// Version recorded on the winning copy, if any.
    pub winner_version: Option<String>,
    /// `true` when every copy already matched — nothing to do.
    pub already_synced: bool,
    /// Locations changed (or, in plan mode, that would change).
    pub targets: Vec<SyncTarget>,
}

// ---------------------------------------------------------------------------
// One physical copy of the skill (shared by ≥1 platform)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Copy {
    /// Every platform that reads this location.
    readers: Vec<Platform>,
    /// The readers to name: those seen on this machine.
    named: Vec<Platform>,
    /// The install directory (the copy lives at `dir/<name>`).
    dir: PathBuf,
    /// The installed skill path (its directory).
    path: PathBuf,
    version: Option<String>,
    checksum: String,
}

impl Copy {
    fn as_target(&self, winner: &Copy, ctx: &AppContext<'_>) -> Result<SyncTarget> {
        Ok(SyncTarget {
            platforms: self.named.clone(),
            location: self.dir.clone(),
            artifact_path: self.path.clone(),
            from_version: self.version.clone(),
            file_changes: file_changes_between(ArtifactKind::Skill, &self.path, &winner.path, ctx)?,
        })
    }
}

/// Whether any copy of `name` matches an `external` config rule. `sync`
/// reconciles it anyway but tells the user the note is path-rule based.
fn is_external(name: &str, copies: &[Copy], ctx: &AppContext<'_>) -> Result<bool> {
    let rules = crate::config::load_config(ctx.fs, ctx.paths)?.external;
    Ok(copies
        .iter()
        .any(|c| crate::config::matches_external(&rules, name, &c.dir, &ctx.paths.home_dir)))
}

// ---------------------------------------------------------------------------
// Pure helpers
// ---------------------------------------------------------------------------

/// Compare two version strings "newest-first": numeric dotted segments compared
/// numerically, with a non-numeric segment falling back to lexical order. An
/// absent version sorts below any present one.
fn cmp_versions(a: Option<&str>, b: Option<&str>) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(a), Some(b)) => {
            let mut ai = a.split('.');
            let mut bi = b.split('.');
            loop {
                match (ai.next(), bi.next()) {
                    (None, None) => return Ordering::Equal,
                    (None, Some(_)) => return Ordering::Less,
                    (Some(_), None) => return Ordering::Greater,
                    (Some(x), Some(y)) => {
                        let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                            (Ok(xn), Ok(yn)) => xn.cmp(&yn),
                            _ => x.cmp(y),
                        };
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                }
            }
        }
    }
}

/// The copy a `--from <platform>` selection points at, or an error if that
/// platform has no copy.
fn pick_from(copies: &[Copy], p: Platform) -> Result<&Copy> {
    copies
        .iter()
        .find(|c| c.readers.contains(&p))
        .ok_or_else(|| CliError::SyncNoCopy {
            platform: p.to_string(),
        })
}

/// The copy with the strictly-newest version, or `None` when the choice is
/// ambiguous: another *differing* copy ties it on version, or all are
/// unversioned, or the slice is empty. The caller turns `None` into an
/// actionable error.
fn auto_winner(copies: &[Copy]) -> Option<&Copy> {
    let best = copies
        .iter()
        .max_by(|x, y| cmp_versions(x.version.as_deref(), y.version.as_deref()))?;
    let ambiguous = copies.iter().any(|c| {
        c.checksum != best.checksum
            && cmp_versions(c.version.as_deref(), best.version.as_deref()) == Ordering::Equal
    });
    (!ambiguous).then_some(best)
}

/// Render a byte count compactly (e.g. `4.2 KB`), using integer math to avoid a
/// lossy float cast.
fn human_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{}.{} KB", bytes / 1024, (bytes % 1024) * 10 / 1024)
    }
}

/// Whether any copy of `name` is tracked from the canonical `home` source — if
/// so, the user can also promote a copy and re-project instead of picking
/// between install locations.
fn is_home_tracked(
    name: &str,
    scope: InstallScope,
    copies: &[Copy],
    ctx: &AppContext<'_>,
) -> Result<bool> {
    let candidates: Vec<Platform> = copies.iter().flat_map(|c| c.readers.iter().copied()).collect();
    Ok(
        !home_provenance::home_tracked_entries(name, ArtifactKind::Skill, scope, &candidates, ctx)?
            .is_empty(),
    )
}

/// Build the actionable error for an ambiguous auto-pick: list each diverging
/// copy (platforms, location, size), the exact `--from` command per copy, and —
/// when the skill is home-tracked — the `promote` alternative.
fn ambiguity_error(
    name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    copies: &[Copy],
    managed: Option<&[Platform]>,
    ctx: &AppContext<'_>,
) -> CliError {
    let mut msg = format!(
        "Can't tell which copy of '{name}' is newest — the differing copies are unversioned \
         or share a version.\n"
    );
    for c in copies {
        let size = ctx.fs.read_to_string(&kind.content_path(&c.path)).map_or(0, |s| s.len());
        let _ = writeln!(
            msg,
            "  {}  {}  ({})",
            names_or(&c.named, "no tool seen"),
            c.dir.display(),
            human_size(size)
        );
    }
    // Name the platform via the shared representative-platform decision (active
    // platform if it reads the copy, else a managed one, else the first) — see
    // `crate::platform_copies::representative_platform`.
    let _ = writeln!(msg, "Choose which copy wins:");
    for c in copies {
        if let Some(p) = crate::platform_copies::representative_platform(
            crate::platform_copies::nameable(&c.readers, &c.named),
            ctx.paths.platform,
            managed,
        ) {
            let _ = writeln!(msg, "  cmx {kind} sync {name} --from {p}");
        }
    }
    if is_home_tracked(name, scope, copies, ctx).unwrap_or(false) {
        let _ = write!(
            msg,
            "This skill is tracked from the home — you can also make one copy canonical and \
             re-project it:\n  cmx {kind} promote {name}"
        );
    }
    CliError::Message(msg)
}

/// Gather the distinct physical copies of a skill across the candidate
/// platforms, one entry per install directory (the shared `.agents/skills` dir
/// collapses several platforms into one location).
fn gather_copies(
    name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    ctx: &AppContext<'_>,
) -> Result<Vec<Copy>> {
    let candidates = crate::config::managed_or_all_platforms(ctx.fs, ctx.paths)?;
    crate::platform_copies::gather_platform_copies(&candidates, kind, name, scope, ctx, |copy| {
        let path = copy.path;
        let dir = path.parent().map_or_else(|| path.clone(), std::borrow::ToOwned::to_owned);
        let content = ctx.fs.read_to_string(&kind.content_path(&path)).ok();
        let version = content.as_deref().and_then(crate::scan::extract_version_from_content);
        let checksum = checksum::checksum_artifact(&path, kind, ctx.fs)?;
        Ok(Some(Copy {
            readers: copy.readers,
            named: copy.named,
            dir,
            path,
            version,
            checksum,
        }))
    })
}

/// Overwrite each diverging copy with the winner's content, then refresh every
/// tracked lock entry (winner + targets) so they agree on checksum and version.
/// Copies with no lock entry (external) are left untracked — only their files
/// are equalized.
///
/// `source_checksum` follows the content only where provenance is unambiguous:
/// a copy that now holds the winner's content descends from the source state
/// the winner was installed from, so an entry tracking the **same source repo**
/// takes the winner's recorded `source_checksum` (see
/// [`winner_source_baseline`]). Entries tracking another repo, and every entry
/// when the winner's baseline is unknown or ambiguous, keep theirs.
fn apply_winner(
    name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    winner: &Copy,
    targets: &[&Copy],
    ctx: &AppContext<'_>,
) -> Result<()> {
    let platforms: Vec<Platform> = targets
        .iter()
        .chain(std::iter::once(&winner))
        .flat_map(|copy_| copy_.readers.iter().copied())
        .collect();
    // Both guards undo their part if any later step fails.
    let locks = LockRollback::capture(scope, platforms.iter().copied(), ctx.fs, ctx.paths);
    let mut copies = Replacements::new(ctx.fs);
    for target in targets {
        copies.replace(&target.path, Existing::Discard, |staging| {
            copy::copy_artifact(&winner.path, staging, kind, name, ctx)
        })?;
    }
    let winner_checksum = checksum::checksum_artifact(&winner.path, kind, ctx.fs)?;
    let now = crate::timestamp::to_rfc3339(ctx.clock.now());

    let baseline = winner_source_baseline(name, kind, scope, winner, ctx)?;
    let mut same_source = Vec::new();
    let mut other = Vec::new();
    for platform in platforms {
        let repo = lock_entry(name, kind, scope, platform, ctx)?.map(|entry| entry.source.repo);
        match (&baseline, repo) {
            (Some((winner_repo, _)), Some(repo)) if *winner_repo == repo => {
                same_source.push(platform);
            }
            _ => other.push(platform),
        }
    }

    let winner_source_checksum = baseline.as_ref().map(|(_, checksum)| checksum.as_str());
    for (group, source_checksum) in [(&same_source, winner_source_checksum), (&other, None)] {
        crate::lock_baseline::refresh_baseline(
            name,
            scope,
            group,
            &crate::lock_baseline::BaselineUpdate {
                checksum: &winner_checksum,
                version: winner.version.as_deref(),
                source_checksum,
                now: &now,
            },
            ctx,
        )?;
    }
    locks.keep();
    copies.commit();
    Ok(())
}

/// The source baseline the winning copy descends from, as `(repo,
/// source_checksum)`: known only when every lock entry tracking the winner's
/// location agrees on both. `None` when nothing tracks it (an external copy)
/// or when platforms sharing its directory disagree — there is then no single
/// answer to carry.
fn winner_source_baseline(
    name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    winner: &Copy,
    ctx: &AppContext<'_>,
) -> Result<Option<(String, String)>> {
    let mut baselines = std::collections::BTreeSet::new();
    for &platform in &winner.readers {
        if let Some(entry) = lock_entry(name, kind, scope, platform, ctx)? {
            baselines.insert((entry.source.repo, entry.source_checksum));
        }
    }
    Ok(if baselines.len() == 1 {
        baselines.pop_first()
    } else {
        None
    })
}

/// `name`'s lock entry of `kind` for `platform` at `scope`, if any.
fn lock_entry(
    name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    platform: Platform,
    ctx: &AppContext<'_>,
) -> Result<Option<crate::types::LockEntry>> {
    let pv = ctx.paths.with_platform(platform);
    Ok(crate::lockfile::load(scope, ctx.fs, &pv)?
        .packages
        .remove(name)
        .filter(|entry| entry.artifact_type == kind))
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// Reconcile a skill across the managed platforms by copying the winning copy
/// over the others. `from` forces the winner; otherwise the newest version wins.
pub fn sync(
    name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    from: Option<Platform>,
    mode: RunMode,
    ctx: &AppContext<'_>,
) -> Result<SyncResult> {
    if kind != ArtifactKind::Skill {
        return Err(CliError::SyncAgentsNotSupported);
    }

    let copies = gather_copies(name, kind, scope, ctx)?;
    if copies.is_empty() {
        return Err(CliError::SyncNotInstalled {
            name: name.to_string(),
            hint: crate::suggestions::installed_artifact_hint(
                name,
                Some(ArtifactKind::Skill),
                crate::suggestions::SearchedScope::Only(scope),
                ctx,
            ),
        });
    }

    let external = is_external(name, &copies, ctx)?;

    // Already consistent when every copy shares one checksum (covers the
    // single-copy case too).
    if copies.iter().all(|c| c.checksum == copies[0].checksum) {
        return Ok(SyncResult {
            name: name.to_string(),
            apply: mode.is_apply(),
            external,
            winner_platforms: copies[0].named.clone(),
            winner_path: copies[0].path.clone(),
            winner_version: copies[0].version.clone(),
            already_synced: true,
            targets: Vec::new(),
        });
    }

    let winner = if let Some(p) = from {
        pick_from(&copies, p)?
    } else if let Some(w) = auto_winner(&copies) {
        w
    } else {
        // Load the managed set here (propagating I/O errors) rather than
        // swallowing them inside the error constructor.
        let managed = crate::config::managed_platforms(ctx.fs, ctx.paths)?;
        return Err(ambiguity_error(name, kind, scope, &copies, managed.as_deref(), ctx));
    };
    let targets: Vec<&Copy> = copies.iter().filter(|c| c.checksum != winner.checksum).collect();

    let result = SyncResult {
        name: name.to_string(),
        apply: mode.is_apply(),
        external,
        winner_platforms: winner.named.clone(),
        winner_path: winner.path.clone(),
        winner_version: winner.version.clone(),
        already_synced: false,
        targets: targets.iter().map(|c| c.as_target(winner, ctx)).collect::<Result<_>>()?,
    };

    if mode.is_apply() {
        apply_winner(name, kind, scope, winner, &targets, ctx)?;
    }
    Ok(result)
}

#[cfg(test)]
#[path = "sync/tests.rs"]
mod tests;
