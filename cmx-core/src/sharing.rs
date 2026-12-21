//! Platforms that read the same install directory, and which of them to name.
//!
//! Several tools read one skills directory (`.agents/skills`). A copy there is a
//! copy for all of them, whichever one was asked for, so they are one group: any
//! member's lock entry speaks for the copy, and removing the copy removes it for
//! every member. The directory decides who is in the group. Nothing lists the
//! members, so a tool that joins the directory only at project scope (Amp, Hermes)
//! is in the group only there.
//!
//! Output does not list the whole group. It names the members
//! [`seen_platforms`] finds a trace of. That choice affects names only: it never
//! decides where a file goes or which lock entry is read, written, or cleared.

use std::path::PathBuf;

use crate::checksum;
use crate::config;
use crate::context::AppContext;
use crate::error::Result;
use crate::lockfile;
use crate::platform::Platform;
use crate::types::{ArtifactKind, InstallScope, LockEntry, LockFile};

/// Every platform that installs `kind` at `scope` into the same directory as
/// `platform`, itself included, in [`Platform::ALL`] order.
///
/// Empty when `platform` does not support `kind`.
pub fn sharing(platform: Platform, kind: ArtifactKind, scope: InstallScope) -> Vec<Platform> {
    let Some(dir) = platform.install_subpath(kind, scope) else {
        return Vec::new();
    };
    Platform::ALL
        .into_iter()
        .filter(|other| other.install_subpath(kind, scope).as_ref() == Some(&dir))
        .collect()
}

/// `platforms` followed by every platform that shares a directory with one of
/// them, each once.
pub fn with_sharing(
    platforms: &[Platform],
    kind: ArtifactKind,
    scope: InstallScope,
) -> Vec<Platform> {
    let mut all: Vec<Platform> = Vec::new();
    let mates = platforms.iter().flat_map(|&platform| sharing(platform, kind, scope));
    for platform in platforms.iter().copied().chain(mates) {
        if !all.contains(&platform) {
            all.push(platform);
        }
    }
    all
}

/// The platforms there is a trace of on this machine, in [`Platform::ALL`] order.
///
/// A platform is seen when any of these is true:
/// - it is in the managed `platforms` list in `config.json`;
/// - its lock file at either scope has an entry;
/// - its own configuration folder exists under the home directory.
///
/// This is for naming platforms only, so an unreadable lock file counts as no
/// trace instead of failing the command.
pub fn seen_platforms(ctx: &AppContext<'_>) -> Vec<Platform> {
    let managed = config::managed_platforms(ctx.fs, ctx.paths).ok().flatten().unwrap_or_default();
    let has_records = |platform: Platform| {
        let paths = ctx.paths.with_platform(platform);
        [InstallScope::Global, InstallScope::Local].into_iter().any(|scope| {
            lockfile::load(scope, ctx.fs, &paths).is_ok_and(|lock| !lock.packages.is_empty())
        })
    };
    let has_config_dir = |platform: Platform| {
        platform
            .config_dirs()
            .iter()
            .any(|dir| ctx.fs.is_dir(&ctx.paths.home_dir.join(dir)))
    };
    Platform::ALL
        .into_iter()
        .filter(|platform| {
            managed.contains(platform) || has_config_dir(*platform) || has_records(*platform)
        })
        .collect()
}

/// The platforms to name for a copy of `kind` that `platform` reads at `scope`:
/// the ones in `seen` that read the same directory.
///
/// Empty when none of them has been seen; the directory itself is then the only
/// thing to show.
pub fn seen_sharing(
    platform: Platform,
    kind: ArtifactKind,
    scope: InstallScope,
    seen: &[Platform],
) -> Vec<Platform> {
    sharing(platform, kind, scope)
        .into_iter()
        .filter(|member| seen.contains(member))
        .collect()
}

