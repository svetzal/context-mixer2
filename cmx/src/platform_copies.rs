//! Shared primitive for iterating distinct physical artifact copies across platforms.
//!
//! Skills installed for multiple platforms may resolve to the **same physical
//! directory** (e.g. `.agents/skills` is shared by Codex, Pi, Opencode and
//! other skills-only tools). Rather than repeating the dedup-by-path loop in
//! every call site, this module provides a single primitive that:
//!
//! 1. Iterates the `candidates` list filtered by `platform.supports(kind)`.
//! 2. Resolves the artifact's install path for each platform.
//! 3. Skips platforms where the path does not exist on disk.
//! 4. Collapses platforms that share the same physical path into one entry.
//! 5. Calls `f(copy)` once per distinct physical path, collecting
//!    the `Some(T)` values.
//!
//! Callers supply the closure that computes the per-copy result (checksum,
//! version, drift flag, etc.); the primitive handles only the iteration and
//! collapse.
//!
//! ## Known un-unified sibling: `cmx-core/src/artifact_remove.rs`
//!
//! `cmx-core::artifact_remove::remove_artifact_across_platforms` has a similar
//! hand-rolled "dedup distinct physical paths across platforms" sequence that
//! could in principle share this primitive. It deliberately has **not** been
//! folded in here: `gather_platform_copies` lives in `cmx` (a path-dependent
//! binary crate), while `artifact_remove` lives in `cmx-core`, which is
//! published to crates.io/npm on its own `cmx-core-v*`/`cmx-core-ts-v*` release
//! channel (see `AGENTS.md`, "cmx-core & cmx-core-ts"). Moving this primitive
//! down into `cmx-core` would add a new public item to that crate's surface and
//! put it on the coordinated release lockstep — that's a real decision, not a
//! silent refactor, and needs explicit authorization before it happens. Treat
//! this as a flagged follow-up, not a TODO to pick up unprompted.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::context::AppContext;
use crate::error::Result;
use crate::platform::Platform;
use crate::sharing;
use crate::types::{ArtifactKind, InstallScope};

/// The platform to name in a reconcile command (`--from <platform>`) for a copy
/// shared by several platforms: the active platform if it reads this copy,
/// else a managed platform, else the first — so `--from codex` is suggested
/// over `--from opencode`.
///
/// Every reconcile command (`diff`, `sync`, `promote`) that names a platform in
/// a suggested command for a shared physical copy answers this the same way;
/// see `cmx/src/home_provenance.rs` for the cautionary tale about what happens
/// when a decision like this gets hand-rolled at each call site instead.
pub(crate) fn representative_platform(
    platforms: &[Platform],
    active: Platform,
    managed: Option<&[Platform]>,
) -> Option<Platform> {
    if platforms.contains(&active) {
        return Some(active);
    }
    managed
        .and_then(|m| platforms.iter().find(|p| m.contains(p)).copied())
        .or_else(|| platforms.first().copied())
}

/// One physical copy of an artifact and who reads it.
pub struct PlatformCopy {
    /// Where the copy is.
    pub path: PathBuf,
    /// Every platform that reads it, whether or not it was a candidate. Never
    /// empty. Use this to decide which lock entries and `--from` platforms belong
    /// to the copy.
    pub readers: Vec<Platform>,
    /// The readers to name in output: those seen on this machine. Can be empty.
    pub named: Vec<Platform>,
}

/// The platforms to choose from when a command has to name one for a copy: the
/// named ones, or any reader when none was seen.
pub(crate) fn nameable<'a>(readers: &'a [Platform], named: &'a [Platform]) -> &'a [Platform] {
    if named.is_empty() { readers } else { named }
}

