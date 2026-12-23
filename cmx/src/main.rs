//! Binary entry point for the `cmx` CLI: reads the command line and the environment,
//! and has `cmx::dispatch` run the command with the real gateways and the process's
//! own streams.

use anyhow::Result;
use clap::{CommandFactory, FromArgMatches};
use std::fmt::Arguments;
use std::io::{self, Write};
use std::process::ExitCode;

use cmx::cli::{Cli, Commands};
use cmx::context::AppContext;
use cmx::dispatch::{self, Session};
use cmx::gateway::real::{RealFilesystem, RealGitClient, SystemClock};
use cmx::paths::ConfigPaths;

fn main() -> Result<ExitCode> {
    let cli = read_command_line();
    if let Commands::Completions { shell } = &cli.command {
        // Completions work without a home folder, which the paths below need.
        cmx::completions::generate_to(*shell, io::stdout().lock())?;
        return Ok(ExitCode::SUCCESS);
    }

    let paths = ConfigPaths::from_env(cli.active_platform())?;
    let ctx = AppContext {
        fs: &RealFilesystem,
        git: &RealGitClient,
        clock: &SystemClock,
        paths: &paths,
        llm: None,
    };
    dispatch::run(
        cli,
        &mut Session {
            ctx: &ctx,
            out: &mut Stdout,
            err: &mut Stderr,
            #[cfg(feature = "llm")]
            connect: &dispatch::connect_llm,
        },
    )
}

/// Read the command line, with `CMX_PLATFORM` for a `--platform` that is not in it.
/// The variable is named here and not on [`Cli`], because `clap` reads it as soon as
/// it is named, and the tests of the command line do not depend on the environment.
fn read_command_line() -> Cli {
    let mut command = Cli::command().mut_args(|arg| {
        if arg.get_id() == "platform" {
            arg.env("CMX_PLATFORM")
        } else {
            arg
        }
    });
    let mut matches = command.get_matches_mut();
    Cli::from_arg_matches_mut(&mut matches)
        .unwrap_or_else(|error| error.format(&mut command).exit())
}

/// Standard output as `print!` writes to it: the program stops with exit code 101
/// when the reader of a pipe is gone.
struct Stdout;

impl Write for Stdout {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        io::stdout().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        io::stdout().flush()
    }

    fn write_fmt(&mut self, text: Arguments<'_>) -> io::Result<()> {
        print!("{text}");
        Ok(())
    }
}

/// Standard error as `eprint!` writes to it.
struct Stderr;

impl Write for Stderr {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        io::stderr().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        io::stderr().flush()
    }

    fn write_fmt(&mut self, text: Arguments<'_>) -> io::Result<()> {
        eprint!("{text}");
        Ok(())
    }
}
