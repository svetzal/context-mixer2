//! `cmx agent uninstall` / `cmx skill uninstall`.

use std::path::Path;

use crate::error::{CliError, Result};

use crate::artifact_remove::remove_artifact_across_platforms;
use crate::context::AppContext;
use crate::gateway::Filesystem;
use crate::platform::Platform;
use crate::types::{ArtifactKind, InstallScope};

// ---------------------------------------------------------------------------
// Result types
// ---------------------------------------------------------------------------

/// Outcome of uninstalling a single named artifact.
#[derive(Debug)]
pub struct UninstallResult {
    /// Artifact name.
    pub name: String,
    /// Whether the removed artifact is an agent or a skill.
    pub kind: ArtifactKind,
    /// Display label for the scope the artifact was removed from (e.g. "global", "local").
    pub scope: &'static str,
    /// Whether any lock entry was removed (the artifact was tracked somewhere).
    pub was_tracked: bool,
    /// Whether any physical copy was removed. `false` with `was_tracked` means we
    /// only reconciled stale lock entries (the files were already gone).
    pub was_on_disk: bool,
    /// The platforms to name as no longer having the artifact: those whose lock
    /// entry was cleared, and those seen on this machine that read a removed copy.
    pub platforms: Vec<Platform>,
}

/// Result of uninstalling one or more named artifacts.
#[derive(Debug)]
pub struct BatchUninstallResult {
    /// The artifact kind that was targeted by this uninstall run.
    pub kind: ArtifactKind,
    /// Every artifact successfully removed during this run.
    pub removed: Vec<UninstallResult>,
    /// Names that were not installed anywhere (nothing to remove).
    pub not_found: Vec<(String, String)>,
    /// Names that could not be removed, each with the reason. They are still
    /// installed, and the other names were still attempted.
    pub failed: Vec<(String, String)>,
}

// ---------------------------------------------------------------------------
// Imperative shell helpers
// ---------------------------------------------------------------------------

