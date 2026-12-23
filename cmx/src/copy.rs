//! File copy helpers used by install.

use crate::error::{CliError, Result};
use std::path::Path;

use crate::context::AppContext;
use crate::gateway::Filesystem;
use crate::types::ArtifactKind;

/// Copy an artifact verbatim from `source` to exactly `dest`: one file for an
/// agent, the directory tree for a skill.
///
/// Like [`copy_artifact`], this is the write step of a
/// [`Replacements::replace`](crate::replace::Replacements::replace): `dest` is
/// the staging path, never an installed copy.
pub(crate) fn copy_verbatim(
    kind: ArtifactKind,
    source: &Path,
    dest: &Path,
    fs: &dyn Filesystem,
) -> Result<()> {
    match kind {
        ArtifactKind::Agent => Ok(fs.copy_file(source, dest)?),
        ArtifactKind::Skill => copy_dir_recursive_with(source, dest, fs),
    }
}

/// Write an artifact to exactly `dest` in the form the active platform installs.
///
/// Most artifacts are copied verbatim. Codex agents are the exception: the
/// source markdown is transformed into a codex subagent TOML document (see
/// [`crate::codex_agent`]). A skill must end up with a `SKILL.md`.
pub(crate) fn copy_artifact(
    source: &Path,
    dest: &Path,
    kind: ArtifactKind,
    artifact_name: &str,
    ctx: &AppContext<'_>,
) -> Result<()> {
    if kind == ArtifactKind::Agent && ctx.paths.platform.transforms_agent_to_toml() {
        let markdown = ctx.fs.read_to_string(source)?;
        let toml = crate::codex_agent::markdown_to_codex_toml(&markdown, artifact_name);
        return Ok(ctx.fs.write(dest, &toml)?);
    }

    copy_verbatim(kind, source, dest, ctx.fs)?;

    if kind == ArtifactKind::Skill && !ctx.fs.exists(&dest.join("SKILL.md")) {
        return Err(CliError::MissingSkillMdOnInstall {
            name: artifact_name.to_string(),
        });
    }
    Ok(())
}

/// The checksum the installed copy will have once [`copy_artifact`] writes
/// `artifact_path` for the active platform: the source's own checksum, except
/// for an agent the platform transforms to Codex TOML, whose installed bytes
/// are that projection.
pub(crate) fn installed_checksum_for(
    artifact_path: &Path,
    kind: ArtifactKind,
    artifact_name: &str,
    source_checksum: &str,
    ctx: &AppContext<'_>,
) -> Result<String> {
    if kind == ArtifactKind::Agent && ctx.paths.platform.transforms_agent_to_toml() {
        let markdown = ctx.fs.read_to_string(artifact_path)?;
        let toml = crate::codex_agent::markdown_to_codex_toml(&markdown, artifact_name);
        return Ok(crate::checksum::checksum_bytes(toml.as_bytes()));
    }
    Ok(source_checksum.to_string())
}

