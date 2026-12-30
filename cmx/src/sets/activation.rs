//! Set activation and deactivation logic.

use crate::error::{CliError, Result};
use crate::flags::{Force, RunMode};
use std::collections::{HashMap, HashSet};

use crate::config;
use crate::context::AppContext;
use crate::install::{self, InstallFailure};
use crate::platform::Platform;
use crate::platform_copies::gather_platform_copies;
use crate::sharing;
use crate::source_iter;
use crate::types::{ArtifactKind, InstallScope, SetMember, SetState, SetsFile, SourcesFile};
use crate::uninstall;

use super::{
    MemberActivateOutcome, MemberActivateStatus, MemberActivateTarget, MemberDeactivateOutcome,
    MemberDeactivateStatus, MemberDeactivateTarget, SetActivateResult, SetDeactivateResult,
};

/// Install every member of `name` from its pinned source, into the normally
/// resolved install targets (a set does not pin platforms). Best-effort: a
/// member whose pinned source is no longer registered, or cannot provide it, is
/// reported unresolvable and the rest still proceed; a member that fails to install on
/// some target platforms is reported partially installed, and one that fails on
/// all of them is reported failed. Idempotent — already-installed members are
/// harmless no-ops (`install`'s own `decide_install`), so re-running `activate`
/// doubles as "repair this set back to fully installed."
///
/// Agents and skills are both planned before either is installed, so an error
/// that stops the whole operation comes before anything is written.
///
/// The set's state is persisted as `Active` once at least one resolvable
/// member installed on at least one platform (or immediately, for an empty
/// set) — never on a run where every member was unresolvable/failed. Without
/// `--apply`, no install calls or state writes occur; the command only
/// describes the concrete plan.
pub fn activate(
    name: &str,
    mode: RunMode,
    scope: InstallScope,
    ctx: &AppContext<'_>,
) -> Result<SetActivateResult> {
    let sets = config::load_sets(scope, ctx.fs, ctx.paths)?;
    let def = sets.sets.get(name).ok_or_else(|| CliError::SetNotFound {
        name: name.to_string(),
    })?;
    let sources = config::load_sources(ctx.fs, ctx.paths)?;

    let members_is_empty = def.members.is_empty();
    let (resolvable, mut statuses) = partition_members(&def.members, &sources);

    let mut plans = Vec::new();
    for kind in [ArtifactKind::Agent, ArtifactKind::Skill] {
        let (plan, unresolvable) = plan_kind(kind, &resolvable, scope, ctx)?;
        plans.push(plan);
        statuses.extend(unresolvable);
    }
    for plan in plans {
        statuses.extend(activate_kind(plan, scope, mode, ctx)?);
    }

    let any_failed = statuses.iter().any(|s| {
        matches!(
            s.outcome,
            MemberActivateOutcome::Unresolvable(_)
                | MemberActivateOutcome::PartiallyInstalled(_)
                | MemberActivateOutcome::Failed(_)
        )
    });

    persist_active_state(name, members_is_empty, &statuses, mode, scope, ctx)?;

    Ok(SetActivateResult {
        name: name.to_string(),
        members: statuses,
        any_failed,
        apply: mode.is_apply(),
    })
}

/// The members of one kind to install, and where.
struct KindPlan {
    kind: ArtifactKind,
    install_targets: Vec<Platform>,
    members: Vec<PlannedMember>,
}

struct PlannedMember {
    name: String,
    /// `<source>:<name>`, which is how `install` is asked for it.
    pin: String,
    targets: Vec<MemberActivateTarget>,
    /// Whether any target platform had the member before this run.
    already_installed: bool,
}

fn unresolvable(member: &SetMember, reason: String) -> MemberActivateStatus {
    MemberActivateStatus {
        kind: member.kind,
        name: member.name.clone(),
        outcome: MemberActivateOutcome::Unresolvable(reason),
        targets: Vec::new(),
    }
}

/// Partition `members` into resolvable (source registered) and unresolvable
/// (missing source pin or unregistered source), returning the statuses for the
/// unresolvable ones alongside the resolvable member list.
fn partition_members(
    members: &[SetMember],
    sources: &SourcesFile,
) -> (Vec<SetMember>, Vec<MemberActivateStatus>) {
    let mut statuses = Vec::new();
    let mut resolvable = Vec::new();
    for m in members {
        match &m.source {
            Some(src) if sources.sources.contains_key(src) => resolvable.push(m.clone()),
            Some(src) => {
                statuses.push(unresolvable(m, format!("source '{src}' is not registered")));
            }
            None => statuses.push(unresolvable(m, "no source pin recorded".to_string())),
        }
    }
    (resolvable, statuses)
}

