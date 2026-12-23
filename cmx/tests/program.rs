//! What only the real `cmx` program can show: how it reads the environment and the
//! current folder, its exit codes and its two outputs, and one trip over a real disk.
//! `cmx/tests/commands` proves what the commands themselves do.
//!
//! Every test starts the program with a throwaway folder as home. They run on purpose,
//! with `cargo test --all-features -- --ignored`.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

/// A throwaway folder with a home, and a project to start the program in.
struct Computer {
    root: TempDir,
}

impl Computer {
    fn new() -> Self {
        let computer = Self {
            root: TempDir::new().unwrap(),
        };
        fs::create_dir(computer.home()).unwrap();
        fs::create_dir(computer.project()).unwrap();
        computer
    }

    fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    fn project(&self) -> PathBuf {
        self.root.path().join("project")
    }

    fn write(&self, path: &str, content: &str) -> PathBuf {
        let path = self.root.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    /// The program with `args`. Nothing listens on the endpoints for the LLMs.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cmx"));
        command
            .args(args)
            .current_dir(self.project())
            .env("HOME", self.home())
            .env("OPENAI_API_KEY", "")
            .env("OPENAI_API_ENDPOINT", "http://127.0.0.1:9")
            .env("OLLAMA_HOST", "http://127.0.0.1:9")
            .env("NO_PROXY", "127.0.0.1")
            .env_remove("CMX_PLATFORM");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// Run the program, which must succeed, and return what it prints.
    fn print(&self, args: &[&str]) -> String {
        printed(&self.run(args))
    }
}

fn printed(output: &Output) -> String {
    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn is_empty(folder: &Path) -> bool {
    fs::read_dir(folder).unwrap().next().is_none()
}

#[test]
#[ignore = "integration: starts the program, on a real disk"]
fn home_and_current_folder_decide_where_files_go() {
    let computer = Computer::new();

    let home_path: Value =
        serde_json::from_str(&computer.print(&["home", "path", "--json"])).unwrap();
    assert_eq!(
        home_path["path"],
        computer.home().join(".config/context-mixer/home").display().to_string()
    );

    computer.print(&["init", "--local"]);
    assert!(computer.project().join(".claude/skills/cmx/SKILL.md").is_file());
    assert!(!computer.home().join(".claude").exists());

    computer.print(&["init"]);
    assert!(computer.home().join(".claude/skills/cmx/SKILL.md").is_file());
}

#[test]
#[ignore = "integration: starts the program with an environment variable"]
fn skill_info_honors_cmx_platform_env() {
    let computer = Computer::new();
    computer.write(
        "home/.claude/skills/shared-skill/SKILL.md",
        "---\ndescription: Claude copy.\n---\n# shared-skill\n",
    );
    computer.write(
        "home/.agents/skills/shared-skill/SKILL.md",
        "---\ndescription: Codex copy.\n---\n# shared-skill\n",
    );
    let info = ["skill", "info", "shared-skill", "--json"];

    let default: Value = serde_json::from_str(&computer.print(&info)).unwrap();
    assert_eq!(default["activation_description"], "Claude copy.");

    let output = computer.command(&info).env("CMX_PLATFORM", "codex").output().unwrap();
    let chosen: Value = serde_json::from_str(&printed(&output)).unwrap();
    assert_eq!(chosen["name"], "shared-skill");
    assert_eq!(chosen["kind"], "skill");
    assert_eq!(chosen["activation_description"], "Codex copy.");
    assert!(
        chosen["path"].as_str().unwrap().contains("/.agents/skills/shared-skill"),
        "CMX_PLATFORM=codex should change the preferred copy"
    );

    let output = computer.command(&["list"]).env("CMX_PLATFORM", "bogus").output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid value 'bogus'"));
}

#[test]
#[ignore = "integration: starts the program"]
fn help_names_the_platform_variable() {
    let computer = Computer::new();

    assert!(computer.print(&["--help"]).contains("CMX_PLATFORM"));
    let help = computer.print(&["source", "add", "--help"]);
    assert!(help.contains("CMX_PLATFORM"), "{help}");
    assert!(help.lines().count() < 25, "{help}");
}

#[test]
#[ignore = "integration: starts the program"]
fn completions_are_printed_and_nothing_is_written() {
    let computer = Computer::new();

    let output = computer.run(&["completions", "zsh"]);

    assert!(printed(&output).starts_with("#compdef"));
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    assert!(is_empty(&computer.home()) && is_empty(&computer.project()));
}

#[test]
#[ignore = "integration: starts the program, on a real disk"]
fn exit_codes_and_outputs_tell_what_happened() {
    let computer = Computer::new();

    let output = computer.run(&["outdated"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "Everything is up to date.\n");
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");

    let output = computer.run(&["skill", "uninstall"]);
    assert_eq!(output.status.code(), Some(1), "a command that fails");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.starts_with("Error: Provide artifact name(s) to uninstall"), "{stderr}");
    assert!(stderr.contains("try: cmx skill uninstall <name>"), "{stderr}");

    let output = computer.run(&["completions", "bogus"]);
    assert_eq!(output.status.code(), Some(2), "a command line that is wrong");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    assert!(String::from_utf8_lossy(&output.stderr).contains("possible values"));

    computer.write(
        "home/.claude/skills/orphan/SKILL.md",
        "---\ndescription: Nothing tracks this.\n---\n# orphan\n",
    );
    let output = computer.run(&["doctor"]);
    assert_eq!(output.status.code(), Some(2), "a survey that finds something");
    assert!(String::from_utf8_lossy(&output.stdout).contains("orphan"));

    let orphans = computer.home().join(".claude/skills").display().to_string();
    let output = computer.run(&["skill", "adopt", "--all", "--from", &orphans]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "--from is deprecated; use --from-dir\n"
    );
}

#[test]
#[cfg(unix)]
#[ignore = "integration: starts the program with a closed pipe"]
fn a_reader_that_is_gone_stops_the_program() {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    let (reader, writer) = UnixStream::pair().unwrap();
    drop(reader);

    let output = Computer::new()
        .command(&["list"])
        .stdout(OwnedFd::from(writer))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(101));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("failed printing to stdout"), "{stderr}");
}

