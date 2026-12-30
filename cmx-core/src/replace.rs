//! Putting an agent file or skill directory in place so that a failure never
//! costs the copy that was there before.
//!
//! [`Replacements`] writes the new copy completely to a hidden sibling, then
//! swaps it in with two renames: the old copy aside, the new one in. The old
//! copy stays aside until [`Replacements::commit`], so a later step that fails
//! (typically the lock-file write) puts it back by dropping the set.
//!
//! The siblings are `.<name>.cmx-new` and `.<name>.cmx-old`. Every scan skips
//! names that start with a dot, and the suffix keeps an agent's sibling from
//! ending in `.md` or `.toml`, so a crash between two steps never leaves
//! something that reads as an installed artifact. The next replacement of the
//! same path clears what a crash left, after putting the old copy back if the
//! crash came between the two renames ([`settle_leftovers`]).
//!
//! A removal uses the same set: the copy is set aside, and deleted on commit.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::error::{CmxError, Result};
use crate::gateway::Filesystem;

/// What happens to files of the previous copy that the new copy does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existing {
    /// They go: the new copy takes the place of the old one. An installed path
    /// that is a symlink is itself replaced; what it points to is not touched.
    Discard,
    /// They stay: the new files are laid over a copy of the old directory. An
    /// installed path that is a symlink is followed, and stays a symlink.
    Keep,
}

/// A set of copies put in place together, and taken back together unless
/// [`commit`](Self::commit) is called.
///
/// ```no_run
/// # use std::path::Path;
/// # use cmx_core::{error::Result, gateway::Filesystem, replace::{Existing, Replacements}};
/// # fn install(live: &Path, fs: &dyn Filesystem, write_lock: impl Fn() -> Result<()>) -> Result<()> {
/// let mut copies = Replacements::new(fs);
/// copies.replace(live, Existing::Discard, |staging| fs.write(staging, "new content"))?;
/// write_lock()?; // on failure `copies` is dropped, which restores the old copy
/// copies.commit();
/// # Ok(())
/// # }
/// ```
#[must_use = "dropping the set without `commit` puts the previous copies back"]
pub struct Replacements<'a> {
    fs: &'a dyn Filesystem,
    swapped: Vec<Swapped>,
    written: BTreeSet<PathBuf>,
}

/// One copy that is in place, or taken away, but not committed.
struct Swapped {
    live: PathBuf,
    had_previous: bool,
}

impl<'a> Replacements<'a> {
    /// An empty set.
    ///
    /// ```
    /// use cmx_core::error::Result;
    /// use cmx_core::gateway::{Filesystem, fakes::FakeFilesystem};
    /// use cmx_core::replace::{Existing, Replacements};
    /// use std::path::Path;
    ///
    /// let fs = FakeFilesystem::new();
    /// let agent = Path::new("/agents/reviewer.md");
    /// fs.add_file(agent, "the old copy");
    ///
    /// let install = || -> Result<()> {
    ///     let mut copies = Replacements::new(&fs);
    ///     copies
    ///         .replace(agent, Existing::Discard, |staging| fs.write(staging, "the new copy"))?;
    ///     fs.write(Path::new("/no-such-folder/lock.json"), "{}")?; // fails
    ///     copies.commit();
    ///     Ok(())
    /// };
    ///
    /// // The set was dropped without `commit`, so the old copy is back.
    /// assert!(install().is_err());
    /// assert_eq!(fs.read_to_string(agent)?, "the old copy");
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn new(fs: &'a dyn Filesystem) -> Self {
        Self {
            fs,
            swapped: Vec::new(),
            written: BTreeSet::new(),
        }
    }

