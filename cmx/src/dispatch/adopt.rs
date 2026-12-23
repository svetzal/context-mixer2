//! `cmx adopt` command dispatch, a submodule of `cmx/src/dispatch/mod.rs`.

use anyhow::Result;
use std::path::Path;

use crate::flags::{Selection, SurveyScope};
use crate::types::ArtifactKind;

use super::{Session, usage_error};

/// Dispatch `cmx agent unadopt` / `cmx skill unadopt`: reverse adoption for
/// one or more named artifacts, optionally marking them `external` afterward.
pub fn handle_unadopt(
    names: &[String],
    kind: ArtifactKind,
    external: bool,
    session: &mut Session<'_>,
) -> Result<()> {
    if names.is_empty() {
        return Err(usage_error(
            "Provide artifact name(s) to unadopt",
            &format!("cmx {kind} unadopt <name>"),
        ));
    }
    let outcome = crate::adopt::unadopt_many(names, kind, session.ctx)?;
    session.print(&outcome)?;
    if external {
        for name in names {
            let r = crate::cmx_config::external_add(name, session.ctx)?;
            session.print(&r)?;
        }
    }
    Ok(())
}

/// Dispatch `cmx agent adopt` / `cmx skill adopt`: bring either every orphaned
/// artifact of `kind` (`--all`) or the named ones under management.
pub fn handle_adopt(
    names: &[String],
    kind: ArtifactKind,
    all: Selection,
    from: Option<&Path>,
    scope: SurveyScope,
    session: &mut Session<'_>,
) -> Result<()> {
    let outcome = if all.is_all() {
        crate::adopt::adopt_all(Some(kind), from, scope, session.ctx)?
    } else if names.is_empty() {
        return Err(usage_error(
            "Provide artifact name(s) to adopt, or use --all",
            &format!("cmx {kind} adopt <name>"),
        ));
    } else {
        crate::adopt::adopt_named(kind, names, scope, session.ctx)?
    };
    session.print(&outcome)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::test_support::{fake_trio, in_session, make_test_ctx};
    use crate::flags::Selection;

    #[test]
    fn handle_unadopt_empty_names_errors() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let result =
            in_session(&ctx, |session| handle_unadopt(&[], ArtifactKind::Agent, false, session));
        assert!(result.is_err());
        assert!(
            result.unwrap_err().to_string().contains("try: cmx agent unadopt <name>"),
            "missing unadopt hint"
        );
    }

    #[test]
    fn handle_adopt_empty_names_no_all_errors() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let result = in_session(&ctx, |session| {
            handle_adopt(
                &[],
                ArtifactKind::Agent,
                Selection::Named,
                None,
                SurveyScope::GlobalOnly,
                session,
            )
        });
        assert!(result.is_err());
        assert!(
            result.unwrap_err().to_string().contains("try: cmx agent adopt <name>"),
            "missing adopt hint"
        );
    }
}
