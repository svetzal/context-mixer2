//! Install-e2e fixtures: files, locks and report before and after a whole install.

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::action::{ActionSnapshot, snapshot_action};
use super::fixture_tool::{
    FIXTURE_TOOL_NAME, FIXTURE_VERSION, bundle, bundled_checksum, bundled_lock_entry, fixed_time,
    installer, reconciled_files, save_bundled_lock, skill_dest, write_bundle_version,
    write_drifted_bundle_version,
};
use super::output::{normalized_path_string, platform_names, write_bytes, write_json};
use crate::gateway::Filesystem;
use crate::lockfile;
use crate::platform::Platform;
use crate::skill_fs::{self, SkillFile};
use crate::skill_install::{BundledSkill, InstallPlan, Report, Scope};
use crate::test_support::TestContext;
use crate::types::{ArtifactKind, InstallScope, LockFile};

fn all_lock_paths(paths: &crate::paths::ConfigPaths, scope: InstallScope) -> BTreeSet<PathBuf> {
    Platform::ALL
        .iter()
        .map(|platform| paths.with_platform(*platform).lock_path(scope))
        .collect()
}

fn normalized_fixture_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.strip_prefix(Path::new("/"))
            .expect("absolute path always strips root")
            .to_path_buf()
    } else {
        PathBuf::from("project").join(path)
    }
}

fn snapshot_tree(test: &TestContext, scope: InstallScope) -> BTreeMap<PathBuf, Vec<u8>> {
    let lock_paths = all_lock_paths(&test.paths, scope);
    test.fs
        .snapshot_files()
        .into_iter()
        .filter(|(path, _)| !lock_paths.contains(path))
        .map(|(path, bytes)| (normalized_fixture_path(&path), bytes))
        .collect()
}

fn snapshot_locks(test: &TestContext, scope: InstallScope) -> Result<BTreeMap<String, Value>> {
    let mut locks = BTreeMap::new();
    for platform in Platform::ALL {
        let path = test.paths.with_platform(platform).lock_path(scope);
        if let Some(bytes) = test.fs.get_file_content(&path) {
            let name = path
                .file_name()
                .context("lock path has file name")?
                .to_string_lossy()
                .to_string();
            let value = serde_json::from_slice::<Value>(&bytes)
                .with_context(|| format!("parse fake lock {}", path.display()))?;
            locks.insert(name, value);
        }
    }
    Ok(locks)
}

fn write_tree_snapshot(
    root: &Path,
    files: &BTreeMap<PathBuf, Vec<u8>>,
    fs: &dyn Filesystem,
) -> Result<()> {
    fs.create_dir_all(root)?;
    for (rel_path, bytes) in files {
        write_bytes(&root.join(rel_path), bytes, fs)?;
    }
    Ok(())
}

fn write_lock_snapshot(
    root: &Path,
    locks: &BTreeMap<String, Value>,
    fs: &dyn Filesystem,
) -> Result<()> {
    fs.create_dir_all(root)?;
    for (name, value) in locks {
        write_json(&root.join(name), value, fs)?;
    }
    Ok(())
}

#[derive(Serialize)]
struct InstallE2eManifest {
    schema_version: u32,
    cases: Vec<InstallE2eCase>,
}

#[derive(Serialize)]
struct InstallE2eCase {
    name: String,
    description: String,
    input: InstallE2eInput,
    expected: InstallE2eExpectedPaths,
}

#[derive(Serialize)]
struct InstallE2eInput {
    tool_name: String,
    tool_version: String,
    scope: String,
    force: bool,
    bundle_dir: String,
    pre_tree_dir: String,
    pre_locks_dir: String,
}

#[derive(Serialize)]
struct InstallE2eExpectedPaths {
    tree_dir: String,
    locks_dir: String,
    report_path: String,
}

#[derive(Serialize)]
struct PlanSnapshot {
    blocked: bool,
    cmx_present: bool,
    scope: String,
    source_checksum: String,
    targets: Vec<PlanTargetSnapshot>,
}

