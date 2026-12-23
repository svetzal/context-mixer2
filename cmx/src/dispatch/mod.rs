//! Command dispatch: `run` takes a parsed command line, and one submodule per
//! command family does the work:
//! `cmx/src/dispatch/adopt.rs`, `cmx/src/dispatch/artifact.rs`,
//! `cmx/src/dispatch/config.rs`, `cmx/src/dispatch/diff.rs`,
//! `cmx/src/dispatch/info.rs`, `cmx/src/dispatch/run.rs`,
//! `cmx/src/dispatch/session.rs`, `cmx/src/dispatch/set.rs`,
//! `cmx/src/dispatch/source.rs`, `cmx/src/dispatch/test_support.rs`.

pub mod adopt;
pub mod artifact;
pub mod config;
pub mod diff;
pub mod info;
pub mod run;
pub mod session;
pub mod set;
pub mod source;

#[cfg(test)]
pub mod test_support;

pub use adopt::{handle_adopt, handle_unadopt};
pub use artifact::{handle_artifact, handle_install, handle_uninstall, handle_update};
pub use config::{handle_config, handle_home};
pub use diff::handle_diff;
pub use info::handle_info;
pub use run::run;
pub use session::Session;
#[cfg(feature = "llm")]
pub use session::{LlmConnection, connect_llm};
pub use set::handle_set;
pub use source::handle_source;

use crate::types::InstallScope;

/// Convert the raw `--local` flag onto an [`InstallScope`]. The single
/// conversion point shared by the `set`/`artifact`/`adopt` dispatch modules —
/// only call sites in `cmx/src/dispatch/` should call this, per the boundary
/// convention described in `crate::flags`.
pub fn scope_from(local: bool) -> InstallScope {
    if local {
        InstallScope::Local
    } else {
        InstallScope::Global
    }
}

pub(crate) fn usage_error(message: &str, example: &str) -> anyhow::Error {
    anyhow::anyhow!("{message}\ntry: {example}")
}