/// Remove an installed artifact from disk, dispatching to the correct strategy:
/// file removal for agents, recursive directory removal for skills.
pub(crate) fn remove_installed(kind: ArtifactKind, path: &Path, fs: &dyn Filesystem) -> Result<()> {
    match kind {
        ArtifactKind::Agent => fs.remove_file(path)?,
        ArtifactKind::Skill => fs.remove_dir_all(path)?,
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Resolve which platforms an uninstall considers.
///
/// - `Some(p)` — only that platform (`--platform`).
/// - `None`, explicit managed set configured — exactly the managed platforms.
/// - `None`, no managed set — every platform, so the artifact is removed
///   wherever it's tracked.
fn candidate_platforms(selector: Option<Platform>, ctx: &AppContext<'_>) -> Result<Vec<Platform>> {
    if let Some(p) = selector {
        return Ok(vec![p]);
    }
    Ok(crate::config::managed_or_all_platforms(ctx.fs, ctx.paths)?)
}

/// Uninstall one artifact from the given `candidates`, at the given scope —
/// returning `Ok(None)` when it isn't installed on any of them (rather than
/// erroring), so batch callers can report it without aborting.
///
/// `cmx doctor` presents a cross-platform, grouped view, so its inverse should
/// too: removing a skill deletes every physical copy and clears every platform's
/// lock entry for it. Because skills-only tools share one `.agents/skills`
/// directory, a single physical copy may be read by several tools; it is deleted
/// once, and each platform that *tracked* it has its lock entry cleared, even when
/// `candidates` names only one of them.
fn uninstall_one(
    name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    candidates: &[Platform],
    ctx: &AppContext<'_>,
) -> Result<Option<UninstallResult>> {
    let removal = remove_artifact_across_platforms(name, kind, scope, candidates, ctx)?;

    if removal.removed_paths.is_empty() && removal.platforms_cleared.is_empty() {
        return Ok(None);
    }

    Ok(Some(UninstallResult {
        name: name.to_string(),
        kind,
        scope: scope.label(),
        was_tracked: removal.was_tracked,
        was_on_disk: removal.was_on_disk,
        platforms: removal.removed_for,
    }))
}

/// Uninstall a single named artifact, erroring if it isn't installed anywhere
/// in the targeted scope (across all platforms, or just `only` when set).
pub fn uninstall(
    name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    only: Option<Platform>,
    ctx: &AppContext<'_>,
) -> Result<UninstallResult> {
    let where_ = match only {
        Some(p) => format!("the {p} platform"),
        None => "any managed platform".to_string(),
    };
    let candidates = candidate_platforms(only, ctx)?;
    uninstall_one(name, kind, scope, &candidates, ctx)?.ok_or_else(|| {
        CliError::ArtifactNotFoundToUninstall {
            kind,
            name: name.to_string(),
            scope: scope.label().to_string(),
            where_: where_.clone(),
            hint: crate::suggestions::installed_artifact_hint(
                name,
                Some(kind),
                crate::suggestions::SearchedScope::Only(scope),
                ctx,
            ),
        }
    })
}

/// Uninstall several named artifacts in one pass. Best-effort: each name is
/// removed everywhere it's tracked (or just from `only` when set); names not
/// installed in range are collected into `not_found`, and names that could not be
/// removed into `failed`, rather than aborting the batch.
pub fn uninstall_many(
    names: &[String],
    kind: ArtifactKind,
    scope: InstallScope,
    only: Option<Platform>,
    ctx: &AppContext<'_>,
) -> Result<BatchUninstallResult> {
    let candidates = candidate_platforms(only, ctx)?;
    let mut result = BatchUninstallResult {
        kind,
        removed: Vec::new(),
        not_found: Vec::new(),
        failed: Vec::new(),
    };
    for name in names {
        match uninstall_one(name, kind, scope, &candidates, ctx) {
            Ok(Some(removed)) => result.removed.push(removed),
            Ok(None) => {
                let hint = crate::suggestions::installed_artifact_hint(
                    name,
                    Some(kind),
                    crate::suggestions::SearchedScope::Only(scope),
                    ctx,
                );
                result.not_found.push((name.clone(), hint));
            }
            Err(error) => result.failed.push((name.clone(), error.to_string())),
        }
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::fakes::{FakeClock, FakeFilesystem, FakeGitClient};
    use crate::lockfile;
    use crate::platform::Platform;
    use crate::test_support::{
        TestContext, fixed_now, make_ctx, sample_lock_entry, test_paths_for,
    };
    use crate::types::LockEntry;
    use crate::types::{ArtifactKind, InstallScope, LockFile};
    use std::collections::BTreeMap;

    #[test]
    fn uninstall_bails_when_agent_not_installed() {
        let t = TestContext::new();
        let ctx = t.ctx();

        let result =
            uninstall("nonexistent", ArtifactKind::Agent, InstallScope::Global, None, &ctx);
        assert!(result.is_err());
        let msg = result.err().unwrap().to_string();
        assert!(msg.contains("nonexistent"), "unexpected: {msg}");
    }

    #[test]
    fn uninstall_reconciles_tracked_but_absent_artifact() {
        // The "missing" case `cmx doctor` reports: a lock entry whose file is
        // already gone. uninstall must clear the stale entry, not bail.
        let t = TestContext::new();

        let mut packages = BTreeMap::new();
        packages.insert("skill-writing".to_string(), skill_lock_entry());
        let lock = LockFile {
            version: 1,
            packages,
        };
        lockfile::save(&lock, InstallScope::Global, &t.fs, &t.paths).unwrap();
        // Note: no file on disk for skill-writing.

        let ctx = t.ctx();
        let result =
            uninstall("skill-writing", ArtifactKind::Skill, InstallScope::Global, None, &ctx)
                .unwrap();

        assert!(result.was_tracked, "the stale lock entry was tracked");
        assert!(!result.was_on_disk, "the file was already gone");

        let updated = lockfile::load(InstallScope::Global, &t.fs, &t.paths).unwrap();
        assert!(
            !updated.packages.contains_key("skill-writing"),
            "stale lock entry should be removed"
        );
    }

    #[test]
    fn uninstall_bails_when_neither_on_disk_nor_tracked() {
        let t = TestContext::new();
        let ctx = t.ctx();
        let result = uninstall("ghost", ArtifactKind::Skill, InstallScope::Global, None, &ctx);
        assert!(result.is_err(), "nothing on disk and no lock entry → bail");
        assert!(result.unwrap_err().to_string().contains("ghost"));
    }

    #[test]
    fn uninstall_removes_agent_file() {
        let t = TestContext::new();

        let agent_path = t
            .paths
            .install_dir(ArtifactKind::Agent, InstallScope::Global)
            .unwrap()
            .join("my-agent.md");
        t.fs.add_file(agent_path.clone(), "# agent");

        let ctx = t.ctx();
        uninstall("my-agent", ArtifactKind::Agent, InstallScope::Global, None, &ctx).unwrap();

        assert!(!t.fs.file_exists(&agent_path), "agent file should be removed");
    }

    #[test]
    fn uninstall_removes_skill_dir() {
        let t = TestContext::new();

        let skill_dir = t
            .paths
            .install_dir(ArtifactKind::Skill, InstallScope::Global)
            .unwrap()
            .join("my-skill");
        t.fs.add_file(skill_dir.join("SKILL.md"), "---\n---\n");
        t.fs.add_file(skill_dir.join("tool.py"), "code");

        let ctx = t.ctx();
        uninstall("my-skill", ArtifactKind::Skill, InstallScope::Global, None, &ctx).unwrap();

        assert!(!t.fs.file_exists(&skill_dir.join("SKILL.md")), "skill dir should be removed");
    }

    #[test]
    fn uninstall_removes_lock_entry() {
        let t = TestContext::new();

        let agent_path = t
            .paths
            .install_dir(ArtifactKind::Agent, InstallScope::Global)
            .unwrap()
            .join("my-agent.md");
        t.fs.add_file(agent_path.clone(), "# agent");

        // Write a lock file with an entry
        let mut packages = BTreeMap::new();
        packages.insert("my-agent".to_string(), sample_lock_entry());
        let lock = LockFile {
            version: 1,
            packages,
        };
        lockfile::save(&lock, InstallScope::Global, &t.fs, &t.paths).unwrap();

        let ctx = t.ctx();
        let result =
            uninstall("my-agent", ArtifactKind::Agent, InstallScope::Global, None, &ctx).unwrap();

        // Verify result fields
        assert_eq!(result.name, "my-agent");
        assert_eq!(result.kind, ArtifactKind::Agent);
        assert_eq!(result.scope, "global");
        assert!(result.was_tracked, "expected was_tracked to be true");

        let updated_lock = lockfile::load(InstallScope::Global, &t.fs, &t.paths).unwrap();
        assert!(!updated_lock.packages.contains_key("my-agent"), "lock entry should be removed");
    }

    #[test]
    fn uninstall_succeeds_even_without_lock_entry() {
        let t = TestContext::new();

        let agent_path = t
            .paths
            .install_dir(ArtifactKind::Agent, InstallScope::Global)
            .unwrap()
            .join("untracked.md");
        t.fs.add_file(agent_path, "# untracked agent");

        let ctx = t.ctx();
        let result = uninstall("untracked", ArtifactKind::Agent, InstallScope::Global, None, &ctx);
        assert!(result.is_ok(), "uninstall should succeed even without lock entry");

        let result = result.unwrap();
        assert!(!result.was_tracked, "expected was_tracked to be false for untracked artifact");
    }

    #[test]
    fn uninstall_with_delegates_to_perform_and_succeeds() {
        let t = TestContext::new();

        let agent_path = t
            .paths
            .install_dir(ArtifactKind::Agent, InstallScope::Global)
            .unwrap()
            .join("my-agent.md");
        t.fs.add_file(agent_path, "# agent");

        let ctx = t.ctx();
        let result = uninstall("my-agent", ArtifactKind::Agent, InstallScope::Global, None, &ctx);
        assert!(result.is_ok(), "uninstall_with should succeed: {:?}", result.err());
    }

    // --- Platform-aware uninstall tests ---

    #[test]
    fn uninstall_cursor_removes_from_cursor_dir_and_per_platform_lock() {
        let fs = FakeFilesystem::new();
        let git = FakeGitClient::new();
        let clock = FakeClock::at(fixed_now());
        let paths = test_paths_for(Platform::Cursor);

        // Install a file at the Cursor global path
        let agent_path = paths
            .install_dir(ArtifactKind::Agent, InstallScope::Global)
            .unwrap()
            .join("my-agent.md");
        assert_eq!(
            agent_path,
            std::path::PathBuf::from("/home/testuser/.cursor/agents/my-agent.md")
        );
        fs.add_file(agent_path.clone(), "# agent");

        // Write lock entry into the Cursor lock file
        let mut packages = BTreeMap::new();
        packages.insert("my-agent".to_string(), sample_lock_entry());
        let lock = LockFile {
            version: 1,
            packages,
        };
        crate::lockfile::save(&lock, InstallScope::Global, &fs, &paths).unwrap();

        // Verify lock file path is Cursor-specific
        let lock_path = paths.lock_path(InstallScope::Global);
        assert!(
            lock_path.to_string_lossy().contains("cmx-lock-cursor.json"),
            "expected cursor-specific lock file, got: {}",
            lock_path.display()
        );

        let ctx = make_ctx(&fs, &git, &clock, &paths);
        let result =
            uninstall("my-agent", ArtifactKind::Agent, InstallScope::Global, None, &ctx).unwrap();

        assert_eq!(result.name, "my-agent");
        assert!(result.was_tracked);
        assert!(!fs.file_exists(&agent_path), "agent file should be removed from cursor dir");

        let updated_lock = crate::lockfile::load(InstallScope::Global, &fs, &paths).unwrap();
        assert!(
            !updated_lock.packages.contains_key("my-agent"),
            "lock entry should be removed from cursor lock"
        );
    }

    #[test]
    fn uninstall_codex_agent_removes_toml_file() {
        let fs = FakeFilesystem::new();
        let git = FakeGitClient::new();
        let clock = FakeClock::at(fixed_now());
        let paths = test_paths_for(Platform::Codex);

        let toml_path = paths
            .installed_artifact_path(ArtifactKind::Agent, "my-agent", InstallScope::Global)
            .unwrap();
        assert_eq!(
            toml_path,
            std::path::PathBuf::from("/home/testuser/.codex/agents/my-agent.toml")
        );
        fs.add_file(toml_path.clone(), "name = \"my-agent\"\n");

        let ctx = make_ctx(&fs, &git, &clock, &paths);
        let result =
            uninstall("my-agent", ArtifactKind::Agent, InstallScope::Global, None, &ctx).unwrap();

        assert_eq!(result.name, "my-agent");
        assert!(!fs.file_exists(&toml_path), "codex agent TOML should be removed");
    }

    #[test]
    fn uninstall_many_removes_each_and_reports_not_found() {
        let t = TestContext::new();
        let skills_dir = t.paths.install_dir(ArtifactKind::Skill, InstallScope::Global).unwrap();
        for s in ["webapp-testing", "web-artifacts-builder"] {
            t.fs.add_file(skills_dir.join(s).join("SKILL.md"), "---\n---\n");
        }

        let ctx = t.ctx();
        let result = uninstall_many(
            &[
                "webapp-testing".to_string(),
                "web-artifacts-builder".to_string(),
                "nope".to_string(),
            ],
            ArtifactKind::Skill,
            InstallScope::Global,
            None,
            &ctx,
        )
        .unwrap();

        assert_eq!(result.removed.len(), 2, "both installed skills removed");
        assert_eq!(result.not_found.len(), 1, "missing one reported, not fatal");
        assert_eq!(result.not_found[0].0, "nope");
        assert!(result.not_found[0].1.contains("cmx skill list"), "got: {:?}", result.not_found);
        assert!(!t.fs.file_exists(&skills_dir.join("webapp-testing").join("SKILL.md")));
        assert!(!t.fs.file_exists(&skills_dir.join("web-artifacts-builder").join("SKILL.md")));
    }

    fn skill_lock_entry() -> LockEntry {
        LockEntry {
            artifact_type: ArtifactKind::Skill,
            ..sample_lock_entry()
        }
    }

    #[test]
    fn uninstalling_a_shared_skill_for_one_platform_leaves_nothing_missing() {
        // Codex recorded it; Pi reads the same directory. Removing it for Pi used to
        // leave Codex's entry behind, which `doctor` then reported as missing.
        let t = TestContext::new();
        let codex = t.paths.with_platform(Platform::Codex);
        let copy = t.paths.home_dir.join(".agents/skills/slack-gif/SKILL.md");
        t.fs.add_file(copy, "---\n---\n");
        crate::test_support::save_lock_with_entry(
            &t.fs,
            &codex,
            "slack-gif",
            skill_lock_entry(),
            InstallScope::Global,
        );

        let only = Some(Platform::Pi);
        let result =
            uninstall("slack-gif", ArtifactKind::Skill, InstallScope::Global, only, &t.ctx())
                .unwrap();

        assert_eq!(result.platforms, vec![Platform::Codex]);
        let report =
            crate::doctor::survey(crate::flags::SurveyScope::GlobalOnly, &t.ctx()).unwrap();
        assert!(!report.has_issues(), "{report}");
    }

    #[test]
    fn uninstall_removes_skill_tracked_for_another_platform() {
        // The slack-gif-creator case: a skill in the shared .agents/skills dir,
        // tracked for codex, must be removable with the DEFAULT (claude) context
        // — uninstall is cross-platform, not bound to the active platform.
        let t = TestContext::new(); // active platform = claude
        let codex = t.paths.with_platform(Platform::Codex);
        let skill_dir = codex
            .install_dir(ArtifactKind::Skill, InstallScope::Global)
            .unwrap()
            .join("slack-gif");
        t.fs.add_file(skill_dir.join("SKILL.md"), "---\n---\n");
        let mut packages = BTreeMap::new();
        packages.insert("slack-gif".to_string(), skill_lock_entry());
        lockfile::save(
            &LockFile {
                version: 1,
                packages,
            },
            InstallScope::Global,
            &t.fs,
            &codex,
        )
        .unwrap();

        let ctx = t.ctx();
        let result =
            uninstall("slack-gif", ArtifactKind::Skill, InstallScope::Global, None, &ctx).unwrap();

        assert!(result.was_on_disk, "the shared .agents/skills copy was removed");
        assert!(result.platforms.contains(&Platform::Codex), "codex lock entry cleared");
        assert!(!t.fs.file_exists(&skill_dir.join("SKILL.md")), "physical copy gone");
        let codex_lock = lockfile::load(InstallScope::Global, &t.fs, &codex).unwrap();
        assert!(!codex_lock.packages.contains_key("slack-gif"), "codex lock entry removed");
    }

    #[test]
    fn uninstall_with_platform_only_clears_that_platform() {
        // The same agent is tracked on both Claude and Codex.
        let t = TestContext::new();
        let claude = t.paths.with_platform(Platform::Claude);
        let codex = t.paths.with_platform(Platform::Codex);
        for pv in [&claude, &codex] {
            let mut packages = BTreeMap::new();
            packages.insert("my-agent".to_string(), sample_lock_entry());
            lockfile::save(
                &LockFile {
                    version: 1,
                    packages,
                },
                InstallScope::Global,
                &t.fs,
                pv,
            )
            .unwrap();
        }

        // Constrain the uninstall to Codex only.
        let ctx = t.ctx();
        let result = uninstall(
            "my-agent",
            ArtifactKind::Agent,
            InstallScope::Global,
            Some(Platform::Codex),
            &ctx,
        )
        .unwrap();

        assert_eq!(result.platforms, vec![Platform::Codex], "only Codex was touched");
        let codex_lock = lockfile::load(InstallScope::Global, &t.fs, &codex).unwrap();
        let claude_lock = lockfile::load(InstallScope::Global, &t.fs, &claude).unwrap();
        assert!(!codex_lock.packages.contains_key("my-agent"), "Codex entry removed");
        assert!(claude_lock.packages.contains_key("my-agent"), "Claude entry left intact");
    }

    #[test]
    fn uninstall_default_sweeps_only_the_managed_platform_set() {
        // Tracked on both Claude and Codex, but the user manages Codex only.
        let t = TestContext::new();
        let claude = t.paths.with_platform(Platform::Claude);
        let codex = t.paths.with_platform(Platform::Codex);
        for pv in [&claude, &codex] {
            let mut packages = BTreeMap::new();
            packages.insert("my-agent".to_string(), sample_lock_entry());
            lockfile::save(
                &LockFile {
                    version: 1,
                    packages,
                },
                InstallScope::Global,
                &t.fs,
                pv,
            )
            .unwrap();
        }
        let cfg = crate::types::CmxConfig {
            platforms: vec![Platform::Codex],
            ..Default::default()
        };
        crate::config::save_config(&cfg, &t.fs, &t.paths).unwrap();

        // No --platform: the sweep is bounded by the managed set, not all platforms.
        let ctx = t.ctx();
        let result =
            uninstall("my-agent", ArtifactKind::Agent, InstallScope::Global, None, &ctx).unwrap();

        assert_eq!(result.platforms, vec![Platform::Codex]);
        let claude_lock = lockfile::load(InstallScope::Global, &t.fs, &claude).unwrap();
        assert!(
            claude_lock.packages.contains_key("my-agent"),
            "an unmanaged platform is left untouched"
        );
    }

    #[test]
    fn uninstall_hint_for_another_platforms_local_copy_gives_a_rerun_that_succeeds() {
        let t = TestContext::new();
        let codex = t.paths.with_platform(Platform::Codex);
        crate::test_support::install_skill_on_disk(
            &t.fs,
            &codex,
            "focus",
            &crate::test_support::skill_content("f"),
            InstallScope::Local,
        );
        let mut entry = sample_lock_entry();
        entry.artifact_type = ArtifactKind::Skill;
        crate::test_support::save_lock_with_entry(
            &t.fs,
            &codex,
            "focus",
            entry,
            InstallScope::Local,
        );

        let err = uninstall(
            "focus",
            ArtifactKind::Skill,
            InstallScope::Global,
            Some(Platform::Claude),
            &t.ctx(),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.ends_with(
                "It is installed for codex at local scope. Re-run with '--platform codex --local'."
            ),
            "{err}"
        );

        // The suggested re-run: `--platform codex --local`.
        let codex_ctx = t.ctx().with_paths(&codex);
        let removed = uninstall(
            "focus",
            ArtifactKind::Skill,
            InstallScope::Local,
            Some(Platform::Codex),
            &codex_ctx,
        );
        assert!(removed.is_ok(), "{removed:?}");
    }

    #[test]
    fn uninstall_hint_for_the_active_platforms_global_copy_says_drop_local() {
        let t = TestContext::new();
        let mut entry = sample_lock_entry();
        entry.artifact_type = ArtifactKind::Skill;
        crate::test_support::save_lock_with_entry(
            &t.fs,
            &t.paths,
            "focus",
            entry,
            InstallScope::Global,
        );

        let err = uninstall("focus", ArtifactKind::Skill, InstallScope::Local, None, &t.ctx())
            .unwrap_err()
            .to_string();
        assert!(
            err.ends_with("It is installed for claude at global scope. Re-run without '--local'."),
            "{err}"
        );
    }

    #[test]
    fn uninstall_many_reports_the_name_that_failed_and_removes_the_others() {
        let t = TestContext::new();
        let skills = t.paths.install_dir(ArtifactKind::Skill, InstallScope::Global).unwrap();
        for name in ["a", "b", "c"] {
            t.fs.add_file(skills.join(name).join("SKILL.md"), "# Skill");
        }
        t.fs.set_fail_on_rename(skills.join(".b.cmx-old"));

        let names = ["a", "b", "c", "ghost"].map(String::from);
        let result =
            uninstall_many(&names, ArtifactKind::Skill, InstallScope::Global, None, &t.ctx())
                .unwrap();

        let removed: Vec<&str> = result.removed.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(removed, ["a", "c"]);
        assert_eq!(result.not_found[0].0, "ghost");
        let [(name, reason)] = result.failed.as_slice() else {
            panic!("unexpected: {:?}", result.failed);
        };
        assert_eq!(name, "b");
        assert!(reason.contains(".b.cmx-old"), "{reason}");
        let left: Vec<_> = t.fs.snapshot_files().into_keys().collect();
        assert_eq!(left, [skills.join("b/SKILL.md")]);
    }
}
