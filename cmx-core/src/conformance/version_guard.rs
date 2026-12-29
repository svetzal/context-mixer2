//! Version-guard fixtures: what an install does about the version already there.

use anyhow::{Result, bail, ensure};
use serde::Serialize;
use std::path::Path;

use super::action::{ActionSnapshot, snapshot_action};
use super::fixture_tool::{
    FIXTURE_VERSION, bundle, bundled_checksum, fixed_time, installer, save_bundled_lock,
    write_bundle_version, write_drifted_bundle_version,
};
use super::output::write_json;
use crate::gateway::Filesystem;
use crate::skill_install::Scope;
use crate::test_support::TestContext;
use crate::types::InstallScope;

#[derive(Serialize)]
struct VersionGuardManifest {
    schema_version: u32,
    cases: Vec<VersionGuardCase>,
}

#[derive(Serialize)]
struct VersionGuardCase {
    name: String,
    description: String,
    input: VersionGuardInput,
    expected: ActionSnapshot,
}

#[derive(Serialize)]
struct VersionGuardInput {
    bundled_version: String,
    tracked: bool,
    installed_version: Option<String>,
    /// The version in the installed `SKILL.md`, when it is not the bundled one.
    #[serde(skip_serializing_if = "Option::is_none")]
    declared_version: Option<String>,
    disk_state: String,
    force: bool,
}

fn observe_version_guard(input: &VersionGuardInput) -> Result<ActionSnapshot> {
    let test = TestContext::at(fixed_time());
    let skill = bundle();
    let bundled_version = input.bundled_version.as_str();
    let checksum = bundled_checksum(&skill, bundled_version);

    if input.tracked {
        let installed_version = input.installed_version.as_deref();
        save_bundled_lock(&test, InstallScope::Global, installed_version, &checksum)?;
    }

    match (input.disk_state.as_str(), input.declared_version.as_deref()) {
        ("missing", None) => {}
        ("matches-source", None) => {
            write_bundle_version(&test, InstallScope::Global, &skill, bundled_version)?;
        }
        ("drifted", None) => {
            write_drifted_bundle_version(&test, InstallScope::Global, &skill, bundled_version)?;
        }
        ("drifted", Some(declared)) => {
            write_bundle_version(&test, InstallScope::Global, &skill, declared)?;
        }
        (other, declared) => {
            bail!("unknown version-guard disk state `{other}` with declared version {declared:?}")
        }
    }

    let plan = installer(bundled_version).plan(&skill, Scope::Global, input.force, &test.ctx())?;
    ensure!(
        plan.targets.len() == 1,
        "version-guard fixtures expect a single target, got {}",
        plan.targets.len()
    );
    Ok(snapshot_action(&plan.targets[0].action))
}

fn version_guard_semver_install_inputs() -> Vec<(&'static str, &'static str, VersionGuardInput)> {
    vec![
        (
            "untracked-install",
            "No lock entry always plans an install.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: false,
                installed_version: None,
                declared_version: None,
                disk_state: "missing".to_string(),
                force: false,
            },
        ),
        (
            "tracked-version-absent-update",
            "A tracked entry with no installed version compares as Less and updates.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: None,
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: false,
            },
        ),
        (
            "older-update",
            "An older installed semver version updates.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some("1.9.0".to_string()),
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: false,
            },
        ),
        (
            "equal-missing-disk-install",
            "An equal tracked version with no on-disk copy installs again.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some(FIXTURE_VERSION.to_string()),
                declared_version: None,
                disk_state: "missing".to_string(),
                force: false,
            },
        ),
        (
            "equal-same-skip",
            "An equal tracked version with matching bytes skips.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some(FIXTURE_VERSION.to_string()),
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: false,
            },
        ),
        (
            "equal-drifted-skip",
            "An equal tracked version with local edits drift-skips when force is false.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some(FIXTURE_VERSION.to_string()),
                declared_version: None,
                disk_state: "drifted".to_string(),
                force: false,
            },
        ),
        (
            "equal-drifted-force-update",
            "An equal tracked version with local edits updates when force is true.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some(FIXTURE_VERSION.to_string()),
                declared_version: None,
                disk_state: "drifted".to_string(),
                force: true,
            },
        ),
    ]
}

