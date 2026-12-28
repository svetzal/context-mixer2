//! `cmx agent install` / `cmx skill install`.

use crate::error::{CliError, Result};
use crate::flags::Force;
use std::path::{Path, PathBuf};

use crate::artifact_status;
use crate::checksum;
use crate::context::AppContext;
use crate::copy;
use crate::diff::file_changes_between;
use crate::local_modification;
use crate::lockfile::{self, LockRollback};
use crate::paths::ConfigPaths;
use crate::platform::Platform;
use crate::replace::{self, Existing, Replacements};
use crate::sharing;
use crate::source_iter::{self, SourceArtifact};
use crate::types::{
    self, ArtifactKind, InstallScope, LockEntry, LockFile, LockSource, SourcesFile,
};

// ---------------------------------------------------------------------------
// Result types
// ---------------------------------------------------------------------------

/// Outcome of a single successful install onto one platform.
#[derive(Debug)]
pub struct InstallResult {
    /// Name of the artifact that was installed.
    pub artifact_name: String,
    /// Version installed, if the source declares one.
    pub version: Option<String>,
    /// Whether this artifact is an agent or a skill.
    pub kind: ArtifactKind,
    /// Name of the source the artifact was installed from.
    pub source_name: String,
    /// Directory the artifact was installed into.
    pub dest_dir: PathBuf,
    /// The platform this copy was installed for.
    pub platform: Platform,
    /// The platforms to name for this copy: `platform` and the others seen on
    /// this machine that read the same directory.
    pub platforms: Vec<Platform>,
    /// Concrete target files whose local changes were discarded by `--force`.
    pub discarded_paths: Vec<PathBuf>,
}

/// Outcome of installing every available artifact of one kind, or of updating
/// every tracked one: what was written, and what failed.
#[derive(Debug)]
pub struct BatchInstallResult {
    /// One entry per artifact/platform combination installed.
    pub items: Vec<InstallResult>,
    /// One entry per artifact that failed, naming the platforms it failed for.
    /// The other artifacts were still attempted.
    pub failed: Vec<InstallFailure>,
    /// Whether these are agents or skills.
    pub kind: ArtifactKind,
    /// True when this batch was produced by `update_all` rather than `install_all`.
    pub is_update: bool,
}

/// Outcome of updating a single named artifact.
#[derive(Debug)]
pub struct UpdateResult {
    /// The install result for the platform that was updated.
    pub updated: InstallResult,
    /// Sibling platforms whose copy of this artifact has now drifted from the
    /// just-updated copy (e.g. a locally-edited skill on another tool).
    pub sibling_drifted_platforms: Vec<Platform>,
}

/// Why an artifact was not installed on some or all of its targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallFailure {
    /// The name as it was asked for, with its `<source>:` prefix if it had one.
    /// For `--all`, where no name was asked for, the name of the artifact.
    pub name: String,
    /// The target platforms that failed for this reason. Empty when the reason
    /// applies to the whole name: it landed nowhere, for this reason only.
    pub platforms: Vec<Platform>,
    /// What went wrong.
    pub reason: String,
}

/// Outcome of installing several named artifacts in one pass.
#[derive(Debug)]
pub struct InstallManyResult {
    /// Whether these are agents or skills.
    pub kind: ArtifactKind,
    /// Install results for every name/platform combination that succeeded.
    pub installed: Vec<InstallResult>,
    /// Every failure (not found, ambiguous, locally modified without
    /// `--force`, …). A name that landed on some platforms and failed on others
    /// is both here and in `installed`.
    pub failed: Vec<InstallFailure>,
}

/// Pure description of an intended installation — computed from source metadata
/// and path configuration, with no filesystem access.
#[derive(Debug)]
pub struct InstallPlan {
    /// Name of the artifact to install.
    pub artifact_name: String,
    /// Version to install, if the source declares one.
    pub version: Option<String>,
    /// Name of the source the artifact resolves to.
    pub source_name: String,
    /// Root directory of the source repo the artifact was found in.
    pub source_root: PathBuf,
    /// Directory the artifact will be installed into.
    pub dest_dir: PathBuf,
    /// Path of the artifact relative to `source_root`.
    pub relative_path: String,
}

