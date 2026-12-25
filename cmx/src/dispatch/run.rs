//! Runs one parsed command line: hands each command to its handler, and has the
//! handlers of the commands that belong to no family (`list`, `doctor`, `outdated`,
//! `search`, `completions` and `init`).

use anyhow::{Result, bail};
use std::process::ExitCode;

use crate::cli::{ArtifactAction, Cli, Commands, OutputArgs, SetAction, SourceAction};
use crate::flags::{Force, SurveyScope};
use crate::platform::Platform;
use crate::types::{ArtifactKind, InstallScope};

use super::{
    Session, handle_artifact, handle_config, handle_home, handle_info, handle_set, handle_source,
    scope_from,
};

/// Run one parsed command line, and say what the program must exit with.
///
/// An error is for the caller to report. Everything else that there is to say is
/// written to the outputs of `session`. That includes a notice for each artifact that a
/// source has and that cannot be used, after a command that reads the sources: the
/// command itself works as if the artifact were not there.
pub fn run(cli: Cli, session: &mut Session<'_>) -> Result<ExitCode> {
    let reads_sources = reads_sources(&cli.command);
    let result = run_command(cli, session);
    if !reads_sources {
        return result;
    }
    let noticed = match crate::source_iter::skipped_artifacts(session.ctx) {
        Ok(skipped) => skipped.iter().try_for_each(|entry| session.notice(&entry.to_string())),
        // The command did its work, so this does not change its exit code.
        Err(error) if result.is_ok() => session.notice(&format!(
            "Warning: could not look for artifacts that cannot be used in the sources: {error}"
        )),
        // The error of the command is the one to report.
        Err(_) => Ok(()),
    };
    let exit_code = result?;
    noticed?;
    Ok(exit_code)
}

/// Whether what `command` says or does depends on which artifacts the sources provide.
///
/// `source add` and `source update` are not among them, because they report what they
/// skip as part of their answer.
fn reads_sources(command: &Commands) -> bool {
    match command {
        Commands::Agent { action } | Commands::Skill { action } => matches!(
            action,
            ArtifactAction::Install { .. }
                | ArtifactAction::Update { .. }
                | ArtifactAction::List { .. }
                | ArtifactAction::Info { .. }
                | ArtifactAction::Diff { .. }
        ),
        Commands::Source { action } => matches!(action, SourceAction::Browse { .. }),
        Commands::Set { action } => matches!(
            action,
            SetAction::Create {
                from_plugin: Some(_),
                ..
            } | SetAction::Create {
                deprecated_from: Some(_),
                ..
            }
        ),
        Commands::List { .. }
        | Commands::Info { .. }
        | Commands::Outdated { .. }
        | Commands::Search { .. }
        | Commands::Doctor { .. } => true,
        Commands::Home { .. }
        | Commands::Config { .. }
        | Commands::Completions { .. }
        | Commands::Init { .. } => false,
    }
}

fn run_command(cli: Cli, session: &mut Session<'_>) -> Result<ExitCode> {
    let Cli {
        platform: selector,
        command,
    } = cli;
    match command {
        Commands::Source { action } => handle_source(action, session).map(|()| ExitCode::SUCCESS),
        Commands::Set { action } => handle_set(action, session),
        Commands::Agent { action } => {
            handle_artifact(action, ArtifactKind::Agent, selector, session)
        }
        Commands::Skill { action } => {
            handle_artifact(action, ArtifactKind::Skill, selector, session)
        }
        Commands::List { all, output } => handle_list(all, output, session),
        Commands::Doctor {
            local,
            adopt_all,
            from,
            all,
            output,
        } => handle_doctor(
            SurveyScope::from_flag(local),
            adopt_all,
            from.as_deref(),
            all,
            output,
            session,
        ),
        Commands::Home { action } => handle_home(&action, session).map(|()| ExitCode::SUCCESS),
        Commands::Info { name, output } => {
            handle_info(&name, None, output.json, session).map(|()| ExitCode::SUCCESS)
        }
        Commands::Completions { shell } => handle_completions(shell, session),
        Commands::Outdated { output } => handle_outdated(output, session),
        Commands::Search { query, output } => handle_search(&query, output, session),
        Commands::Config { action } => handle_config(action, session).map(|()| ExitCode::SUCCESS),
        Commands::Init {
            local,
            global: _,
            force,
            remove,
            output,
        } => handle_init(
            InitArgs {
                scope: scope_from(local),
                force: Force::from_flag(force),
                remove,
                platform: selector,
                output,
            },
            session,
        ),
    }
}

