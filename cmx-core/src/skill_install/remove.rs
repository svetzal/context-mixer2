use crate::artifact_remove::remove_artifact_across_platforms;
use crate::bundled_source;
use crate::config;
use crate::context::AppContext;
use crate::error::Result;
use crate::platform::Platform;
use crate::sharing;
use crate::types::{ArtifactKind, InstallScope};

use super::{RemoveReport, Scope, SkillInstaller};

impl SkillInstaller {
    /// Remove this skill from all relevant platforms.
    ///
    /// Fails, and removes nothing, when `sources.json` cannot be read or parsed, or
    /// when a copy cannot be moved or a lock file read or written.
    ///
    /// ```
    /// use cmx_core::skill_install::{BundledSkill, Scope, SkillInstaller, ToolIdentity};
    /// use cmx_core::test_support::TestContext;
    /// use std::path::Path;
    ///
    /// let t = TestContext::new();
    /// let ctx = t.ctx();
    /// let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
    /// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.2.0"));
    /// let plan = installer.plan(&skill, Scope::Global, false, &ctx)?;
    /// installer.apply(&skill, &plan, &ctx)?;
    ///
    /// let removed = installer.remove(Scope::Global, &ctx)?;
    /// assert_eq!(removed.removed_dirs, [Path::new("/home/testuser/.claude/skills/mytool")]);
    ///
    /// // A second time there is nothing to remove, which is not an error.
    /// let again = installer.remove(Scope::Global, &ctx)?;
    /// assert!(!again.was_on_disk && !again.was_tracked);
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn remove(&self, scope: Scope, ctx: &AppContext<'_>) -> Result<RemoveReport> {
        self.remove_for_platform(scope, None, ctx)
    }

    /// Remove this skill from one platform, and from those that read the same
    /// directory, or from all relevant platforms when `platform` is `None`.
    ///
    /// With a platform, the bundled source stays registered while any platform
    /// still has the skill recorded, at either scope.
    ///
    /// Fails, and removes nothing, when `sources.json` cannot be read or parsed, or
    /// when a copy cannot be moved or a lock file read or written. That is so with a
    /// platform too.
    ///
    /// ```
    /// use cmx_core::platform::Platform;
    /// use cmx_core::skill_install::{BundledSkill, Scope, SkillInstaller, ToolIdentity};
    /// use cmx_core::test_support::TestContext;
    /// use std::path::Path;
    ///
    /// let t = TestContext::new();
    /// let ctx = t.ctx();
    /// let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
    /// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.2.0"));
    /// for platform in [Platform::Claude, Platform::Cursor] {
    ///     let plan =
    ///         installer.plan_for_platform(&skill, Scope::Global, false, Some(platform), &ctx)?;
    ///     installer.apply(&skill, &plan, &ctx)?;
    /// }
    ///
    /// let removed = installer.remove_for_platform(Scope::Global, Some(Platform::Cursor), &ctx)?;
    /// assert_eq!(removed.platforms_cleared, [Platform::Cursor]);
    /// assert!(t.fs.file_exists(Path::new("/home/testuser/.claude/skills/mytool/SKILL.md")));
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn remove_for_platform(
        &self,
        scope: Scope,
        platform: Option<Platform>,
        ctx: &AppContext<'_>,
    ) -> Result<RemoveReport> {
        let install_scope = scope.to_install_scope();
        let platform_targets = match platform {
            Some(platform) => vec![platform],
            None => config::managed_or_all_platforms(ctx.fs, ctx.paths)?,
        };

        // Before anything is deleted: whether the bundled source is registered must be
        // known, or it would stay behind without a word.
        let sources = config::load_sources(ctx.fs, ctx.paths)?;

        let removal = remove_artifact_across_platforms(
            &self.tool.name,
            ArtifactKind::Skill,
            install_scope,
            &platform_targets,
            ctx,
        )?;

        // Source unregistration is specific to bundled skills and not part of the
        // shared remove primitive.
        let source_name = bundled_source::name(&self.tool.name);
        let source_in_use = platform.is_some() && self.is_recorded_anywhere(ctx)?;
        let source_unregistered = match sources.sources.get(&source_name) {
            Some(entry) if !source_in_use => {
                if let Some(path) = &entry.path
                    && ctx.fs.exists(path)
                {
                    ctx.fs.remove_dir_all(path)?;
                    crate::replace::discard_leftovers(path, ctx.fs)?;
                }
                config::mutate_sources(ctx.fs, ctx.paths, |s| -> Result<()> {
                    s.sources.remove(&source_name);
                    Ok(())
                })?;
                true
            }
            _ => false,
        };

        Ok(RemoveReport {
            tool_name: self.tool.name.clone(),
            scope: install_scope,
            removed_dirs: removal.removed_paths,
            platforms_cleared: removal.platforms_cleared,
            removed_for: removal.removed_for,
            source_unregistered,
            was_on_disk: removal.was_on_disk,
            was_tracked: removal.was_tracked,
        })
    }

