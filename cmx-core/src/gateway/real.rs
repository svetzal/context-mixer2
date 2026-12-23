//! Production gateway implementations that perform real I/O: [`RealFilesystem`]
//! (delegates to `std::fs`), [`RealGitClient`] (shells out to `git`), [`SystemClock`]
//! (wall-clock time), and, under feature `llm`, `MojenticLlmClient` (the mojentic
//! crate's LLM broker). Wired together by [`crate::production::ProductionContext`].

use jiff::Timestamp;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::clock::Clock;
use super::filesystem::{DirEntry, Filesystem};
use super::git::GitClient;

use crate::error::{CmxError, GitOp, Result};

#[cfg(feature = "llm")]
use mojentic::llm::gateways::{OllamaConfig, OllamaGateway, OpenAIConfig, OpenAIGateway};
#[cfg(feature = "llm")]
use mojentic::llm::{LlmBroker, LlmGateway, LlmMessage};
#[cfg(feature = "llm")]
use std::future::Future;
#[cfg(feature = "llm")]
use std::pin::Pin;
#[cfg(feature = "llm")]
use std::sync::Arc;

#[cfg(feature = "llm")]
use super::llm::LlmClient;
#[cfg(feature = "llm")]
use crate::error::LlmError;
#[cfg(feature = "llm")]
use crate::types::{LlmConfig, LlmGatewayType};

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// Construct `CmxError::Io` for a single-path operation.
#[inline]
fn io_err(op: &str, path: &Path, source: std::io::Error) -> CmxError {
    CmxError::Io {
        context: format!("Failed to {op} {}", path.display()),
        path: path.to_path_buf(),
        source,
    }
}

// ---------------------------------------------------------------------------
// RealFilesystem
// ---------------------------------------------------------------------------

/// Production implementation of [`Filesystem`] that delegates to `std::fs`.
pub struct RealFilesystem;

impl Filesystem for RealFilesystem {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn read_to_string(&self, path: &Path) -> Result<String> {
        std::fs::read_to_string(path).map_err(|e| io_err("read", path, e))
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>> {
        std::fs::read(path).map_err(|e| io_err("read", path, e))
    }

    fn write(&self, path: &Path, contents: &str) -> Result<()> {
        std::fs::write(path, contents).map_err(|e| io_err("write", path, e))
    }

    fn write_bytes(&self, path: &Path, contents: &[u8]) -> Result<()> {
        std::fs::write(path, contents).map_err(|e| io_err("write", path, e))
    }

    fn create_dir_all(&self, path: &Path) -> Result<()> {
        std::fs::create_dir_all(path).map_err(|e| io_err("create directory", path, e))
    }

    fn copy_file(&self, src: &Path, dest: &Path) -> Result<()> {
        std::fs::copy(src, dest)
            .map_err(|e| CmxError::Io {
                context: format!("Failed to copy {} to {}", src.display(), dest.display()),
                path: dest.to_path_buf(),
                source: e,
            })
            .map(|_| ())
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        std::fs::rename(from, to).map_err(|e| CmxError::Io {
            context: format!("Failed to rename {} to {}", from.display(), to.display()),
            path: to.to_path_buf(),
            source: e,
        })
    }

    fn remove_file(&self, path: &Path) -> Result<()> {
        std::fs::remove_file(path).map_err(|e| io_err("remove file", path, e))
    }

    fn remove_dir_all(&self, path: &Path) -> Result<()> {
        std::fs::remove_dir_all(path).map_err(|e| io_err("remove directory", path, e))
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<DirEntry>> {
        let entries = std::fs::read_dir(path).map_err(|e| io_err("read directory", path, e))?;

        let mut result = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| io_err("read entry in", path, e))?;
            let file_name = entry.file_name().to_string_lossy().to_string();
            let entry_path = entry.path();
            let is_dir = entry_path.is_dir();
            result.push(DirEntry {
                path: entry_path,
                file_name,
                is_dir,
            });
        }

        Ok(result)
    }

    fn canonicalize(&self, path: &Path) -> Result<PathBuf> {
        path.canonicalize().map_err(|e| io_err("canonicalize", path, e))
    }
}

// ---------------------------------------------------------------------------
// RealGitClient
// ---------------------------------------------------------------------------

