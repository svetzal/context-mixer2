//! Applying the plan of a bundled artifact: the checks, and the order of the writes
//! that lets a failure at any step change nothing (see `cmx-core/SPEC.md` §9).
//! Shared by the skill and agent installers, which each install their own kind.

use std::path::Path;

use crate::bundled_source;
use crate::context::AppContext;
use crate::error::{CmxError, Result};
use crate::lockfile::LockRollback;
use crate::platform::Platform;
use crate::replace::Replacements;
use crate::types::{ArtifactKind, InstallScope};

/// What the workflow needs to know of a plan, whichever kind it installs.
pub(crate) struct BundledApply<'a> {
    pub(crate) kind: ArtifactKind,
    pub(crate) artifact: &'a str,
    pub(crate) scope: InstallScope,
    /// Whether the version guard refused a target.
    pub(crate) blocked: bool,
    /// Checksum of the bundle when the plan was made.
    pub(crate) planned_checksum: &'a str,
    /// Checksum of the bundle that was given to `apply`.
    pub(crate) current_checksum: &'a str,
    /// Every platform whose lock file `install` can change.
    pub(crate) platforms: Vec<Platform>,
}

impl BundledApply<'_> {
    /// Check the plan, `install` the copies with their lock entries, and register the
    /// bundled source, whose home copy `write_home` writes.
    ///
    /// `install` gets the time to record. Returns its result, and whether the source
    /// was registered.
    pub(crate) fn run<T>(
        self,
        ctx: &AppContext<'_>,
        install: impl FnOnce(&mut Replacements<'_>, &str) -> Result<T>,
        write_home: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<(T, bool)> {
        if self.blocked {
            return Err(CmxError::VersionGuard {
                tool: self.artifact.to_string(),
            });
        }
        if self.current_checksum != self.planned_checksum {
            return Err(CmxError::Drift {
                tool: self.artifact.to_string(),
            });
        }

        let applied_at = crate::timestamp::to_rfc3339(ctx.clock.now());
        // Both guards undo their part if any later step fails.
        let locks = LockRollback::capture(self.scope, self.platforms, ctx.fs, ctx.paths);
        let mut copies = Replacements::new(ctx.fs);
        let installed = install(&mut copies, &applied_at)?;
        let source_registered = bundled_source::register(
            self.kind,
            self.artifact,
            &applied_at,
            &mut copies,
            ctx,
            write_home,
        )?;
        locks.keep();
        copies.commit();
        Ok((installed, source_registered))
    }
}