/// Install a single named artifact, resolving `<source>:<name>` syntax and
/// applying the standard already-installed/locally-modified/version-guard
/// checks. Backs `cmx {agent,skill} install <name>`.
pub fn install(
    name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    force: Force,
    ctx: &AppContext<'_>,
) -> Result<InstallResult> {
    let sources = crate::config::load_sources(ctx.fs, ctx.paths)?;
    let (source_name, artifact_name) = parse_name_with_sources(name, &sources);
    install_resolved(source_name, artifact_name, kind, scope, force, &[], ctx)
}

/// Install onto the active platform and record it for `also_record` too: the
/// other requested platforms that read the same copy.
fn install_resolved(
    source_name: Option<&str>,
    artifact_name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    force: Force,
    also_record: &[Platform],
    ctx: &AppContext<'_>,
) -> Result<InstallResult> {
    ctx.paths.ensure_supports(kind)?;

    let found = source_iter::find_unique(artifact_name, kind, source_name, ctx)?;
    let plan = plan_install(artifact_name, kind, scope, &found, ctx.paths)?;
    // Before the facts are gathered: a copy that a crashed install left set
    // aside is put back, so it counts as installed.
    replace::settle_leftovers(&installed_copy_path(&plan, kind, ctx.paths.platform), ctx.fs)?;
    let source_checksum = checksum::checksum_artifact(&found.artifact.path, kind, ctx.fs)?;
    let install_checksum = copy::installed_checksum_for(
        &found.artifact.path,
        kind,
        artifact_name,
        &source_checksum,
        ctx,
    )?;

    let facts =
        gather_install_facts(artifact_name, kind, scope, force, Some(&install_checksum), ctx)?;

    // Version guard: refuse to downgrade a newer-installed copy unless forced.
    if facts.already_installed && !force.is_yes() {
        let lock = sharing::load_group_lock(scope, ctx)?;
        if let Some(entry) = lock.entry(artifact_name, kind)
            && artifact_status::installed_is_newer(
                entry.version.as_deref(),
                plan.version.as_deref(),
            )
        {
            return Err(CliError::InstalledNewerThanSource {
                name: artifact_name.to_string(),
                installed: entry.version.clone().unwrap_or_default(),
                source_version: plan.version.clone().unwrap_or_default(),
            });
        }
    }

    let decision = decide_install(&facts, force);
    if decision.blocked {
        return Err(CliError::LocallyModified {
            name: artifact_name.to_string(),
            kind,
        });
    }
    let discarded_paths = if force.is_yes() && facts.locally_modified {
        collect_discarded_paths(
            kind,
            &ctx.paths.require_installed_artifact_path(kind, artifact_name, scope)?,
            &found.artifact.path,
            ctx,
        )?
    } else {
        Vec::new()
    };

    let mut recorded = sharing::holders(ctx.paths.platform, kind, artifact_name, scope, ctx)?;
    for platform in also_record.iter().copied().chain([ctx.paths.platform]) {
        if !recorded.contains(&platform) {
            recorded.push(platform);
        }
    }
    let new_copy = NewCopy {
        source_path: &found.artifact.path,
        source_checksum: &source_checksum,
        recorded: &recorded,
    };
    commit_install(&plan, kind, scope, &new_copy, &decision, ctx)?;
    let seen = sharing::seen_platforms(ctx);

    Ok(InstallResult {
        artifact_name: artifact_name.to_string(),
        version: plan.version,
        kind,
        source_name: plan.source_name,
        dest_dir: plan.dest_dir,
        platform: ctx.paths.platform,
        platforms: sharing::seen_sharing(ctx.paths.platform, kind, scope, &seen),
        discarded_paths,
    })
}