/// Production implementation of [`GitClient`] that shells out to `git`.
pub struct RealGitClient;

impl GitClient for RealGitClient {
    fn clone_repo(&self, url: &str, dest: &Path) -> Result<()> {
        let output = Command::new("git")
            .args(["clone", url, &dest.display().to_string()])
            .output()
            .map_err(|e| io_err("run git clone", dest, e))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();
            return Err(CmxError::Git {
                operation: GitOp::Clone,
                stderr,
            });
        }

        Ok(())
    }

    fn pull(&self, repo_path: &Path) -> Result<()> {
        let output = Command::new("git")
            .args(["-C", &repo_path.display().to_string(), "pull", "--quiet"])
            .output()
            .map_err(|e| io_err("run git pull", repo_path, e))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();
            return Err(CmxError::Git {
                operation: GitOp::Pull,
                stderr,
            });
        }

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// SystemClock
// ---------------------------------------------------------------------------

/// Production implementation of [`Clock`] that returns `Timestamp::now()`.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

// ---------------------------------------------------------------------------
// MojenticLlmClient
// ---------------------------------------------------------------------------

/// Production [`LlmClient`] that delegates to the mojentic LLM library.
#[cfg(feature = "llm")]
pub struct MojenticLlmClient {
    config: LlmConfig,
}

#[cfg(feature = "llm")]
impl MojenticLlmClient {
    /// Build a client for the gateway and model described by `config`.
    ///
    /// ```no_run
    /// use cmx_core::config::load_config;
    /// use cmx_core::gateway::MojenticLlmClient;
    /// use cmx_core::production::ProductionContext;
    ///
    /// let production = ProductionContext::claude()?;
    /// let ctx = production.ctx();
    ///
    /// // Use the provider and the model that the user chose for cmx.
    /// let llm = MojenticLlmClient::new(load_config(ctx.fs, ctx.paths)?.llm);
    /// let ctx = ctx.with_llm(&llm);
    /// assert!(ctx.llm.is_some());
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn new(config: LlmConfig) -> Self {
        Self { config }
    }
}

/// What one call to an LLM needs, worked out before anything is sent.
#[cfg(feature = "llm")]
struct LlmRequest {
    provider: LlmProvider,
    model: String,
    messages: [LlmMessage; 2],
}

/// The provider to call, and how to reach it.
#[cfg(feature = "llm")]
enum LlmProvider {
    OpenAi(OpenAIConfig),
    Ollama(OllamaConfig),
}

#[cfg(feature = "llm")]
impl LlmRequest {
    /// `openai` and `ollama` say how to reach each provider. Only the one that
    /// `config` names is asked, because both read the environment.
    fn new(
        config: &LlmConfig,
        system_prompt: &str,
        user_prompt: &str,
        openai: impl FnOnce() -> OpenAIConfig,
        ollama: impl FnOnce() -> OllamaConfig,
    ) -> Self {
        Self {
            provider: match config.gateway {
                LlmGatewayType::OpenAI => LlmProvider::OpenAi(openai()),
                LlmGatewayType::Ollama => LlmProvider::Ollama(ollama()),
            },
            model: config.model.clone(),
            messages: [
                LlmMessage::system(system_prompt),
                LlmMessage::user(user_prompt),
            ],
        }
    }
}

#[cfg(feature = "llm")]
impl LlmClient for MojenticLlmClient {
    fn analyze(
        &self,
        system_prompt: &str,
        user_prompt: &str,
    ) -> Pin<Box<dyn Future<Output = crate::error::Result<String>> + Send + '_>> {
        let LlmRequest {
            provider,
            model,
            messages,
        } = LlmRequest::new(
            &self.config,
            system_prompt,
            user_prompt,
            OpenAIConfig::default,
            OllamaConfig::default,
        );
        // network boundary: cmx/tests/program.rs covers it with a stand-in provider
        let gateway: Arc<dyn LlmGateway + Send + Sync> = match provider {
            LlmProvider::OpenAi(config) => Arc::new(OpenAIGateway::with_config(config)),
            LlmProvider::Ollama(config) => Arc::new(OllamaGateway::with_config(config)),
        };
        let broker = LlmBroker::new(&model, gateway, None);
        Box::pin(async move {
            broker
                .generate(&messages, None, None, None)
                .await
                .map_err(|e| CmxError::Llm(classify_mojentic_error(&e.into())))
        })
    }
}