fn version_guard_semver_newer_inputs() -> Vec<(&'static str, &'static str, VersionGuardInput)> {
    vec![
        (
            "newer-refuse",
            "A newer installed semver version blocks the plan without force.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some("9.0.0".to_string()),
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: false,
            },
        ),
        (
            "newer-force-downgrade",
            "A newer installed semver version downgrades when force is true.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some("9.0.0".to_string()),
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: true,
            },
        ),
    ]
}

fn version_guard_non_semver_inputs() -> Vec<(&'static str, &'static str, VersionGuardInput)> {
    vec![
        (
            "non-semver-equal-fallback",
            "Equal non-semver strings fall back to string equality and then to normal equal-version handling.",
            VersionGuardInput {
                bundled_version: "dev-build".to_string(),
                tracked: true,
                installed_version: Some("dev-build".to_string()),
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: false,
            },
        ),
        (
            "non-semver-unequal-fallback",
            "Unequal non-semver strings fall back to Less and update.",
            VersionGuardInput {
                bundled_version: "dev-build".to_string(),
                tracked: true,
                installed_version: Some("nightly".to_string()),
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: false,
            },
        ),
    ]
}

/// Name, description, bundled version, lock entry's version, declared version, force.
type DeclaredGuardCase = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
    &'static str,
    bool,
);

/// The installed `SKILL.md` declares a version other than the bundled one, as a
/// copy that another installer or another machine wrote does.
const DECLARED_GUARD_CASES: [DeclaredGuardCase; 15] = [
    (
        "untracked-declared-newer-refuse",
        "An untracked copy that declares a newer version blocks the plan without force.",
        FIXTURE_VERSION,
        None,
        "9.0.0",
        false,
    ),
    (
        "untracked-declared-newer-force-downgrade",
        "An untracked copy that declares a newer version downgrades when force is true.",
        FIXTURE_VERSION,
        None,
        "9.0.0",
        true,
    ),
    (
        "untracked-declared-older-install",
        "An untracked copy that declares an older version is installed over.",
        FIXTURE_VERSION,
        None,
        "1.9.0",
        false,
    ),
    (
        "untracked-declared-prerelease-install",
        "A pre-release of the bundled version is older than it.",
        FIXTURE_VERSION,
        None,
        "2.4.6-rc.1",
        false,
    ),
    (
        "untracked-declared-newer-than-bundled-prerelease-refuse",
        "The release is newer than a bundled pre-release of it.",
        "2.4.6-rc.1",
        None,
        "2.4.6",
        false,
    ),
    (
        "untracked-declared-build-metadata-install",
        "Build metadata does not make a version newer.",
        FIXTURE_VERSION,
        None,
        "2.4.6+local",
        false,
    ),
    (
        "untracked-declared-not-semver-install",
        "A declared version that is not strict semver is ignored.",
        FIXTURE_VERSION,
        None,
        "v9.0.0",
        false,
    ),
    (
        "untracked-declared-bundled-not-semver-install",
        "A bundled version that is not semver cannot be compared, so the declared version is ignored.",
        "dev-build",
        None,
        "9.0.0",
        false,
    ),
    (
        "stale-lock-declared-newer-refuse",
        "The lock entry is older than the bundle but the file is newer than both.",
        FIXTURE_VERSION,
        Some("1.9.0"),
        "9.0.0",
        false,
    ),
    (
        "stale-lock-declared-newer-force-downgrade",
        "Force downgrades from the version the file declares, not from the lock's.",
        FIXTURE_VERSION,
        Some("1.9.0"),
        "9.0.0",
        true,
    ),
    (
        "equal-lock-declared-newer-refuse",
        "The lock entry equals the bundle but the file is newer than both.",
        FIXTURE_VERSION,
        Some(FIXTURE_VERSION),
        "9.0.0",
        false,
    ),
    (
        "newer-lock-declared-newest-refuse",
        "The newer of the lock's version and the declared one is reported.",
        FIXTURE_VERSION,
        Some("9.0.0"),
        "10.0.0",
        false,
    ),
    (
        "newer-lock-declared-less-new-refuse",
        "A declared version below the lock's does not replace it.",
        FIXTURE_VERSION,
        Some("10.0.0"),
        "9.0.0",
        false,
    ),
    (
        "stale-lock-declared-below-bundled-update",
        "A file newer than the lock but older than the bundle updates from the lock's version.",
        FIXTURE_VERSION,
        Some("1.0.0"),
        "1.9.0",
        false,
    ),
    (
        "equal-lock-declared-older-drifted-skip",
        "A declared version below an equal lock entry is an ordinary local edit.",
        FIXTURE_VERSION,
        Some(FIXTURE_VERSION),
        "1.9.0",
        false,
    ),
];