#[derive(Serialize)]
struct PlanTargetSnapshot {
    platform: String,
    dest_dir: String,
    action: ActionSnapshot,
    cmx_managed: bool,
    named_platforms: Vec<String>,
}

#[derive(Serialize)]
struct ReportSnapshot {
    tool_name: String,
    scope: String,
    source_registered: bool,
    targets: Vec<ReportTargetSnapshot>,
}

#[derive(Serialize)]
struct ReportTargetSnapshot {
    platform: String,
    dest_dir: String,
    action: ActionSnapshot,
    files_written: usize,
    installed_checksum: Option<String>,
    discarded_paths: Vec<String>,
    named_platforms: Vec<String>,
}

#[derive(Serialize)]
struct ApplySnapshot {
    status: String,
    error: Option<String>,
    report: Option<ReportSnapshot>,
}

#[derive(Serialize)]
struct InstallE2eReport {
    plan: PlanSnapshot,
    apply: ApplySnapshot,
}

fn snapshot_plan(plan: &InstallPlan) -> PlanSnapshot {
    PlanSnapshot {
        blocked: plan.is_blocked(),
        cmx_present: plan.cmx_present,
        scope: plan.scope.label().to_string(),
        source_checksum: plan.source_checksum.clone(),
        targets: plan
            .targets
            .iter()
            .map(|target| PlanTargetSnapshot {
                platform: target.platform.to_string(),
                dest_dir: normalized_path_string(&target.dest_dir),
                action: snapshot_action(&target.action),
                cmx_managed: target.cmx_managed,
                named_platforms: platform_names(&target.named_platforms),
            })
            .collect(),
    }
}

fn snapshot_report(report: &Report) -> ReportSnapshot {
    ReportSnapshot {
        tool_name: report.tool.name.clone(),
        scope: report.scope.label().to_string(),
        source_registered: report.source_registered,
        targets: report
            .targets
            .iter()
            .map(|target| ReportTargetSnapshot {
                platform: target.platform.to_string(),
                dest_dir: normalized_path_string(&target.dest_dir),
                action: snapshot_action(&target.action),
                files_written: target.files_written,
                installed_checksum: target.installed_checksum.clone(),
                discarded_paths: target
                    .discarded_paths
                    .iter()
                    .map(|path| normalized_path_string(path))
                    .collect(),
                named_platforms: platform_names(&target.named_platforms),
            })
            .collect(),
    }
}

struct InstallE2eFixture<'a> {
    name: &'a str,
    description: &'a str,
    tool_version: &'a str,
    force: bool,
    setup: fn(&TestContext, &BundledSkill) -> Result<()>,
}

fn setup_fresh_install(test: &TestContext, _skill: &BundledSkill) -> Result<()> {
    let _ = snapshot_locks(test, InstallScope::Global)?;
    Ok(())
}

fn setup_skip_identical(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    let checksum = write_bundle_version(test, InstallScope::Global, skill, FIXTURE_VERSION)?;
    save_bundled_lock(test, InstallScope::Global, Some(FIXTURE_VERSION), &checksum)
}

fn setup_drifted_skip(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    let checksum = bundled_checksum(skill, FIXTURE_VERSION);
    save_bundled_lock(test, InstallScope::Global, Some(FIXTURE_VERSION), &checksum)?;
    let _ = write_drifted_bundle_version(test, InstallScope::Global, skill, FIXTURE_VERSION)?;
    Ok(())
}

fn setup_update_from_older(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    let checksum = write_bundle_version(test, InstallScope::Global, skill, "1.0.0")?;
    save_bundled_lock(test, InstallScope::Global, Some("1.0.0"), &checksum)
}

fn setup_refuse_newer(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    let checksum = write_bundle_version(test, InstallScope::Global, skill, "9.0.0")?;
    save_bundled_lock(test, InstallScope::Global, Some("9.0.0"), &checksum)
}

