//! The tool and bundled skill the fixtures install, and the installed states they start from.

use anyhow::{Context, Result};
use jiff::Timestamp;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::platform::Platform;
use crate::skill_fs::{self, SkillFile};
use crate::skill_install::{BundledSkill, SkillInstaller, ToolIdentity};
use crate::test_support::TestContext;
use crate::types::{ArtifactKind, InstallScope, LockEntry, LockFile, LockSource};
use crate::{frontmatter, lockfile};

pub(super) const FIXTURE_TOOL_NAME: &str = "fixture-tool";
pub(super) const FIXTURE_VERSION: &str = "2.4.6";

pub(super) fn fixed_time() -> Timestamp {
    "2026-07-05T12:00:00Z".parse().expect("fixed conformance timestamp is valid")
}

fn fixed_timestamp() -> String {
    crate::timestamp::to_rfc3339(fixed_time())
}

pub(super) fn bundle() -> BundledSkill {
    BundledSkill::from_files(vec![
        SkillFile::text(
            "SKILL.md",
            "---\nname: fixture-tool\ndescription: Fixture skill\nmetadata:\n  author: Fixture Bot\n---\n# Fixture skill\n",
        ),
        SkillFile::text("scripts/tool.py", "print('fixture tool')\n"),
    ])
}

fn tool_identity(version: &str) -> ToolIdentity {
    ToolIdentity::new(FIXTURE_TOOL_NAME, version)
}

pub(super) fn installer(version: &str) -> SkillInstaller {
    SkillInstaller::new(tool_identity(version))
}

pub(super) fn reconciled_files(skill: &BundledSkill, version: &str) -> Vec<SkillFile> {
    frontmatter::reconcile_skill_version(&skill.files, version)
}

pub(super) fn bundled_checksum(skill: &BundledSkill, version: &str) -> String {
    skill_fs::checksum_bundled(&reconciled_files(skill, version))
}

pub(super) fn skill_dest(paths: &crate::paths::ConfigPaths, scope: InstallScope) -> PathBuf {
    paths
        .with_platform(Platform::Claude)
        .require_install_dir(ArtifactKind::Skill, scope)
        .expect("claude supports skill installs")
        .join(FIXTURE_TOOL_NAME)
}

pub(super) fn bundled_lock_entry(version: Option<&str>, checksum: &str) -> LockEntry {
    LockEntry {
        artifact_type: ArtifactKind::Skill,
        version: version.map(str::to_string),
        installed_at: fixed_timestamp(),
        source: LockSource {
            repo: format!("bundled:{FIXTURE_TOOL_NAME}"),
            path: format!("skills/{FIXTURE_TOOL_NAME}"),
        },
        source_checksum: checksum.to_string(),
        installed_checksum: checksum.to_string(),
    }
}

pub(super) fn save_bundled_lock(
    test: &TestContext,
    scope: InstallScope,
    version: Option<&str>,
    checksum: &str,
) -> Result<()> {
    let mut packages = BTreeMap::new();
    packages.insert(FIXTURE_TOOL_NAME.to_string(), bundled_lock_entry(version, checksum));
    let lock = LockFile {
        version: 1,
        packages,
    };
    let paths = test.paths.with_platform(Platform::Claude);
    Ok(lockfile::save(&lock, scope, &test.fs, &paths)?)
}

pub(super) fn write_bundle_version(
    test: &TestContext,
    scope: InstallScope,
    skill: &BundledSkill,
    version: &str,
) -> Result<String> {
    let files = reconciled_files(skill, version);
    let checksum = skill_fs::checksum_bundled(&files);
    skill_fs::write_skill_files(&skill_dest(&test.paths, scope), &files, &test.fs)?;
    Ok(checksum)
}

pub(super) fn write_drifted_bundle_version(
    test: &TestContext,
    scope: InstallScope,
    skill: &BundledSkill,
    version: &str,
) -> Result<String> {
    let mut files = reconciled_files(skill, version);
    let checksum = skill_fs::checksum_bundled(&files);
    let drifted = files
        .iter_mut()
        .find(|file| file.rel_path == Path::new("scripts/tool.py"))
        .context("bundle contains scripts/tool.py")?;
    drifted.bytes = b"print('drifted local edit')\n".to_vec();
    skill_fs::write_skill_files(&skill_dest(&test.paths, scope), &files, &test.fs)?;
    Ok(checksum)
}
