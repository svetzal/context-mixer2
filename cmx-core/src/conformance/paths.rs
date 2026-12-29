//! Paths fixtures: the install directory and lock file of each platform, kind and scope.

use anyhow::{Context, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};

use super::output::{normalized_path_string, write_json};
use crate::gateway::Filesystem;
use crate::platform::Platform;
use crate::types::{ArtifactKind, InstallScope};

#[derive(Serialize)]
struct PathsManifest {
    schema_version: u32,
    cases: Vec<PathCase>,
}

#[derive(Serialize)]
struct PathCase {
    name: String,
    input: PathInput,
    expected: PathExpected,
}

#[derive(Serialize)]
pub(super) struct PathInput {
    pub(super) platform: String,
    pub(super) kind: String,
    pub(super) scope: String,
}

#[derive(Serialize)]
struct PathExpected {
    subpath: String,
    lockname: String,
}

pub(super) fn generate(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;

    let mut cases = Vec::new();
    for scope in InstallScope::ALL {
        for platform in Platform::ALL {
            let paths = crate::paths::ConfigPaths::for_test_with_platform(
                PathBuf::from("/home/testuser"),
                PathBuf::from("/home/testuser/.config/context-mixer"),
                platform,
            );
            let subpath = platform
                .install_subpath(ArtifactKind::Skill, scope)
                .expect("every platform supports skills");
            let lockname = paths
                .lock_path(scope)
                .file_name()
                .context("lock path has file name")?
                .to_string_lossy()
                .to_string();

            cases.push(PathCase {
                name: format!("{}-{}", platform, scope.label()),
                input: PathInput {
                    platform: platform.to_string(),
                    kind: "skill".to_string(),
                    scope: scope.label().to_string(),
                },
                expected: PathExpected {
                    subpath: normalized_path_string(&subpath),
                    lockname,
                },
            });
        }
    }

    let manifest = PathsManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}
