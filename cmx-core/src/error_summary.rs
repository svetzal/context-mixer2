//! Reduce noisy, nested error chains (LLM gateway/provider errors in particular) to a
//! short, single-line phrase suitable for a CLI degradation note, rather than dumping
//! a raw `anyhow` chain with JSON bodies and wrapper prefixes at the user.

use anyhow::Error;

use crate::error::LlmError;

const MAX_LEN: usize = 120;
pub(crate) const WRAPPER_PREFIXES: &[&str] = &["LLM analysis failed:", "LLM gateway error:"];

/// Reduce a nested gateway/provider error chain to a short, one-line phrase
/// suitable for CLI degradation notes.
///
/// ```
/// use cmx_core::error_summary::summarize_gateway_error;
///
/// let cause =
///     anyhow::anyhow!("OpenAI API error: 401 Unauthorized - {{\"error\": \"bad key\"}}");
/// let error = cause.context("LLM analysis failed");
///
/// // The wrapping and the JSON of the provider are left out.
/// assert_eq!(summarize_gateway_error(&error), "OpenAI API error: 401 Unauthorized");
///
/// // An Ollama server is named by the address that was called.
/// let refused = anyhow::anyhow!("error sending request for url (http://gpu-box:8080/api/chat)");
/// assert_eq!(summarize_gateway_error(&refused), "Ollama unreachable at gpu-box:8080");
/// ```
pub fn summarize_gateway_error(error: &Error) -> String {
    let flattened = collapse_whitespace(&format!("{error:#}"));
    let without_wrappers = strip_wrappers(&flattened);
    let without_body =
        trim_suffix_at_any(without_wrappers, &[" - {", " - [", " caused by: ", " Caused by: "]);

    let summary = if let Some(openai) = provider_phrase(without_body, "OpenAI API error:") {
        openai
    } else if let Some(unreachable) = ollama_unreachable(without_body) {
        unreachable.to_string()
    } else {
        without_body.to_string()
    };

    truncate(&summary)
}

fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn strip_wrappers(mut text: &str) -> &str {
    loop {
        let mut stripped = false;
        for prefix in WRAPPER_PREFIXES {
            if let Some(rest) = text.strip_prefix(prefix) {
                text = rest.trim_start();
                stripped = true;
                break;
            }
        }
        if !stripped {
            return text;
        }
    }
}

fn trim_suffix_at_any<'a>(text: &'a str, delimiters: &[&str]) -> &'a str {
    let cutoff = delimiters.iter().filter_map(|d| text.find(d)).min().unwrap_or(text.len());
    text[..cutoff].trim_end_matches([' ', ':'])
}

fn provider_phrase(text: &str, marker: &str) -> Option<String> {
    let start = text.find(marker)?;
    Some(text[start..].trim().to_string())
}

/// Whether `text`, an error from a request to an LLM, is about an Ollama server.
///
/// The URL that was called decides, when `text` has one: it is Ollama's when the path is
/// one of Ollama's own API (such as `/api/chat`), or the port is Ollama's usual 11434.
/// The gateways word a failed connection in the same way for every provider, so there is
/// nothing else to go by. Without a URL, the text must say `ollama` or `localhost:11434`.
///
/// ```
/// use cmx_core::error_summary::is_about_ollama;
///
/// let failed = |url| format!("error sending request for url ({url})");
/// assert!(is_about_ollama(&failed("http://gpu-box:8080/api/chat")));
/// assert!(!is_about_ollama(&failed("https://api.openai.com/v1/responses")));
/// ```
pub fn is_about_ollama(text: &str) -> bool {
    if let Some(url) = HttpUrl::first_in(text) {
        return url.is_ollama();
    }
    let lower = text.to_ascii_lowercase();
    lower.contains(OLLAMA_DEFAULT_ADDRESS) || lower.contains("ollama")
}

const OLLAMA_DEFAULT_PORT: u16 = 11434;
const OLLAMA_DEFAULT_ADDRESS: &str = "localhost:11434";

