//! Shared iterators for cross-platform traversal.
//!
//! The `for platform in Platform::ALL { if !platform.supports(kind) { continue }
//! let pv = ctx.paths.with_platform(platform); ... }` pattern appears throughout
//! the codebase. This module centralises it so every call site reads as a
//! one-liner filter-map rather than a three-line hand-rolled guard.
//!
//! # Usage
//!
//! ```
//! use cmx_core::config::managed_or_all_platforms;
//! use cmx_core::platform::Platform;
//! use cmx_core::platform_iter::{active_first_of, views_for};
//! use cmx_core::test_support::TestContext;
//! use cmx_core::types::ArtifactKind;
//!
//! let t = TestContext::for_platform(Platform::Codex);
//! let ctx = t.ctx();
//!
//! // Take the candidates from `managed_or_all_platforms`, not from `Platform::ALL`, so
//! // that the platforms the user chose to manage are honoured.
//! let candidates = managed_or_all_platforms(ctx.fs, ctx.paths)?;
//! let active_first = active_first_of(ctx.paths.platform, candidates);
//! let mut views = views_for(ctx.paths, active_first, ArtifactKind::Agent);
//! assert_eq!(views.next().map(|view| view.platform), Some(Platform::Codex));
//! # Ok::<(), cmx_core::error::CmxError>(())
//! ```

use std::iter;

use crate::paths::ConfigPaths;
use crate::platform::Platform;
use crate::types::ArtifactKind;

/// A platform together with the `ConfigPaths` view scoped to it.
///
/// Callers use `view.paths` wherever a platform-specific `ConfigPaths` is
/// needed, and `view.platform` for display or comparisons.
pub struct PlatformView {
    /// The platform this view is scoped to.
    pub platform: Platform,
    /// A `ConfigPaths` bound to `platform`, sharing the same `home_dir`/`config_dir`.
    pub paths: ConfigPaths,
}

/// Filter `platforms` to those that support `kind` and map each to a
/// [`PlatformView`] that bundles the platform with its scoped [`ConfigPaths`].
///
/// The base paths (`home_dir`, `config_dir`) are cloned from `base_paths` into
/// each view via [`ConfigPaths::with_platform`]; only the active `platform`
/// field changes.
///
/// ```
/// use cmx_core::platform::Platform;
/// use cmx_core::platform_iter::views_for;
/// use cmx_core::test_support::test_paths;
/// use cmx_core::types::{ArtifactKind, InstallScope};
///
/// let platforms = [Platform::Claude, Platform::Pi, Platform::Codex];
/// let lock_files: Vec<_> = views_for(&test_paths(), platforms, ArtifactKind::Agent)
///     .map(|view| view.paths.lock_path(InstallScope::Local))
///     .collect();
///
/// // Pi has no agents, so there is no view for it.
/// assert_eq!(lock_files.len(), 2);
/// assert!(lock_files[0].ends_with("cmx-lock.json"));
/// assert!(lock_files[1].ends_with("cmx-lock-codex.json"));
/// ```
pub fn views_for(
    base_paths: &ConfigPaths,
    platforms: impl IntoIterator<Item = Platform>,
    kind: ArtifactKind,
) -> impl Iterator<Item = PlatformView> {
    // Pre-clone both path roots so the closure owns them and does not hold a
    // reference to `base_paths` across the iterator's lifetime.
    let config_dir = base_paths.config_dir.clone();
    let home_dir = base_paths.home_dir.clone();
    platforms
        .into_iter()
        .filter(move |p| p.supports(kind))
        .map(move |platform| PlatformView {
            paths: ConfigPaths {
                config_dir: config_dir.clone(),
                home_dir: home_dir.clone(),
                platform,
            },
            platform,
        })
}

/// Iterate every platform in [`Platform::ALL`] in canonical order.
///
/// ```
/// use cmx_core::platform::Platform;
/// use cmx_core::platform_iter;
/// use cmx_core::test_support::test_paths;
/// use cmx_core::types::ArtifactKind;
///
/// let paths = test_paths();
/// let views = platform_iter::views_for(&paths, platform_iter::all(), ArtifactKind::Skill);
/// let platforms: Vec<Platform> = views.map(|view| view.platform).collect();
/// assert_eq!(platforms, Platform::ALL);
/// ```
pub fn all() -> impl Iterator<Item = Platform> {
    Platform::ALL.iter().copied()
}

/// Iterate `active` first, then every other platform in `platforms`, in the
/// order `platforms` yields them.
///
/// Mirrors the pattern in `info/mod.rs`: the active platform is searched first
/// so a locally-installed artifact is found without scanning every tool. The
/// caller supplies the candidate set — normally
/// `config::managed_or_all_platforms` — rather than `Platform::ALL` directly,
/// so callers honour the managed-platform allowlist instead of silently
/// searching every supported platform.
///
/// ```
/// use cmx_core::platform::Platform;
/// use cmx_core::platform_iter::active_first_of;
///
/// let managed = [Platform::Claude, Platform::Codex, Platform::Pi];
/// let order: Vec<Platform> = active_first_of(Platform::Codex, managed).collect();
/// assert_eq!(order, [Platform::Codex, Platform::Claude, Platform::Pi]);
///
/// // The active platform is there also when it is not one of the managed ones.
/// let order: Vec<Platform> = active_first_of(Platform::Zed, [Platform::Pi]).collect();
/// assert_eq!(order, [Platform::Zed, Platform::Pi]);
/// ```
pub fn active_first_of(
    active: Platform,
    platforms: impl IntoIterator<Item = Platform>,
) -> impl Iterator<Item = Platform> {
    iter::once(active).chain(platforms.into_iter().filter(move |&p| p != active))
}