fn setup_untracked_newer(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    write_bundle_version(test, InstallScope::Global, skill, "9.0.0").map(|_| ())
}

fn setup_untracked_older(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    write_bundle_version(test, InstallScope::Global, skill, "1.0.0").map(|_| ())
}

fn setup_untracked_unversioned(test: &TestContext, _skill: &BundledSkill) -> Result<()> {
    let files = [SkillFile::text(
        "SKILL.md",
        "---\nname: fixture-tool\n---\n# Hand-installed\n",
    )];
    let dest = skill_dest(&test.paths, InstallScope::Global);
    Ok(skill_fs::write_skill_files(&dest, &files, &test.fs)?)
}

fn setup_stale_lock_newer_file(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    let checksum = bundled_checksum(skill, "1.0.0");
    save_bundled_lock(test, InstallScope::Global, Some("1.0.0"), &checksum)?;
    setup_untracked_newer(test, skill)
}

/// Codex and Pi share `.agents/skills`. Codex has an entry for the edited copy;
/// Pi is in use, but has no entry for it.
fn setup_shared_dir_drifted(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    let mut files = reconciled_files(skill, FIXTURE_VERSION);
    let entry = bundled_lock_entry(Some(FIXTURE_VERSION), &skill_fs::checksum_bundled(&files));
    let edited = files
        .iter_mut()
        .find(|file| file.rel_path == Path::new("scripts/tool.py"))
        .context("bundle contains scripts/tool.py")?;
    edited.bytes = b"print('drifted local edit')\n".to_vec();

    let codex = test.paths.with_platform(Platform::Codex);
    let dest = codex.require_install_dir(ArtifactKind::Skill, InstallScope::Global)?;
    skill_fs::write_skill_files(&dest.join(FIXTURE_TOOL_NAME), &files, &test.fs)?;
    for (paths, name) in [
        (codex, FIXTURE_TOOL_NAME),
        (test.paths.with_platform(Platform::Pi), "other-tool"),
    ] {
        let lock = LockFile {
            version: 1,
            packages: BTreeMap::from([(name.to_string(), entry.clone())]),
        };
        lockfile::save(&lock, InstallScope::Global, &test.fs, &paths)?;
    }
    Ok(())
}

fn run_install_e2e_case(
    root: &Path,
    fixture: &InstallE2eFixture<'_>,
    fs: &dyn Filesystem,
) -> Result<InstallE2eCase> {
    let test = TestContext::at(fixed_time());
    let skill = bundle();

    (fixture.setup)(&test, &skill)?;

    let pre_tree = snapshot_tree(&test, InstallScope::Global);
    let pre_locks = snapshot_locks(&test, InstallScope::Global)?;

    let case_dir = root.join(fixture.name);
    write_tree_snapshot(&case_dir.join("bundle"), &bundle_snapshot(&skill), fs)?;
    write_tree_snapshot(&case_dir.join("pre").join("tree"), &pre_tree, fs)?;
    write_lock_snapshot(&case_dir.join("pre").join("locks"), &pre_locks, fs)?;

    let installer = installer(fixture.tool_version);
    let plan = installer.plan(&skill, Scope::Global, fixture.force, &test.ctx())?;
    let plan_snapshot = snapshot_plan(&plan);

    let apply = match installer.apply(&skill, &plan, &test.ctx()) {
        Ok(report) => ApplySnapshot {
            status: "applied".to_string(),
            error: None,
            report: Some(snapshot_report(&report)),
        },
        Err(error) => ApplySnapshot {
            status: "blocked".to_string(),
            error: Some(error.to_string()),
            report: None,
        },
    };

    let expected_tree = snapshot_tree(&test, InstallScope::Global);
    let expected_locks = snapshot_locks(&test, InstallScope::Global)?;

    write_tree_snapshot(&case_dir.join("expected").join("tree"), &expected_tree, fs)?;
    write_lock_snapshot(&case_dir.join("expected").join("locks"), &expected_locks, fs)?;
    write_json(
        &case_dir.join("expected").join("report.json"),
        &InstallE2eReport {
            plan: plan_snapshot,
            apply,
        },
        fs,
    )?;

    Ok(InstallE2eCase {
        name: fixture.name.to_string(),
        description: fixture.description.to_string(),
        input: InstallE2eInput {
            tool_name: FIXTURE_TOOL_NAME.to_string(),
            tool_version: fixture.tool_version.to_string(),
            scope: InstallScope::Global.label().to_string(),
            force: fixture.force,
            bundle_dir: format!("{}/bundle", fixture.name),
            pre_tree_dir: format!("{}/pre/tree", fixture.name),
            pre_locks_dir: format!("{}/pre/locks", fixture.name),
        },
        expected: InstallE2eExpectedPaths {
            tree_dir: format!("{}/expected/tree", fixture.name),
            locks_dir: format!("{}/expected/locks", fixture.name),
            report_path: format!("{}/expected/report.json", fixture.name),
        },
    })
}