/// Plan the `resolvable` members of the given `kind`, writing nothing. Returns
/// the plan, and a status for each member that its source cannot provide.
fn plan_kind(
    kind: ArtifactKind,
    resolvable: &[SetMember],
    scope: InstallScope,
    ctx: &AppContext<'_>,
) -> Result<(KindPlan, Vec<MemberActivateStatus>)> {
    let mut plan = KindPlan {
        kind,
        install_targets: Vec::new(),
        members: Vec::new(),
    };
    let mut statuses = Vec::new();
    let members: Vec<&SetMember> = resolvable.iter().filter(|m| m.kind == kind).collect();
    if members.is_empty() {
        return Ok((plan, statuses));
    }

    plan.install_targets = install::resolve_targets(None, kind, scope, ctx)?;
    for m in members {
        match build_activation_targets(m, scope, &plan.install_targets, ctx) {
            Ok(targets) => plan.members.push(PlannedMember {
                name: m.name.clone(),
                pin: format!("{}:{}", m.source.as_deref().unwrap_or_default(), m.name),
                targets,
                already_installed: plan.install_targets.iter().any(|&platform| {
                    let paths = ctx.paths.with_platform(platform);
                    paths.is_installed(kind, &m.name, scope, ctx.fs)
                }),
            }),
            Err(error) => statuses.push(unresolvable(m, error.to_string())),
        }
    }
    Ok((plan, statuses))
}

/// Install the planned members when `mode` is [`RunMode::Apply`], returning
/// their per-member statuses.
fn activate_kind(
    plan: KindPlan,
    scope: InstallScope,
    mode: RunMode,
    ctx: &AppContext<'_>,
) -> Result<Vec<MemberActivateStatus>> {
    let kind = plan.kind;
    // Failures by pin: one member can fail for a different reason on each platform.
    let mut failed: HashMap<String, Vec<InstallFailure>> = HashMap::new();
    let mut landed: HashSet<String> = HashSet::new();
    if mode.is_apply() && !plan.members.is_empty() {
        let pinned: Vec<String> = plan.members.iter().map(|m| m.pin.clone()).collect();
        let result =
            install::install_many(&pinned, kind, scope, Force::No, &plan.install_targets, ctx)?;
        for failure in result.failed {
            failed.entry(failure.name.clone()).or_default().push(failure);
        }
        landed.extend(result.installed.into_iter().map(|copy| copy.artifact_name));
    }

    let mut statuses = Vec::new();
    for m in plan.members {
        let outcome = if let Some(failures) = failed.remove(&m.pin) {
            if landed.contains(&m.name) {
                MemberActivateOutcome::PartiallyInstalled(failures)
            } else {
                MemberActivateOutcome::Failed(failures)
            }
        } else if m.already_installed {
            MemberActivateOutcome::AlreadyInstalled
        } else {
            MemberActivateOutcome::Installed
        };
        statuses.push(MemberActivateStatus {
            kind,
            name: m.name,
            outcome,
            targets: m.targets,
        });
    }
    Ok(statuses)
}

