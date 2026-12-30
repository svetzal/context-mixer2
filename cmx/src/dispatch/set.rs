//! `cmx set` command dispatch, a submodule of `cmx/src/dispatch/mod.rs`.

use anyhow::Result;
use std::process::ExitCode;

use crate::cli::{self, OutputArgs, SetAction};
use crate::flags::{Force, Purge, RunMode};
use crate::types::InstallScope;

use super::{Session, scope_from, usage_error};

/// Dispatch `cmx set` subcommands (create, list, show, add, remove, activate,
/// deactivate, delete, rename).
pub fn handle_set(action: SetAction, session: &mut Session<'_>) -> Result<ExitCode> {
    match action {
        SetAction::Create {
            name,
            desc,
            from_plugin,
            deprecated_from,
            local,
        } => {
            if deprecated_from.is_some() {
                session.notice("--from is deprecated; use --from-plugin")?;
            }
            handle_set_create(
                &name,
                desc.as_deref(),
                from_plugin.as_deref().or(deprecated_from.as_deref()),
                scope_from(local),
                session,
            )
        }
        SetAction::List { local, output } => handle_set_list(scope_from(local), output, session),
        SetAction::Show {
            name,
            local,
            output,
        } => handle_set_show(&name, scope_from(local), output, session),
        SetAction::Add {
            name,
            artifacts,
            local,
        } => handle_set_add(&name, &artifacts, scope_from(local), session),
        SetAction::Remove {
            name,
            artifacts,
            local,
        } => handle_set_remove(&name, &artifacts, scope_from(local), session),
        SetAction::Activate {
            name,
            apply,
            dry_run,
            local,
        } => {
            let mode = cli::run_mode(dry_run, apply, session.err)?;
            handle_set_activate(&name, mode, scope_from(local), session)
        }
        SetAction::Deactivate {
            name,
            apply,
            dry_run,
            force,
            local,
        } => {
            let mode = cli::run_mode(dry_run, apply, session.err)?;
            handle_set_deactivate(&name, mode, Force::from_flag(force), scope_from(local), session)
        }
        SetAction::Delete {
            name,
            local,
            purge,
            apply,
            force,
        } => {
            let result = crate::sets::delete(
                &name,
                Purge::from_flag(purge),
                Force::from_flag(force),
                RunMode::from_flag(apply),
                scope_from(local),
                session.ctx,
            )?;
            let deleted = result.deleted;
            let any_failed = result.deactivate.as_ref().is_some_and(|purge| purge.any_failed);
            let preview = result.purge && !result.apply && !any_failed;
            session.print(&result)?;
            Ok(if deleted || preview {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        SetAction::Rename { old, new, local } => {
            handle_set_rename(&old, &new, scope_from(local), session)
        }
    }
}

fn handle_set_create(
    name: &str,
    desc: Option<&str>,
    from: Option<&str>,
    scope: InstallScope,
    session: &mut Session<'_>,
) -> Result<ExitCode> {
    let result = crate::sets::create(name, desc, from, scope, session.ctx)?;
    session.print(&result)?;
    Ok(ExitCode::SUCCESS)
}

fn handle_set_list(
    scope: InstallScope,
    output: OutputArgs,
    session: &mut Session<'_>,
) -> Result<ExitCode> {
    let result = crate::sets::list(scope, session.ctx)?;
    if output.json {
        session.print_json(&crate::display::json::set_list_json(&result, scope))?;
    } else {
        session.print(&result)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_set_show(
    name: &str,
    scope: InstallScope,
    output: OutputArgs,
    session: &mut Session<'_>,
) -> Result<ExitCode> {
    let result = crate::sets::show(name, scope, session.ctx)?;
    if output.json {
        session.print_json(&crate::display::json::set_show_json(&result, scope))?;
    } else {
        session.print(&result)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_set_add(
    name: &str,
    artifacts: &[String],
    scope: InstallScope,
    session: &mut Session<'_>,
) -> Result<ExitCode> {
    if artifacts.is_empty() {
        return Err(usage_error(
            "Provide artifact name(s) to add to the set",
            &format!("cmx set add {name} <artifact>"),
        ));
    }
    let result = crate::sets::add(name, artifacts, scope, session.ctx)?;
    session.print(&result)?;
    Ok(ExitCode::SUCCESS)
}

fn handle_set_remove(
    name: &str,
    artifacts: &[String],
    scope: InstallScope,
    session: &mut Session<'_>,
) -> Result<ExitCode> {
    if artifacts.is_empty() {
        return Err(usage_error(
            "Provide artifact name(s) to remove from the set",
            &format!("cmx set remove {name} <artifact>"),
        ));
    }
    let result = crate::sets::remove(name, artifacts, scope, session.ctx)?;
    session.print(&result)?;
    Ok(ExitCode::SUCCESS)
}

fn handle_set_activate(
    name: &str,
    mode: RunMode,
    scope: InstallScope,
    session: &mut Session<'_>,
) -> Result<ExitCode> {
    let result = crate::sets::activate(name, mode, scope, session.ctx)?;
    let any_failed = result.any_failed;
    session.print(&result)?;
    Ok(if any_failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn handle_set_deactivate(
    name: &str,
    mode: RunMode,
    force: Force,
    scope: InstallScope,
    session: &mut Session<'_>,
) -> Result<ExitCode> {
    let result = crate::sets::deactivate(name, force, mode, scope, session.ctx)?;
    let incomplete = result.any_blocked || result.any_failed;
    session.print(&result)?;
    Ok(if incomplete {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn handle_set_rename(
    old: &str,
    new: &str,
    scope: InstallScope,
    session: &mut Session<'_>,
) -> Result<ExitCode> {
    let result = crate::sets::rename(old, new, scope, session.ctx)?;
    session.print(&result)?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::dispatch::test_support::{fake_trio, in_session, make_test_ctx, no_json};
    use crate::types::{ArtifactKind, SetMember};
    use cmx_core::test_support::setup_source_with_agent;

    #[test]
    fn handle_set_add_empty_artifacts_errors_with_try_line() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let result =
            in_session(&ctx, |session| handle_set_add("daily", &[], InstallScope::Global, session));
        assert!(result.is_err());
        assert!(
            result.unwrap_err().to_string().contains("try: cmx set add daily <artifact>"),
            "missing set add hint"
        );
    }

    #[test]
    fn handle_set_remove_empty_artifacts_errors_with_try_line() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let result = in_session(&ctx, |session| {
            handle_set_remove("daily", &[], InstallScope::Global, session)
        });
        assert!(result.is_err());
        assert!(
            result.unwrap_err().to_string().contains("try: cmx set remove daily <artifact>"),
            "missing set remove hint"
        );
    }

    #[test]
    fn handle_set_list_ok() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        assert!(
            in_session(&ctx, |session| handle_set(
                SetAction::List {
                    local: false,
                    output: no_json(),
                },
                session
            ))
            .is_ok()
        );
    }

    #[test]
    fn handle_set_create_then_show_ok() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        assert!(
            in_session(&ctx, |session| handle_set(
                SetAction::Create {
                    name: "rust-work".to_string(),
                    desc: None,
                    from_plugin: None,
                    deprecated_from: None,
                    local: false,
                },
                session
            ))
            .is_ok()
        );
        assert!(
            in_session(&ctx, |session| handle_set(
                SetAction::Show {
                    name: "rust-work".to_string(),
                    local: false,
                    output: no_json(),
                },
                session
            ))
            .is_ok()
        );
    }

    #[test]
    fn handle_set_delete_with_purge_deactivates_then_deletes() {
        let (fs, git, clock, paths) = fake_trio();
        setup_source_with_agent(&fs, &paths, "guidelines", "/src", "rust-craftsperson");
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let _ = in_session(&ctx, |session| {
            handle_set(
                SetAction::Create {
                    name: "rust-work".to_string(),
                    desc: None,
                    from_plugin: None,
                    deprecated_from: None,
                    local: false,
                },
                session,
            )
        })
        .unwrap();
        config::mutate_sets(InstallScope::Global, &fs, &paths, |sets| -> Result<()> {
            sets.sets.get_mut("rust-work").unwrap().members.push(SetMember {
                kind: ArtifactKind::Agent,
                name: "rust-craftsperson".to_string(),
                source: Some("guidelines".to_string()),
            });
            Ok(())
        })
        .unwrap();
        let _ = in_session(&ctx, |session| {
            handle_set(
                SetAction::Activate {
                    name: "rust-work".to_string(),
                    apply: true,
                    dry_run: false,
                    local: false,
                },
                session,
            )
        })
        .unwrap();

        let result = in_session(&ctx, |session| {
            handle_set(
                SetAction::Delete {
                    name: "rust-work".to_string(),
                    local: false,
                    purge: true,
                    apply: true,
                    force: false,
                },
                session,
            )
        });
        assert_eq!(result.unwrap(), ExitCode::SUCCESS);
        let sets = config::load_sets(InstallScope::Global, &fs, &paths).unwrap();
        assert!(!sets.sets.contains_key("rust-work"));
    }

    #[test]
    fn handle_set_delete_with_purge_plan_returns_success_without_deleting() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let _ = in_session(&ctx, |session| {
            handle_set(
                SetAction::Create {
                    name: "rust-work".to_string(),
                    desc: None,
                    from_plugin: None,
                    deprecated_from: None,
                    local: false,
                },
                session,
            )
        })
        .unwrap();

        let result = in_session(&ctx, |session| {
            handle_set(
                SetAction::Delete {
                    name: "rust-work".to_string(),
                    local: false,
                    purge: true,
                    apply: false,
                    force: false,
                },
                session,
            )
        });

        assert_eq!(result.unwrap(), ExitCode::SUCCESS);
        let sets = config::load_sets(InstallScope::Global, &fs, &paths).unwrap();
        assert!(sets.sets.contains_key("rust-work"));
    }

    #[test]
    fn handle_set_activate_unresolvable_source_returns_failure_exit_code() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let _ = in_session(&ctx, |session| {
            handle_set(
                SetAction::Create {
                    name: "rust-work".to_string(),
                    desc: None,
                    from_plugin: None,
                    deprecated_from: None,
                    local: false,
                },
                session,
            )
        })
        .unwrap();
        config::mutate_sets(InstallScope::Global, &fs, &paths, |sets| -> Result<()> {
            sets.sets.get_mut("rust-work").unwrap().members.push(SetMember {
                kind: ArtifactKind::Skill,
                name: "ghost".to_string(),
                source: Some("gone".to_string()),
            });
            Ok(())
        })
        .unwrap();

        let result = in_session(&ctx, |session| {
            handle_set(
                SetAction::Activate {
                    name: "rust-work".to_string(),
                    apply: true,
                    dry_run: false,
                    local: false,
                },
                session,
            )
        });
        assert_eq!(result.unwrap(), ExitCode::FAILURE);
    }

    #[test]
    fn handle_set_deactivate_drift_blocked_returns_failure_exit_code() {
        let (fs, git, clock, paths) = fake_trio();
        setup_source_with_agent(&fs, &paths, "guidelines", "/src", "rust-craftsperson");
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let _ = in_session(&ctx, |session| {
            handle_set(
                SetAction::Create {
                    name: "rust-work".to_string(),
                    desc: None,
                    from_plugin: None,
                    deprecated_from: None,
                    local: false,
                },
                session,
            )
        })
        .unwrap();
        config::mutate_sets(InstallScope::Global, &fs, &paths, |sets| -> Result<()> {
            sets.sets.get_mut("rust-work").unwrap().members.push(SetMember {
                kind: ArtifactKind::Agent,
                name: "rust-craftsperson".to_string(),
                source: Some("guidelines".to_string()),
            });
            Ok(())
        })
        .unwrap();
        let _ = in_session(&ctx, |session| {
            handle_set(
                SetAction::Activate {
                    name: "rust-work".to_string(),
                    apply: true,
                    dry_run: false,
                    local: false,
                },
                session,
            )
        })
        .unwrap();
        let installed_path = paths
            .installed_artifact_path(ArtifactKind::Agent, "rust-craftsperson", InstallScope::Global)
            .unwrap();
        fs.add_file(installed_path, "edited by hand");

        let result = in_session(&ctx, |session| {
            handle_set(
                SetAction::Deactivate {
                    name: "rust-work".to_string(),
                    apply: true,
                    dry_run: false,
                    force: false,
                    local: false,
                },
                session,
            )
        });
        assert_eq!(result.unwrap(), ExitCode::FAILURE);
    }

    #[test]
    fn handle_set_activate_dry_run_returns_success() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let _ = in_session(&ctx, |session| {
            handle_set(
                SetAction::Create {
                    name: "rust-work".to_string(),
                    desc: None,
                    from_plugin: None,
                    deprecated_from: None,
                    local: false,
                },
                session,
            )
        })
        .unwrap();
        let result = in_session(&ctx, |session| {
            handle_set(
                SetAction::Activate {
                    name: "rust-work".to_string(),
                    apply: false,
                    dry_run: true,
                    local: false,
                },
                session,
            )
        });
        assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    }
}
