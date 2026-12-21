//! Output formatting for `cmx skill sync`, a submodule of
//! `cmx/src/display/mod.rs`.

use std::fmt;

use crate::sync::SyncResult;

use super::util::{APPLY_HINT, change_counts, names_or, version_label, write_change_lines};

impl fmt::Display for SyncResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.external {
            writeln!(
                f,
                "Note: '{}' matches an external rule at one install location; reconciling its copies anyway.",
                self.name
            )?;
        }

        if self.already_synced {
            return writeln!(f, "'{}' is already in sync across its install locations.", self.name);
        }

        let winner = names_or(&self.winner_platforms, "the copy below");
        let winner_v = version_label(self.winner_version.as_deref());
        if !self.apply {
            writeln!(f, "Plan to reconcile '{}' from {winner} ({winner_v}):", self.name)?;
            writeln!(f, "  source: {}", self.winner_path.display())?;
            for target in &self.targets {
                let (modified, added, deleted) = change_counts(&target.file_changes);
                writeln!(
                    f,
                    "  {} -> {}  [{}]  ({} -> {})",
                    self.winner_path.display(),
                    target.artifact_path.display(),
                    names_or(&target.platforms, "no tool seen"),
                    version_label(target.from_version.as_deref()),
                    winner_v,
                )?;
                writeln!(f, "    files: {modified} modified, {added} added, {deleted} deleted")?;
                write_change_lines(f, &target.artifact_path, &target.file_changes)?;
            }
            return writeln!(f, "{APPLY_HINT}");
        }

        writeln!(
            f,
            "Reconciled '{}' from {winner} ({winner_v}); {} target{} changed.",
            self.name,
            self.targets.len(),
            crate::table::plural_s(self.targets.len())
        )?;
        writeln!(f, "  source: {}", self.winner_path.display())?;
        for target in &self.targets {
            writeln!(
                f,
                "  updated {} [{}]",
                target.artifact_path.display(),
                names_or(&target.platforms, "no tool seen"),
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::diff::{FileChange, FileStatus};
    use crate::platform::Platform;
    use crate::sync::{SyncResult, SyncTarget};
    use std::path::PathBuf;

    fn base_result() -> SyncResult {
        SyncResult {
            name: "my-skill".to_string(),
            apply: false,
            external: false,
            winner_platforms: vec![Platform::Claude],
            winner_path: PathBuf::from("/claude/my-skill"),
            winner_version: Some("2.0.0".to_string()),
            already_synced: false,
            targets: vec![SyncTarget {
                platforms: vec![Platform::Copilot],
                location: PathBuf::from("/copilot"),
                artifact_path: PathBuf::from("/copilot/my-skill"),
                from_version: Some("1.0.0".to_string()),
                file_changes: vec![
                    // Plan-oriented counts: `added` is what applying adds to
                    // the target, `removed` is what it takes away. Deliberately
                    // asymmetric so a re-inversion can't pass by symmetry.
                    FileChange {
                        path: "SKILL.md".to_string(),
                        status: FileStatus::Modified,
                        added: 6,
                        removed: 2,
                    },
                    FileChange {
                        path: "extra.md".to_string(),
                        status: FileStatus::OnlyInInstalled,
                        added: 0,
                        removed: 2,
                    },
                    FileChange {
                        path: "new.md".to_string(),
                        status: FileStatus::OnlyInSource,
                        added: 3,
                        removed: 0,
                    },
                ],
            }],
        }
    }

    #[test]
    fn already_synced_branch() {
        let r = SyncResult {
            already_synced: true,
            ..base_result()
        };
        let out = r.to_string();
        assert!(out.contains("is already in sync across its install locations"), "got: {out}");
    }

    #[test]
    fn external_note_branch() {
        let out = SyncResult {
            external: true,
            ..base_result()
        }
        .to_string();
        assert!(out.contains("matches an external rule"), "got: {out}");
    }

    #[test]
    fn plan_mode_ends_with_apply_hint() {
        let out = base_result().to_string();
        assert!(out.contains("Plan to reconcile"), "got: {out}");
        assert!(
            out.contains("/copilot/my-skill/SKILL.md  modified (+6 -2)"),
            "lists changed file with plan-oriented counts: {out}"
        );
        assert!(out.contains("files: 1 modified, 1 added, 1 deleted"), "got: {out}");
        assert!(out.contains("/copilot/my-skill/extra.md  deleted (-2)"), "got: {out}");
        assert!(out.contains("/copilot/my-skill/new.md  added (+3)"), "got: {out}");
        assert!(out.trim_end().ends_with("Re-run with --apply to make these changes."));
    }

    #[test]
    fn apply_mode_reports_changed_targets() {
        let out = SyncResult {
            apply: true,
            ..base_result()
        }
        .to_string();
        assert!(out.contains("Reconciled 'my-skill' from claude (2.0.0); 1 target changed."));
        assert!(out.contains("updated /copilot/my-skill [copilot]"), "got: {out}");
    }
}