/// The lock file of the active platform at `scope`, completed with what the
/// platforms sharing its directories record there.
///
/// One copy has one record. This is where every reader gets it from, so whichever
/// member holds the entry, all of them see it. The active platform's own entry
/// comes first, then the others in platform order. When a member holds an entry
/// whose `installed_checksum` matches the copy on disk and the one that would win
/// does not, the matching entry is the record: the other was left behind when an
/// older cmx rewrote the copy for one member only.
pub fn load_group_lock(scope: InstallScope, ctx: &AppContext<'_>) -> Result<LockFile> {
    let active = ctx.paths.platform;
    let mut group = lockfile::load(scope, ctx.fs, ctx.paths)?;
    for mate in with_sharing(&[active], ArtifactKind::Skill, scope).into_iter().skip(1) {
        let lock = lockfile::load(scope, ctx.fs, &ctx.paths.with_platform(mate))?;
        for (name, entry) in lock.packages {
            if entry.artifact_type != ArtifactKind::Skill {
                continue;
            }
            let replaces = match group.packages.get(&name) {
                None => true,
                Some(current) => {
                    current.artifact_type == ArtifactKind::Skill
                        && current.installed_checksum != entry.installed_checksum
                        && on_disk_matches(&name, &entry, scope, ctx)
                        && !on_disk_matches(&name, current, scope, ctx)
                }
            };
            if replaces {
                group.packages.insert(name, entry);
            }
        }
    }
    Ok(group)
}

fn on_disk_matches(
    name: &str,
    entry: &LockEntry,
    scope: InstallScope,
    ctx: &AppContext<'_>,
) -> bool {
    ctx.paths
        .installed_artifact_path(ArtifactKind::Skill, name, scope)
        .filter(|path| ctx.fs.exists(path))
        .and_then(|path| checksum::checksum_artifact(&path, ArtifactKind::Skill, ctx.fs).ok())
        .is_some_and(|on_disk| on_disk == entry.installed_checksum)
}

/// The platforms sharing `platform`'s directory whose own lock file has an entry
/// for `kind` `name` at `scope`, in [`Platform::ALL`] order.
pub fn holders(
    platform: Platform,
    kind: ArtifactKind,
    name: &str,
    scope: InstallScope,
    ctx: &AppContext<'_>,
) -> Result<Vec<Platform>> {
    let mut holders = Vec::new();
    for member in sharing(platform, kind, scope) {
        let lock = lockfile::load(scope, ctx.fs, &ctx.paths.with_platform(member))?;
        if lock.packages.get(name).is_some_and(|entry| entry.artifact_type == kind) {
            holders.push(member);
        }
    }
    Ok(holders)
}

