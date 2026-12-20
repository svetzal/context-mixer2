//! The version an installed copy declares about itself, and the guard on it.
//!
//! A lock entry can be missing, or older than the copy it describes: another
//! installer wrote the copy, or a teammate updated a committed project skill. So
//! the installers also read the file (see `cmx-core/SPEC.md` §7.1).

use std::path::Path;

use semver::Version;

use crate::agent::{self, frontmatter_lines, nested_lines, scalar};
use crate::frontmatter::split_frontmatter_spans;
use crate::gateway::Filesystem;
use crate::skill_install::TargetAction;

/// Read `metadata.version`, or else a top-level `version`, from the frontmatter
/// of a `SKILL.md`, a Markdown agent, or a generated Codex agent.
pub(crate) fn read(document: &str) -> Option<String> {
    let inner = match split_frontmatter_spans(document) {
        Some(spans) => spans.inner.to_string(),
        None => agent::preserved_frontmatter(document)?,
    };
    let lines = frontmatter_lines(&inner);
    let version_in = |lines: &[&str]| scalar(lines, "version").filter(|v| !v.is_empty());
    version_in(&nested_lines(&lines, "metadata")).or_else(|| version_in(&lines))
}

/// The action for an installed file that declares a version newer than both the
/// bundle and the lock entry. `None` leaves the decision to the lock entry.
///
/// A file that cannot be read, or whose version cannot be compared, gives `None`.
pub(crate) fn guard(
    installed_file: &Path,
    locked: Option<&str>,
    bundled: &str,
    force: bool,
    fs: &dyn Filesystem,
) -> Option<TargetAction> {
    let document = fs.read_to_string(installed_file).ok()?;
    let declared = read(&document).filter(|declared| is_newest(declared, locked, bundled))?;
    Some(if force {
        TargetAction::Downgrade { from: declared }
    } else {
        TargetAction::RefuseNewer {
            installed: declared,
        }
    })
}

/// Whether `declared` is newer than `bundled` and than `locked`, by semver
/// precedence. A `locked` version that is not semver counts as older.
fn is_newest(declared: &str, locked: Option<&str>, bundled: &str) -> bool {
    let (Ok(declared), Ok(bundled)) = (Version::parse(declared), Version::parse(bundled)) else {
        return false;
    };
    let newer_than = |other: &Version| declared.cmp_precedence(other).is_gt();
    newer_than(&bundled)
        && locked
            .and_then(|locked| Version::parse(locked).ok())
            .is_none_or(|locked| newer_than(&locked))
}