fn bundle_snapshot(skill: &BundledSkill) -> BTreeMap<PathBuf, Vec<u8>> {
    skill
        .files
        .iter()
        .map(|file| (file.rel_path.clone(), file.bytes.clone()))
        .collect()
}

fn install_e2e_fixtures() -> Vec<InstallE2eFixture<'static>> {
    vec![
        InstallE2eFixture {
            name: "fresh-install",
            description: "Fresh unmanaged install onto a machine with no existing locks.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_fresh_install,
        },
        InstallE2eFixture {
            name: "skip-identical",
            description: "Tracked current install with matching bytes skips cleanly.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_skip_identical,
        },
        InstallE2eFixture {
            name: "drifted-skip",
            description: "Tracked current install with local edits preserves those edits when force is false.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_drifted_skip,
        },
        InstallE2eFixture {
            name: "update-from-older",
            description: "Tracked older install updates to the bundled version.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_update_from_older,
        },
        InstallE2eFixture {
            name: "refuse-newer",
            description: "Tracked newer install blocks the plan without force.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_refuse_newer,
        },
        InstallE2eFixture {
            name: "force-downgrade",
            description: "Tracked newer install downgrades when force is true.",
            tool_version: FIXTURE_VERSION,
            force: true,
            setup: setup_refuse_newer,
        },
        InstallE2eFixture {
            name: "untracked-newer-refuse",
            description: "An untracked copy that declares a newer version blocks the plan and is left as it was.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_untracked_newer,
        },
        InstallE2eFixture {
            name: "untracked-newer-force-downgrade",
            description: "An untracked copy that declares a newer version is replaced when force is true.",
            tool_version: FIXTURE_VERSION,
            force: true,
            setup: setup_untracked_newer,
        },
        InstallE2eFixture {
            name: "untracked-older-install",
            description: "An untracked copy that declares an older version is installed over without force.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_untracked_older,
        },
        InstallE2eFixture {
            name: "untracked-unversioned-install",
            description: "An untracked copy that declares no version is installed over without force.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_untracked_unversioned,
        },
        InstallE2eFixture {
            name: "stale-lock-newer-file-refuse",
            description: "The lock names an older version but the installed file declares a newer one than the bundle.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_stale_lock_newer_file,
        },
        InstallE2eFixture {
            name: "shared-dir-drifted-skip",
            description: "Local edits to a directory that two platforms share are kept when only one of them has a lock entry.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_shared_dir_drifted,
        },
        InstallE2eFixture {
            name: "shared-dir-drifted-force",
            description: "Force replaces local edits to a shared directory and both platforms report what was discarded.",
            tool_version: FIXTURE_VERSION,
            force: true,
            setup: setup_shared_dir_drifted,
        },
    ]
}

pub(super) fn generate(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;

    let mut cases = Vec::new();
    for fixture in &install_e2e_fixtures() {
        cases.push(run_install_e2e_case(out, fixture, fs)?);
    }

    let manifest = InstallE2eManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}
