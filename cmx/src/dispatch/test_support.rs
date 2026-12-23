//! Shared test helpers for command dispatch tests, a submodule of
//! `cmx/src/dispatch/mod.rs`.

use super::Session;
use crate::cli::OutputArgs;
use crate::context::AppContext;
use crate::gateway::fakes::{FakeClock, FakeFilesystem, FakeGitClient};
use crate::paths::ConfigPaths;
use crate::test_support::fixed_now;
use std::path::PathBuf;

pub(crate) fn test_paths() -> ConfigPaths {
    ConfigPaths::for_test(
        PathBuf::from("/home/testuser"),
        PathBuf::from("/home/testuser/.config/context-mixer"),
    )
}

pub(crate) fn make_test_ctx<'a>(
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

pub(crate) fn fake_trio() -> (FakeFilesystem, FakeGitClient, FakeClock, ConfigPaths) {
    let paths = test_paths();
    (FakeFilesystem::new(), FakeGitClient::new(), FakeClock::at(fixed_now()), paths)
}

pub(crate) fn no_json() -> OutputArgs {
    OutputArgs { json: false }
}

/// Do `work` in a session that has no LLM, and whose outputs nobody reads. What a
/// command prints is tested in `cmx/tests/commands`.
pub(crate) fn in_session<T>(ctx: &AppContext<'_>, work: impl FnOnce(&mut Session<'_>) -> T) -> T {
    work(&mut Session {
        ctx,
        out: &mut std::io::sink(),
        err: &mut std::io::sink(),
        #[cfg(feature = "llm")]
        connect: &|_| anyhow::bail!("there is no LLM in this test"),
    })
}
