//! `cmx source` command dispatch, a submodule of `cmx/src/dispatch/mod.rs`.

use anyhow::Result;

use crate::cli::SourceAction;

use super::Session;

/// Dispatch `cmx source` subcommands (add, list, browse, update, remove).
pub fn handle_source(action: SourceAction, session: &mut Session<'_>) -> Result<()> {
    match action {
        SourceAction::Add { name, path_or_url } => {
            if crate::source::looks_like_url(&path_or_url) {
                let clone_dir = session.ctx.paths.git_clones_dir().join(&name);
                session.print_line(&format_args!(
                    "Cloning {path_or_url} to {}...",
                    clone_dir.display()
                ))?;
            }
            let result = crate::source::add(&name, &path_or_url, session.ctx)?;
            session.print(&result)?;
            Ok(())
        }
        SourceAction::List { output } => {
            let result = crate::source::list(session.ctx)?;
            if output.json {
                session.print_json(&crate::display::json::source_list_json(&result))?;
            } else {
                session.print(&result)?;
            }
            Ok(())
        }
        SourceAction::Browse { name, output } => {
            let result = crate::source::browse(&name, session.ctx)?;
            if output.json {
                session.print_json(&crate::display::json::source_browse_json(&result))?;
            } else {
                session.print(&result)?;
            }
            Ok(())
        }
        SourceAction::Update { name } => {
            let output = crate::source_update::update(name.as_deref(), session.ctx)?;
            session.print(&output)?;
            Ok(())
        }
        SourceAction::Remove { name } => {
            let result = crate::source::remove(&name, session.ctx)?;
            session.print(&result)?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::test_support::{fake_trio, in_session, make_test_ctx, no_json};

    #[test]
    fn handle_source_list_ok() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        assert!(
            in_session(&ctx, |session| handle_source(
                SourceAction::List { output: no_json() },
                session
            ))
            .is_ok()
        );
    }
}