/// Resolve the platforms an install targets, given the optional `--platform`
/// selector.
///
/// - `Some(p)` — exactly that platform, or an error if it can't host `kind`.
/// - `None`, explicit managed set configured — every managed platform that
///   supports `kind`. The user has declared which tools cmx manages, so that
///   list is authoritative.
/// - `None`, no managed set — every platform already **in use** (a non-empty
///   lock file at `scope`) that supports `kind`, so a default install lands in
///   the tools you actually use rather than scattering into all supported
///   tools. Falls back to `[Claude]` when nothing is tracked yet, so a
///   first-ever install still has a sensible home.
pub fn resolve_targets(
    selector: Option<Platform>,
    kind: ArtifactKind,
    scope: InstallScope,
    ctx: &AppContext<'_>,
) -> Result<Vec<Platform>> {
    Ok(crate::targets::resolve_targets(selector, kind, scope, ctx)?)
}

/// `targets` with the platforms that read one directory gathered together, so a
/// shared copy is written once. Order follows the first of each group.
pub(crate) fn group_targets(
    targets: &[Platform],
    kind: ArtifactKind,
    scope: InstallScope,
) -> Vec<Vec<Platform>> {
    let mut groups: Vec<Vec<Platform>> = Vec::new();
    for &target in targets {
        let sharing = sharing::sharing(target, kind, scope);
        match groups.iter_mut().find(|group| sharing.contains(&group[0])) {
            Some(group) => group.push(target),
            None => groups.push(vec![target]),
        }
    }
    groups
}

/// What to report for `name`, given whether it `landed` on any target and the
/// `refusals`: the platforms of each target that failed, and why.
///
/// Platforms that failed for the same reason share one failure. When nothing
/// landed and there is only one reason, it applies to the whole name and no
/// platforms are given.
fn failures_for(
    name: &str,
    landed: bool,
    refusals: Vec<(Vec<Platform>, String)>,
) -> Vec<InstallFailure> {
    let failure = |platforms, reason| InstallFailure {
        name: name.to_string(),
        platforms,
        reason,
    };
    if !landed && refusals.is_empty() {
        return vec![failure(Vec::new(), "no target platforms".to_string())];
    }
    let mut failures: Vec<InstallFailure> = Vec::new();
    for (platforms, reason) in refusals {
        match failures.iter_mut().find(|known| known.reason == reason) {
            Some(known) => known.platforms.extend(platforms),
            None => failures.push(failure(platforms, reason)),
        }
    }
    if !landed && let [only] = failures.as_mut_slice() {
        only.platforms.clear();
    }
    failures
}

/// Install several named artifacts in one pass, into each of `targets`.
///
/// Best-effort along two axes: each name is installed independently, and each
/// target platform is attempted independently. A name yields one
/// [`InstallResult`] per platform it lands on. A failure on one platform (such
/// as a locally-modified copy) keeps the successes on the others, and every
/// target that failed is reported in `failed`. Backs
/// `cmx {skill,agent} install <name>...`.
pub fn install_many(
    names: &[String],
    kind: ArtifactKind,
    scope: InstallScope,
    force: Force,
    targets: &[Platform],
    ctx: &AppContext<'_>,
) -> Result<InstallManyResult> {
    let sources = crate::config::load_sources(ctx.fs, ctx.paths)?;
    let groups = group_targets(targets, kind, scope);
    let mut installed = Vec::new();
    let mut failed = Vec::new();
    for name in names {
        let (source_name, artifact_name) = parse_name_with_sources(name, &sources);
        let mut landed = false;
        let mut refusals = Vec::new();
        for group in &groups {
            let pv = ctx.paths.with_platform(group[0]);
            let pctx = ctx.with_paths(&pv);
            match install_resolved(
                source_name,
                artifact_name,
                kind,
                scope,
                force,
                &group[1..],
                &pctx,
            ) {
                Ok(r) => {
                    landed = true;
                    installed.push(r);
                }
                Err(e) => refusals.push((group.clone(), e.to_string())),
            }
        }
        failed.extend(failures_for(name, landed, refusals));
    }
    Ok(InstallManyResult {
        kind,
        installed,
        failed,
    })
}

