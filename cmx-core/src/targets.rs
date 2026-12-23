//! Target platform resolution for install operations.
//!
//! This module provides the shared [`resolve_targets`] function used by both
//! the `cmx` CLI (`cmx skill install`) and the embeddable `SkillInstaller` API.
//! The logic is the same in both cases:
//!
//! - An explicit selector (`Some(p)`) → just that platform, or an error when it does
//!   not support `kind`.
//! - Explicit managed set in config → every managed platform that supports `kind`.
//! - No managed set → every platform with a non-empty lock file at `scope`
//!   (i.e. platforms "in use"), falling back to `[Claude]` on a fresh machine.

use crate::error::Result;

use crate::context::AppContext;
use crate::lockfile;
use crate::platform::Platform;
use crate::platform_iter;
use crate::types::{ArtifactKind, InstallScope};

/// Resolve the platforms an install should target.
///
/// See module-level documentation for the resolution rules.
///
/// # Errors
///
/// [`CmxError::UnsupportedArtifact`](crate::error::CmxError::UnsupportedArtifact) when
/// `selector` is a platform without artifacts of `kind`. Nobody asked for the managed
/// platforms by name, so those without support for `kind` are left out instead.
///
/// ```
/// use cmx_core::config::save_config;
/// use cmx_core::platform::Platform;
/// use cmx_core::targets::resolve_targets;
/// use cmx_core::test_support::TestContext;
/// use cmx_core::types::{ArtifactKind, CmxConfig, InstallScope};
///
/// let t = TestContext::new();
/// let targets =
///     |selector, kind| resolve_targets(selector, kind, InstallScope::Global, &t.ctx());
/// assert_eq!(targets(None, ArtifactKind::Agent)?, [Platform::Claude]);
///
/// let config = CmxConfig {
///     platforms: vec![Platform::Codex, Platform::Pi],
///     ..CmxConfig::default()
/// };
/// save_config(&config, &t.fs, &t.paths)?;
/// assert_eq!(targets(None, ArtifactKind::Skill)?, [Platform::Codex, Platform::Pi]);
/// // Pi has no agents, so it is left out.
/// assert_eq!(targets(None, ArtifactKind::Agent)?, [Platform::Codex]);
///
/// // What the user asks for comes before the settings.
/// assert_eq!(targets(Some(Platform::Cursor), ArtifactKind::Agent)?, [Platform::Cursor]);
/// let refused = targets(Some(Platform::Pi), ArtifactKind::Agent).unwrap_err();
/// assert_eq!(refused.code(), "unsupported-artifact");
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn resolve_targets(
    selector: Option<Platform>,
    kind: ArtifactKind,
    scope: InstallScope,
    ctx: &AppContext<'_>,
) -> Result<Vec<Platform>> {
    if let Some(p) = selector {
        ctx.paths.with_platform(p).ensure_supports(kind)?;
        return Ok(vec![p]);
    }
    if let Some(managed) = crate::config::managed_platforms(ctx.fs, ctx.paths)? {
        return Ok(managed.into_iter().filter(|p| p.supports(kind)).collect());
    }
    let mut targets = Vec::new();
    for view in platform_iter::views_for(ctx.paths, platform_iter::all(), kind) {
        if !lockfile::load(scope, ctx.fs, &view.paths)?.packages.is_empty() {
            targets.push(view.platform);
        }
    }
    if targets.is_empty() {
        targets.push(Platform::Claude);
    }
    Ok(targets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::error::CmxError;
    use crate::test_support::{TestContext, sample_lock_entry, save_lock_with_entry};
    use crate::types::{ArtifactKind, CmxConfig, InstallScope};

    #[test]
    fn fresh_machine_returns_claude() {
        let t = TestContext::new();
        let ctx = t.ctx();
        let targets =
            resolve_targets(None, ArtifactKind::Skill, InstallScope::Global, &ctx).unwrap();
        assert_eq!(targets, vec![Platform::Claude]);
    }

    #[test]
    fn explicit_selector_returns_that_platform() {
        let t = TestContext::new();
        let ctx = t.ctx();
        let targets =
            resolve_targets(Some(Platform::Codex), ArtifactKind::Skill, InstallScope::Global, &ctx)
                .unwrap();
        assert_eq!(targets, vec![Platform::Codex]);
    }

    #[test]
    fn explicit_selector_without_support_for_the_kind_is_refused() {
        let t = TestContext::new();
        let refused = resolve_targets(
            Some(Platform::Devin),
            ArtifactKind::Agent,
            InstallScope::Global,
            &t.ctx(),
        );
        assert!(
            matches!(
                refused,
                Err(CmxError::UnsupportedArtifact {
                    platform: Platform::Devin,
                    kind: ArtifactKind::Agent,
                })
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn managed_platforms_override_inference() {
        let t = TestContext::new();
        let cfg = CmxConfig {
            platforms: vec![Platform::Claude, Platform::Codex],
            ..Default::default()
        };
        config::save_config(&cfg, &t.fs, &t.paths).unwrap();

        let ctx = t.ctx();
        let targets =
            resolve_targets(None, ArtifactKind::Skill, InstallScope::Global, &ctx).unwrap();
        assert_eq!(targets, vec![Platform::Claude, Platform::Codex]);
    }

    #[test]
    fn non_empty_codex_lock_adds_codex_to_targets() {
        let t = TestContext::new();
        let codex_paths = t.paths.with_platform(Platform::Codex);
        save_lock_with_entry(
            &t.fs,
            &codex_paths,
            "some-skill",
            sample_lock_entry(),
            InstallScope::Global,
        );

        let ctx = t.ctx();
        let targets =
            resolve_targets(None, ArtifactKind::Skill, InstallScope::Global, &ctx).unwrap();
        assert!(targets.contains(&Platform::Codex), "Codex has a non-empty lock");
    }
}
