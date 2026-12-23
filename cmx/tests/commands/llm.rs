//! What a command asks an LLM, which LLM that is, and what it does with the reply.

use crate::world::{Outcome, World, populated};
use cmx::dispatch::LlmConnection;
use cmx::gateway::fakes::FakeLlmClient;
use cmx::types::{CmxConfig, LlmConfig, LlmGatewayType};
use serde_json::Value;
use std::cell::RefCell;

/// A connection to a provider that refuses every request.
pub fn failing_connection() -> LlmConnection {
    connection(FakeLlmClient {
        should_fail: true,
        ..FakeLlmClient::new("")
    })
}

/// The runtime has no drivers, so it can wait for nothing outside the test.
fn connection(client: FakeLlmClient) -> LlmConnection {
    LlmConnection {
        client: Box::new(client),
        runtime: tokio::runtime::Builder::new_current_thread().build().unwrap(),
    }
}

/// Run `args` with a provider that always answers with `reply`. Also returns the
/// configurations that the command connected with.
fn run_with_reply(world: &World, args: &[&str], reply: &str) -> (Outcome, Vec<LlmConfig>) {
    let asked = RefCell::new(Vec::new());
    let outcome = world.run_with(args, &|config| {
        asked.borrow_mut().push(config);
        Ok(connection(FakeLlmClient::new(reply)))
    });
    (outcome, asked.into_inner())
}

/// Run `cmx info focus-skill --json` with `llm` configured.
fn info_with_summary(llm: LlmConfig) -> (Value, Vec<LlmConfig>) {
    let world = World::new();
    world.write_json(
        &world.config_dir.join("config.json"),
        &CmxConfig {
            llm,
            ..Default::default()
        },
    );
    world.fs.add_file(
        world.home.join(".claude/skills/focus-skill/SKILL.md"),
        "---\ndescription: Focus\n---\n# Focus\n",
    );
    let (outcome, asked) =
        run_with_reply(&world, &["info", "focus-skill", "--json"], "Keeps you focused.");
    outcome.assert_success();
    (serde_json::from_str(&outcome.stdout).unwrap(), asked)
}

#[test]
fn info_asks_the_configured_openai_model_and_shows_the_reply() {
    let (info, asked) = info_with_summary(LlmConfig {
        gateway: LlmGatewayType::OpenAI,
        model: "gpt-4o".to_string(),
    });

    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].gateway, LlmGatewayType::OpenAI);
    assert_eq!(asked[0].model, "gpt-4o");
    assert_eq!(info["summary"], "Keeps you focused.");
}

#[test]
fn info_asks_the_configured_ollama_model_and_shows_the_reply() {
    let (info, asked) = info_with_summary(LlmConfig {
        gateway: LlmGatewayType::Ollama,
        model: "llama3".to_string(),
    });

    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].gateway, LlmGatewayType::Ollama);
    assert_eq!(asked[0].model, "llama3");
    assert_eq!(info["summary"], "Keeps you focused.");
}

#[test]
fn info_says_why_there_is_no_summary_and_succeeds() {
    let outcome = populated().run(&["info", "focus-skill"]);

    outcome.assert_success();
    assert!(outcome.stdout.contains("summary unavailable"), "{}", outcome.stdout);
}

#[test]
fn diff_shows_the_analysis_of_the_configured_model() {
    let (outcome, asked) =
        run_with_reply(&populated(), &["agent", "diff", "rust-agent"], "Only the version differs.");

    outcome.assert_success();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].model, "gpt-5.4");
    assert!(outcome.stdout.contains("Only the version differs."), "{}", outcome.stdout);
}

#[test]
fn diff_without_a_connection_still_shows_what_differs() {
    let outcome =
        populated().run_with(&["agent", "diff", "rust-agent"], &|_| anyhow::bail!("no runtime"));

    outcome.assert_success();
    assert!(outcome.stdout.contains("rust-agent"), "{}", outcome.stdout);
    assert!(outcome.stdout.contains("note: LLM summary unavailable"), "{}", outcome.stdout);
}
