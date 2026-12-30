//! Shared primitive for removing an artifact's physical copies and lock entries
//! across multiple platforms.
//!
//! Both `cmx/src/uninstall.rs` and `cmx-core/src/skill_install/remove.rs` use it.
//! It reads every lock file before it writes anything, sets the copies aside, clears
//! the lock entries, and only then deletes the copies. A failure before that puts
//! the copies and the lock files back.

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::context::AppContext;
use crate::error::Result;
use crate::lockfile::{self, LockRollback};
use crate::platform::Platform;
use crate::replace::{self, Replacements};
use crate::sharing;
use crate::types::{ArtifactKind, InstallScope};

// ---------------------------------------------------------------------------
// Result type
// ---------------------------------------------------------------------------

/// Summary of what [`remove_artifact_across_platforms`] did.
pub struct RemoveArtifactResult {
    /// Distinct physical paths that were removed from disk.  Empty when the
    /// artifact was not on disk (lock-entry-only reconciliation).
    pub removed_paths: Vec<PathBuf>,
    /// Platforms whose lock entry for the artifact was cleared.
    pub platforms_cleared: Vec<Platform>,
    /// The platforms to name as no longer having the artifact: those whose lock
    /// entry was cleared, and those that read a deleted copy and were seen on this
    /// machine. Tools there is no trace of are not mentioned.
    pub removed_for: Vec<Platform>,
    /// `true` when at least one physical path was removed.
    pub was_on_disk: bool,
    /// `true` when at least one lock entry was removed.
    pub was_tracked: bool,
}

// ---------------------------------------------------------------------------
// Core primitive
// ---------------------------------------------------------------------------

