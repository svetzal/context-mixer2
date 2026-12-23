//! `cmx info` command dispatch, a submodule of `cmx/src/dispatch/mod.rs`.

use anyhow::Result;

use crate::types::ArtifactKind;

use super::Session;

/// Format a user-facing message when LLM summarization is unavailable.
///
/// Distinguishes gateway/auth failures (with actionable guidance) from other
/// errors (truncated raw message). Lives here because it takes `&anyhow::Error`
/// — the dispatch layer is the only code that should touch `anyhow`.
#[cfg(feature = "llm")]
pub(crate) fn summary_unavailable_message(e: &anyhow::Error) -> String {
    if is_gateway_failure(e) {
        return format!(
            "summary unavailable — {}. Fix with 'cmx config gateway'/'cmx config model' or set OPENAI_API_KEY.",
            crate::error_summary::summarize_gateway_error(e)
        );
    }

    let flattened = format!("{e:#}").split_whitespace().collect::<Vec<_>>().join(" ");
    let detail = crate::error_summary::truncate_summary(&flattened);
    if detail.ends_with(['.', '!', '?', '…']) {
        format!("summary unavailable — {detail}")
    } else {
        format!("summary unavailable — {detail}.")
    }
}

#[cfg(feature = "llm")]
fn is_gateway_failure(e: &anyhow::Error) -> bool {
    let rendered = format!("{e:#}");
    rendered.contains("LLM gateway error")
        || rendered.contains("OpenAI API error")
        || rendered.contains("Ollama")
        || crate::error_summary::is_about_ollama(&rendered)
}

/// Show details for an installed artifact. `kind` is `Some` for the kind-scoped
/// `cmx {skill,agent} info`, `None` for the top-level `cmx info` (searches both).
/// In an `llm`-feature build with a configured gateway it also attaches a
/// generated "what it does" summary, best-effort — a generation failure leaves
/// the summary blank rather than failing the command.
pub fn handle_info(
    name: &str,
    kind: Option<ArtifactKind>,
    json_output: bool,
    session: &mut Session<'_>,
) -> Result<()> {
    crate::source_update::ensure_fresh(session.ctx)?;
    #[cfg_attr(not(feature = "llm"), allow(unused_mut))]
    let mut info = match kind {
        Some(k) => crate::info::info_for_kind(name, k, session.ctx)?,
        None => crate::info::info(name, session.ctx)?,
    };

    #[cfg(feature = "llm")]
    {
        let llm = session.connect_configured_llm()?;
        let llm_ctx = session.ctx.with_llm(&*llm.client);
        match llm.runtime.block_on(crate::info::summarize(&info, &llm_ctx)) {
            Ok(summary) => info.summary = Some(summary),
            // Best-effort: record *why* so the display reports the real reason
            // rather than always blaming the provider; never fail the command.
            Err(e) => {
                info.summary_error = Some(summary_unavailable_message(&anyhow::Error::from(e)));
            }
        }
    }

    if json_output {
        session.print_json(&crate::display::json::info_json(&info))?;
    } else {
        session.print(&info)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::test_support::{fake_trio, in_session, make_test_ctx};
    use crate::error::CliError;

    #[cfg(feature = "llm")]
    #[test]
    fn an_unreachable_ollama_on_any_host_is_a_gateway_failure() {
        for text in [
            "Ollama unreachable at gpu-box:8080",
            "HTTP error: error sending request for url (http://gpu-box:8080/api/chat): client \
             error (Connect): tcp connect error: Connection refused",
        ] {
            assert_eq!(
                summary_unavailable_message(&anyhow::anyhow!(text)),
                "summary unavailable — Ollama unreachable at gpu-box:8080. Fix with 'cmx config \
                 gateway'/'cmx config model' or set OPENAI_API_KEY."
            );
        }
    }

    #[test]
    fn handle_info_unknown_errors() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let err = in_session(&ctx, |session| handle_info("nonexistent", None, false, session))
            .unwrap_err();
        assert!(
            matches!(
                err.downcast_ref::<CliError>(),
                Some(CliError::ArtifactNotFound { name, .. }) if name == "nonexistent"
            ),
            "expected ArtifactNotFound for 'nonexistent', got {err:?}"
        );
    }
}