/// Translate a mojentic `anyhow::Error` into the typed [`LlmError`] taxonomy.
///
/// This is the **single location** in the codebase where string inspection of
/// an opaque error chain is permitted.  It confines the pattern-matching that
/// `error_summary` previously applied everywhere to a tested, documented
/// boundary adapter.
///
/// # Classification rules
///
/// 1. If the formatted chain contains `" API error:"` preceded by a provider
///    name, classify as [`LlmError::Provider`].
/// 2. If the chain tells of a failed connection to an Ollama server (see
///    [`is_about_ollama`](crate::error_summary::is_about_ollama)), classify as
///    [`LlmError::Unreachable`] with the host and port of the URL in the chain.
/// 3. Everything else falls through to [`LlmError::Other`].
///
/// ```
/// use cmx_core::error::LlmError;
/// use cmx_core::gateway::real::classify_mojentic_error;
///
/// let refused =
///     anyhow::anyhow!("OpenAI API error: 401 Unauthorized - {{\"error\": \"bad key\"}}");
/// assert_eq!(
///     classify_mojentic_error(&refused),
///     LlmError::Provider {
///         provider: "OpenAI".to_string(),
///         status: Some(401),
///         message: "401 Unauthorized".to_string(),
///     },
/// );
///
/// let not_started =
///     anyhow::anyhow!("error sending request for url (http://gpu-box:11434/api/chat)");
/// assert_eq!(
///     classify_mojentic_error(&not_started),
///     LlmError::Unreachable {
///         endpoint: "gpu-box:11434".to_string(),
///     },
/// );
/// ```
#[cfg(feature = "llm")]
pub fn classify_mojentic_error(e: &anyhow::Error) -> LlmError {
    let text = format!("{e:#}");

    // Strip any wrapper context like "LLM analysis failed: LLM gateway error: "
    // — same predicate `error_summary` uses for its CLI degradation notes, so
    // this classifier and that summary must not diverge on what counts as a
    // wrapper prefix.
    let stripped = crate::error_summary::strip_wrappers(&text);

    // Provider error: look for "OpenAI API error: 401 Unauthorized" style
    if let Some(provider_err) = extract_provider_error(stripped) {
        return provider_err;
    }

    // The same function `error_summary::summarize_gateway_error` uses, so the two
    // cannot disagree on what is an unreachable Ollama, or on where it is.
    if let Some(unreachable) = crate::error_summary::ollama_unreachable(stripped) {
        return unreachable;
    }

    LlmError::Other(crate::error_summary::truncate_summary(stripped))
}

#[cfg(feature = "llm")]
fn extract_provider_error(text: &str) -> Option<LlmError> {
    // Matches: "OpenAI API error: 401 Unauthorized - {json body}"
    let api_error_pos = text.find(" API error:")?;
    // Extract provider: everything before " API error:"
    let provider = text[..api_error_pos].split_whitespace().last()?.to_string();
    let after_marker = text[api_error_pos + " API error:".len()..].trim();
    // Strip trailing JSON body starting at " - {"
    let message_end = after_marker.find(" - {").unwrap_or(after_marker.len());
    let message = after_marker[..message_end].trim_end_matches([' ', ':']).to_string();
    // Parse optional status code as the first token in message
    let status = message.split_whitespace().next().and_then(|s| s.parse::<u16>().ok());
    Some(LlmError::Provider {
        provider,
        status,
        message,
    })
}

