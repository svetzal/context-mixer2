//! The dependency-injection seam: [`AppContext`] bundles every I/O gateway a
//! command needs, and [`LoadedState`] pre-loads the config-root documents that
//! almost every command reads at startup.
//!
//! Production code builds an `AppContext` from real gateways via
//! [`crate::production::ProductionContext`]; tests build one from
//! [`crate::gateway::fakes`] so command logic runs against an in-memory filesystem.

use crate::error::Result;
use std::collections::BTreeMap;

use crate::config;
use crate::gateway::{Clock, Filesystem, GitClient, LlmClient};
use crate::paths::ConfigPaths;
use crate::sharing;
use crate::types::{InstallScope, LockFile, SourcesFile};

/// Bundles all I/O gateway dependencies for a command invocation.
///
/// Production code constructs one `AppContext` in `main` with real
/// implementations and passes it down.  Tests construct it with fakes.
pub struct AppContext<'a> {
    /// The filesystem gateway used for all file reads/writes.
    pub fs: &'a dyn Filesystem,
    /// The git client gateway used for clone/pull operations on git sources.
    pub git: &'a dyn GitClient,
    /// The clock gateway, so timestamps (e.g. `installed_at`) are injectable in tests.
    pub clock: &'a dyn Clock,
    /// The resolved config-root and install-directory paths for this invocation.
    pub paths: &'a ConfigPaths,
    /// The LLM gateway, when the caller has one available (feature `llm`); `None`
    /// for commands that never need LLM-powered analysis.
    pub llm: Option<&'a dyn LlmClient>,
}

impl<'a> AppContext<'a> {
    /// Return a copy of this context with `paths` replaced.
    ///
    /// ```
    /// use cmx_core::platform::Platform;
    /// use cmx_core::test_support::TestContext;
    /// use cmx_core::types::InstallScope;
    ///
    /// let t = TestContext::new();
    /// let ctx = t.ctx();
    ///
    /// // Ask the same machine about another tool.
    /// let codex_paths = ctx.paths.with_platform(Platform::Codex);
    /// let codex = ctx.with_paths(&codex_paths);
    /// assert!(codex.paths.lock_path(InstallScope::Global).ends_with("cmx-lock-codex.json"));
    /// assert!(ctx.paths.lock_path(InstallScope::Global).ends_with("cmx-lock.json"));
    /// ```
    pub fn with_paths<'b>(&self, paths: &'b ConfigPaths) -> AppContext<'b>
    where
        'a: 'b,
    {
        AppContext {
            fs: self.fs,
            git: self.git,
            clock: self.clock,
            paths,
            llm: self.llm,
        }
    }

    /// Return a copy of this context with `llm` set to `Some(llm)`.
    ///
    /// ```
    /// use cmx_core::gateway::fakes::FakeLlmClient;
    /// use cmx_core::test_support::TestContext;
    ///
    /// let t = TestContext::new();
    /// let llm = FakeLlmClient::new("The new version is shorter.");
    ///
    /// // The other gateways stay the same.
    /// let ctx = t.ctx().with_llm(&llm);
    /// assert!(ctx.llm.is_some());
    /// assert!(t.ctx().llm.is_none());
    /// ```
    #[cfg(feature = "llm")]
    pub fn with_llm<'b>(&self, llm: &'b dyn LlmClient) -> AppContext<'b>
    where
        'a: 'b,
    {
        AppContext {
            fs: self.fs,
            git: self.git,
            clock: self.clock,
            paths: self.paths,
            llm: Some(llm),
        }
    }
}

/// Pre-loaded configuration state — sources file plus both lock files.
///
/// Consolidates the repeated pattern of loading sources + both lock files at
/// the start of every command into a single I/O step.  Command modules call
/// [`LoadedState::load`] once and then pass the plain data to pure logic
/// functions that accept no `&AppContext`.
pub struct LoadedState {
    /// The parsed `sources.json` contents.
    pub sources: SourcesFile,
    /// The parsed lock file for every [`InstallScope`] (global and local).
    pub locks: BTreeMap<InstallScope, LockFile>,
}

impl LoadedState {
    /// Load `sources.json` and both scopes' lock files via `ctx`'s gateways.
    ///
    /// Each lock file includes what the platforms sharing the active platform's
    /// skills directory record (see [`sharing::load_group_lock`]).
    ///
    /// ```
    /// use cmx_core::context::LoadedState;
    /// use cmx_core::test_support::{
    ///     TestContext, sample_lock_entry, save_lock_with_entry, setup_source,
    /// };
    /// use cmx_core::types::InstallScope;
    ///
    /// let t = TestContext::new();
    /// setup_source(&t.fs, &t.paths, "guidelines", "/repos/guidelines");
    /// save_lock_with_entry(
    ///     &t.fs,
    ///     &t.paths,
    ///     "my-agent",
    ///     sample_lock_entry(),
    ///     InstallScope::Global,
    /// );
    ///
    /// let state = LoadedState::load(&t.ctx())?;
    /// assert!(state.sources.get_source("guidelines").is_ok());
    /// assert!(state.locks[&InstallScope::Global].packages.contains_key("my-agent"));
    /// // A file that is not there gives an empty document.
    /// assert!(state.locks[&InstallScope::Local].packages.is_empty());
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn load(ctx: &AppContext<'_>) -> Result<Self> {
        let sources = config::load_sources(ctx.fs, ctx.paths)?;
        let mut locks = BTreeMap::new();
        for scope in InstallScope::ALL {
            locks.insert(scope, sharing::load_group_lock(scope, ctx)?);
        }
        Ok(Self { sources, locks })
    }