/// The failure to reach an Ollama server that `text` tells of, or `None` when it tells of
/// something else. The endpoint is the host and port of the URL in `text`, and empty when
/// `text` does not say where the server is.
pub(crate) fn ollama_unreachable(text: &str) -> Option<LlmError> {
    let lower = text.to_ascii_lowercase();
    let could_not_connect = [
        "connection refused",
        "failed to connect",
        "error sending request",
        "tcp connect error",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase));
    if !could_not_connect || !is_about_ollama(text) {
        return None;
    }
    let endpoint = match HttpUrl::first_in(text) {
        Some(url) => url.address,
        None if lower.contains(OLLAMA_DEFAULT_ADDRESS) => OLLAMA_DEFAULT_ADDRESS,
        None => "",
    };
    Some(LlmError::Unreachable {
        endpoint: endpoint.to_string(),
    })
}

/// The parts of an `http` or `https` URL that say which server was called.
struct HttpUrl<'a> {
    /// The host, and the port when the URL has one. Never the user name or password.
    address: &'a str,
    port: Option<u16>,
    path: &'a str,
}

impl<'a> HttpUrl<'a> {
    /// The first URL in `text`. `None` when there is none, or it has no valid host and
    /// port.
    fn first_in(text: &'a str) -> Option<Self> {
        let lower = text.to_ascii_lowercase();
        let start = ["http://", "https://"]
            .iter()
            .filter_map(|scheme| lower.find(scheme).map(|at| at + scheme.len()))
            .min()?;
        let rest = &text[start..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | '"' | '\'' | '>'))
            .unwrap_or(rest.len());
        let url = rest[..end].trim_end_matches([':', ',', ';', '.']);

        let (authority, path_and_query) =
            url.split_at(url.find(['/', '?', '#']).unwrap_or(url.len()));
        let address = authority.rsplit_once('@').map_or(authority, |(_, address)| address);
        // The colons between the brackets of an IPv6 address do not start a port.
        let after_brackets = address.rfind(']').map_or(0, |at| at + 1);
        let (host_end, port) = match address[after_brackets..].find(':') {
            Some(at) => {
                let colon = after_brackets + at;
                (colon, Some(address[colon + 1..].parse().ok()?))
            }
            None => (address.len(), None),
        };
        let path_end = path_and_query.find(['?', '#']).unwrap_or(path_and_query.len());
        (host_end > 0).then_some(Self {
            address,
            port,
            path: &path_and_query[..path_end],
        })
    }

    fn is_ollama(&self) -> bool {
        self.port == Some(OLLAMA_DEFAULT_PORT)
            || ["chat", "embeddings", "pull", "show", "tags"].iter().any(|call| {
                self.path.strip_suffix(call).is_some_and(|before| before.ends_with("/api/"))
            })
    }
}

/// Elide `text` to a short, single-line phrase suitable for a CLI degradation
/// note, appending `…` when truncated. The one definition of "how long is too
/// long" for these notes — see the module header for why this must not be
/// re-duplicated per call site.
///
/// Text at or under the limit is returned unchanged (`MAX_LEN` chars →
/// unchanged); anything longer is cut to `MAX_LEN` chars with `…` appended.
///
/// ```
/// use cmx_core::error_summary::truncate_summary;
///
/// assert_eq!(truncate_summary("connection refused"), "connection refused");
///
/// let long = truncate_summary(&"very ".repeat(100));
/// assert!(long.ends_with('…'));
/// assert_eq!(long.chars().count(), 121);
/// ```
pub fn truncate_summary(text: &str) -> String {
    truncate(text)
}