    /// Put a new copy at `live`. `write` is given the staging path and creates
    /// the file or directory there; an error from it leaves `live` untouched.
    ///
    /// Platforms can share an install directory, also through a symlink. A path
    /// this set has already replaced is left as it is.
    ///
    /// ```
    /// use cmx_core::gateway::{Filesystem, fakes::FakeFilesystem};
    /// use cmx_core::replace::{Existing, Replacements};
    /// use std::path::Path;
    ///
    /// let fs = FakeFilesystem::new();
    /// let skill = Path::new("/skills/reviewer");
    /// fs.add_file("/skills/reviewer/SKILL.md", "old");
    /// fs.add_file("/skills/reviewer/my-notes.md", "mine");
    ///
    /// // `Keep` leaves the files that the new copy does not have.
    /// let mut copies = Replacements::new(&fs);
    /// copies
    ///     .replace(skill, Existing::Keep, |staging| fs.write(&staging.join("SKILL.md"), "new"))?;
    /// copies.commit();
    /// assert_eq!(fs.read_to_string(&skill.join("SKILL.md"))?, "new");
    /// assert_eq!(fs.read_to_string(&skill.join("my-notes.md"))?, "mine");
    ///
    /// // `Discard` does not. The closure has to make the directory itself.
    /// let mut copies = Replacements::new(&fs);
    /// copies.replace(skill, Existing::Discard, |staging| {
    ///     fs.create_dir_all(staging)?;
    ///     fs.write(&staging.join("SKILL.md"), "newest")
    /// })?;
    /// copies.commit();
    /// assert!(!fs.exists(&skill.join("my-notes.md")));
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn replace<E: From<CmxError>>(
        &mut self,
        live: &Path,
        existing: Existing,
        write: impl FnOnce(&Path) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        let fs = self.fs;
        if let Some(parent) = live.parent() {
            fs.create_dir_all(parent)?;
        }
        let target = target_path(live, existing, fs);
        let physical = physical_path(&target, fs);
        if self.written.contains(&physical) {
            return Ok(());
        }
        settle_leftovers(&target, fs)?;

        let staging = staging_path(&target);
        let staged = keep_previous(&target, existing, &staging, fs)
            .map_err(E::from)
            .and_then(|()| write(&staging));
        if let Err(error) = staged {
            let _ = remove(&staging, fs);
            return Err(error);
        }

        let had_previous = swap_in(&target, &staging, fs)?;
        self.swapped.push(Swapped {
            live: target,
            had_previous,
        });
        self.written.insert(physical);
        Ok(())
    }

    /// Take away the copy at `live`. It waits in its backup path until
    /// [`commit`](Self::commit) deletes it, and dropping the set puts it back.
    ///
    /// Two platform paths can be one location through a symlink. The second one
    /// finds nothing there any more, which is not an error.
    pub(crate) fn remove(&mut self, live: &Path) -> Result<()> {
        if !self.fs.exists(live) {
            return Ok(());
        }
        settle_leftovers(live, self.fs)?;
        self.fs.rename(live, &backup_path(live))?;
        self.swapped.push(Swapped {
            live: live.to_path_buf(),
            had_previous: true,
        });
        Ok(())
    }

    /// Keep the new copies and delete the previous ones.
    ///
    /// The new copies are complete at this point, so a previous copy that
    /// cannot be deleted is not an error. It stays hidden until the next
    /// replacement of the same path deletes it.
    ///
    /// ```
    /// use cmx_core::gateway::{Filesystem, fakes::FakeFilesystem};
    /// use cmx_core::replace::{Existing, Replacements};
    /// use std::path::Path;
    ///
    /// let fs = FakeFilesystem::new();
    /// let agent = Path::new("/agents/reviewer.md");
    /// fs.add_file(agent, "old");
    ///
    /// let mut copies = Replacements::new(&fs);
    /// copies.replace(agent, Existing::Discard, |staging| fs.write(staging, "new"))?;
    /// // Until now the old copy waits in a hidden file beside the new one.
    /// assert_eq!(fs.read_dir(Path::new("/agents"))?.len(), 2);
    ///
    /// copies.commit();
    /// assert_eq!(fs.read_dir(Path::new("/agents"))?.len(), 1);
    /// assert_eq!(fs.read_to_string(agent)?, "new");
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn commit(mut self) {
        for copy in std::mem::take(&mut self.swapped) {
            if copy.had_previous {
                let _ = remove(&backup_path(&copy.live), self.fs);
            }
        }
    }
}