/// Update an already-installed artifact to the latest version from its
/// pinned source (looked up from the lock file, not re-resolved by name).
/// Backs `cmx {agent,skill} update <name>`.
pub fn update(
    name: &str,
    kind: ArtifactKind,
    force: Force,
    ctx: &AppContext<'_>,
) -> Result<UpdateResult> {
    let Some((entry, scope)) = find_group_entry(name, kind, ctx)? else {
        return Err(CliError::ArtifactNotInstalled {
            kind,
            name: name.to_string(),
            hint: crate::suggestions::installed_artifact_hint(
                name,
                Some(kind),
                crate::suggestions::SearchedScope::Both,
                ctx,
            ),
        });
    };
    let updated = install_resolved(Some(&entry.source.repo), name, kind, scope, force, &[], ctx)?;
    let sibling_drifted_platforms = drifted_sibling_platforms(name, kind, scope, &updated, ctx)?;
    Ok(UpdateResult {
        updated,
        sibling_drifted_platforms,
    })
}

/// The record of `kind` `name` the active platform reads, global scope first,
/// whichever platform sharing its directory holds it.
fn find_group_entry(
    name: &str,
    kind: ArtifactKind,
    ctx: &AppContext<'_>,
) -> Result<Option<(LockEntry, InstallScope)>> {
    for scope in InstallScope::ALL {
        if let Some(entry) = sharing::load_group_lock(scope, ctx)?.entry(name, kind) {
            return Ok(Some((entry.clone(), scope)));
        }
    }
    Ok(None)
}

/// Install every available artifact of `kind` from the sources into each of
/// `targets`, skipping the ones that are up to date there.
///
/// Best-effort: each artifact is installed independently on each target. One
/// that fails is reported in `failed`, and the others are still attempted. An
/// error that applies to the whole batch, such as an unreadable lock file or a
/// platform that does not support `kind`, is returned before anything is
/// written. Backs `cmx {agent,skill} install --all`.
pub fn install_all(
    kind: ArtifactKind,
    scope: InstallScope,
    force: Force,
    targets: &[Platform],
    ctx: &AppContext<'_>,
) -> Result<BatchInstallResult> {
    let mut artifacts = source_iter::all_artifacts(ctx)?;
    artifacts.retain(|sa| sa.artifact.kind == kind);
    let mut groups = Vec::new();
    for group in group_targets(targets, kind, scope) {
        let pv = ctx.paths.with_platform(group[0]);
        pv.ensure_supports(kind)?;
        let lock = sharing::load_group_lock(scope, &ctx.with_paths(&pv))?;
        groups.push((group, lock));
    }

    let mut items = Vec::new();
    let mut failed = Vec::new();
    for (group, lock) in &groups {
        let pv = ctx.paths.with_platform(group[0]);
        let pctx = ctx.with_paths(&pv);
        for sa in &artifacts {
            match install_if_outdated(sa, lock, scope, force, &group[1..], &pctx) {
                Ok(Some(result)) => items.push(result),
                Ok(None) => {}
                Err(e) => failed.push(InstallFailure {
                    name: sa.artifact.name.clone(),
                    platforms: group.clone(),
                    reason: e.to_string(),
                }),
            }
        }
    }
    Ok(BatchInstallResult {
        items,
        failed,
        kind,
        is_update: false,
    })
}

/// Install `sa` onto the active platform, or give `None` when `lock` records it
/// as up to date with its source.
fn install_if_outdated(
    sa: &SourceArtifact,
    lock: &LockFile,
    scope: InstallScope,
    force: Force,
    also_record: &[Platform],
    ctx: &AppContext<'_>,
) -> Result<Option<InstallResult>> {
    let artifact = &sa.artifact;
    if let Some(lock_entry) = lock.entry(&artifact.name, artifact.kind) {
        let source_cs = checksum::checksum_artifact(&artifact.path, artifact.kind, ctx.fs)?;
        if !artifact_status::source_outdated(
            Some(lock_entry),
            &source_cs,
            artifact.version.as_deref(),
        ) {
            return Ok(None);
        }
    }
    install_resolved(
        Some(&sa.source_name),
        &artifact.name,
        artifact.kind,
        scope,
        force,
        also_record,
        ctx,
    )
    .map(Some)
}