/// Iterate distinct physical copies of `name` across `candidates`, collapsing
/// platforms that share the same install directory into one entry, and call
/// `f(copy) -> Result<Option<T>>` for each.
///
/// Any candidate brings in every platform that shares its directory, because
/// what happens to the copy happens to all of them.
///
/// Returns the collected `T`s for every `Some(T)` the closure returned.
pub fn gather_platform_copies<F, T>(
    candidates: &[Platform],
    kind: ArtifactKind,
    name: &str,
    scope: InstallScope,
    ctx: &AppContext<'_>,
    mut f: F,
) -> Result<Vec<T>>
where
    F: FnMut(PlatformCopy) -> Result<Option<T>>,
{
    let mut by_path: BTreeMap<PathBuf, Vec<Platform>> = BTreeMap::new();
    for &platform in candidates {
        if !platform.supports(kind) {
            continue;
        }
        let pv = ctx.paths.with_platform(platform);
        let Some(path) = pv.installed_artifact_path(kind, name, scope) else {
            continue;
        };
        if !ctx.fs.exists(&path) {
            continue;
        }
        by_path.entry(path).or_default().push(platform);
    }

    let mut results = Vec::new();
    let seen = sharing::seen_platforms(ctx);
    for (path, candidates) in by_path {
        let readers = sharing::with_sharing(&candidates, kind, scope);
        let named = readers.iter().copied().filter(|reader| seen.contains(reader)).collect();
        if let Some(t) = f(PlatformCopy {
            path,
            readers,
            named,
        })? {
            results.push(t);
        }
    }
    Ok(results)
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Platform;
    use crate::test_support::{TestContext, skill_content};
    use crate::types::{ArtifactKind, CmxConfig, InstallScope};

    fn install_skill(
        fs: &crate::gateway::fakes::FakeFilesystem,
        paths: &crate::paths::ConfigPaths,
        platform: Platform,
        name: &str,
        content: &str,
        scope: InstallScope,
    ) {
        let dir = paths.with_platform(platform).install_dir(ArtifactKind::Skill, scope).unwrap();
        fs.add_file(dir.join(name).join("SKILL.md"), content);
    }

    fn save_managed(
        fs: &crate::gateway::fakes::FakeFilesystem,
        paths: &crate::paths::ConfigPaths,
        platforms: Vec<Platform>,
    ) {
        let config = CmxConfig {
            platforms,
            ..Default::default()
        };
        crate::config::save_config(&config, fs, paths).unwrap();
    }

    // --- representative_platform ---

    #[test]
    fn representative_platform_returns_active_when_present() {
        let platforms = vec![Platform::Claude, Platform::Codex];
        assert_eq!(
            representative_platform(&platforms, Platform::Claude, None),
            Some(Platform::Claude)
        );
    }

    #[test]
    fn representative_platform_prefers_managed_over_first_when_active_absent() {
        // Active (Gemini) not in platforms; managed includes Codex which is in platforms.
        let platforms = vec![Platform::Opencode, Platform::Codex];
        let managed = vec![Platform::Codex];
        assert_eq!(
            representative_platform(&platforms, Platform::Gemini, Some(&managed)),
            Some(Platform::Codex)
        );
    }

    #[test]
    fn representative_platform_falls_back_to_first_when_no_managed() {
        let platforms = vec![Platform::Opencode, Platform::Codex];
        assert_eq!(
            representative_platform(&platforms, Platform::Gemini, None),
            Some(Platform::Opencode)
        );
    }

    #[test]
    fn representative_platform_returns_none_when_platforms_empty() {
        assert_eq!(representative_platform(&[], Platform::Claude, None), None);
    }

    #[test]
    fn shared_dir_collapses_to_one_entry() {
        // Codex and Pi both resolve to .agents/skills at global scope.
        let t = TestContext::new();
        let content = skill_content("shared skill");
        install_skill(&t.fs, &t.paths, Platform::Codex, "my-skill", &content, InstallScope::Global);
        save_managed(&t.fs, &t.paths, vec![Platform::Codex, Platform::Pi]);

        let candidates = crate::config::managed_or_all_platforms(&t.fs, &t.paths).unwrap();
        let ctx = t.ctx();
        let entries = gather_platform_copies(
            &candidates,
            ArtifactKind::Skill,
            "my-skill",
            InstallScope::Global,
            &ctx,
            |copy| Ok(Some((copy.path, copy.readers))),
        )
        .unwrap();

        assert_eq!(entries.len(), 1, "shared dir must collapse to one entry");
        assert!(entries[0].1.contains(&Platform::Codex));
        assert!(entries[0].1.contains(&Platform::Pi));
    }

    #[test]
    fn two_distinct_dirs_yield_two_entries() {
        // Claude uses .claude/skills; Codex uses .agents/skills.
        let t = TestContext::new();
        let content = skill_content("multi-platform skill");
        install_skill(
            &t.fs,
            &t.paths,
            Platform::Claude,
            "my-skill",
            &content,
            InstallScope::Global,
        );
        install_skill(&t.fs, &t.paths, Platform::Codex, "my-skill", &content, InstallScope::Global);
        save_managed(&t.fs, &t.paths, vec![Platform::Claude, Platform::Codex]);

        let candidates = crate::config::managed_or_all_platforms(&t.fs, &t.paths).unwrap();
        let ctx = t.ctx();
        let entries = gather_platform_copies(
            &candidates,
            ArtifactKind::Skill,
            "my-skill",
            InstallScope::Global,
            &ctx,
            |copy| Ok(Some((copy.path, copy.readers))),
        )
        .unwrap();

        assert_eq!(entries.len(), 2, "distinct install dirs must yield two entries");
    }

    #[test]
    fn unsupported_platform_is_skipped() {
        // Pi supports only skills, not agents.  A request for agents must skip it.
        let t = TestContext::new();
        let candidates = vec![Platform::Pi];
        let ctx = t.ctx();
        let entries = gather_platform_copies(
            &candidates,
            ArtifactKind::Agent, // Pi does not support agents
            "my-agent",
            InstallScope::Global,
            &ctx,
            |copy| Ok(Some((copy.path, copy.readers))),
        )
        .unwrap();
        assert!(entries.is_empty(), "Pi must be skipped for agent kind");
    }

    #[test]
    fn missing_path_is_skipped() {
        let t = TestContext::new();
        // No files installed; the closure should never be called.
        let candidates = vec![Platform::Claude];
        let ctx = t.ctx();
        let entries = gather_platform_copies(
            &candidates,
            ArtifactKind::Skill,
            "missing-skill",
            InstallScope::Global,
            &ctx,
            |copy| Ok(Some((copy.path, copy.readers))),
        )
        .unwrap();
        assert!(entries.is_empty(), "missing path must be skipped");
    }
}