impl Drop for Replacements<'_> {
    /// Take back every copy that was not committed. This runs while another
    /// error is on its way to the caller, so a failure here is not reported;
    /// the previous copy then stays in its backup path.
    fn drop(&mut self) {
        for copy in std::mem::take(&mut self.swapped).iter().rev() {
            let staging = staging_path(&copy.live);
            let _ = self.fs.rename(&copy.live, &staging);
            if copy.had_previous && self.fs.rename(&backup_path(&copy.live), &copy.live).is_err() {
                let _ = self.fs.rename(&staging, &copy.live);
            }
            let _ = remove(&staging, self.fs);
        }
    }
}

/// Clear what an interrupted replacement of `live` left beside it. A previous
/// copy that was aside when `live` itself was missing is put back first.
///
/// ```
/// use cmx_core::gateway::{Filesystem, fakes::FakeFilesystem};
/// use cmx_core::replace::settle_leftovers;
/// use std::path::Path;
///
/// // A crash came after the old copy was set aside and before the new one was in.
/// let fs = FakeFilesystem::new();
/// fs.add_file("/agents/.reviewer.md.cmx-old", "the old copy");
/// fs.add_file("/agents/.reviewer.md.cmx-new", "the new copy");
///
/// let agent = Path::new("/agents/reviewer.md");
/// settle_leftovers(agent, &fs)?;
/// assert_eq!(fs.read_to_string(agent)?, "the old copy");
/// assert_eq!(fs.read_dir(Path::new("/agents"))?.len(), 1);
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn settle_leftovers(live: &Path, fs: &dyn Filesystem) -> Result<()> {
    remove(&staging_path(live), fs)?;
    let backup = backup_path(live);
    if fs.exists(&backup) && !fs.exists(live) {
        return fs.rename(&backup, live);
    }
    remove(&backup, fs)
}

/// Delete what an interrupted replacement of `live` left beside it, without
/// putting anything back. For use when `live` itself is being removed.
///
/// ```
/// use cmx_core::gateway::{Filesystem, fakes::FakeFilesystem};
/// use cmx_core::replace::discard_leftovers;
/// use std::path::Path;
///
/// let fs = FakeFilesystem::new();
/// fs.add_file("/agents/.reviewer.md.cmx-old", "the old copy");
///
/// // The user removes the agent, so the next install must not bring this back.
/// let agent = Path::new("/agents/reviewer.md");
/// discard_leftovers(agent, &fs)?;
/// assert!(fs.read_dir(Path::new("/agents"))?.is_empty());
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn discard_leftovers(live: &Path, fs: &dyn Filesystem) -> Result<()> {
    remove(&staging_path(live), fs)?;
    remove(&backup_path(live), fs)
}

/// Where the new copy of `live` is written before it is swapped in.
fn staging_path(live: &Path) -> PathBuf {
    hidden_sibling(live, "cmx-new")
}

/// Where the previous copy of `live` waits until the new one is committed.
fn backup_path(live: &Path) -> PathBuf {
    hidden_sibling(live, "cmx-old")
}

fn hidden_sibling(live: &Path, suffix: &str) -> PathBuf {
    let name = live.file_name().unwrap_or_default().to_string_lossy();
    live.with_file_name(format!(".{name}.{suffix}"))
}

/// The path to swap at: `live`, or what `live` links to when the previous copy
/// is kept.
fn target_path(live: &Path, existing: Existing, fs: &dyn Filesystem) -> PathBuf {
    if existing == Existing::Keep
        && fs.exists(live)
        && let Ok(resolved) = fs.canonicalize(live)
        && resolved != physical_path(live, fs)
    {
        return resolved;
    }
    live.to_path_buf()
}

