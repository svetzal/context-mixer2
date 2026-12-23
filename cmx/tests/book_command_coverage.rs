//! Book documentation-coverage drift guard.
//!
//! Every top-level `cmx` command noun, and every `cmx set` subcommand, must appear
//! as a literal string somewhere in `book/src/reference/commands.md`, which is
//! compiled into this test.
//!
//! The command names are read straight from the `clap` `Command` tree (via
//! `CommandFactory`), not hand-copied, so this test can't itself drift from
//! the actual CLI surface — only the book can.

use clap::CommandFactory;
use cmx::cli::Cli;

const COMMANDS_PAGE: &str = include_str!("../../book/src/reference/commands.md");

#[test]
fn every_top_level_command_is_documented() {
    let root = Cli::command();

    let undocumented: Vec<&str> = root
        .get_subcommands()
        .map(clap::Command::get_name)
        .filter(|name| !COMMANDS_PAGE.contains(name))
        .collect();

    assert!(
        undocumented.is_empty(),
        "book/src/reference/commands.md is missing coverage for top-level command(s): {undocumented:?}\n\
         Add a section (or table row) documenting each one."
    );
}

#[test]
fn every_set_subcommand_is_documented() {
    let root = Cli::command();

    let set_cmd = root.find_subcommand("set").expect(
        "Cli must have a top-level 'set' subcommand — this test needs updating if it was renamed",
    );

    let undocumented: Vec<&str> = set_cmd
        .get_subcommands()
        .map(clap::Command::get_name)
        .filter(|name| !COMMANDS_PAGE.contains(name))
        .collect();

    assert!(
        undocumented.is_empty(),
        "book/src/reference/commands.md is missing coverage for 'cmx set' subcommand(s): {undocumented:?}\n\
         Add each one to the ## Sets section's grammar block."
    );
}
