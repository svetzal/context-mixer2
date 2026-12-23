//! What a command works with: its context, and the outputs that it writes to.

use anyhow::Result;
use serde::Serialize;
use std::fmt::Display;
use std::io::Write;

use crate::context::AppContext;
#[cfg(feature = "llm")]
use crate::gateway::{LlmClient, MojenticLlmClient};
#[cfg(feature = "llm")]
use crate::types::LlmConfig;

/// What a command works with. No command prints to the process's own streams, so
/// that a test can read what a command says and `main.rs` alone decides where it goes.
pub struct Session<'a> {
    /// The gateways and paths of this invocation.
    pub ctx: &'a AppContext<'a>,
    /// Takes the answer: what a person asked for, in words or as JSON.
    pub out: &'a mut dyn Write,
    /// Takes the notices about how the command was used or what it left undone.
    pub err: &'a mut dyn Write,
    /// Connects to the LLM that a configuration names. A command calls this when it
    /// has something to ask; [`connect_llm`] is the one to use outside tests.
    #[cfg(feature = "llm")]
    pub connect: &'a dyn Fn(LlmConfig) -> Result<LlmConnection>,
}

/// A client for an LLM, and the runtime that its requests run on.
#[cfg(feature = "llm")]
pub struct LlmConnection {
    /// Sends the prompts.
    pub client: Box<dyn LlmClient>,
    /// Waits for the replies.
    pub runtime: tokio::runtime::Runtime,
}

/// Connect to the provider that `config` names. Sends nothing yet.
#[cfg(feature = "llm")]
pub fn connect_llm(config: LlmConfig) -> Result<LlmConnection> {
    Ok(LlmConnection {
        client: Box::new(MojenticLlmClient::new(config)),
        runtime: tokio::runtime::Builder::new_current_thread().enable_all().build()?,
    })
}

impl Session<'_> {
    /// Write an answer as its `Display` gives it, which includes the last newline.
    pub(crate) fn print(&mut self, answer: &impl Display) -> Result<()> {
        Ok(write!(self.out, "{answer}")?)
    }

    /// Write one line of an answer.
    pub(crate) fn print_line(&mut self, line: &impl Display) -> Result<()> {
        Ok(writeln!(self.out, "{line}")?)
    }

    /// Write an answer as JSON.
    pub(crate) fn print_json(&mut self, answer: &impl Serialize) -> Result<()> {
        self.print_line(&serde_json::to_string_pretty(answer)?)
    }

    /// Write one notice, on a line of its own.
    pub(crate) fn notice(&mut self, notice: &str) -> Result<()> {
        Ok(writeln!(self.err, "{notice}")?)
    }

    /// Connect to the LLM that `config.json` names.
    #[cfg(feature = "llm")]
    pub(crate) fn connect_configured_llm(&self) -> Result<LlmConnection> {
        (self.connect)(crate::config::load_config(self.ctx.fs, self.ctx.paths)?.llm)
    }
}