/// `live` with every link above it resolved, to recognize one location that is
/// reached through two paths.
fn physical_path(live: &Path, fs: &dyn Filesystem) -> PathBuf {
    match (live.parent().map(|parent| fs.canonicalize(parent)), live.file_name()) {
        (Some(Ok(parent)), Some(name)) => parent.join(name),
        _ => live.to_path_buf(),
    }
}

/// Start the staged directory from the previous one when its files are kept.
fn keep_previous(
    live: &Path,
    existing: Existing,
    staging: &Path,
    fs: &dyn Filesystem,
) -> Result<()> {
    if existing == Existing::Keep && fs.is_dir(live) {
        copy_tree(live, staging, fs)?;
    }
    Ok(())
}

/// Copy a whole directory, with the hidden and generated files an install from
/// a source leaves out: they belong to whoever put them there.
fn copy_tree(from: &Path, to: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(to)?;
    for entry in fs.read_dir(from)? {
        let dest = to.join(&entry.file_name);
        if entry.is_dir {
            copy_tree(&entry.path, &dest, fs)?;
        } else {
            fs.copy_file(&entry.path, &dest)?;
        }
    }
    Ok(())
}

/// Move the staged copy to `live`, setting a previous copy aside first (a
/// directory cannot be renamed over another one, and on Windows not over
/// anything). Returns whether there was a previous copy. On failure the
/// previous copy is back at `live` and the staged one is gone.
fn swap_in(live: &Path, staging: &Path, fs: &dyn Filesystem) -> Result<bool> {
    let backup = backup_path(live);
    let had_previous = fs.exists(live);
    let moved = if had_previous {
        fs.rename(live, &backup)
    } else {
        Ok(())
    };
    let Err(error) = moved.and_then(|()| fs.rename(staging, live)) else {
        return Ok(had_previous);
    };

    let _ = remove(staging, fs);
    if had_previous
        && !fs.exists(live)
        && let Err(restore) = fs.rename(&backup, live)
    {
        return Err(CmxError::Io {
            context: format!(
                "{error}. The previous copy could not be put back either; \
                 it is in {} and the next install restores it",
                backup.display()
            ),
            path: backup,
            source: std::io::Error::other(restore),
        });
    }
    Err(error)
}