/// Persist the `Active` state for the set when `mode` is [`RunMode::Apply`]
/// and at least one member installed on at least one platform (or the set is
/// empty).
fn persist_active_state(
    name: &str,
    members_is_empty: bool,
    statuses: &[MemberActivateStatus],
    mode: RunMode,
    scope: InstallScope,
    ctx: &AppContext<'_>,
) -> Result<()> {
    if !mode.is_apply() {
        return Ok(());
    }
    let any_installed_ok = statuses.iter().any(|s| {
        matches!(
            s.outcome,
            MemberActivateOutcome::Installed
                | MemberActivateOutcome::AlreadyInstalled
                | MemberActivateOutcome::PartiallyInstalled(_)
        )
    });
    if members_is_empty || any_installed_ok {
        config::mutate_sets(scope, ctx.fs, ctx.paths, |sets| -> Result<()> {
            if let Some(d) = sets.sets.get_mut(name) {
                d.state = SetState::Active;
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// Uninstall every member of `name`, reference-counted against other active
/// sets and guarded against clobbering local edits.
///
/// A member still claimed by another `Active` set is retained (only the
/// claim is dropped, per `SETS.md`'s reference-counting rule). A member with
/// local edits (the same drift detection `install` uses) blocks that
/// member's uninstall unless `force` is passed. Best-effort: a member that
/// cannot be uninstalled is reported failed and the rest still proceed. The
/// set's state is persisted as `Inactive` only when no member was drift-blocked
/// or failed — a partially deactivated set stays `Active` so `set show`/`doctor` can surface the gap
/// (see `SETS.md`, "Drift is surfaced, not auto-corrected"). Without
/// `--apply`, no uninstall calls or state writes occur.
pub fn deactivate(
    name: &str,
    force: Force,
    mode: RunMode,
    scope: InstallScope,
    ctx: &AppContext<'_>,
) -> Result<SetDeactivateResult> {
    let sets = config::load_sets(scope, ctx.fs, ctx.paths)?;
    let def = sets
        .sets
        .get(name)
        .ok_or_else(|| CliError::SetNotFound {
            name: name.to_string(),
        })?
        .clone();

    let candidates = config::managed_or_all_platforms(ctx.fs, ctx.paths)?;

    let members: Vec<MemberDeactivateStatus> = def
        .members
        .iter()
        .map(|m| {
            let holder = held_by_other_active_set(m.kind, &m.name, name, &sets);
            deactivate_member(m, holder, &candidates, force, mode, scope, ctx)
        })
        .collect();
    let any_blocked = members
        .iter()
        .any(|m| matches!(m.outcome, MemberDeactivateOutcome::DriftBlocked));
    let any_failed =
        members.iter().any(|m| matches!(m.outcome, MemberDeactivateOutcome::Failed(_)));

    if mode.is_apply() && !any_blocked && !any_failed {
        config::mutate_sets(scope, ctx.fs, ctx.paths, |sets| -> Result<()> {
            if let Some(d) = sets.sets.get_mut(name) {
                d.state = SetState::Inactive;
            }
            Ok(())
        })?;
    }

    Ok(SetDeactivateResult {
        name: name.to_string(),
        members,
        any_blocked,
        any_failed,
        apply: mode.is_apply(),
    })
}

/// Uninstall one member, or say why it stays. `holder` is another active set that
/// claims it. Any error becomes the outcome of this member alone.
fn deactivate_member(
    member: &SetMember,
    holder: Option<String>,
    candidates: &[Platform],
    force: Force,
    mode: RunMode,
    scope: InstallScope,
    ctx: &AppContext<'_>,
) -> MemberDeactivateStatus {
    let status = |outcome, targets| MemberDeactivateStatus {
        kind: member.kind,
        name: member.name.clone(),
        outcome,
        targets,
    };
    let targets = match member_deactivate_targets(member, candidates, scope, ctx) {
        Ok(targets) => targets,
        Err(error) => {
            return status(MemberDeactivateOutcome::Failed(error.to_string()), Vec::new());
        }
    };
    let drifted = targets.iter().any(|target| !target.discarded_paths.is_empty());
    let outcome = if targets.is_empty() {
        MemberDeactivateOutcome::NotInstalled
    } else if let Some(holder) = holder {
        MemberDeactivateOutcome::Retained(holder)
    } else if drifted && !force.is_yes() {
        MemberDeactivateOutcome::DriftBlocked
    } else if mode.is_apply()
        && let Err(error) = uninstall::uninstall(&member.name, member.kind, scope, None, ctx)
    {
        MemberDeactivateOutcome::Failed(error.to_string())
    } else {
        MemberDeactivateOutcome::Uninstalled
    };
    status(outcome, targets)
}

fn build_activation_targets(
    member: &SetMember,
    scope: InstallScope,
    targets: &[Platform],
    ctx: &AppContext<'_>,
) -> Result<Vec<MemberActivateTarget>> {
    let found = source_iter::find_unique(&member.name, member.kind, member.source.as_deref(), ctx)?;
    let mut plans = Vec::new();
    let seen = sharing::seen_platforms(ctx);
    for group in install::group_targets(targets, member.kind, scope) {
        let platform = group[0];
        let pv = ctx.paths.with_platform(platform);
        let plan = install::plan_install(&member.name, member.kind, scope, &found, &pv)?;
        let target_path = install::installed_copy_path(&plan, member.kind, platform);
        plans.push(MemberActivateTarget {
            platforms: sharing::sharing(platform, member.kind, scope)
                .into_iter()
                .filter(|reader| seen.contains(reader) || group.contains(reader))
                .collect(),
            source_path: found.artifact.path.clone(),
            target_path,
            version: found.artifact.version.clone(),
        });
    }
    Ok(plans)
}

fn member_deactivate_targets(
    member: &SetMember,
    candidates: &[Platform],
    scope: InstallScope,
    ctx: &AppContext<'_>,
) -> Result<Vec<MemberDeactivateTarget>> {
    let source_artifact = member.source.as_deref().and_then(|source| {
        source_iter::find_unique(&member.name, member.kind, Some(source), ctx).ok()
    });
    // Use the first platform in each shared-dir group to probe install facts;
    // platforms sharing a dir share the same physical files, so one probe suffices.
    gather_platform_copies(candidates, member.kind, &member.name, scope, ctx, |copy| {
        let artifact_path = copy.path;
        let platform_paths = ctx.paths.with_platform(copy.readers[0]);
        let pctx = ctx.with_paths(&platform_paths);
        let facts = install::gather_install_facts(
            &member.name,
            member.kind,
            scope,
            Force::No,
            None,
            &pctx,
        )?;
        if !facts.already_installed {
            return Ok(None);
        }
        let discarded_paths = if facts.locally_modified {
            if let Some(source_artifact) = &source_artifact {
                install::collect_discarded_paths(
                    member.kind,
                    &artifact_path,
                    &source_artifact.artifact.path,
                    &pctx,
                )?
            } else {
                vec![artifact_path.clone()]
            }
        } else {
            Vec::new()
        };
        Ok(Some(MemberDeactivateTarget {
            platforms: copy.named,
            artifact_path,
            discarded_paths,
        }))
    })
}

/// The name of another `Active` set that still claims `(kind, member_name)`,
/// if any — the reference-counting check that keeps `deactivate` from
/// uninstalling a member a sibling set still needs (see `SETS.md`, "Lifecycle
/// semantics").
fn held_by_other_active_set(
    kind: ArtifactKind,
    member_name: &str,
    this_set: &str,
    sets: &SetsFile,
) -> Option<String> {
    sets.sets.iter().find_map(|(set_name, other_def)| {
        if set_name == this_set || other_def.state != SetState::Active {
            return None;
        }
        other_def
            .members
            .iter()
            .any(|m| m.kind == kind && m.name == member_name)
            .then(|| set_name.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::flags::{Force, RunMode};
    use crate::gateway::Filesystem;
    use crate::test_support::TestContext;
    use crate::types::{ArtifactKind, InstallScope, SetMember, SetState};

    fn seed_members(
        set_name: &str,
        members: Vec<SetMember>,
        scope: InstallScope,
        ctx: &AppContext<'_>,
    ) {
        config::mutate_sets(scope, ctx.fs, ctx.paths, |sets| -> Result<()> {
            sets.sets.get_mut(set_name).unwrap().members = members;
            Ok(())
        })
        .unwrap();
    }

    fn pinned_agent(name: &str, source: &str) -> SetMember {
        SetMember {
            kind: ArtifactKind::Agent,
            name: name.to_string(),
            source: Some(source.to_string()),
        }
    }

    fn pinned_skill(name: &str, source: &str) -> SetMember {
        SetMember {
            kind: ArtifactKind::Skill,
            name: name.to_string(),
            source: Some(source.to_string()),
        }
    }

    #[test]
    fn partition_members_separates_resolvable_from_unresolvable() {
        let t = TestContext::new();
        crate::test_support::setup_source_with_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "rust-craftsperson",
        );
        let ctx = t.ctx();
        let sources = crate::config::load_sources(ctx.fs, ctx.paths).unwrap();

        let members = vec![
            SetMember {
                kind: ArtifactKind::Agent,
                name: "rust-craftsperson".to_string(),
                source: Some("guidelines".to_string()),
            },
            SetMember {
                kind: ArtifactKind::Skill,
                name: "ghost-skill".to_string(),
                source: Some("gone-source".to_string()),
            },
            SetMember {
                kind: ArtifactKind::Skill,
                name: "no-pin".to_string(),
                source: None,
            },
        ];

        let (resolvable, unresolvable) = partition_members(&members, &sources);
        assert_eq!(resolvable.len(), 1, "only the registered-source member is resolvable");
        assert_eq!(resolvable[0].name, "rust-craftsperson");
        assert_eq!(unresolvable.len(), 2, "unregistered-source and no-pin both unresolvable");
        assert!(matches!(unresolvable[0].outcome, MemberActivateOutcome::Unresolvable(_)));
        assert!(matches!(unresolvable[1].outcome, MemberActivateOutcome::Unresolvable(_)));
    }

    #[test]
    fn activate_installs_all_members_and_sets_state_active() {
        let t = TestContext::new();
        crate::test_support::setup_source_with_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "rust-craftsperson",
        );
        crate::test_support::setup_source_with_skill(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "foundry",
            "1.0.0",
        );
        let ctx = t.ctx();
        crate::sets::create("rust-work", None, None, InstallScope::Global, &ctx).unwrap();
        seed_members(
            "rust-work",
            vec![
                pinned_agent("rust-craftsperson", "guidelines"),
                pinned_skill("foundry", "guidelines"),
            ],
            InstallScope::Global,
            &ctx,
        );

        let result = activate("rust-work", RunMode::Apply, InstallScope::Global, &ctx).unwrap();
        assert!(!result.any_failed);
        assert!(t.paths.is_installed(
            ArtifactKind::Agent,
            "rust-craftsperson",
            InstallScope::Global,
            &t.fs
        ));
        assert!(
            t.paths
                .is_installed(ArtifactKind::Skill, "foundry", InstallScope::Global, &t.fs)
        );

        let sets = config::load_sets(InstallScope::Global, &t.fs, &t.paths).unwrap();
        assert_eq!(sets.sets.get("rust-work").unwrap().state, SetState::Active);
    }

    #[test]
    fn activate_is_idempotent_on_already_installed_members() {
        let t = TestContext::new();
        crate::test_support::setup_source_with_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "rust-craftsperson",
        );
        let ctx = t.ctx();
        crate::sets::create("rust-work", None, None, InstallScope::Global, &ctx).unwrap();
        seed_members(
            "rust-work",
            vec![pinned_agent("rust-craftsperson", "guidelines")],
            InstallScope::Global,
            &ctx,
        );

        activate("rust-work", RunMode::Apply, InstallScope::Global, &ctx).unwrap();
        let second = activate("rust-work", RunMode::Apply, InstallScope::Global, &ctx).unwrap();

        assert!(!second.any_failed);
        assert!(matches!(second.members[0].outcome, MemberActivateOutcome::AlreadyInstalled));
        let sets = config::load_sets(InstallScope::Global, &t.fs, &t.paths).unwrap();
        assert_eq!(sets.sets.get("rust-work").unwrap().state, SetState::Active);
    }

    #[test]
    fn activate_reports_unresolvable_source_installs_rest_and_fails() {
        let t = TestContext::new();
        crate::test_support::setup_source_with_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "rust-craftsperson",
        );
        let ctx = t.ctx();
        crate::sets::create("rust-work", None, None, InstallScope::Global, &ctx).unwrap();
        seed_members(
            "rust-work",
            vec![
                pinned_agent("rust-craftsperson", "guidelines"),
                pinned_skill("ghost-skill", "gone-source"),
            ],
            InstallScope::Global,
            &ctx,
        );

        let result = activate("rust-work", RunMode::Apply, InstallScope::Global, &ctx).unwrap();
        assert!(result.any_failed);
        assert!(
            t.paths.is_installed(
                ArtifactKind::Agent,
                "rust-craftsperson",
                InstallScope::Global,
                &t.fs
            ),
            "the resolvable member still installs"
        );
        let ghost = result.members.iter().find(|m| m.name == "ghost-skill").unwrap();
        assert!(matches!(ghost.outcome, MemberActivateOutcome::Unresolvable(_)));

        // At least one resolvable member installed, so the set is still marked Active.
        let sets = config::load_sets(InstallScope::Global, &t.fs, &t.paths).unwrap();
        assert_eq!(sets.sets.get("rust-work").unwrap().state, SetState::Active);
    }

    /// Activate a set whose one skill is managed for Claude and Codex, after the
    /// copies of `edited` were changed by hand. Returns the result and the set's state.
    fn activate_after_edits(edited: &[Platform]) -> (SetActivateResult, SetState) {
        let t = TestContext::new();
        crate::test_support::setup_source_with_skill(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "focus",
            "1.0.0",
        );
        let platforms = [Platform::Claude, Platform::Codex];
        let config = crate::types::CmxConfig {
            platforms: platforms.to_vec(),
            ..Default::default()
        };
        config::save_config(&config, &t.fs, &t.paths).unwrap();
        let ctx = t.ctx();
        let (kind, scope) = (ArtifactKind::Skill, InstallScope::Global);
        crate::sets::create("work", None, None, scope, &ctx).unwrap();
        seed_members("work", vec![pinned_skill("focus", "guidelines")], scope, &ctx);
        install::install_many(&["focus".to_string()], kind, scope, Force::No, &platforms, &ctx)
            .unwrap();
        for &platform in edited {
            let copy = t
                .paths
                .with_platform(platform)
                .require_installed_artifact_path(kind, "focus", scope)
                .unwrap();
            t.fs.add_file(copy.join("SKILL.md"), "edited by hand");
        }

        let result = activate("work", RunMode::Apply, scope, &ctx).unwrap();
        let state = config::load_sets(scope, &t.fs, &t.paths).unwrap().sets["work"].state;
        (result, state)
    }

    #[test]
    fn activate_reports_a_member_that_one_platform_refused_as_partially_installed() {
        let (result, state) = activate_after_edits(&[Platform::Claude]);

        assert!(result.any_failed);
        let MemberActivateOutcome::PartiallyInstalled(failures) = &result.members[0].outcome else {
            panic!("unexpected: {:?}", result.members[0].outcome);
        };
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].platforms, [Platform::Claude]);
        assert!(failures[0].reason.contains("local modifications"), "{failures:?}");
        assert_eq!(state, SetState::Active, "a copy did land on the set's behalf");
    }

    #[test]
    fn activate_reports_a_member_that_every_platform_refused_as_failed() {
        let (result, state) = activate_after_edits(&[Platform::Claude, Platform::Codex]);

        assert!(result.any_failed);
        let MemberActivateOutcome::Failed(failures) = &result.members[0].outcome else {
            panic!("unexpected: {:?}", result.members[0].outcome);
        };
        assert_eq!(failures.len(), 1);
        assert!(failures[0].platforms.is_empty(), "{failures:?}");
        assert_eq!(state, SetState::Inactive);
    }

    #[test]
    fn activate_plan_names_the_codex_toml_as_an_agent_target() {
        let t = TestContext::for_platform(Platform::Codex);
        crate::test_support::setup_source_with_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "rust-craftsperson",
        );
        let ctx = t.ctx();
        crate::sets::create("rust-work", None, None, InstallScope::Global, &ctx).unwrap();
        seed_members(
            "rust-work",
            vec![pinned_agent("rust-craftsperson", "guidelines")],
            InstallScope::Global,
            &ctx,
        );
        let config = crate::types::CmxConfig {
            platforms: vec![Platform::Codex],
            ..Default::default()
        };
        config::save_config(&config, &t.fs, &t.paths).unwrap();

        let result = activate("rust-work", RunMode::Plan, InstallScope::Global, &ctx).unwrap();

        let target = &result.members[0].targets[0];
        assert_eq!(target.platforms, vec![Platform::Codex]);
        assert_eq!(
            target.target_path,
            std::path::PathBuf::from("/home/testuser/.codex/agents/rust-craftsperson.toml")
        );
    }

    #[test]
    fn activate_dry_run_makes_no_changes() {
        let t = TestContext::new();
        crate::test_support::setup_source_with_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "rust-craftsperson",
        );
        let ctx = t.ctx();
        crate::sets::create("rust-work", None, None, InstallScope::Global, &ctx).unwrap();
        seed_members(
            "rust-work",
            vec![pinned_agent("rust-craftsperson", "guidelines")],
            InstallScope::Global,
            &ctx,
        );

        let result = activate("rust-work", RunMode::Plan, InstallScope::Global, &ctx).unwrap();
        assert!(!result.apply);
        assert!(
            !t.paths.is_installed(
                ArtifactKind::Agent,
                "rust-craftsperson",
                InstallScope::Global,
                &t.fs
            ),
            "dry-run must not install anything"
        );
        let sets = config::load_sets(InstallScope::Global, &t.fs, &t.paths).unwrap();
        assert_eq!(sets.sets.get("rust-work").unwrap().state, SetState::Inactive);
    }

    #[test]
    fn deactivate_uninstalls_members_and_sets_state_inactive() {
        let t = TestContext::new();
        crate::test_support::setup_source_with_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "rust-craftsperson",
        );
        let ctx = t.ctx();
        crate::sets::create("rust-work", None, None, InstallScope::Global, &ctx).unwrap();
        seed_members(
            "rust-work",
            vec![pinned_agent("rust-craftsperson", "guidelines")],
            InstallScope::Global,
            &ctx,
        );
        activate("rust-work", RunMode::Apply, InstallScope::Global, &ctx).unwrap();

        let result =
            deactivate("rust-work", Force::No, RunMode::Apply, InstallScope::Global, &ctx).unwrap();
        assert!(!result.any_blocked);
        assert!(matches!(result.members[0].outcome, MemberDeactivateOutcome::Uninstalled));
        assert!(!t.paths.is_installed(
            ArtifactKind::Agent,
            "rust-craftsperson",
            InstallScope::Global,
            &t.fs
        ));
        let sets = config::load_sets(InstallScope::Global, &t.fs, &t.paths).unwrap();
        assert_eq!(sets.sets.get("rust-work").unwrap().state, SetState::Inactive);
    }

    #[test]
    fn deactivate_retains_member_held_by_another_active_set() {
        let t = TestContext::new();
        crate::test_support::setup_source_with_skill(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "foundry",
            "1.0.0",
        );
        let ctx = t.ctx();
        crate::sets::create("rust-work", None, None, InstallScope::Global, &ctx).unwrap();
        crate::sets::create("blog", None, None, InstallScope::Global, &ctx).unwrap();
        seed_members(
            "rust-work",
            vec![pinned_skill("foundry", "guidelines")],
            InstallScope::Global,
            &ctx,
        );
        seed_members(
            "blog",
            vec![pinned_skill("foundry", "guidelines")],
            InstallScope::Global,
            &ctx,
        );
        activate("rust-work", RunMode::Apply, InstallScope::Global, &ctx).unwrap();
        activate("blog", RunMode::Apply, InstallScope::Global, &ctx).unwrap();

        let result =
            deactivate("rust-work", Force::No, RunMode::Apply, InstallScope::Global, &ctx).unwrap();
        assert!(!result.any_blocked);
        assert!(matches!(
            result.members[0].outcome,
            MemberDeactivateOutcome::Retained(ref holder) if holder == "blog"
        ));
        assert!(
            t.paths
                .is_installed(ArtifactKind::Skill, "foundry", InstallScope::Global, &t.fs),
            "still held by 'blog', must not be uninstalled"
        );
    }

    #[test]
    fn deactivate_drift_guard_blocks_without_force_and_proceeds_with_force() {
        let t = TestContext::new();
        crate::test_support::setup_source_with_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "rust-craftsperson",
        );
        let ctx = t.ctx();
        crate::sets::create("rust-work", None, None, InstallScope::Global, &ctx).unwrap();
        seed_members(
            "rust-work",
            vec![pinned_agent("rust-craftsperson", "guidelines")],
            InstallScope::Global,
            &ctx,
        );
        activate("rust-work", RunMode::Apply, InstallScope::Global, &ctx).unwrap();

        // Simulate a local hand-edit of the installed copy.
        let installed_path = t
            .paths
            .installed_artifact_path(ArtifactKind::Agent, "rust-craftsperson", InstallScope::Global)
            .unwrap();
        t.fs.add_file(
            installed_path.clone(),
            "---\nname: rust-craftsperson\n---\nedited by hand\n",
        );

        let blocked =
            deactivate("rust-work", Force::No, RunMode::Apply, InstallScope::Global, &ctx).unwrap();
        assert!(blocked.any_blocked);
        assert!(matches!(blocked.members[0].outcome, MemberDeactivateOutcome::DriftBlocked));
        assert!(t.fs.file_exists(&installed_path), "drifted copy must be left in place");
        let sets = config::load_sets(InstallScope::Global, &t.fs, &t.paths).unwrap();
        assert_eq!(
            sets.sets.get("rust-work").unwrap().state,
            SetState::Active,
            "partial deactivation leaves the set Active"
        );

        let forced =
            deactivate("rust-work", Force::Yes, RunMode::Apply, InstallScope::Global, &ctx)
                .unwrap();
        assert!(!forced.any_blocked);
        assert!(matches!(forced.members[0].outcome, MemberDeactivateOutcome::Uninstalled));
        assert!(!t.fs.file_exists(&installed_path), "--force discards the edits and uninstalls");
        let sets = config::load_sets(InstallScope::Global, &t.fs, &t.paths).unwrap();
        assert_eq!(sets.sets.get("rust-work").unwrap().state, SetState::Inactive);
    }

    #[test]
    fn deactivate_dry_run_makes_no_changes() {
        let t = TestContext::new();
        crate::test_support::setup_source_with_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "rust-craftsperson",
        );
        let ctx = t.ctx();
        crate::sets::create("rust-work", None, None, InstallScope::Global, &ctx).unwrap();
        seed_members(
            "rust-work",
            vec![pinned_agent("rust-craftsperson", "guidelines")],
            InstallScope::Global,
            &ctx,
        );
        activate("rust-work", RunMode::Apply, InstallScope::Global, &ctx).unwrap();

        let result =
            deactivate("rust-work", Force::No, RunMode::Plan, InstallScope::Global, &ctx).unwrap();
        assert!(!result.apply);
        assert!(
            t.paths.is_installed(
                ArtifactKind::Agent,
                "rust-craftsperson",
                InstallScope::Global,
                &t.fs
            ),
            "dry-run must not uninstall anything"
        );
        let sets = config::load_sets(InstallScope::Global, &t.fs, &t.paths).unwrap();
        assert_eq!(sets.sets.get("rust-work").unwrap().state, SetState::Active);
    }

    /// The set `work` with the agent `reviewer` and the skill `focus`, both in the source.
    fn agent_and_skill_in_a_set() -> TestContext {
        let t = TestContext::new();
        crate::test_support::setup_source_with_agent(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "reviewer",
        );
        crate::test_support::setup_source_with_skill(
            &t.fs,
            &t.paths,
            "guidelines",
            "/src",
            "focus",
            "1.0.0",
        );
        let ctx = t.ctx();
        let scope = InstallScope::Global;
        crate::sets::create("work", None, None, scope, &ctx).unwrap();
        let members = vec![
            pinned_agent("reviewer", "guidelines"),
            pinned_skill("focus", "guidelines"),
        ];
        seed_members("work", members, scope, &ctx);
        t
    }

    /// Pi has skills and no agents, so only a skill needs its lock file.
    fn break_pi_lock(t: &TestContext) -> std::path::PathBuf {
        let path = t.paths.with_platform(Platform::Pi).lock_path(InstallScope::Global);
        t.fs.add_file(&path, "not JSON");
        path
    }

    fn state_of_work(t: &TestContext) -> SetState {
        config::load_sets(InstallScope::Global, &t.fs, &t.paths).unwrap().sets["work"].state
    }

    #[test]
    fn activate_reports_a_member_its_source_no_longer_has_and_installs_the_rest() {
        let t = agent_and_skill_in_a_set();
        let scope = InstallScope::Global;
        t.fs.remove_dir_all(std::path::Path::new("/src/focus")).unwrap();
        let before = t.fs.snapshot_files();

        for mode in [RunMode::Plan, RunMode::Apply] {
            let result = activate("work", mode, scope, &t.ctx()).unwrap();

            assert!(result.any_failed);
            let focus = result.members.iter().find(|m| m.name == "focus").unwrap();
            assert!(
                matches!(&focus.outcome, MemberActivateOutcome::Unresolvable(reason)
                    if reason.contains("focus")),
                "{focus:?}"
            );
            let reviewer = result.members.iter().find(|m| m.name == "reviewer").unwrap();
            assert_eq!(reviewer.outcome, MemberActivateOutcome::Installed);
            if !mode.is_apply() {
                assert_eq!(t.fs.snapshot_files(), before, "a plan changes nothing");
            }
        }
        assert!(t.paths.is_installed(ArtifactKind::Agent, "reviewer", scope, &t.fs));
        assert_eq!(state_of_work(&t), SetState::Active);
    }

    #[test]
    fn activate_installs_nothing_when_the_targets_of_one_kind_are_unknown() {
        let t = agent_and_skill_in_a_set();
        break_pi_lock(&t);
        let before = t.fs.snapshot_files();

        let result = activate("work", RunMode::Apply, InstallScope::Global, &t.ctx());

        assert!(result.is_err());
        assert_eq!(t.fs.snapshot_files(), before);
    }

    #[test]
    fn deactivate_reports_a_member_that_failed_and_a_second_run_finishes() {
        let t = agent_and_skill_in_a_set();
        let scope = InstallScope::Global;
        let installed = |kind, name| t.paths.is_installed(kind, name, scope, &t.fs);
        activate("work", RunMode::Apply, scope, &t.ctx()).unwrap();
        let pi_lock = break_pi_lock(&t);

        let first = deactivate("work", Force::No, RunMode::Apply, scope, &t.ctx()).unwrap();

        assert!(first.any_failed && !first.any_blocked);
        assert_eq!(first.members[0].outcome, MemberDeactivateOutcome::Uninstalled);
        assert!(
            matches!(&first.members[1].outcome, MemberDeactivateOutcome::Failed(reason)
                if reason.contains(&pi_lock.display().to_string())),
            "{:?}",
            first.members[1]
        );
        assert!(!installed(ArtifactKind::Agent, "reviewer"));
        assert!(installed(ArtifactKind::Skill, "focus"));
        assert_eq!(state_of_work(&t), SetState::Active);

        t.fs.remove_file(&pi_lock).unwrap();
        let second = deactivate("work", Force::No, RunMode::Apply, scope, &t.ctx()).unwrap();

        assert!(!second.any_failed);
        assert_eq!(second.members[0].outcome, MemberDeactivateOutcome::NotInstalled);
        assert_eq!(second.members[1].outcome, MemberDeactivateOutcome::Uninstalled);
        assert!(!installed(ArtifactKind::Skill, "focus"));
        assert_eq!(state_of_work(&t), SetState::Inactive);
    }

    #[test]
    fn a_purge_keeps_the_definition_when_a_member_failed() {
        let t = agent_and_skill_in_a_set();
        let scope = InstallScope::Global;
        activate("work", RunMode::Apply, scope, &t.ctx()).unwrap();
        break_pi_lock(&t);

        let result = crate::sets::delete(
            "work",
            crate::flags::Purge::Yes,
            Force::No,
            RunMode::Apply,
            scope,
            &t.ctx(),
        )
        .unwrap();

        assert!(!result.deleted);
        assert!(result.deactivate.unwrap().any_failed);
        assert_eq!(state_of_work(&t), SetState::Active);
    }
}