pub(crate) fn copy_dir_recursive_with(src: &Path, dest: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(dest)?;

    for entry in fs.read_dir(src)? {
        // Skip transient/generated content (node_modules, __pycache__, …) so the
        // canonical home and projected installs don't accumulate vendored deps or
        // build artifacts. Mirrors the checksum collector's ignore set, keeping a
        // copied skill identical to its checksummed identity.
        if crate::fs_util::is_transient(&entry.file_name) {
            continue;
        }

        let dest_path = dest.join(&entry.file_name);

        if entry.is_dir {
            copy_dir_recursive_with(&entry.path, &dest_path, fs)?;
        } else {
            fs.copy_file(&entry.path, &dest_path)?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::fakes::FakeFilesystem;
    use crate::test_support::{TestContext, add_skill, skill_content};
    use cmx_core::error::CmxError;

    #[test]
    fn copy_dir_recursive_with_copies_flat_directory() {
        let fs = FakeFilesystem::new();
        fs.add_file("/src/alpha.md", "# alpha");
        fs.add_file("/src/beta.md", "# beta");

        copy_dir_recursive_with(Path::new("/src"), Path::new("/dest"), &fs).unwrap();

        assert!(fs.file_exists(Path::new("/dest/alpha.md")));
        assert!(fs.file_exists(Path::new("/dest/beta.md")));
    }

    #[test]
    fn copy_dir_recursive_with_copies_nested_directories() {
        let fs = FakeFilesystem::new();
        fs.add_file("/src/SKILL.md", skill_content(""));
        fs.add_file("/src/subdir/tool.py", "code");

        copy_dir_recursive_with(Path::new("/src"), Path::new("/dest"), &fs).unwrap();

        assert!(fs.file_exists(Path::new("/dest/SKILL.md")));
        assert!(fs.file_exists(Path::new("/dest/subdir/tool.py")));
    }

    #[test]
    fn copy_dir_recursive_with_skips_transient_content() {
        let fs = FakeFilesystem::new();
        fs.add_file("/src/SKILL.md", skill_content(""));
        fs.add_file("/src/scripts/tool.mjs", "code");
        fs.add_file("/src/scripts/package.json", "{}");
        fs.add_file("/src/scripts/node_modules/dep/index.js", "vendored");
        fs.add_file("/src/scripts/__pycache__/tool.cpython-312.pyc", "bytecode");

        copy_dir_recursive_with(Path::new("/src"), Path::new("/dest"), &fs).unwrap();

        // Authored content is copied.
        assert!(fs.file_exists(Path::new("/dest/SKILL.md")));
        assert!(fs.file_exists(Path::new("/dest/scripts/tool.mjs")));
        assert!(fs.file_exists(Path::new("/dest/scripts/package.json")));
        // Transient content is not.
        assert!(
            !fs.file_exists(Path::new("/dest/scripts/node_modules/dep/index.js")),
            "node_modules must not be copied"
        );
        assert!(
            !fs.file_exists(Path::new("/dest/scripts/__pycache__/tool.cpython-312.pyc")),
            "__pycache__ must not be copied"
        );
    }

    #[test]
    fn copy_dir_recursive_with_fails_on_unreadable_source() {
        let fs = FakeFilesystem::new();
        let err = copy_dir_recursive_with(Path::new("/nonexistent"), Path::new("/dest"), &fs)
            .unwrap_err();
        assert!(
            matches!(
                &err,
                CliError::Core(CmxError::Io { path, source, .. })
                    if path == Path::new("/nonexistent")
                        && source.kind() == std::io::ErrorKind::NotFound
            ),
            "expected the missing source directory to be named, got {err:?}"
        );
    }

    #[test]
    fn copy_artifact_skill_with_skill_md_succeeds() {
        let t = TestContext::new();

        add_skill(&t.fs, "/source", "my-skill", "A skill");
        t.fs.add_file("/source/my-skill/tool.py", "code");

        let ctx = t.ctx();
        let result = copy_artifact(
            Path::new("/source/my-skill"),
            Path::new("/dest/my-skill"),
            ArtifactKind::Skill,
            "my-skill",
            &ctx,
        );

        assert!(result.is_ok(), "expected ok, got: {:?}", result.err());
        assert!(t.fs.file_exists(Path::new("/dest/my-skill/SKILL.md")));
    }

    #[test]
    fn copy_artifact_rejects_a_skill_without_skill_md() {
        let t = TestContext::new();

        t.fs.add_file("/source/my-skill/tool.py", "code");

        let ctx = t.ctx();
        let result = copy_artifact(
            Path::new("/source/my-skill"),
            Path::new("/dest/my-skill"),
            ArtifactKind::Skill,
            "my-skill",
            &ctx,
        );

        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(msg.contains("missing SKILL.md"), "unexpected: {msg}");
    }

    #[test]
    fn copy_artifact_agent_does_not_require_skill_md() {
        let t = TestContext::new();

        t.fs.add_file(
            "/source/agents/my-agent.md",
            "---\nname: my-agent\ndescription: An agent\n---\n",
        );
        t.fs.add_dir("/dest/agents");

        let ctx = t.ctx();
        let result = copy_artifact(
            Path::new("/source/agents/my-agent.md"),
            Path::new("/dest/agents/my-agent.md"),
            ArtifactKind::Agent,
            "my-agent",
            &ctx,
        );

        assert!(result.is_ok(), "agent copy should succeed without SKILL.md: {:?}", result.err());
        assert!(t.fs.file_exists(Path::new("/dest/agents/my-agent.md")));
    }

    /// Copy `source` for `kind` with the context's platform and check that
    /// `installed_checksum_for` predicted the checksum of what landed.
    fn assert_prediction_matches_copy(t: &TestContext, source: &Path, kind: ArtifactKind) {
        let ctx = t.ctx();
        let source_cs = crate::checksum::checksum_artifact(source, kind, &t.fs).unwrap();
        let predicted = installed_checksum_for(source, kind, "my-art", &source_cs, &ctx).unwrap();
        let dest = Path::new("/dest/my-art");
        t.fs.add_dir("/dest");
        copy_artifact(source, dest, kind, "my-art", &ctx).unwrap();
        let actual = crate::checksum::checksum_artifact(dest, kind, &t.fs).unwrap();
        assert_eq!(predicted, actual);
    }

    #[test]
    fn installed_checksum_for_a_skill_is_the_source_checksum() {
        let t = TestContext::new();
        add_skill(&t.fs, "/source", "my-art", "A skill");
        t.fs.add_file("/source/my-art/node_modules/dep/index.js", "transient");
        assert_prediction_matches_copy(&t, Path::new("/source/my-art"), ArtifactKind::Skill);
    }

    #[test]
    fn installed_checksum_for_a_codex_agent_is_the_toml_projection() {
        let t = TestContext::for_platform(crate::platform::Platform::Codex);
        t.fs.add_file(
            "/source/agents/my-art.md",
            "---\nname: my-art\ndescription: An agent\n---\nBody\n",
        );
        assert_prediction_matches_copy(
            &t,
            Path::new("/source/agents/my-art.md"),
            ArtifactKind::Agent,
        );
    }
}