fn remove(path: &Path, fs: &dyn Filesystem) -> Result<()> {
    if fs.is_dir(path) {
        fs.remove_dir_all(path)
    } else if fs.exists(path) {
        fs.remove_file(path)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::fakes::FakeFilesystem;

    const SKILL: &str = "/skills/foo";

    /// A skill directory at [`SKILL`] holding `SKILL.md` ("old") and a file the
    /// new copy does not have.
    fn installed_skill() -> FakeFilesystem {
        let fs = FakeFilesystem::new();
        fs.add_file("/skills/foo/SKILL.md", "old");
        fs.add_file("/skills/foo/notes.md", "mine");
        fs
    }

    fn write_new(fs: &FakeFilesystem) -> impl FnOnce(&Path) -> Result<()> + '_ {
        |staging| {
            fs.create_dir_all(staging)?;
            fs.write(&staging.join("SKILL.md"), "new")
        }
    }

    /// Every path below `/skills`, with file contents.
    fn skills_tree(fs: &FakeFilesystem) -> Vec<(String, Option<String>)> {
        fn walk(dir: &Path, fs: &FakeFilesystem, out: &mut Vec<(String, Option<String>)>) {
            for entry in fs.read_dir(dir).unwrap() {
                let content = (!entry.is_dir).then(|| fs.read_to_string(&entry.path).unwrap());
                out.push((entry.path.display().to_string(), content));
                if entry.is_dir {
                    walk(&entry.path, fs, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(Path::new("/skills"), fs, &mut out);
        out.sort();
        out
    }

    fn tree(entries: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        entries
            .iter()
            .map(|(path, content)| ((*path).to_string(), content.map(str::to_string)))
            .collect()
    }

    #[test]
    fn discard_replaces_the_whole_directory_and_leaves_no_siblings() {
        let fs = installed_skill();
        let mut copies = Replacements::new(&fs);
        copies.replace(Path::new(SKILL), Existing::Discard, write_new(&fs)).unwrap();
        copies.commit();

        assert_eq!(
            skills_tree(&fs),
            tree(&[("/skills/foo", None), ("/skills/foo/SKILL.md", Some("new"))])
        );
    }

    #[test]
    fn keep_lays_the_new_files_over_the_old_ones() {
        let fs = installed_skill();
        fs.add_file("/skills/foo/.git/HEAD", "ref");
        let mut copies = Replacements::new(&fs);
        copies.replace(Path::new(SKILL), Existing::Keep, write_new(&fs)).unwrap();
        copies.commit();

        assert_eq!(
            skills_tree(&fs),
            tree(&[
                ("/skills/foo", None),
                ("/skills/foo/.git", None),
                ("/skills/foo/.git/HEAD", Some("ref")),
                ("/skills/foo/SKILL.md", Some("new")),
                ("/skills/foo/notes.md", Some("mine")),
            ])
        );
    }

    #[test]
    fn the_old_copy_is_in_place_until_the_new_one_is_complete() {
        let fs = installed_skill();
        let mut copies = Replacements::new(&fs);
        copies
            .replace(Path::new(SKILL), Existing::Discard, |staging| {
                write_new(&fs)(staging)?;
                assert_eq!(fs.read_to_string(Path::new("/skills/foo/SKILL.md"))?, "old");
                Ok::<_, CmxError>(())
            })
            .unwrap();
        copies.commit();
    }

    #[test]
    fn a_failure_at_any_step_restores_the_previous_state() {
        for existing in [Existing::Discard, Existing::Keep] {
            for failing in ["/skills/.foo.cmx-old", "/skills/foo"] {
                let fs = installed_skill();
                let before = skills_tree(&fs);
                fs.set_fail_on_rename_once(failing);
                let mut copies = Replacements::new(&fs);
                let err = copies.replace(Path::new(SKILL), existing, write_new(&fs)).unwrap_err();
                drop(copies);

                assert!(
                    matches!(&err, CmxError::Io { path, .. } if path == Path::new(failing)),
                    "{existing:?}, rename to {failing}: {err:?}"
                );
                assert_eq!(skills_tree(&fs), before, "{existing:?}, rename to {failing}");
            }
        }
    }

    #[test]
    fn a_half_written_new_copy_is_removed() {
        for fs in [installed_skill(), FakeFilesystem::new()] {
            fs.add_dir("/skills");
            let before = skills_tree(&fs);
            fs.set_fail_on_write("/skills/.foo.cmx-new/tool.py");
            let mut copies = Replacements::new(&fs);
            copies
                .replace(Path::new(SKILL), Existing::Discard, |staging| {
                    write_new(&fs)(staging)?;
                    fs.write(&staging.join("tool.py"), "code")
                })
                .unwrap_err();
            drop(copies);

            assert_eq!(skills_tree(&fs), before);
        }
    }

    #[test]
    fn dropping_the_set_takes_every_copy_back() {
        let fs = installed_skill();
        fs.add_file("/skills/agent.md", "old agent");
        let before = skills_tree(&fs);

        let mut copies = Replacements::new(&fs);
        copies.replace(Path::new(SKILL), Existing::Discard, write_new(&fs)).unwrap();
        copies
            .replace(Path::new("/skills/agent.md"), Existing::Discard, |staging| {
                fs.write(staging, "new agent")
            })
            .unwrap();
        copies
            .replace(Path::new("/skills/fresh"), Existing::Discard, write_new(&fs))
            .unwrap();
        assert_ne!(skills_tree(&fs), before, "the copies are in place before the commit");
        drop(copies);

        assert_eq!(skills_tree(&fs), before);
    }

    #[test]
    fn a_removed_copy_is_put_back_by_a_drop_and_deleted_by_a_commit() {
        let fs = installed_skill();
        fs.add_file("/skills/agent.md", "an agent");
        fs.add_file("/skills/.foo.cmx-old/SKILL.md", "older");
        let remove_both = || {
            let mut copies = Replacements::new(&fs);
            copies.remove(Path::new(SKILL)).unwrap();
            copies.remove(Path::new("/skills/agent.md")).unwrap();
            assert!(!fs.exists(Path::new(SKILL)) && !fs.exists(Path::new("/skills/agent.md")));
            copies
        };

        drop(remove_both());
        assert_eq!(
            skills_tree(&fs),
            tree(&[
                ("/skills/agent.md", Some("an agent")),
                ("/skills/foo", None),
                ("/skills/foo/SKILL.md", Some("old")),
                ("/skills/foo/notes.md", Some("mine")),
            ])
        );

        remove_both().commit();
        assert_eq!(skills_tree(&fs), tree(&[]));
    }

    #[test]
    fn a_previous_copy_that_cannot_be_put_back_is_named_and_restored_next_time() {
        let fs = installed_skill();
        fs.set_fail_on_rename(SKILL);
        let mut copies = Replacements::new(&fs);
        let err = copies.replace(Path::new(SKILL), Existing::Discard, write_new(&fs)).unwrap_err();
        drop(copies);

        assert!(err.to_string().contains("/skills/.foo.cmx-old"), "unexpected: {err}");
        assert!(!fs.exists(Path::new(SKILL)));

        fs.set_fail_on_rename("/elsewhere");
        settle_leftovers(Path::new(SKILL), &fs).unwrap();
        assert_eq!(skills_tree(&fs), skills_tree(&installed_skill()));
    }

    #[test]
    fn leftovers_of_a_crash_are_cleared_by_the_next_replacement() {
        let fs = installed_skill();
        fs.add_file("/skills/.foo.cmx-new/half.md", "half");
        fs.add_file("/skills/.foo.cmx-old/SKILL.md", "older");

        let mut copies = Replacements::new(&fs);
        copies.replace(Path::new(SKILL), Existing::Keep, write_new(&fs)).unwrap();
        copies.commit();

        assert_eq!(
            skills_tree(&fs),
            tree(&[
                ("/skills/foo", None),
                ("/skills/foo/SKILL.md", Some("new")),
                ("/skills/foo/notes.md", Some("mine")),
            ])
        );
    }

    #[test]
    fn siblings_never_read_as_installed_artifacts() {
        use crate::config::installed_names;
        use crate::test_support::TestContext;
        use crate::types::{ArtifactKind, InstallScope};

        let t = TestContext::new();
        for (kind, name) in [
            (ArtifactKind::Skill, "foo"),
            (ArtifactKind::Agent, "foo.md"),
        ] {
            let live = t.paths.install_dir(kind, InstallScope::Global).unwrap().join(name);
            for sibling in [staging_path(&live), backup_path(&live)] {
                match kind {
                    ArtifactKind::Skill => t.fs.add_file(sibling.join("SKILL.md"), "x"),
                    ArtifactKind::Agent => t.fs.add_file(sibling, "x"),
                }
            }
            let names = installed_names(kind, InstallScope::Global, &t.fs, &t.paths).unwrap();
            assert_eq!(names, Vec::<String>::new(), "{kind}");
        }
    }

    #[test]
    fn one_location_reached_through_two_paths_is_written_once_and_restored() {
        let fs = installed_skill();
        fs.add_dir_alias("/linked", "/skills");
        let before = skills_tree(&fs);

        let mut copies = Replacements::new(&fs);
        copies.replace(Path::new(SKILL), Existing::Discard, write_new(&fs)).unwrap();
        copies
            .replace(Path::new("/linked/foo"), Existing::Discard, |_| -> Result<()> {
                panic!("the shared location must not be written twice")
            })
            .unwrap();
        drop(copies);

        assert_eq!(skills_tree(&fs), before);
    }
}
