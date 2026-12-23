//! Production `AppContext` factory for embedding tools.
//!
//! Embedding tools (parite, gilt, hopper, …) construct a [`ProductionContext`]
//! once at startup and use [`ProductionContext::ctx`] to obtain an `AppContext`
//! for every library call, avoiding the need to know about gateway internals.

use crate::error::Result;

use crate::context::AppContext;
use crate::gateway::real::{RealFilesystem, RealGitClient, SystemClock};
use crate::paths::ConfigPaths;
use crate::platform::Platform;

/// Owns the production gateway implementations and the resolved paths.
///
/// Constructed once per process via [`from_env`](Self::from_env) and kept alive
/// for the duration of the call — the `AppContext` it vends borrows from it.
pub struct ProductionContext {
    fs: RealFilesystem,
    git: RealGitClient,
    clock: SystemClock,
    paths: ConfigPaths,
}

impl ProductionContext {
    /// Build a production context bound to the Claude platform.
    ///
    /// This is the one-call default for tools that target Claude Code. It is
    /// equivalent to `from_env(Platform::Claude)`.
    ///
    /// The platform binding determines which lock file and install directory are
    /// used as the *default* for path resolution. It does **not** determine
    /// which platforms a skill installs to — installation targets are resolved
    /// from the cmx config and existing lock files at plan time.
    ///
    /// ```no_run
    /// use cmx_core::production::ProductionContext;
    /// use cmx_core::skill_install::{Scope, SkillInstaller, ToolIdentity};
    ///
    /// // Make one when your program starts, and lend it to every call.
    /// let production = ProductionContext::claude()?;
    /// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.2.0"));
    /// let status = installer.status(Scope::Global, &production.ctx())?;
    /// println!("installed: {}", status.targets.iter().any(|target| target.installed));
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn claude() -> Result<Self> {
        Self::from_env(Platform::Claude)
    }

    /// Build a production context from the real environment for the given
    /// platform binding.
    ///
    /// `default_platform` controls the default lock file name and install
    /// directory used for path resolution (e.g. which `cmx-lock*.json` file is
    /// the primary one). It does **not** set the config root directory — that is
    /// always `$HOME/.config/context-mixer` — and it does **not** determine
    /// which platforms a skill installs to. Installation targets come from
    /// the plan (resolved from the cmx config and existing lock files).
    ///
    /// For Claude Code tools, prefer [`claude()`](Self::claude) over calling
    /// this directly.
    ///
    /// ```no_run
    /// use cmx_core::platform::Platform;
    /// use cmx_core::production::ProductionContext;
    ///
    /// let production = ProductionContext::from_env(Platform::Codex)?;
    /// assert_eq!(production.ctx().paths.platform, Platform::Codex);
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn from_env(default_platform: Platform) -> Result<Self> {
        let paths = ConfigPaths::from_env(default_platform)?;
        Ok(Self {
            fs: RealFilesystem,
            git: RealGitClient,
            clock: SystemClock,
            paths,
        })
    }

    /// Borrow an `AppContext` for a single library call.
    ///
    /// The returned context does not include an LLM client — embedding tools
    /// do not need LLM-powered analysis.
    ///
    /// ```no_run
    /// use cmx_core::config::load_sources;
    /// use cmx_core::context::AppContext;
    /// use cmx_core::error::Result;
    /// use cmx_core::production::ProductionContext;
    ///
    /// // Take an `AppContext` in your own functions, so that a test can give a fake one.
    /// fn source_names(ctx: &AppContext<'_>) -> Result<Vec<String>> {
    ///     Ok(load_sources(ctx.fs, ctx.paths)?.sources.into_keys().collect())
    /// }
    ///
    /// let production = ProductionContext::claude()?;
    /// println!("{:?}", source_names(&production.ctx())?);
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn ctx(&self) -> AppContext<'_> {
        AppContext {
            fs: &self.fs,
            git: &self.git,
            clock: &self.clock,
            paths: &self.paths,
            llm: None,
        }
    }
}
