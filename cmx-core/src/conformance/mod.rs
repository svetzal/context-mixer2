//! Generator and replay tests for the language-neutral conformance fixtures under
//! `cmx-core/conformance/` that pin the behavior described in `cmx-core/SPEC.md`
//! (checksum, frontmatter, agent-transform, declared-version, version-guard,
//! paths, sharing, target-resolve, source-registration, install-e2e).
//!
//! This crate is the fixtures' oracle: [`generate_conformance_fixtures`] derives them
//! from the in-memory `test-support` implementation and writes them through the
//! [`Filesystem`] it is given. Two gates confirm that the reference stays a faithful
//! source of truth. The tests beside the categories replay cases in memory, under
//! `cargo test`. [`conformance_drift`] generates the whole tree again in memory and
//! compares it with the committed one, under `generate-conformance-fixtures --check`.
//! The `cmx-core-ts` port runs the same fixtures via `bun test` to prove behavioral
//! parity.
//!
//! Each category has a module of its own, with its inputs, its schema and any tests
//! of it. This one only generates them all, in order.

mod action;
mod agent_transform;
mod checksum;
mod declared_version;
mod drift;
mod fixture_tool;
mod frontmatter;
mod install_e2e;
mod output;
mod paths;
mod readme;
mod sharing;
mod source_registration;
mod target_resolve;
mod version_guard;

pub use drift::conformance_drift;

use anyhow::Result;
use std::path::Path;

use self::output::recreate_dir;
use self::readme::write_readme;
use crate::gateway::Filesystem;

/// Generate the committed language-neutral conformance fixtures under `out` in `fs`.
///
/// An existing `out` is deleted first. The observable behavior always comes from
/// the in-memory `test-support` oracle and a fixed injected clock. `fs` receives
/// the fixture files and nothing else.
///
/// ```
/// use cmx_core::conformance::generate_conformance_fixtures;
/// use cmx_core::gateway::fakes::FakeFilesystem;
/// use std::path::Path;
///
/// let (fs, out) = (FakeFilesystem::new(), Path::new("/repo/conformance"));
/// fs.add_file("/repo/conformance/retired.json", "{}");
/// generate_conformance_fixtures(out, &fs)?;
///
/// assert!(fs.file_exists(&out.join("README.md")));
/// // A fixture that is not generated any more does not stay behind.
/// assert!(!fs.file_exists(&out.join("retired.json")));
/// # Ok::<(), anyhow::Error>(())
/// ```
pub fn generate_conformance_fixtures(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    recreate_dir(out, fs)?;
    write_readme(&out.join("README.md"), fs)?;
    checksum::generate(&out.join("checksum"), fs)?;
    frontmatter::generate(&out.join("frontmatter"), fs)?;
    agent_transform::generate(&out.join("agent-transform"), fs)?;
    declared_version::generate(&out.join("declared-version"), fs)?;
    version_guard::generate(&out.join("version-guard"), fs)?;
    paths::generate(&out.join("paths"), fs)?;
    sharing::generate(&out.join("sharing"), fs)?;
    target_resolve::generate(&out.join("target-resolve"), fs)?;
    source_registration::generate(&out.join("source-registration"), fs)?;
    install_e2e::generate(&out.join("install-e2e"), fs)?;
    Ok(())
}