#[test]
#[ignore = "integration: starts the program, on a real disk"]
fn artifacts_are_installed_from_a_source_and_uninstalled() {
    let computer = Computer::new();
    let agent = computer.write(
        "guidelines/agents/reviewer.md",
        "---\nname: reviewer\ndescription: Reviews.\nversion: 1.0.0\n---\n# reviewer\n",
    );
    let skill = computer.write(
        "guidelines/focus/SKILL.md",
        "---\ndescription: Focus.\nversion: 1.0.0\n---\n# focus\n",
    );
    computer.write("guidelines/focus/scripts/run.sh", "echo focus\n");
    let source = computer.root.path().join("guidelines").display().to_string();
    let installed_agent = computer.home().join(".claude/agents/reviewer.md");
    let installed_skill = computer.home().join(".claude/skills/focus");

    computer.print(&["source", "add", "guidelines", &source]);
    computer.print(&["agent", "install", "reviewer"]);
    computer.print(&["skill", "install", "focus"]);

    assert_eq!(fs::read(&installed_agent).unwrap(), fs::read(&agent).unwrap());
    assert_eq!(fs::read(installed_skill.join("SKILL.md")).unwrap(), fs::read(&skill).unwrap());
    assert!(installed_skill.join("scripts/run.sh").is_file());
    let lock = computer.home().join(".config/context-mixer/cmx-lock.json");
    let lock: Value = serde_json::from_slice(&fs::read(lock).unwrap()).unwrap();
    assert_eq!(lock["packages"].as_object().unwrap().len(), 2);

    computer.print(&["agent", "uninstall", "reviewer"]);
    computer.print(&["skill", "uninstall", "focus"]);

    assert!(!installed_agent.exists());
    assert!(!installed_skill.exists());
    let list: Value = serde_json::from_str(&computer.print(&["list", "--json"])).unwrap();
    assert_eq!(list["artifacts"], serde_json::json!([]));
    assert!(agent.is_file() && skill.is_file(), "the source stays as it is");
}

/// The program talking HTTP to a stand-in provider on the loopback interface. No
/// request leaves the machine.
#[cfg(feature = "llm")]
mod llm {
    use super::{Computer, printed};
    use cmx::types::{CmxConfig, LlmConfig, LlmGatewayType};
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{self, Receiver};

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
        let config = CmxConfig {
            llm,
            ..Default::default()
        };
        let computer = Computer::new();
        computer.write(
            "home/.config/context-mixer/config.json",
            &serde_json::to_string(&config).unwrap(),
        );
        computer.write(
            "home/.claude/skills/focus-skill/SKILL.md",
            "---\ndescription: Focus\n---\n# Focus\n",
        );

        let output = computer
            .command(&["info", "focus-skill", "--json"])
            .env(endpoint.0, endpoint.1)
            .output()
            .unwrap();
        serde_json::from_str(&printed(&output)).unwrap()
    }

    #[test]
    #[ignore = "integration: starts the program and an HTTP listener on this computer"]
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
    #[ignore = "integration: starts the program and an HTTP listener on this computer"]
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
}