fn truncate(text: &str) -> String {
    if text.chars().count() <= MAX_LEN {
        text.to_string()
    } else {
        let head: String = text.chars().take(MAX_LEN).collect();
        format!("{head}…")
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_LEN, is_about_ollama, summarize_gateway_error, truncate_summary};

    /// The error of a request to `url` that found nobody there, as the gateways of
    /// Mojentic word it for every provider.
    fn refused(url: &str) -> anyhow::Error {
        anyhow::anyhow!(
            "HTTP error: error sending request for url ({url}): client error (Connect): tcp \
             connect error: Connection refused (os error 61)"
        )
    }

    #[test]
    fn an_unreachable_ollama_is_named_with_the_address_in_the_url() {
        for (url, address) in [
            ("http://localhost:11434/api/chat", "localhost:11434"),
            ("http://gpu-box:11434/api/chat", "gpu-box:11434"),
            ("http://127.0.0.1:9/api/chat", "127.0.0.1:9"),
            ("http://gpu-box/api/chat", "gpu-box"),
            ("https://gpu.example.com/ollama/api/chat", "gpu.example.com"),
            ("https://gpu.example.com:8443/api/chat?x=1", "gpu.example.com:8443"),
            ("http://[::1]:11434/api/chat", "[::1]:11434"),
            ("http://[::1]/api/chat", "[::1]"),
            ("http://user:pass@gpu-box:8080/api/chat", "gpu-box:8080"),
            ("http://user:p@ss@[::1]:8080/api/chat", "[::1]:8080"),
            // The API of Ollama that works as the one of OpenAI, on Ollama's own port.
            ("http://gpu-box:11434/v1/responses", "gpu-box:11434"),
            ("http://gpu-box:11434", "gpu-box:11434"),
        ] {
            assert_eq!(
                summarize_gateway_error(&refused(url)),
                format!("Ollama unreachable at {address}"),
                "{url}"
            );
            assert!(is_about_ollama(&refused(url).to_string()), "{url}");
        }
    }

    #[test]
    fn the_address_is_found_without_parentheses_around_the_url() {
        let error = anyhow::anyhow!("failed to connect to http://gpu-box:11434: timed out");
        assert_eq!(summarize_gateway_error(&error), "Ollama unreachable at gpu-box:11434");
    }

    #[test]
    fn another_provider_that_is_unreachable_is_not_called_ollama() {
        for url in [
            "https://api.openai.com/v1/responses",
            "https://api.openai.com/v1/chat/completions",
            "http://localhost:8080/v1/responses",
            "https://proxy.example.com/api/chat/completions",
            "http://gpu-box:114340/v1/responses",
        ] {
            let summary = summarize_gateway_error(&refused(url));
            assert!(!summary.contains("Ollama"), "{summary}");
            assert!(!is_about_ollama(&refused(url).to_string()), "{url}");
        }
        // The provider is the one that was called, whatever else the text says.
        let error = refused("https://api.openai.com/v1/responses").context("not using ollama");
        assert!(!summarize_gateway_error(&error).contains("unreachable"));
    }

    #[test]
    fn an_unreachable_ollama_without_an_address_is_not_given_one() {
        for text in [
            "Ollama: connection refused",
            "ollama: error sending request",
            "Ollama: failed to connect to http://user:pa/ss@gpu-box:11434/api/chat",
        ] {
            assert_eq!(summarize_gateway_error(&anyhow::anyhow!(text)), "Ollama unreachable");
        }
    }

    #[test]
    fn the_usual_address_is_known_without_a_url() {
        let error = anyhow::anyhow!("failed to connect to localhost:11434");
        assert_eq!(summarize_gateway_error(&error), "Ollama unreachable at localhost:11434");
    }

    #[test]
    fn ollama_that_answers_is_not_unreachable() {
        let error = anyhow::anyhow!("Ollama API error: 404 Not Found");
        assert_eq!(summarize_gateway_error(&error), "Ollama API error: 404 Not Found");
    }

    #[test]
    fn summarize_gateway_error_keeps_short_message() {
        assert_eq!(summarize_gateway_error(&anyhow::anyhow!("short error")), "short error");
    }

    #[test]
    fn truncate_summary_leaves_exact_boundary_unchanged() {
        let text: String = "a".repeat(MAX_LEN);
        assert_eq!(truncate_summary(&text), text);
    }

    #[test]
    fn truncate_summary_elides_past_boundary() {
        let text: String = "a".repeat(MAX_LEN + 1);
        let result = truncate_summary(&text);
        assert_eq!(result.chars().count(), MAX_LEN + 1);
        assert!(result.ends_with('…'));
        assert_eq!(&result[..result.len() - '…'.len_utf8()], "a".repeat(MAX_LEN));
    }

    #[test]
    fn summarize_gateway_error_strips_openai_json_body() {
        let error = anyhow::anyhow!(
            "LLM analysis failed: LLM gateway error: OpenAI API error: 401 Unauthorized - {{ \
             \"error\": {{ \"message\": \"You didn't provide an API key\", \"type\": \
             \"invalid_request_error\" }} }}"
        );

        let summary = summarize_gateway_error(&error);
        assert_eq!(summary, "OpenAI API error: 401 Unauthorized");
        assert!(!summary.contains('{'));
        assert!(!summary.contains('\n'));
        assert!(!summary.contains("\"error\""));
    }
}
