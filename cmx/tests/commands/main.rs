//! Whole commands, from the command line to what they print and the files they leave,
//! on a computer in memory. `cmx/tests/program.rs` has what only the real program can
//! show.

mod completions;
mod generated_artifacts;
mod json_output;
#[cfg(feature = "llm")]
mod llm;
mod notices;
mod same_name;
mod untracked;
mod world;
