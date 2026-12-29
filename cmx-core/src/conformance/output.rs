//! Writes fixture files, and puts paths and platforms in the form the fixtures use.

use anyhow::Result;
use serde::Serialize;
use std::path::Path;

use crate::gateway::Filesystem;
use crate::platform::Platform;

pub(super) fn recreate_dir(path: &Path, fs: &dyn Filesystem) -> Result<()> {
    if fs.exists(path) {
        fs.remove_dir_all(path)?;
    }
    fs.create_dir_all(path)?;
    Ok(())
}

pub(super) fn write_bytes(path: &Path, bytes: &[u8], fs: &dyn Filesystem) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs.create_dir_all(parent)?;
    }
    fs.write_bytes(path, bytes)?;
    Ok(())
}

pub(super) fn write_json<T>(path: &Path, value: &T, fs: &dyn Filesystem) -> Result<()>
where
    T: Serialize,
{
    let bytes = serde_json::to_vec_pretty(value)?;
    write_bytes(path, &bytes, fs)
}

pub(super) fn normalized_path_string(path: &Path) -> String {
    use std::path::Component;
    // Join the *non-root* components with `/`, re-adding a single leading slash
    // for absolute paths. Joining every component (including `Component::RootDir`,
    // which stringifies to `/`) would emit a doubled leading slash — `//home/...`
    // — for absolute dest_dirs.
    let mut absolute = false;
    let parts: Vec<String> = path
        .components()
        .filter_map(|component| match component {
            Component::RootDir => {
                absolute = true;
                None
            }
            other => Some(other.as_os_str().to_string_lossy().into_owned()),
        })
        .collect();
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

pub(super) fn platform_names(platforms: &[Platform]) -> Vec<String> {
    platforms.iter().map(ToString::to_string).collect()
}