fn handle_list(all: bool, output: OutputArgs, session: &mut Session<'_>) -> Result<ExitCode> {
    let report = crate::list::list_all(all, session.ctx)?;
    if output.json {
        session.print_json(&crate::display::json::list_json(&report))?;
    } else {
        session.print(&report)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_doctor(
    scope: SurveyScope,
    adopt_all: bool,
    from: Option<&std::path::Path>,
    all: bool,
    output: OutputArgs,
    session: &mut Session<'_>,
) -> Result<ExitCode> {
    if adopt_all {
        session.notice(crate::display::doctor::adopt_all_deprecation_notice())?;
        let outcome = crate::adopt::adopt_all(None, from, scope, session.ctx)?;
        if output.json {
            let mut report = crate::doctor::survey(scope, session.ctx)?;
            report.show_all = all;
            session.print_json(&crate::display::doctor::doctor_json(&report))?;
        } else {
            session.print(&outcome)?;
        }
        Ok(ExitCode::SUCCESS)
    } else if from.is_some() {
        bail!("--from only applies together with --adopt-all")
    } else {
        let mut report = crate::doctor::survey(scope, session.ctx)?;
        report.show_all = all;
        if output.json {
            session.print_json(&crate::display::doctor::doctor_json(&report))?;
        } else {
            session.print(&report)?;
        }
        if report.has_issues() {
            Ok(ExitCode::from(2))
        } else {
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn handle_outdated(output: OutputArgs, session: &mut Session<'_>) -> Result<ExitCode> {
    crate::source_update::ensure_fresh(session.ctx)?;
    let report = crate::outdated::outdated(session.ctx)?;
    if output.json {
        session.print_json(&crate::display::json::outdated_json(&report))?;
    } else {
        session.print(&report)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_search(query: &str, output: OutputArgs, session: &mut Session<'_>) -> Result<ExitCode> {
    crate::source_update::ensure_fresh(session.ctx)?;
    let results = crate::search::search(query, session.ctx)?;
    if output.json {
        session.print_json(&crate::display::json::search_json(&results))?;
    } else {
        session.print(&results)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_completions(shell: clap_complete::Shell, session: &mut Session<'_>) -> Result<ExitCode> {
    crate::completions::generate_to(shell, &mut *session.out)?;
    Ok(ExitCode::SUCCESS)
}

/// Flags for `cmx init`, grouped to keep `handle_init`'s signature focused.
/// `--global` is destructured-and-ignored in `run` above: a no-op alias for
/// one release, since global is already the default scope.
#[derive(Clone, Copy)]
struct InitArgs {
    scope: InstallScope,
    force: Force,
    remove: bool,
    platform: Option<Platform>,
    output: OutputArgs,
}

/// `cmx init` — install/remove cmx's own companion skill via cmx-core.
fn handle_init(args: InitArgs, session: &mut Session<'_>) -> Result<ExitCode> {
    let scope = match args.scope {
        InstallScope::Local => cmx_core::skill_install::Scope::Local,
        InstallScope::Global => cmx_core::skill_install::Scope::Global,
    };
    let outcome = if args.remove {
        crate::init::run_remove(scope, args.platform, session.ctx)?
    } else {
        crate::init::run_init(scope, args.force, args.platform, session.ctx)?
    };
    if args.output.json {
        session.print_json(&crate::display::init::init_json(&outcome))?;
    } else {
        session.print(&outcome)?;
    }
    Ok(outcome.exit_code())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::test_support::{fake_trio, in_session, make_test_ctx, no_json};
    use crate::paths::ConfigPaths;
    use crate::test_support::{fixed_now, metadata_versioned_skill_content};
    use std::path::PathBuf;

    #[test]
    fn commands_that_depend_on_the_sources_are_known() {
        use clap::Parser;
        let reads = |line: &str| {
            let cli = Cli::try_parse_from(line.split(' ')).unwrap_or_else(|e| panic!("{e}"));
            reads_sources(&cli.command)
        };
        for line in [
            "cmx agent install a",
            "cmx skill install --all",
            "cmx skill update a",
            "cmx agent list",
            "cmx skill info a",
            "cmx skill diff a",
            "cmx list",
            "cmx info a",
            "cmx outdated",
            "cmx search a",
            "cmx doctor",
            "cmx source browse a",
            "cmx set create a --from-plugin s:p",
            "cmx set create a --from s:p",
        ] {
            assert!(reads(line), "{line}");
        }
        for line in [
            "cmx source add a /a",
            "cmx source update",
            "cmx source list",
            "cmx skill uninstall a",
            "cmx set create a",
            "cmx set list",
            "cmx home path",
            "cmx config show",
            "cmx completions zsh",
            "cmx init",
        ] {
            assert!(!reads(line), "{line}");
        }
    }

    #[test]
    fn run_list_all_returns_ok() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let cli = Cli {
            platform: Some(Platform::Claude),
            command: Commands::List {
                all: false,
                output: no_json(),
            },
        };
        assert!(in_session(&ctx, |session| run(cli, session)).is_ok());
    }

    #[test]
    fn run_outdated_returns_ok() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let cli = Cli {
            platform: Some(Platform::Claude),
            command: Commands::Outdated { output: no_json() },
        };
        assert!(in_session(&ctx, |session| run(cli, session)).is_ok());
    }

    fn setup_stale_git_source(
        fs: &crate::gateway::fakes::FakeFilesystem,
        paths: &ConfigPaths,
        clone_path: &std::path::Path,
    ) {
        use crate::types::{SourceEntry, SourceType, SourcesFile};
        use std::collections::BTreeMap;

        let old_time =
            crate::timestamp::to_rfc3339(fixed_now() - jiff::SignedDuration::from_hours(2));
        let mut sources = SourcesFile::default();
        sources.sources.insert(
            "stale-source".to_string(),
            SourceEntry {
                source_type: SourceType::Git,
                path: None,
                url: Some("https://github.com/example/repo.git".to_string()),
                local_clone: Some(clone_path.to_path_buf()),
                branch: Some("main".to_string()),
                last_updated: Some(old_time),
            },
        );
        let _ = BTreeMap::<String, SourceEntry>::new(); // unused, just to avoid unused import warning
        fs.add_file(paths.sources_path(), serde_json::to_string_pretty(&sources).unwrap());
        fs.add_dir(clone_path);
    }

    #[test]
    fn shell_refresh_happens_for_outdated_command() {
        let (fs, git, clock, paths) = fake_trio();
        let clone_path = std::path::PathBuf::from("/clones/stale-source");
        setup_stale_git_source(&fs, &paths, &clone_path);

        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let cli = Cli {
            platform: Some(Platform::Claude),
            command: Commands::Outdated { output: no_json() },
        };
        let _ = in_session(&ctx, |session| run(cli, session)).unwrap();

        // Shell must have triggered exactly one pull for the stale source
        assert_eq!(
            git.pulled.borrow().len(),
            1,
            "expected shell to refresh stale source before outdated"
        );
    }

    #[test]
    fn outdated_core_does_not_pull_when_called_directly() {
        let (fs, git, clock, paths) = fake_trio();
        let clone_path = std::path::PathBuf::from("/clones/stale-source");
        setup_stale_git_source(&fs, &paths, &clone_path);

        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        // Call the core directly — no pull should happen
        crate::outdated::outdated(&ctx).unwrap();

        assert!(
            git.pulled.borrow().is_empty(),
            "outdated core must not pull; refresh belongs to the shell"
        );
    }

    #[test]
    fn run_search_returns_ok() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let cli = Cli {
            platform: Some(Platform::Claude),
            command: Commands::Search {
                query: "foo".to_string(),
                output: no_json(),
            },
        };
        assert!(in_session(&ctx, |session| run(cli, session)).is_ok());
    }

    #[test]
    fn run_doctor_from_without_adopt_all_errors() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let cli = Cli {
            platform: Some(Platform::Claude),
            command: Commands::Doctor {
                local: false,
                adopt_all: false,
                from: Some(PathBuf::from("/x")),
                all: false,
                output: no_json(),
            },
        };
        let message = in_session(&ctx, |session| run(cli, session)).unwrap_err().to_string();
        assert!(
            message.contains("--from") && message.contains("--adopt-all"),
            "the error must name both flags: {message}"
        );
    }

    #[test]
    fn run_doctor_with_orphaned_artifact_returns_exit_code_2() {
        let (fs, git, clock, paths) = fake_trio();
        // Place an agent on disk with no lock entry — doctor classifies it as
        // Orphaned, which triggers has_issues(); previously process::exit(2),
        // now testable as Ok(ExitCode::from(2)).
        fs.add_file(
            "/home/testuser/.claude/agents/stray-agent.md",
            "---\nname: stray-agent\ndescription: a stray agent\n---\n# stray-agent\n",
        );
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let cli = Cli {
            platform: Some(Platform::Claude),
            command: Commands::Doctor {
                local: false,
                adopt_all: false,
                from: None,
                all: false,
                output: no_json(),
            },
        };
        let result = in_session(&ctx, |session| run(cli, session));
        assert!(result.is_ok(), "expected Ok, not Err: {:?}", result.err());
        assert_eq!(result.unwrap(), ExitCode::from(2));
    }

    #[test]
    fn run_doctor_with_set_inconsistency_returns_exit_code_2() {
        // An active set whose member was never installed (or was manually
        // uninstalled) is a set/installed-state mismatch — Phase 3 of SETS.md
        // wires this into doctor's existing exit-code-2 contract.
        let (fs, git, clock, paths) = fake_trio();
        crate::config::mutate_sets(
            InstallScope::Global,
            &fs,
            &paths,
            |sets| -> crate::error::Result<()> {
                sets.sets.insert(
                    "rust-work".to_string(),
                    crate::types::SetDef {
                        description: None,
                        state: crate::types::SetState::Active,
                        members: vec![crate::types::SetMember {
                            kind: ArtifactKind::Agent,
                            name: "rust-craftsperson".to_string(),
                            source: Some("guidelines".to_string()),
                        }],
                    },
                );
                Ok(())
            },
        )
        .unwrap();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let cli = Cli {
            platform: Some(Platform::Claude),
            command: Commands::Doctor {
                local: false,
                adopt_all: false,
                from: None,
                all: false,
                output: no_json(),
            },
        };
        let result = in_session(&ctx, |session| run(cli, session));
        assert!(result.is_ok(), "expected Ok, not Err: {:?}", result.err());
        assert_eq!(result.unwrap(), ExitCode::from(2));
    }

    #[test]
    fn run_doctor_clean_config_with_no_sets_returns_success() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let cli = Cli {
            platform: Some(Platform::Claude),
            command: Commands::Doctor {
                local: false,
                adopt_all: false,
                from: None,
                all: false,
                output: no_json(),
            },
        };
        let result = in_session(&ctx, |session| run(cli, session));
        assert!(result.is_ok(), "expected Ok, not Err: {:?}", result.err());
        assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    }

    #[test]
    fn run_doctor_adopt_all_still_adopts_despite_deprecation() {
        // `--adopt-all` is soft-deprecated (prints a notice to stderr via
        // `adopt_all_deprecation_notice`) but must keep working this release.
        let (fs, git, clock, paths) = fake_trio();
        fs.add_file(
            "/home/testuser/.claude/agents/stray-agent.md",
            "---\nname: stray-agent\ndescription: a stray agent\n---\n# stray-agent\n",
        );
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let cli = Cli {
            platform: Some(Platform::Claude),
            command: Commands::Doctor {
                local: false,
                adopt_all: true,
                from: None,
                all: false,
                output: no_json(),
            },
        };
        let result = in_session(&ctx, |session| run(cli, session));
        assert!(result.is_ok(), "expected Ok, not Err: {:?}", result.err());
        assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    }

    #[test]
    fn handle_init_installs_and_exits_success() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let args = InitArgs {
            scope: InstallScope::Global,
            force: Force::No,
            remove: false,
            platform: None,
            output: no_json(),
        };
        let result = in_session(&ctx, |session| handle_init(args, session));
        assert!(result.is_ok(), "expected Ok, not Err: {:?}", result.err());
        assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    }

    #[test]
    fn handle_init_json_flag_exits_success() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let args = InitArgs {
            scope: InstallScope::Global,
            force: Force::No,
            remove: false,
            platform: None,
            output: OutputArgs { json: true },
        };
        let result = in_session(&ctx, |session| handle_init(args, session));
        assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    }

    #[test]
    fn handle_init_remove_after_install_ok() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let install = InitArgs {
            scope: InstallScope::Global,
            force: Force::No,
            remove: false,
            platform: None,
            output: no_json(),
        };
        assert!(in_session(&ctx, |session| handle_init(install, session)).is_ok());
        let remove = InitArgs {
            scope: InstallScope::Global,
            force: Force::No,
            remove: true,
            platform: None,
            output: no_json(),
        };
        let result = in_session(&ctx, |session| handle_init(remove, session));
        assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    }

    #[test]
    fn handle_init_global_force_exits_success() {
        // Mirrors the fleet-wide registry contract: `<tool> init --global --force`
        // must exit 0 (foundry's registry derives this invocation for
        // skill-installing tools). `--global` is a no-op alias for `global`;
        // `handle_init` never receives it (destructured-and-ignored in `run`).
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let args = InitArgs {
            scope: InstallScope::Global,
            force: Force::Yes,
            remove: false,
            platform: None,
            output: no_json(),
        };
        let result = in_session(&ctx, |session| handle_init(args, session));
        assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    }

    #[test]
    fn handle_init_drifted_copy_without_force_returns_failure() {
        let (fs, git, clock, paths) = fake_trio();
        let initial_ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let initial_args = InitArgs {
            scope: InstallScope::Global,
            force: Force::No,
            remove: false,
            platform: None,
            output: no_json(),
        };
        assert_eq!(
            in_session(&initial_ctx, |session| handle_init(initial_args, session)).unwrap(),
            ExitCode::SUCCESS
        );

        let pv = paths.with_platform(Platform::Claude);
        let skill_dir =
            pv.install_dir(ArtifactKind::Skill, InstallScope::Global).unwrap().join("cmx");
        fs.add_file(
            skill_dir.join("SKILL.md"),
            metadata_versioned_skill_content("locally edited", env!("CARGO_PKG_VERSION")),
        );

        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let args = InitArgs {
            scope: InstallScope::Global,
            force: Force::No,
            remove: false,
            platform: None,
            output: no_json(),
        };
        let result = in_session(&ctx, |session| handle_init(args, session));
        assert_eq!(result.unwrap(), ExitCode::FAILURE);
    }

    #[test]
    fn handle_init_up_to_date_rerun_remains_success() {
        let (fs, git, clock, paths) = fake_trio();
        let ctx = make_test_ctx(&fs, &git, &clock, &paths);
        let args = InitArgs {
            scope: InstallScope::Global,
            force: Force::No,
            remove: false,
            platform: None,
            output: no_json(),
        };

        assert_eq!(
            in_session(&ctx, |session| handle_init(args, session)).unwrap(),
            ExitCode::SUCCESS
        );
        assert_eq!(
            in_session(&ctx, |session| handle_init(args, session)).unwrap(),
            ExitCode::SUCCESS
        );
    }
}