/// Update every locked artifact of `kind` whose source is outdated relative
/// to its lock entry, across both global and local scope.
///
/// Best-effort: an artifact that fails is reported in `failed`, and the others
/// are still attempted. An error that applies to the whole batch, such as an
/// unreadable lock file or source, is returned before anything is written.
/// Backs `cmx {agent,skill} update --all`.
pub fn update_all(
    kind: ArtifactKind,
    force: Force,
    ctx: &AppContext<'_>,
) -> Result<BatchInstallResult> {
    ctx.paths.ensure_supports(kind)?;

    let all_source_info = source_iter::all_with_checksums(ctx)?;
    let mut locks = Vec::new();
    for scope in InstallScope::ALL {
        locks.push((scope, sharing::load_group_lock(scope, ctx)?));
    }

    let mut items = Vec::new();
    let mut failed = Vec::new();
    for (scope, lock) in &locks {
        for (name, entry) in &lock.packages {
            if entry.artifact_type != kind {
                continue;
            }

            if let Some(source_infos) = all_source_info.get(name, kind)
                && source_infos.iter().any(|si| {
                    si.source_name == entry.source.repo
                        && artifact_status::source_outdated(
                            Some(entry),
                            &si.checksum,
                            si.version.as_deref(),
                        )
                })
            {
                let source = Some(entry.source.repo.as_str());
                match install_resolved(source, name, kind, *scope, force, &[], ctx) {
                    Ok(result) => items.push(result),
                    Err(e) => failed.push(InstallFailure {
                        name: name.clone(),
                        platforms: vec![ctx.paths.platform],
                        reason: e.to_string(),
                    }),
                }
            }
        }
    }

    Ok(BatchInstallResult {
        items,
        failed,
        kind,
        is_update: true,
    })
}

// ---------------------------------------------------------------------------
// Private helpers
// ---------------------------------------------------------------------------

/// I/O facts gathered before the pure install decision is made.
///
/// `pub(crate)` so `cmx set activate`/`deactivate` (see `sets.rs`) can reuse the
/// same drift/already-installed detection install itself uses, rather than
/// reimplementing it.
pub(crate) struct InstallFacts {
    /// The installed copy holds edits an install would overwrite (see
    /// [`LocalModification::conflicts_with_install`](crate::local_modification::LocalModification::conflicts_with_install)).
    pub(crate) locally_modified: bool,
    /// Something is on disk at the artifact's install path.
    pub(crate) already_installed: bool,
    /// A lock file at this scope records this artifact (of this kind) for the
    /// active platform or one sharing its directory — a known baseline the on-disk
    /// copy was checked against.
    pub(crate) tracked: bool,
}

/// Gather the I/O facts needed to decide whether an install should proceed.
/// All filesystem access for the decision lives here; the caller passes the
/// result to the pure [`decide_install`].
///
/// `install_checksum` is the checksum the install is about to write; a copy
/// already equal to it is not treated as locally modified. Pass `None` when
/// nothing is about to be written (e.g. `cmx set deactivate` probing drift).
///
/// An artifact of the other kind with the same name takes over the lock entry when it is
/// installed later. The copy here is then untracked, but cmx may well have installed
/// it, and the checksum that could show it unedited is gone. It counts as locally
/// modified unless it is what the install writes, so edits are not lost without `--force`.
pub(crate) fn gather_install_facts(
    artifact_name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    force: Force,
    install_checksum: Option<&str>,
    ctx: &AppContext<'_>,
) -> Result<InstallFacts> {
    let lock = sharing::load_group_lock(scope, ctx)?;
    let lock_entry = lock.entry(artifact_name, kind);
    let already_installed = ctx.paths.is_installed(kind, artifact_name, scope, ctx.fs);
    let record_replaced = lock_entry.is_none() && lock.packages.contains_key(artifact_name);
    let locally_modified = if record_replaced && already_installed {
        let path = ctx.paths.require_installed_artifact_path(kind, artifact_name, scope)?;
        let on_disk = checksum::checksum_artifact(&path, kind, ctx.fs)?;
        Some(on_disk.as_str()) != install_checksum
    } else {
        local_modification::for_artifact(artifact_name, kind, scope, lock_entry, ctx)?
            .conflicts_with_install(install_checksum)
    };
    Ok(InstallFacts {
        locally_modified: locally_modified && (!force.is_yes() || already_installed),
        already_installed,
        tracked: lock_entry.is_some(),
    })
}