/// The directory `platform` installs `kind` into at `scope`, the way a person
/// writes it: `~/.agents/skills` for the user, `.agents/skills` for a project.
pub fn directory_shorthand(
    platform: Platform,
    kind: ArtifactKind,
    scope: InstallScope,
) -> Option<String> {
    let subpath: PathBuf = platform.install_subpath(kind, scope)?;
    Some(if scope.is_local() {
        subpath.display().to_string()
    } else {
        format!("~/{}", subpath.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestContext, make_lock_entry_with_checksum, save_lock_with_entry};
    use crate::types::CmxConfig;

    const SKILL: ArtifactKind = ArtifactKind::Skill;
    const GLOBAL: InstallScope = InstallScope::Global;

    fn entry(kind: ArtifactKind) -> LockEntry {
        make_lock_entry_with_checksum(kind, Some("1.0.0"), "guidelines", "skills/a", "sha256:a")
    }

    #[test]
    fn the_shared_directory_defines_the_group_at_each_scope() {
        let global = sharing(Platform::Codex, SKILL, GLOBAL);
        assert_eq!(
            global,
            vec![
                Platform::Opencode,
                Platform::Codex,
                Platform::Pi,
                Platform::Crush,
                Platform::Zed,
                Platform::Openhands,
                Platform::Devin,
            ]
        );
        let local = sharing(Platform::Codex, SKILL, InstallScope::Local);
        assert!(local.contains(&Platform::Amp) && local.contains(&Platform::Hermes));
        assert_eq!(sharing(Platform::Amp, SKILL, GLOBAL), vec![Platform::Amp]);
    }

    #[test]
    fn agents_are_never_shared() {
        for platform in Platform::ALL {
            for scope in [GLOBAL, InstallScope::Local] {
                assert!(sharing(platform, ArtifactKind::Agent, scope).len() <= 1);
            }
        }
    }

    #[test]
    fn with_sharing_keeps_the_given_platforms_first_and_lists_each_once() {
        let all = with_sharing(&[Platform::Pi, Platform::Claude, Platform::Codex], SKILL, GLOBAL);
        assert_eq!(all[..3], [Platform::Pi, Platform::Claude, Platform::Codex]);
        assert_eq!(all.len(), 8, "{all:?}");
    }

    #[test]
    fn nothing_is_seen_on_a_bare_machine() {
        assert_eq!(seen_platforms(&TestContext::new().ctx()), Vec::<Platform>::new());
    }

    #[test]
    fn a_config_folder_a_lock_entry_and_the_managed_list_each_count() {
        let t = TestContext::new();
        t.fs.add_file(t.paths.home_dir.join(".codex/config.toml"), "");
        save_lock_with_entry(
            &t.fs,
            &t.paths.with_platform(Platform::Crush),
            "a",
            entry(SKILL),
            InstallScope::Local,
        );
        let cfg = CmxConfig {
            platforms: vec![Platform::Devin],
            ..Default::default()
        };
        config::save_config(&cfg, &t.fs, &t.paths).unwrap();

        assert_eq!(
            seen_platforms(&t.ctx()),
            vec![Platform::Codex, Platform::Crush, Platform::Devin]
        );
    }

    #[test]
    fn the_shared_folder_itself_is_not_a_trace_of_any_tool() {
        let t = TestContext::new();
        t.fs.add_file(t.paths.home_dir.join(".agents/skills/a/SKILL.md"), "");
        t.fs.add_file(t.paths.home_dir.join(".config/agents/skills/a/SKILL.md"), "");
        assert_eq!(seen_platforms(&t.ctx()), Vec::<Platform>::new());
    }

    #[test]
    fn a_damaged_lock_file_does_not_stop_naming() {
        let t = TestContext::new();
        t.fs.add_file(t.paths.with_platform(Platform::Pi).lock_path(GLOBAL), "not json");
        t.fs.add_file(t.paths.home_dir.join(".pi/agent/settings.json"), "{}");
        assert_eq!(seen_platforms(&t.ctx()), vec![Platform::Pi]);
    }

    fn hold(t: &TestContext, platform: Platform, entry: LockEntry) {
        save_lock_with_entry(&t.fs, &t.paths.with_platform(platform), "a", entry, GLOBAL);
    }

    fn group_entry(t: &TestContext, active: Platform) -> Option<LockEntry> {
        let paths = t.paths.with_platform(active);
        let mut lock = load_group_lock(GLOBAL, &t.ctx().with_paths(&paths)).unwrap();
        lock.packages.remove("a")
    }

    #[test]
    fn any_member_sees_the_record_another_member_holds() {
        let t = TestContext::new();
        hold(&t, Platform::Codex, entry(SKILL));
        assert!(group_entry(&t, Platform::Pi).is_some());
        assert!(group_entry(&t, Platform::Claude).is_none(), "claude has its own directory");
    }

    #[test]
    fn an_agent_of_the_same_name_is_not_the_groups_record() {
        let t = TestContext::new();
        hold(&t, Platform::Opencode, entry(ArtifactKind::Agent));
        hold(&t, Platform::Codex, entry(SKILL));
        assert_eq!(group_entry(&t, Platform::Pi).unwrap().artifact_type, ArtifactKind::Skill);
        assert_eq!(
            holders(Platform::Pi, SKILL, "a", GLOBAL, &t.ctx()).unwrap(),
            vec![Platform::Codex]
        );
    }

    #[test]
    fn the_own_entry_wins_unless_only_another_matches_the_copy_on_disk() {
        let t = TestContext::new();
        let mut own = entry(SKILL);
        own.version = Some("own".to_string());
        hold(&t, Platform::Pi, own);
        let mut other = entry(SKILL);
        other.version = Some("other".to_string());
        other.installed_checksum = "sha256:b".to_string();
        hold(&t, Platform::Codex, other.clone());
        let winner = |t: &TestContext| group_entry(t, Platform::Pi).unwrap().version.unwrap();
        assert_eq!(winner(&t), "own");

        let copy = t.paths.home_dir.join(".agents/skills/a");
        t.fs.add_file(copy.join("SKILL.md"), "# A");
        assert_eq!(winner(&t), "own", "neither matches");

        other.installed_checksum = checksum::checksum_artifact(&copy, SKILL, &t.fs).unwrap();
        hold(&t, Platform::Codex, other);
        assert_eq!(winner(&t), "other");
    }

    #[test]
    fn the_shorthand_is_how_a_person_writes_the_directory() {
        assert_eq!(
            directory_shorthand(Platform::Codex, SKILL, GLOBAL).unwrap(),
            "~/.agents/skills"
        );
        assert_eq!(
            directory_shorthand(Platform::Codex, SKILL, InstallScope::Local).unwrap(),
            ".agents/skills"
        );
        assert_eq!(directory_shorthand(Platform::Pi, ArtifactKind::Agent, GLOBAL), None);
    }
}
