//! The cmx source that stands for an artifact a tool bundles: its name, the lock
//! entry that refers to it, and its registration, which writes the home copy and the
//! entry in `sources.json` (see `cmx-core/SPEC.md` §8.2).

use std::path::{Path, PathBuf};

use crate::config;
use crate::context::AppContext;
use crate::error::Result;
use crate::replace::{Existing, Replacements};
use crate::types::{ArtifactKind, LockEntry, LockSource, SourceEntry, SourceType};

/// The source name of the bundled artifact `artifact`.
pub(crate) fn name(artifact: &str) -> String {
    format!("bundled:{artifact}")
}

/// Where the artifact is in its source, and so below the artifact home.
fn relative_path(kind: ArtifactKind, artifact: &str) -> String {
    match kind {
        ArtifactKind::Agent => format!("agents/{artifact}.md"),
        ArtifactKind::Skill => format!("skills/{artifact}"),
    }
}

/// The lock entry of an installed copy of a bundled artifact.
pub(crate) fn lock_entry(
    kind: ArtifactKind,
    artifact: &str,
    version: &str,
    source_checksum: &str,
    installed_checksum: &str,
    installed_at: &str,
) -> LockEntry {
    LockEntry::new(
        kind,
        Some(version.to_string()),
        LockSource::new(name(artifact), relative_path(kind, artifact)),
        source_checksum.to_string(),
        installed_checksum.to_string(),
        installed_at.to_string(),
    )
}

/// The `sources.json` entry for a bundled artifact whose home copy is at `path`.
fn entry(path: PathBuf, registered_at: &str) -> SourceEntry {
    SourceEntry {
        source_type: SourceType::Local,
        path: Some(path),
        url: None,
        local_clone: None,
        branch: None,
        last_updated: Some(registered_at.to_string()),
    }
}

/// Write the home copy with `write` and point the source entry at it, when cmx
/// manages this machine now. Returns whether it did.
///
/// The entry is always written, because the artifact home can have moved since the
/// last time.
pub(crate) fn register(
    kind: ArtifactKind,
    artifact: &str,
    registered_at: &str,
    copies: &mut Replacements<'_>,
    ctx: &AppContext<'_>,
    write: impl FnOnce(&Path) -> Result<()>,
) -> Result<bool> {
    if config::managed_platforms(ctx.fs, ctx.paths)?.is_none() {
        return Ok(false);
    }
    let home = config::resolve_artifact_home(&config::load_config(ctx.fs, ctx.paths)?, ctx.paths);
    let home_copy = home.join(relative_path(kind, artifact));
    copies.replace(&home_copy, Existing::Keep, write)?;
    config::mutate_sources(ctx.fs, ctx.paths, |sources| -> Result<()> {
        sources.sources.insert(name(artifact), entry(home_copy, registered_at));
        Ok(())
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_has_the_bundled_prefix() {
        assert_eq!(name("mytool"), "bundled:mytool");
    }

    #[test]
    fn entry_is_a_local_source_at_the_home_copy() {
        let entry = entry(PathBuf::from("/home/skills/mytool"), "2024-01-01T00:00:00+00:00");
        assert_eq!(
            serde_json::to_value(&entry).unwrap(),
            serde_json::json!({
                "type": "local",
                "path": "/home/skills/mytool",
                "last_updated": "2024-01-01T00:00:00+00:00",
            })
        );
    }

    #[test]
    fn lock_entry_names_the_bundled_source_and_the_path_in_it() {
        for (kind, path) in [
            (ArtifactKind::Agent, "agents/cmx.md"),
            (ArtifactKind::Skill, "skills/cmx"),
        ] {
            let entry = lock_entry(kind, "cmx", "1.2.3", "sha256:a", "sha256:b", "now");
            assert_eq!(
                entry.source.repo, "bundled:cmx",
                "repo must be 'bundled:<name>' — a typo here breaks lockfile round-trips"
            );
            assert_eq!(entry.source.path, path);
        }
    }

    #[test]
    fn lock_entry_records_the_version_and_each_checksum() {
        let entry =
            lock_entry(ArtifactKind::Agent, "cmx", "1.0.0", "sha256:source", "sha256:toml", "now");
        assert_eq!(entry.artifact_type, ArtifactKind::Agent);
        assert_eq!(entry.version.as_deref(), Some("1.0.0"));
        assert_eq!(entry.source_checksum, "sha256:source");
        assert_eq!(entry.installed_checksum, "sha256:toml");
        assert_eq!(entry.installed_at, "now");
    }
}