fn version_guard_declared_inputs() -> Vec<(&'static str, &'static str, VersionGuardInput)> {
    DECLARED_GUARD_CASES
        .into_iter()
        .map(|(name, description, bundled, locked, declared, force)| {
            let input = VersionGuardInput {
                bundled_version: bundled.to_string(),
                tracked: locked.is_some(),
                installed_version: locked.map(str::to_string),
                declared_version: Some(declared.to_string()),
                disk_state: "drifted".to_string(),
                force,
            };
            (name, description, input)
        })
        .collect()
}

fn version_guard_inputs() -> Vec<(&'static str, &'static str, VersionGuardInput)> {
    let mut inputs = version_guard_semver_install_inputs();
    inputs.extend(version_guard_semver_newer_inputs());
    inputs.extend(version_guard_non_semver_inputs());
    inputs.extend(version_guard_declared_inputs());
    inputs
}

pub(super) fn generate(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;
    let mut cases = Vec::new();
    for (name, description, input) in version_guard_inputs() {
        let expected = observe_version_guard(&input)?;
        cases.push(VersionGuardCase {
            name: name.to_string(),
            description: description.to_string(),
            input,
            expected,
        });
    }

    let manifest = VersionGuardManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_declared_version_is_guarded_and_nothing_else_changes() {
        let decided: Vec<_> = version_guard_declared_inputs()
            .into_iter()
            .map(|(name, _, input)| {
                let action = observe_version_guard(&input).unwrap();
                let version = action.from.or(action.installed);
                (name, action.kind, version)
            })
            .collect();
        let expected = [
            ("untracked-declared-newer-refuse", "refuse-newer", Some("9.0.0")),
            ("untracked-declared-newer-force-downgrade", "downgrade", Some("9.0.0")),
            ("untracked-declared-older-install", "install", None),
            ("untracked-declared-prerelease-install", "install", None),
            (
                "untracked-declared-newer-than-bundled-prerelease-refuse",
                "refuse-newer",
                Some("2.4.6"),
            ),
            ("untracked-declared-build-metadata-install", "install", None),
            ("untracked-declared-not-semver-install", "install", None),
            ("untracked-declared-bundled-not-semver-install", "install", None),
            ("stale-lock-declared-newer-refuse", "refuse-newer", Some("9.0.0")),
            ("stale-lock-declared-newer-force-downgrade", "downgrade", Some("9.0.0")),
            ("equal-lock-declared-newer-refuse", "refuse-newer", Some("9.0.0")),
            ("newer-lock-declared-newest-refuse", "refuse-newer", Some("10.0.0")),
            ("newer-lock-declared-less-new-refuse", "refuse-newer", Some("10.0.0")),
            ("stale-lock-declared-below-bundled-update", "update", Some("1.0.0")),
            ("equal-lock-declared-older-drifted-skip", "drifted-skip", Some("2.4.6")),
        ]
        .map(|(name, kind, version)| (name, kind.to_string(), version.map(str::to_string)));
        assert_eq!(decided, expected);
    }
}