/// What an install puts in place, and which lock files record it.
struct NewCopy<'a> {
    source_path: &'a Path,
    source_checksum: &'a str,
    /// The active platform, the other requested ones that read the copy, and every
    /// one that reads it and had an entry. A copy has one record, so they all get
    /// the same entry, whatever source an older one named.
    recorded: &'a [Platform],
}

/// Put the new copy in place and record it in the lock files.
///
/// Either all of it happens or none: until both guards are released at the end,
/// an error restores the previous copy (or removes a fresh one) and the lock
/// files, so what is on disk always matches what is recorded.
fn commit_install(
    plan: &InstallPlan,
    kind: ArtifactKind,
    scope: InstallScope,
    new_copy: &NewCopy<'_>,
    decision: &InstallDecision,
    ctx: &AppContext<'_>,
) -> Result<()> {
    let locks = LockRollback::capture(scope, new_copy.recorded.iter().copied(), ctx.fs, ctx.paths);
    let mut copies = Replacements::new(ctx.fs);

    let dest_path = installed_copy_path(plan, kind, ctx.paths.platform);
    let existing = if decision.replace_existing {
        Existing::Discard
    } else {
        Existing::Keep
    };
    copies.replace(&dest_path, existing, |staging| {
        copy::copy_artifact(new_copy.source_path, staging, kind, &plan.artifact_name, ctx)
    })?;
    let installed_checksum = checksum::checksum_artifact(&dest_path, kind, ctx.fs)?;
    let now = crate::timestamp::to_rfc3339(ctx.clock.now());

    let entry =
        build_lock_entry(plan, kind, new_copy.source_checksum.to_string(), installed_checksum, now);
    for &platform in new_copy.recorded {
        lockfile::mutate(scope, ctx.fs, &ctx.paths.with_platform(platform), |lock| {
            lock.packages.insert(plan.artifact_name.clone(), entry.clone());
        })?;
    }

    locks.keep();
    copies.commit();
    Ok(())
}

/// Where `plan`'s artifact lives once installed on `platform`: the file or
/// directory an install puts in place. Inside
/// `plan.dest_dir`, with the platform's own agent extension — `.toml` for a
/// platform that transforms agents to Codex TOML — so it is the same path
/// [`ConfigPaths::installed_artifact_path`] resolves for that platform.
pub(crate) fn installed_copy_path(
    plan: &InstallPlan,
    kind: ArtifactKind,
    platform: Platform,
) -> PathBuf {
    kind.installed_path(&plan.artifact_name, &plan.dest_dir, platform.agent_extension())
}

/// Compute the destination directory and relative source path for an install.
/// Pure function — no filesystem access.
pub(crate) fn plan_install(
    artifact_name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    found: &source_iter::SourceArtifact,
    paths: &ConfigPaths,
) -> Result<InstallPlan> {
    let dest_dir = paths.require_install_dir(kind, scope)?;
    let relative_path = types::relative_path_string(&found.artifact.path, &found.source_root);
    Ok(InstallPlan {
        artifact_name: artifact_name.to_string(),
        version: found.artifact.version.clone(),
        source_name: found.source_name.clone(),
        source_root: found.source_root.clone(),
        dest_dir,
        relative_path,
    })
}

/// Resolved decisions for a single install operation — pure, no gateway access.
pub(crate) struct InstallDecision {
    /// True when the install should be blocked because the artifact was locally
    /// modified and `--force` was not passed.
    pub blocked: bool,
    /// True when the new copy takes the place of the existing one, so files the
    /// source no longer ships (and local-only files after `--force`) do not
    /// linger. False when it is laid over it.
    pub replace_existing: bool,
}

