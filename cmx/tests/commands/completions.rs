//! Shell completion scripts.

use crate::world::World;

#[test]
fn zsh_completions_start_with_compdef() {
    let world = World::new();
    let files = world.fs.snapshot_files();

    let output = world.run(&["completions", "zsh"]);

    output.assert_success();
    assert!(!output.stdout.is_empty(), "expected completion script on stdout");
    assert!(output.stdout.starts_with("#compdef"), "{}", output.stdout);
    assert!(output.stderr.is_empty(), "stderr should stay empty on success");
    assert_eq!(world.fs.snapshot_files(), files);
}

#[test]
fn bash_completions_register_cmx() {
    let output = World::new().run(&["completions", "bash"]);

    output.assert_success();
    let stdout = output.stdout;
    assert!(!stdout.is_empty(), "expected completion script on stdout");
    assert!(
        stdout.lines().any(|line| line.contains("complete ") && line.contains(" cmx"))
            || stdout.lines().any(|line| line.contains("compgen") && line.contains(" cmx")),
        "{stdout}"
    );
    assert!(output.stderr.is_empty(), "stderr should stay empty on success");
}

#[test]
fn invalid_shell_lists_possible_values() {
    let output = World::new().run(&["completions", "bogus"]);
    assert!(!output.success, "invalid shell should fail");
    assert!(output.stdout.is_empty(), "{}", output.stdout);

    let stderr = output.stderr;
    assert!(stderr.contains("possible values"), "{stderr}");
    assert!(stderr.contains("bash"), "{stderr}");
    assert!(stderr.contains("zsh"), "{stderr}");
    assert!(stderr.contains("fish"), "{stderr}");
    assert!(stderr.contains("elvish"), "{stderr}");
    assert!(stderr.contains("powershell"), "{stderr}");
}