    /// Whether any platform's lock file, at either scope, records this skill.
    fn is_recorded_anywhere(&self, ctx: &AppContext<'_>) -> Result<bool> {
        for scope in InstallScope::ALL {
            for platform in Platform::ALL {
                let kind = ArtifactKind::Skill;
                if !sharing::holders(platform, kind, &self.tool.name, scope, ctx)?.is_empty() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{installer, sample_skill};
    use crate::config;
    use crate::error::CmxError;
    use crate::gateway::filesystem::Filesystem;
    use crate::lockfile;
    use crate::platform::Platform;
    use crate::skill_install::Scope;
    use crate::test_support::TestContext;
    use crate::types::{ArtifactKind, CmxConfig, InstallScope};

    #[test]
    fn remove_deletes_dir_and_clears_lock() {
        let t = TestContext::new();
        let skill = sample_skill("1.0.0");
        let ctx = t.ctx();
        let plan = installer("1.0.0").plan(&skill, Scope::Global, false, &ctx).unwrap();
        installer("1.0.0").apply(&skill, &plan, &ctx).unwrap();

        let skill_dir = t
            .paths
            .install_dir(ArtifactKind::Skill, InstallScope::Global)
            .unwrap()
            .join("sample");
        assert!(t.fs.exists(&skill_dir));

        let report = installer("1.0.0").remove(Scope::Global, &ctx).unwrap();
        assert!(report.was_on_disk);
        assert!(report.was_tracked);
        assert!(!t.fs.exists(&skill_dir));

        let lock = lockfile::load(InstallScope::Global, &t.fs, &t.paths).unwrap();
        assert!(!lock.packages.contains_key("sample"));
    }

    #[test]
    fn removing_for_one_platform_keeps_the_source_until_the_last_copy_goes() {
        let t = TestContext::new();
        let cfg = CmxConfig {
            platforms: vec![Platform::Claude, Platform::Codex],
            ..Default::default()
        };
        config::save_config(&cfg, &t.fs, &t.paths).unwrap();
        let (tool, skill, ctx) = (installer("1.0.0"), sample_skill("1.0.0"), t.ctx());
        let plan = tool.plan(&skill, Scope::Global, false, &ctx).unwrap();
        tool.apply(&skill, &plan, &ctx).unwrap();
        let registered = || {
            let sources = config::load_sources(&t.fs, &t.paths).unwrap();
            sources.sources.contains_key("bundled:sample")
        };

        // Pi reads Codex's copy, so asking for Pi removes it for Codex.
        let first = tool.remove_for_platform(Scope::Global, Some(Platform::Pi), &ctx).unwrap();
        assert_eq!(first.platforms_cleared, vec![Platform::Codex]);
        assert!(!first.source_unregistered && registered());

        let last = tool.remove_for_platform(Scope::Global, Some(Platform::Claude), &ctx).unwrap();
        assert_eq!(last.platforms_cleared, vec![Platform::Claude]);
        assert!(last.source_unregistered && !registered());
    }

    #[test]
    fn shared_dir_managed_codex_pi_removed_once_both_locks_cleared() {
        let t = TestContext::new();
        let cfg = CmxConfig {
            platforms: vec![Platform::Codex, Platform::Pi],
            ..Default::default()
        };
        config::save_config(&cfg, &t.fs, &t.paths).unwrap();

        let skill = sample_skill("1.0.0");
        let ctx = t.ctx();
        let plan = installer("1.0.0").plan(&skill, Scope::Global, false, &ctx).unwrap();
        installer("1.0.0").apply(&skill, &plan, &ctx).unwrap();

        let report = installer("1.0.0").remove(Scope::Global, &ctx).unwrap();
        assert!(report.was_on_disk);
        assert!(report.platforms_cleared.contains(&Platform::Codex));
        assert!(report.platforms_cleared.contains(&Platform::Pi));

        let codex_paths = t.paths.with_platform(Platform::Codex);
        let pi_paths = t.paths.with_platform(Platform::Pi);
        let codex_lock = lockfile::load(InstallScope::Global, &t.fs, &codex_paths).unwrap();
        let pi_lock = lockfile::load(InstallScope::Global, &t.fs, &pi_paths).unwrap();
        assert!(!codex_lock.packages.contains_key("sample"));
        assert!(!pi_lock.packages.contains_key("sample"));
    }

    #[test]
    fn cmx_managed_remove_clears_source_and_materialized_dir() {
        let t = TestContext::new();
        let cfg = CmxConfig {
            platforms: vec![Platform::Claude],
            ..Default::default()
        };
        config::save_config(&cfg, &t.fs, &t.paths).unwrap();

        let skill = sample_skill("1.0.0");
        let ctx = t.ctx();
        let plan = installer("1.0.0").plan(&skill, Scope::Global, false, &ctx).unwrap();
        installer("1.0.0").apply(&skill, &plan, &ctx).unwrap();

        let sources = config::load_sources(&t.fs, &t.paths).unwrap();
        assert!(sources.sources.contains_key("bundled:sample"));

        let report = installer("1.0.0").remove(Scope::Global, &ctx).unwrap();
        assert!(report.source_unregistered);

        let sources_after = config::load_sources(&t.fs, &t.paths).unwrap();
        assert!(!sources_after.sources.contains_key("bundled:sample"));
    }

    #[test]
    fn unparseable_sources_file_stops_every_remove_before_it_deletes_anything() {
        let t = TestContext::new();
        let (tool, skill, ctx) = (installer("1.0.0"), sample_skill("1.0.0"), t.ctx());
        let plan = tool.plan(&skill, Scope::Global, false, &ctx).unwrap();
        tool.apply(&skill, &plan, &ctx).unwrap();
        t.fs.add_file(t.paths.sources_path(), "not JSON");
        let before = t.fs.snapshot_files();

        for platform in [None, Some(Platform::Claude)] {
            let error = tool.remove_for_platform(Scope::Global, platform, &ctx).unwrap_err();
            assert!(
                matches!(&error, CmxError::Json { path, .. } if *path == t.paths.sources_path()),
                "{error:?}"
            );
            assert_eq!(t.fs.snapshot_files(), before);
        }
    }

    #[test]
    fn remove_when_nothing_installed_returns_ok_all_false() {
        let t = TestContext::new();
        let ctx = t.ctx();
        let report = installer("1.0.0").remove(Scope::Global, &ctx).unwrap();
        assert!(!report.was_on_disk);
        assert!(!report.was_tracked);
        assert!(!report.source_unregistered);
    }
}