    /// Return a reference to the lock file for the given scope.
    ///
    /// ```
    /// use cmx_core::context::LoadedState;
    /// use cmx_core::test_support::{TestContext, sample_lock_entry, save_lock_with_entry};
    /// use cmx_core::types::InstallScope;
    ///
    /// let t = TestContext::new();
    /// save_lock_with_entry(&t.fs, &t.paths, "my-agent", sample_lock_entry(), InstallScope::Local);
    ///
    /// let state = LoadedState::load(&t.ctx())?;
    /// assert!(state.lock(InstallScope::Local).packages.contains_key("my-agent"));
    /// assert!(!state.lock(InstallScope::Global).packages.contains_key("my-agent"));
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn lock(&self, scope: InstallScope) -> &LockFile {
        &self.locks[&scope]
    }

    /// Iterate over all scopes and their lock files (global first, then local).
    ///
    /// ```
    /// use cmx_core::context::LoadedState;
    /// use cmx_core::test_support::{TestContext, sample_lock_entry, save_lock_with_entry};
    /// use cmx_core::types::InstallScope;
    ///
    /// let t = TestContext::new();
    /// save_lock_with_entry(&t.fs, &t.paths, "my-agent", sample_lock_entry(), InstallScope::Local);
    ///
    /// let state = LoadedState::load(&t.ctx())?;
    /// let rows: Vec<String> = state
    ///     .scopes()
    ///     .map(|(scope, lock)| format!("{}: {}", scope.label(), lock.packages.len()))
    ///     .collect();
    /// assert_eq!(rows, ["global: 0", "local: 1"]);
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn scopes(&self) -> impl Iterator<Item = (InstallScope, &LockFile)> {
        self.locks.iter().map(|(s, l)| (*s, l))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::fakes::{FakeClock, FakeFilesystem, FakeGitClient};
    use crate::lockfile;
    use crate::test_support::{fixed_now, make_lock_entry_builder, test_paths};
    use crate::types::{ArtifactKind, InstallScope, LockFile};
    use std::collections::BTreeMap;

    fn make_ctx<'a>(
        fs: &'a FakeFilesystem,
        git: &'a FakeGitClient,
        clock: &'a FakeClock,
        paths: &'a ConfigPaths,
    ) -> AppContext<'a> {
        AppContext {
            fs,
            git,
            clock,
            paths,
            llm: None,
        }
    }

    #[test]
    fn loaded_state_load_empty_fs_returns_defaults() {
        let paths = test_paths();
        let fs = FakeFilesystem::new();
        let git = FakeGitClient::new();
        let clock = FakeClock::at(fixed_now());
        let ctx = make_ctx(&fs, &git, &clock, &paths);

        let state = LoadedState::load(&ctx).unwrap();
        assert!(state.sources.sources.is_empty());
        assert!(state.lock(InstallScope::Global).packages.is_empty());
        assert!(state.lock(InstallScope::Local).packages.is_empty());
    }

    #[test]
    fn loaded_state_lock_returns_scope_lockfile() {
        let paths = test_paths();
        let fs = FakeFilesystem::new();
        let git = FakeGitClient::new();
        let clock = FakeClock::at(fixed_now());

        let entry = make_lock_entry_builder(ArtifactKind::Agent, "myrepo", "agents/my-agent.md");
        let mut packages = BTreeMap::new();
        packages.insert("my-agent".to_string(), entry);
        let lock = LockFile {
            version: 1,
            packages,
        };
        lockfile::save(&lock, InstallScope::Global, &fs, &paths).unwrap();

        let ctx = make_ctx(&fs, &git, &clock, &paths);
        let state = LoadedState::load(&ctx).unwrap();

        assert!(state.lock(InstallScope::Global).packages.contains_key("my-agent"));
        assert!(state.lock(InstallScope::Local).packages.is_empty());
    }

    #[test]
    fn loaded_state_scopes_global_first() {
        let paths = test_paths();
        let fs = FakeFilesystem::new();
        let git = FakeGitClient::new();
        let clock = FakeClock::at(fixed_now());
        let ctx = make_ctx(&fs, &git, &clock, &paths);

        let state = LoadedState::load(&ctx).unwrap();
        let scopes: Vec<InstallScope> = state.scopes().map(|(s, _)| s).collect();
        assert_eq!(scopes, vec![InstallScope::Global, InstallScope::Local]);
    }
}
