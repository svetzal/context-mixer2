//! Output formatting for `cmx agent install` / `cmx skill install`, a
//! submodule of `cmx/src/display/mod.rs`.

use std::fmt;

use crate::install::{
    BatchInstallResult, InstallFailure, InstallManyResult, InstallResult, UpdateResult,
};
use crate::platform::platforms_label;
use crate::types::format_version_prefix;

use super::util;
use super::util::write_discarded_paths;

impl fmt::Display for InstallResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_discarded_paths(f, &self.discarded_paths)?;
        let version_info = format_version_prefix(self.version.as_deref());
        writeln!(
            f,
            "Installed {}{version_info} ({}) for {} from '{}' -> {}",
            self.artifact_name,
            self.kind,
            platforms_label(&self.platforms),
            self.source_name,
            self.dest_dir.display()
        )
    }
}

impl fmt::Display for UpdateResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.updated.fmt(f)
    }
}

impl fmt::Display for BatchInstallResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.items.is_empty() && self.failed.is_empty() {
            if self.is_update {
                writeln!(f, "All tracked {}s are up to date.", self.kind)
            } else {
                writeln!(f, "All available {}s are already installed and up to date.", self.kind)
            }
        } else {
            util::write_each(f, &self.items)?;
            util::write_each(f, &self.failed)
        }
    }
}

impl fmt::Display for InstallFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            name,
            platforms,
            reason,
        } = self;
        if platforms.is_empty() {
            writeln!(f, "Failed: {name} — {reason}")
        } else {
            writeln!(f, "Failed: {name} for {} — {reason}", platforms_label(platforms))
        }
    }
}

impl fmt::Display for InstallManyResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        util::write_each(f, &self.installed)?;
        util::write_each(f, &self.failed)?;
        if self.installed.is_empty() && self.failed.is_empty() {
            writeln!(f, "No {}s given to install.", self.kind)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ArtifactKind;
    use std::path::PathBuf;

    fn only_failure(platforms: Vec<crate::platform::Platform>) -> InstallManyResult {
        InstallManyResult {
            kind: ArtifactKind::Skill,
            installed: Vec::new(),
            failed: vec![InstallFailure {
                name: "my-skill".to_string(),
                platforms,
                reason: "it broke".to_string(),
            }],
        }
    }

    #[test]
    fn a_failure_of_the_whole_name_gives_no_platforms() {
        assert_eq!(only_failure(Vec::new()).to_string(), "Failed: my-skill — it broke\n");
    }

    #[test]
    fn a_failure_on_some_platforms_names_them() {
        use crate::platform::Platform;
        assert_eq!(
            only_failure(vec![Platform::Claude, Platform::Cursor]).to_string(),
            "Failed: my-skill for claude, cursor — it broke\n"
        );
    }

    // --- Step 5: InstallResult and BatchInstallResult ---

    #[test]
    fn install_result_with_version_includes_version_prefix() {
        let r = InstallResult {
            artifact_name: "my-agent".to_string(),
            kind: ArtifactKind::Agent,
            source_name: "guidelines".to_string(),
            dest_dir: PathBuf::from("/home/user/.claude/agents"),
            version: Some("1.2.3".to_string()),
            platform: crate::platform::Platform::Claude,
            platforms: vec![crate::platform::Platform::Claude],
            discarded_paths: Vec::new(),
        };
        let out = r.to_string();
        assert!(out.contains("my-agent"));
        assert!(out.contains("v1.2.3"));
        assert!(out.contains("guidelines"));
    }

    #[test]
    fn batch_install_result_empty_update_up_to_date() {
        let r = BatchInstallResult {
            items: vec![],
            failed: Vec::new(),
            kind: ArtifactKind::Agent,
            is_update: true,
        };
        assert!(r.to_string().contains("up to date"));
    }

    #[test]
    fn batch_install_result_empty_install_already_installed() {
        let r = BatchInstallResult {
            items: vec![],
            failed: Vec::new(),
            kind: ArtifactKind::Agent,
            is_update: false,
        };
        assert!(r.to_string().contains("already installed"));
    }

    #[test]
    fn batch_install_result_with_items_delegates_to_install_result() {
        let r = BatchInstallResult {
            items: vec![InstallResult {
                artifact_name: "my-skill".to_string(),
                kind: ArtifactKind::Skill,
                source_name: "src".to_string(),
                dest_dir: PathBuf::from("/home/user/.claude/skills"),
                version: None,
                platform: crate::platform::Platform::Claude,
                platforms: vec![crate::platform::Platform::Claude],
                discarded_paths: Vec::new(),
            }],
            failed: Vec::new(),
            kind: ArtifactKind::Skill,
            is_update: false,
        };
        let out = r.to_string();
        assert!(out.contains("my-skill"));
        assert!(out.contains("src"));
    }

    fn refused(name: &str) -> InstallFailure {
        InstallFailure {
            name: name.to_string(),
            platforms: vec![crate::platform::Platform::Claude],
            reason: "it broke".to_string(),
        }
    }

    #[test]
    fn batch_install_result_with_only_a_failure_does_not_say_up_to_date() {
        for is_update in [false, true] {
            let r = BatchInstallResult {
                items: Vec::new(),
                failed: vec![refused("b")],
                kind: ArtifactKind::Skill,
                is_update,
            };
            assert_eq!(r.to_string(), "Failed: b for claude — it broke\n");
        }
    }

    #[test]
    fn batch_install_result_gives_the_installs_before_the_failures() {
        let r = BatchInstallResult {
            items: vec![InstallResult {
                artifact_name: "c".to_string(),
                kind: ArtifactKind::Skill,
                source_name: "src".to_string(),
                dest_dir: PathBuf::from("/skills"),
                version: None,
                platform: crate::platform::Platform::Claude,
                platforms: vec![crate::platform::Platform::Claude],
                discarded_paths: Vec::new(),
            }],
            failed: vec![refused("b")],
            kind: ArtifactKind::Skill,
            is_update: false,
        };
        assert_eq!(
            r.to_string(),
            "Installed c (skill) for claude from 'src' -> /skills\n\
             Failed: b for claude — it broke\n"
        );
    }
}
