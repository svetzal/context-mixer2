//! Regenerates the golden conformance fixtures under `cmx-core/conformance/` from
//! the in-memory `test-support` oracle. Run it with `cargo run -p cmx-core --features
//! test-support --bin generate-conformance-fixtures` after a behavior change that
//! the fixtures must reflect.
//!
//! With `-- --check` at the end it writes nothing: it says how the committed fixtures
//! differ from what it would write, and exits with 1 when they do.

use anyhow::Result;
use clap::Parser;
use cmx_core::conformance::{conformance_drift, generate_conformance_fixtures};
use cmx_core::gateway::RealFilesystem;
use std::path::PathBuf;
use std::process::ExitCode;

/// Regenerate the conformance fixtures of cmx-core
#[derive(Parser)]
struct Arguments {
    /// Compare the committed fixtures with new ones, and write nothing
    #[arg(long)]
    check: bool,
}

fn main() -> Result<ExitCode> {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("conformance");
    if !Arguments::parse().check {
        generate_conformance_fixtures(&fixtures, &RealFilesystem)?;
        return Ok(ExitCode::SUCCESS);
    }
    let drift = conformance_drift(&fixtures, &RealFilesystem)?;
    if drift.is_empty() {
        println!("The conformance fixtures are up to date.");
        return Ok(ExitCode::SUCCESS);
    }
    for line in &drift {
        eprintln!("cmx-core/conformance/{line}");
    }
    eprintln!("To bring them up to date, run this again without --check.");
    Ok(ExitCode::FAILURE)
}
