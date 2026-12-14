//! Integration tests for the LLM gateways: the `cmx` binary talking HTTP to a
//! stand-in provider on the loopback interface. No request leaves the machine.

#![cfg(feature = "llm")]

use cmx::types::{CmxConfig, LlmConfig, LlmGatewayType};
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_cmx");

struct ProviderRequest {
    path: String,
    body: Value,
}

/// Answer one HTTP request with `reply`, then stop listening. Returns the base
/// URL, and the channel that holds the request before the reply is sent.
fn provider_answering_once(reply: Value) -> (String, Receiver<ProviderRequest>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        drop(listener);
        sender.send(read_request(&stream)).unwrap();
        let body = reply.to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    (base_url, receiver)
}

fn read_request(stream: &TcpStream) -> ProviderRequest {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    reader.read_line(&mut request_line).unwrap();
    let path = request_line.split_whitespace().nth(1).unwrap().to_string();

    let mut content_length = 0;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let Some((name, value)) = header.trim_end().split_once(':') else {
            break;
        };
        if name.eq_ignore_ascii_case("content-length") {
            content_length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body).unwrap();
    ProviderRequest {
        path,
        body: serde_json::from_slice(&body).unwrap(),
    }
}

/// Run `cmx info focus-skill --json` with `llm` configured and the gateway's
/// endpoint variable pointing at the stand-in provider.
fn info_with_summary(llm: LlmConfig, endpoint: (&str, &str)) -> Value {
    let home = TempDir::new().unwrap();
    let config_dir = home.path().join(".config").join("context-mixer");
    let skill_dir = home.path().join(".claude").join("skills").join("focus-skill");
    let project = home.path().join("project");
    for dir in [&config_dir, &skill_dir, &project] {
        fs::create_dir_all(dir).unwrap();
    }
    let config = CmxConfig {
        llm,
        ..Default::default()
    };
    fs::write(config_dir.join("config.json"), serde_json::to_string(&config).unwrap()).unwrap();
    fs::write(skill_dir.join("SKILL.md"), "---\ndescription: Focus\n---\n# Focus\n").unwrap();

    let output = Command::new(BIN)
        .args(["info", "focus-skill", "--json"])
        .current_dir(&project)
        .env("HOME", home.path())
        .env("OPENAI_API_KEY", "")
        .env("NO_PROXY", "127.0.0.1")
        .env(endpoint.0, endpoint.1)
        .output()
        .unwrap();
    assert!(output.status.success(), "stderr:\n{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn openai_gateway_sends_the_configured_model_and_returns_the_reply() {
    let (base_url, requests) = provider_answering_once(json!({
        "status": "completed",
        "output": [{
            "type": "message",
            "role": "assistant",
            "content": [{ "type": "output_text", "text": "Keeps you focused." }]
        }]
    }));

    let info = info_with_summary(
        LlmConfig {
            gateway: LlmGatewayType::OpenAI,
            model: "gpt-4o".to_string(),
        },
        ("OPENAI_API_ENDPOINT", &base_url),
    );

    let request = requests.try_recv().expect("cmx must have called the OpenAI endpoint");
    assert_eq!(request.path, "/responses");
    assert_eq!(request.body["model"], "gpt-4o");
    assert_eq!(info["summary"], "Keeps you focused.");
}

#[test]
fn ollama_gateway_sends_the_configured_model_and_returns_the_reply() {
    let (base_url, requests) = provider_answering_once(json!({
        "model": "llama3",
        "message": { "role": "assistant", "content": "Keeps you focused." },
        "done": true
    }));

    let info = info_with_summary(
        LlmConfig {
            gateway: LlmGatewayType::Ollama,
            model: "llama3".to_string(),
        },
        ("OLLAMA_HOST", &base_url),
    );

    let request = requests.try_recv().expect("cmx must have called the Ollama endpoint");
    assert_eq!(request.path, "/api/chat");
    assert_eq!(request.body["model"], "llama3");
    assert_eq!(info["summary"], "Keeps you focused.");
}