/// Pure decision function: given pre-gathered facts, return the install decisions.
/// No gateway access — all I/O must happen in the shell before calling this.
///
/// An existing copy is replaced whole when `--force` is
/// passed or when it is tracked: a tracked copy that is not blocked has been
/// proven to match a known baseline, so every file in it is one cmx put there
/// and removing files the source dropped loses nothing. An untracked copy has
/// no baseline, so without `--force` the install overlays it and leaves any
/// extra files in place rather than risk deleting hand-authored work.
pub(crate) fn decide_install(facts: &InstallFacts, force: Force) -> InstallDecision {
    InstallDecision {
        blocked: facts.locally_modified && !force.is_yes(),
        replace_existing: facts.already_installed && (force.is_yes() || facts.tracked),
    }
}

fn drifted_sibling_platforms(
    artifact_name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    updated: &InstallResult,
    ctx: &AppContext<'_>,
) -> Result<Vec<Platform>> {
    let updated_checksum = if kind == ArtifactKind::Skill {
        let updated_path = ctx.paths.require_installed_artifact_path(kind, artifact_name, scope)?;
        Some(checksum::checksum_artifact(&updated_path, kind, ctx.fs)?)
    } else {
        None
    };

    let same_copy = sharing::sharing(updated.platform, kind, scope);
    let candidates: Vec<Platform> = crate::config::managed_or_all_platforms(ctx.fs, ctx.paths)?
        .into_iter()
        .filter(|platform| !same_copy.contains(platform))
        .collect();

    let drifted = crate::platform_copies::gather_platform_copies(
        &candidates,
        kind,
        artifact_name,
        scope,
        ctx,
        |copy| {
            let pv = ctx.paths.with_platform(copy.readers[0]);
            let lock = sharing::load_group_lock(scope, &ctx.with_paths(&pv))?;
            let Some(entry) = lock.entry(artifact_name, kind) else {
                return Ok(None);
            };

            let sibling_checksum = checksum::checksum_artifact(&copy.path, kind, ctx.fs)?;
            let lock_drifted = entry.installed_checksum != sibling_checksum;
            let diverged_from_updated =
                updated_checksum.as_ref().is_some_and(|checksum| checksum != &sibling_checksum);
            Ok((lock_drifted || diverged_from_updated).then_some(copy.named))
        },
    )?
    .into_iter()
    .flatten()
    .collect();

    Ok(drifted)
}

/// Pure builder: construct a `LockEntry` from plan data and pre-computed checksums.
/// The shell passes `installed_at` (an RFC 3339 timestamp); no I/O inside.
fn build_lock_entry(
    plan: &InstallPlan,
    kind: ArtifactKind,
    source_checksum: String,
    installed_checksum: String,
    installed_at: String,
) -> LockEntry {
    LockEntry::new(
        kind,
        plan.version.clone(),
        LockSource::new(&plan.source_name, &plan.relative_path),
        source_checksum,
        installed_checksum,
        installed_at,
    )
}

fn parse_name_with_sources<'a>(name: &'a str, sources: &SourcesFile) -> (Option<&'a str>, &'a str) {
    let mut resolved: Option<(Option<&'a str>, &'a str)> = None;
    for (idx, _) in name.match_indices(':') {
        let candidate = &name[..idx];
        if sources.sources.contains_key(candidate) {
            resolved = Some((Some(candidate), &name[idx + 1..]));
        }
    }

    resolved.unwrap_or((None, name))
}

pub(crate) fn collect_discarded_paths(
    kind: ArtifactKind,
    installed_path: &Path,
    source_path: &Path,
    ctx: &AppContext<'_>,
) -> Result<Vec<PathBuf>> {
    let changes = file_changes_between(kind, installed_path, source_path, ctx)?;
    Ok(changes
        .into_iter()
        .map(|change| crate::diff::changed_target_path(installed_path, &change, ctx.fs))
        .collect())
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