/// Remove all physical copies of `name` across `candidates` (filtered to those
/// that support `kind`) and clear the lock entry of every platform that reads
/// one of them.
///
/// **Shared directories:** platforms that read the same install directory (e.g.
/// `.agents/skills` for Codex and Pi) read the same copy, so removing it removes
/// it for all of them. The path is deleted once, and each of those platforms
/// loses its entry even when `candidates` names only one. Entries are cleared
/// whether or not the copy is on disk, so stale ones are reconciled too. An entry
/// of the other kind under the same name is left alone.
///
/// **All or nothing:** when a lock file cannot be read or written, or a copy cannot
/// be moved, this fails and leaves every copy and lock entry as it was. A copy that
/// is set aside and then cannot be deleted is an error too, but the artifact is
/// removed: only a hidden sibling is left, which a second removal deletes.
///
/// ```
/// use cmx_core::artifact_remove::remove_artifact_across_platforms;
/// use cmx_core::platform::Platform;
/// use cmx_core::test_support::{TestContext, install_skill_on_disk};
/// use cmx_core::types::{ArtifactKind, InstallScope};
/// use std::path::PathBuf;
///
/// let t = TestContext::for_platform(Platform::Codex);
/// let (kind, scope) = (ArtifactKind::Skill, InstallScope::Global);
/// install_skill_on_disk(&t.fs, &t.paths, "reviewer", "# Reviewer\n", scope);
/// t.fs.add_dir("/home/testuser/.codex");
/// t.fs.add_dir("/home/testuser/.pi");
///
/// let removed = remove_artifact_across_platforms(
///     "reviewer",
///     kind,
///     scope,
///     &[Platform::Codex],
///     &t.ctx(),
/// )?;
/// assert_eq!(
///     removed.removed_paths,
///     [PathBuf::from("/home/testuser/.agents/skills/reviewer")]
/// );
/// // Pi read the same copy, so it lost the skill too. Tell the user about both.
/// assert_eq!(removed.removed_for, [Platform::Codex, Platform::Pi]);
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn remove_artifact_across_platforms(
    name: &str,
    kind: ArtifactKind,
    scope: InstallScope,
    candidates: &[Platform],
    ctx: &AppContext<'_>,
) -> Result<RemoveArtifactResult> {
    let mut paths_to_delete: BTreeSet<PathBuf> = BTreeSet::new();
    let mut install_paths: BTreeSet<PathBuf> = BTreeSet::new();
    let mut tracked_by: Vec<Platform> = Vec::new();
    let mut removed_for: Vec<Platform> = Vec::new();
    // Before anything is cleared: a lock entry is one of the traces.
    let seen = sharing::seen_platforms(ctx);

    for platform in sharing::with_sharing(candidates, kind, scope) {
        if !platform.supports(kind) {
            continue;
        }
        let pv = ctx.paths.with_platform(platform);
        let mut on_disk = false;

        if let Some(path) = pv.installed_artifact_path(kind, name, scope) {
            if ctx.fs.exists(&path) {
                on_disk = true;
                paths_to_delete.insert(path.clone());
            }
            install_paths.insert(path);
        }

        let tracked = lockfile::load(scope, ctx.fs, &pv)?.entry(name, kind).is_some();
        if tracked {
            tracked_by.push(platform);
        }
        if tracked || (on_disk && seen.contains(&platform)) {
            removed_for.push(platform);
        }
    }

    // From here on, leaving early drops these two, which puts everything back.
    let locks = LockRollback::capture(scope, tracked_by.iter().copied(), ctx.fs, ctx.paths);
    let mut copies = Replacements::new(ctx.fs);
    for path in &paths_to_delete {
        copies.remove(path)?;
    }
    for &platform in &tracked_by {
        lockfile::mutate(scope, ctx.fs, &ctx.paths.with_platform(platform), |lock| {
            lock.packages.remove(name);
        })?;
    }
    locks.keep();
    copies.commit();

    // A copy that an interrupted install set aside would otherwise come back
    // with the next install.
    for path in &install_paths {
        replace::discard_leftovers(path, ctx.fs)?;
    }

    removed_for.sort_by_key(|platform| Platform::ALL.iter().position(|p| p == platform));

    Ok(RemoveArtifactResult {
        was_on_disk: !paths_to_delete.is_empty(),
        was_tracked: !tracked_by.is_empty(),
        removed_paths: paths_to_delete.into_iter().collect(),
        platforms_cleared: tracked_by,
        removed_for,
    })
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::gateway::Filesystem;
    use crate::json_file::tmp_path;
    use crate::test_support::{TestContext, make_lock_entry_with_checksum, save_lock_with_entry};
    use crate::types::{ArtifactKind, CmxConfig, InstallScope, LockFile};
    use std::collections::BTreeMap;

    fn seed_lock(t: &TestContext, platform: Platform, name: &str) {
        let pv = t.paths.with_platform(platform);
        let mut packages = BTreeMap::new();
        packages.insert(
            name.to_string(),
            make_lock_entry_with_checksum(
                ArtifactKind::Skill,
                Some("1.0.0"),
                "home",
                &format!("skills/{name}"),
                "sha256:abc",
            ),
        );
        lockfile::save(
            &LockFile {
                version: 1,
                packages,
            },
            InstallScope::Global,
            &t.fs,
            &pv,
        )
        .unwrap();
    }

    fn add_skill(t: &TestContext, platform: Platform, name: &str) {
        let pv = t.paths.with_platform(platform);
        let dir = pv.install_dir(ArtifactKind::Skill, InstallScope::Global).unwrap();
        t.fs.add_file(dir.join(name).join("SKILL.md"), "---\n---\n");
    }

    #[test]
    fn removes_skill_dir_and_clears_lock_entry() {
        let t = TestContext::new();
        add_skill(&t, Platform::Claude, "my-skill");
        seed_lock(&t, Platform::Claude, "my-skill");

        let ctx = t.ctx();
        let candidates = vec![Platform::Claude];
        let r = remove_artifact_across_platforms(
            "my-skill",
            ArtifactKind::Skill,
            InstallScope::Global,
            &candidates,
            &ctx,
        )
        .unwrap();

        assert!(r.was_on_disk);
        assert!(r.was_tracked);
        assert_eq!(r.platforms_cleared, vec![Platform::Claude]);
        let skill_md = t
            .paths
            .with_platform(Platform::Claude)
            .install_dir(ArtifactKind::Skill, InstallScope::Global)
            .unwrap()
            .join("my-skill")
            .join("SKILL.md");
        assert!(!t.fs.file_exists(&skill_md), "skill SKILL.md should be gone");
    }

    #[test]
    fn shared_dir_deleted_once_both_locks_cleared() {
        // Codex and Pi share .agents/skills; one file removal, two lock clears.
        let t = TestContext::new();
        let cfg = CmxConfig {
            platforms: vec![Platform::Codex, Platform::Pi],
            ..Default::default()
        };
        config::save_config(&cfg, &t.fs, &t.paths).unwrap();

        add_skill(&t, Platform::Codex, "my-skill"); // adds to .agents/skills/my-skill
        seed_lock(&t, Platform::Codex, "my-skill");
        seed_lock(&t, Platform::Pi, "my-skill");

        let ctx = t.ctx();
        let candidates = vec![Platform::Codex, Platform::Pi];
        let r = remove_artifact_across_platforms(
            "my-skill",
            ArtifactKind::Skill,
            InstallScope::Global,
            &candidates,
            &ctx,
        )
        .unwrap();

        assert!(r.was_on_disk);
        assert_eq!(r.removed_paths.len(), 1, "only one physical dir deleted");
        assert!(r.platforms_cleared.contains(&Platform::Codex));
        assert!(r.platforms_cleared.contains(&Platform::Pi));
    }

    #[test]
    fn removing_a_shared_copy_for_one_platform_clears_every_reader() {
        let t = TestContext::new();
        add_skill(&t, Platform::Codex, "my-skill");
        seed_lock(&t, Platform::Codex, "my-skill");
        seed_lock(&t, Platform::Claude, "my-skill");

        let r = remove_artifact_across_platforms(
            "my-skill",
            ArtifactKind::Skill,
            InstallScope::Global,
            &[Platform::Pi],
            &t.ctx(),
        )
        .unwrap();

        assert_eq!(r.platforms_cleared, vec![Platform::Codex]);
        assert_eq!(r.removed_for, vec![Platform::Codex], "nothing shows that pi is in use");
        assert!(r.was_on_disk);
    }

    #[test]
    fn an_agent_of_the_same_name_keeps_its_entry() {
        let t = TestContext::new();
        add_skill(&t, Platform::Codex, "twin");
        let opencode = t.paths.with_platform(Platform::Opencode);
        let agent = make_lock_entry_with_checksum(
            ArtifactKind::Agent,
            Some("1.0.0"),
            "home",
            "agents/twin.md",
            "sha256:abc",
        );
        save_lock_with_entry(&t.fs, &opencode, "twin", agent, InstallScope::Global);

        let r = remove_artifact_across_platforms(
            "twin",
            ArtifactKind::Skill,
            InstallScope::Global,
            &[Platform::Codex],
            &t.ctx(),
        )
        .unwrap();

        assert!(r.platforms_cleared.is_empty(), "{:?}", r.platforms_cleared);
        assert!(
            lockfile::load(InstallScope::Global, &t.fs, &opencode)
                .unwrap()
                .packages
                .contains_key("twin")
        );
    }

    #[test]
    fn unsupported_platform_skipped() {
        // Pi doesn't support agents.
        let t = TestContext::new();
        let ctx = t.ctx();
        let candidates = vec![Platform::Pi];
        let r = remove_artifact_across_platforms(
            "my-agent",
            ArtifactKind::Agent,
            InstallScope::Global,
            &candidates,
            &ctx,
        )
        .unwrap();
        assert!(!r.was_on_disk);
        assert!(!r.was_tracked);
        assert!(r.platforms_cleared.is_empty(), "{:?}", r.platforms_cleared);
    }

    #[test]
    fn stale_lock_entry_cleared_even_when_not_on_disk() {
        let t = TestContext::new();
        // Only lock entry, no file on disk.
        seed_lock(&t, Platform::Claude, "ghost");
        let ctx = t.ctx();
        let candidates = vec![Platform::Claude];
        let r = remove_artifact_across_platforms(
            "ghost",
            ArtifactKind::Skill,
            InstallScope::Global,
            &candidates,
            &ctx,
        )
        .unwrap();
        assert!(!r.was_on_disk, "no file on disk");
        assert!(r.was_tracked, "but lock entry was cleared");
        assert!(r.platforms_cleared.contains(&Platform::Claude));
    }

    #[test]
    fn removing_an_artifact_also_deletes_what_an_interrupted_install_left() {
        let t = TestContext::new();
        add_skill(&t, Platform::Claude, "my-skill");
        add_skill(&t, Platform::Claude, ".my-skill.cmx-old");
        add_skill(&t, Platform::Claude, ".my-skill.cmx-new");

        remove_artifact_across_platforms(
            "my-skill",
            ArtifactKind::Skill,
            InstallScope::Global,
            &[Platform::Claude],
            &t.ctx(),
        )
        .unwrap();

        assert_eq!(t.fs.snapshot_files(), BTreeMap::new());
    }

    /// Claude and Codex each have a copy of their own, and a lock entry for it.
    fn installed_for_claude_and_codex() -> TestContext {
        let t = TestContext::new();
        for platform in [Platform::Claude, Platform::Codex] {
            add_skill(&t, platform, "my-skill");
            seed_lock(&t, platform, "my-skill");
        }
        t
    }

    fn remove_for_claude_and_codex(t: &TestContext) -> Result<RemoveArtifactResult> {
        remove_artifact_across_platforms(
            "my-skill",
            ArtifactKind::Skill,
            InstallScope::Global,
            &[Platform::Claude, Platform::Codex],
            &t.ctx(),
        )
    }

    /// What goes wrong, and how to make it go wrong.
    type Fault = (&'static str, fn(&TestContext));

    fn codex_lock(t: &TestContext) -> PathBuf {
        t.paths.with_platform(Platform::Codex).lock_path(InstallScope::Global)
    }

    fn skills_dir(t: &TestContext, platform: Platform) -> PathBuf {
        t.paths
            .with_platform(platform)
            .install_dir(ArtifactKind::Skill, InstallScope::Global)
            .unwrap()
    }

    #[test]
    fn a_failure_at_any_step_leaves_every_copy_and_lock_entry() {
        let faults: [Fault; 4] = [
            ("codex's lock file cannot be parsed", |t| {
                t.fs.add_file(codex_lock(t), "not JSON");
            }),
            ("codex's lock file cannot be written", |t| {
                t.fs.set_fail_on_write(tmp_path(&codex_lock(t)));
            }),
            ("claude's copy cannot be moved", |t| {
                t.fs.set_fail_on_rename(skills_dir(t, Platform::Claude).join(".my-skill.cmx-old"));
            }),
            ("codex's copy cannot be moved", |t| {
                t.fs.set_fail_on_rename(skills_dir(t, Platform::Codex).join(".my-skill.cmx-old"));
            }),
        ];
        for (fault, inject) in faults {
            let t = installed_for_claude_and_codex();
            inject(&t);
            let before = t.fs.snapshot_files();

            assert!(remove_for_claude_and_codex(&t).is_err(), "{fault}");

            assert_eq!(t.fs.snapshot_files(), before, "{fault}");
        }
    }

    #[test]
    fn two_paths_to_one_directory_are_removed_once() {
        let t = TestContext::new();
        let skills = |platform| skills_dir(&t, platform);
        add_skill(&t, Platform::Codex, "my-skill");
        t.fs.add_dir_alias(skills(Platform::Claude), skills(Platform::Codex));
        seed_lock(&t, Platform::Claude, "my-skill");
        seed_lock(&t, Platform::Codex, "my-skill");

        let r = remove_for_claude_and_codex(&t).unwrap();

        assert_eq!(r.platforms_cleared, [Platform::Claude, Platform::Codex]);
        assert!(!t.fs.exists(&skills(Platform::Codex).join("my-skill")));
        assert!(t.fs.read_dir(&skills(Platform::Codex)).unwrap().is_empty());
    }
}