#[cfg(all(test, feature = "llm"))]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // MojenticLlmClient (no network calls; cmx/tests/program.rs covers the requests)
    // -----------------------------------------------------------------------

    #[test]
    fn mojentic_llm_client_new_stores_config() {
        use crate::types::{LlmConfig, LlmGatewayType};
        let config = LlmConfig {
            gateway: LlmGatewayType::OpenAI,
            model: "gpt-4o".to_string(),
        };
        let client = MojenticLlmClient::new(config.clone());
        assert_eq!(client.config.model, "gpt-4o");
        assert_eq!(client.config.gateway, LlmGatewayType::OpenAI);
    }

    /// The request for a configuration, with a place for each provider that no
    /// environment had a say in.
    fn request(gateway: LlmGatewayType, model: &str) -> LlmRequest {
        let config = LlmConfig {
            gateway,
            model: model.to_string(),
        };
        LlmRequest::new(
            &config,
            "Be brief.",
            "What is this?",
            || OpenAIConfig {
                api_key: "key".to_string(),
                base_url: "http://openai.example".to_string(),
                timeout: None,
                api: mojentic::llm::gateways::OpenAIApi::default(),
            },
            || OllamaConfig {
                host: "http://ollama.example".to_string(),
                timeout: None,
                headers: std::collections::HashMap::new(),
            },
        )
    }

    #[test]
    fn a_request_goes_to_the_configured_provider_and_model() {
        let openai = request(LlmGatewayType::OpenAI, "gpt-4o");
        assert_eq!(openai.model, "gpt-4o");
        assert!(matches!(
            openai.provider,
            LlmProvider::OpenAi(config) if config.base_url == "http://openai.example"
        ));

        let ollama = request(LlmGatewayType::Ollama, "llama3");
        assert_eq!(ollama.model, "llama3");
        assert!(matches!(
            ollama.provider,
            LlmProvider::Ollama(config) if config.host == "http://ollama.example"
        ));
    }

    #[test]
    fn a_request_has_the_system_prompt_and_then_the_question() {
        use mojentic::llm::MessageRole;
        let said = request(LlmGatewayType::OpenAI, "gpt-4o")
            .messages
            .map(|message| (message.role, message.content));
        assert_eq!(
            said,
            [
                (MessageRole::System, Some("Be brief.".to_string())),
                (MessageRole::User, Some("What is this?".to_string())),
            ]
        );
    }

    // -----------------------------------------------------------------------
    // classify_mojentic_error
    // -----------------------------------------------------------------------

    #[test]
    fn classify_openai_provider_error() {
        let raw = anyhow::anyhow!(
            "LLM analysis failed: LLM gateway error: OpenAI API error: 401 Unauthorized - \
             {{\"error\":{{\"message\":\"No API key\"}}}}"
        );
        let classified = classify_mojentic_error(&raw);
        assert!(
            matches!(classified, LlmError::Provider { .. }),
            "expected Provider, got {classified:?}"
        );
        if let LlmError::Provider {
            provider,
            status,
            message,
        } = classified
        {
            assert_eq!(provider, "OpenAI");
            assert_eq!(status, Some(401));
            assert!(message.contains("Unauthorized"), "message: {message}");
        }
    }

    #[test]
    fn classify_ollama_unreachable() {
        let raw = anyhow::anyhow!(
            "LLM gateway error: error sending request for url (http://localhost:11434/api/chat): \
             connection refused"
        );
        let classified = classify_mojentic_error(&raw);
        assert!(
            matches!(classified, LlmError::Unreachable { .. }),
            "expected Unreachable, got {classified:?}"
        );
    }

    #[test]
    fn classify_names_the_ollama_host_that_was_called() {
        let refused = |url: &str| {
            classify_mojentic_error(&anyhow::anyhow!(
                "HTTP error: error sending request for url ({url}): client error (Connect): tcp \
                 connect error: Connection refused (os error 61)"
            ))
        };
        for (url, endpoint) in [
            ("http://localhost:11434/api/chat", "localhost:11434"),
            ("http://gpu-box:8080/api/chat", "gpu-box:8080"),
            ("http://user:pass@[::1]:11434/api/chat", "[::1]:11434"),
        ] {
            let endpoint = endpoint.to_string();
            assert_eq!(refused(url), LlmError::Unreachable { endpoint });
        }
        let openai = refused("https://api.openai.com/v1/responses");
        assert!(matches!(openai, LlmError::Other(_)), "{openai:?}");
    }

    #[test]
    fn classify_does_not_invent_an_address() {
        let error = classify_mojentic_error(&anyhow::anyhow!("Ollama: connection refused"));
        assert!(matches!(error, LlmError::Unreachable { .. }), "{error:?}");
        assert_eq!(error.to_string(), "Ollama unreachable");
    }

    #[test]
    fn classify_unknown_error_falls_through_to_other() {
        let raw = anyhow::anyhow!("some totally unexpected error");
        let classified = classify_mojentic_error(&raw);
        assert!(matches!(classified, LlmError::Other(_)), "expected Other, got {classified:?}");
    }
}
