use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::error::Result;

use crate::gateway::filesystem::Filesystem;
use crate::paths::ConfigPaths;
use crate::types::{ArtifactKind, InstallScope, InstalledArtifact, LockFile};

/// Whether an artifact at `location` named `name` matches one of the `external`
/// rules (artifacts another tool manages — see [`CmxConfig::external`]).
///
/// Each rule is either a **directory** (contains a path separator or starts with
/// `~` — matches when `location` is at or below it) or a bare **name** (matches
/// when it equals `name`). `home_dir` expands a leading `~` in directory rules.
///
/// [`CmxConfig::external`]: crate::types::CmxConfig::external
///
/// ```
/// use cmx_core::config::matches_external;
/// use std::path::Path;
///
/// let home = Path::new("/home/alice");
/// let external = ["~/.hermes/skills".to_string(), "reviewer".to_string()];
/// let is_external = |name, at| matches_external(&external, name, Path::new(at), home);
///
/// // A rule with a path is about everything in that directory.
/// assert!(is_external("planner", "/home/alice/.hermes/skills/planner"));
/// // A rule without one is about that name, wherever it is.
/// assert!(is_external("reviewer", "/home/alice/.claude/skills/reviewer"));
/// assert!(!is_external("planner", "/home/alice/.claude/skills/planner"));
/// ```
pub fn matches_external(
    external: &[String],
    name: &str,
    location: &std::path::Path,
    home_dir: &std::path::Path,
) -> bool {
    external.iter().any(|rule| {
        if rule.contains('/') || rule.starts_with('~') {
            location.starts_with(super::expand_tilde(rule, home_dir))
        } else {
            rule == name
        }
    })
}

/// List artifact names currently installed for `kind`/`scope`, sorted, by reading
/// the platform's install directory directly (no lock file lookup).
///
/// Returns an empty list if the platform has no install directory for this kind
/// or the directory does not exist yet.
///
/// ```
/// use cmx_core::config::installed_names;
/// use cmx_core::test_support::{TestContext, install_skill_on_disk};
/// use cmx_core::types::{ArtifactKind, InstallScope};
///
/// let t = TestContext::new();
/// let global = InstallScope::Global;
/// install_skill_on_disk(&t.fs, &t.paths, "reviewer", "# Reviewer\n", global);
/// install_skill_on_disk(&t.fs, &t.paths, "planner", "# Planner\n", global);
///
/// // These are the directories that are there, tracked or not.
/// let names = installed_names(ArtifactKind::Skill, global, &t.fs, &t.paths)?;
/// assert_eq!(names, ["planner", "reviewer"]);
/// assert!(installed_names(ArtifactKind::Agent, global, &t.fs, &t.paths)?.is_empty());
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn installed_names(
    kind: ArtifactKind,
    scope: InstallScope,
    fs: &dyn Filesystem,
    paths: &ConfigPaths,
) -> Result<Vec<String>> {
    let Some(dir) = paths.install_dir(kind, scope) else {
        return Ok(Vec::new());
    };
    if !fs.exists(&dir) {
        return Ok(Vec::new());
    }

    let mut names = Vec::new();
    for entry in fs.read_dir(&dir)? {
        if entry.file_name.starts_with('.') {
            continue;
        }

        if let Some(name) = kind.artifact_name_from_entry(&entry, paths.platform.agent_extension())
        {
            names.push(name);
        }
    }

    names.sort();
    Ok(names)
}

/// Pair each installed artifact name (from [`installed_names`]) with its matching
/// entry in `lock`, if any, as an [`InstalledArtifact`]. An entry of the other kind
/// under the same name does not match.
///
/// ```
/// use cmx_core::config::installed_with_lock_data;
/// use cmx_core::test_support::{TestContext, install_agent_on_disk, sample_lock_file};
/// use cmx_core::types::{ArtifactKind, InstallScope};
///
/// let t = TestContext::new();
/// let global = InstallScope::Global;
/// install_agent_on_disk(&t.fs, &t.paths, "my-agent", "My agent.\n", global);
/// install_agent_on_disk(&t.fs, &t.paths, "by-hand", "Not from cmx.\n", global);
/// let lock = sample_lock_file(); // records `my-agent` at 1.0.0
///
/// let found = installed_with_lock_data(ArtifactKind::Agent, global, &lock, &t.fs, &t.paths)?;
/// let rows: Vec<(&str, Option<&str>)> = found
///     .iter()
///     .map(|one| (one.name.as_str(), one.installed_version.as_deref()))
///     .collect();
/// // An agent that nothing recorded is in the list, without a version.
/// assert_eq!(rows, [("by-hand", None), ("my-agent", Some("1.0.0"))]);
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn installed_with_lock_data<'a>(
    kind: ArtifactKind,
    scope: InstallScope,
    lock: &'a LockFile,
    fs: &dyn Filesystem,
    paths: &ConfigPaths,
) -> Result<Vec<InstalledArtifact<'a>>> {
    let names = installed_names(kind, scope, fs, paths)?;
    Ok(names
        .into_iter()
        .map(|name| {
            let lock_entry = lock.entry(&name, kind);
            let installed_version = lock_entry.and_then(|e| e.version.clone());
            InstalledArtifact {
                name,
                lock_entry,
                installed_version,
            }
        })
        .collect())
}

/// Look up a single installed artifact by name and kind in the lock file.
///
/// Returns `Some(InstalledArtifact)` if the artifact is present in `lock`,
/// or `None` if there is no lock entry for `name`, or only one of the other kind.
///
/// ```
/// use cmx_core::config::installed_single_with_lock_data;
/// use cmx_core::test_support::sample_lock_file;
/// use cmx_core::types::ArtifactKind;
///
/// let lock = sample_lock_file(); // records `my-agent` at 1.0.0
/// let version_of = |name| {
///     installed_single_with_lock_data(name, &lock, ArtifactKind::Agent)
///         .and_then(|found| found.installed_version)
/// };
///
/// assert_eq!(version_of("my-agent").as_deref(), Some("1.0.0"));
/// assert_eq!(version_of("by-hand"), None);
///
/// // The entry is for an agent, so it says nothing about a skill with that name.
/// assert!(installed_single_with_lock_data("my-agent", &lock, ArtifactKind::Skill).is_none());
/// ```
pub fn installed_single_with_lock_data<'a>(
    name: &str,
    lock: &'a LockFile,
    kind: ArtifactKind,
) -> Option<InstalledArtifact<'a>> {
    let lock_entry = lock.entry(name, kind)?;
    Some(InstalledArtifact {
        name: name.to_string(),
        lock_entry: Some(lock_entry),
        installed_version: lock_entry.version.clone(),
    })
}

/// Each element returned by [`match_installed_to_sources`]: an installed
/// artifact paired with its optional source entries.
pub type InstalledWithSources<'a, S> = (InstalledArtifact<'a>, Option<&'a Vec<S>>);

/// Pair every installed artifact of the given `kind` and `scope` with its
/// source entries from `source_map`, if any.
///
/// Calls [`installed_with_lock_data`] internally and enriches each result with
/// a reference to the matching `Vec<S>` in `source_map` (keyed by artifact
/// name), returning `None` for the source slot when no entry exists. The names in
/// `source_map` do not say the kind, so pass a map that only has artifacts of `kind`.
///
/// ```
/// use cmx_core::config::match_installed_to_sources;
/// use cmx_core::test_support::{TestContext, install_agent_on_disk};
/// use cmx_core::types::{ArtifactKind, InstallScope, LockFile};
/// use std::collections::BTreeMap;
///
/// let t = TestContext::new();
/// let global = InstallScope::Global;
/// install_agent_on_disk(&t.fs, &t.paths, "reviewer", "Review carefully.\n", global);
/// install_agent_on_disk(&t.fs, &t.paths, "by-hand", "Only here.\n", global);
///
/// // What each artifact is offered by. The values can be of any type.
/// let offered = BTreeMap::from([("reviewer".to_string(), vec!["guidelines", "team"])]);
/// let lock = LockFile::default();
/// let matched = match_installed_to_sources(
///     ArtifactKind::Agent,
///     global,
///     &lock,
///     &offered,
///     &t.fs,
///     &t.paths,
/// )?;
///
/// let rows: Vec<_> = matched.iter().map(|(one, from)| (one.name.as_str(), *from)).collect();
/// assert_eq!(
///     rows,
///     [
///         ("by-hand", None),
///         ("reviewer", Some(&vec!["guidelines", "team"]))
///     ]
/// );
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn match_installed_to_sources<'a, S>(
    kind: ArtifactKind,
    scope: InstallScope,
    lock: &'a LockFile,
    source_map: &'a BTreeMap<String, Vec<S>>,
    fs: &dyn Filesystem,
    paths: &ConfigPaths,
) -> Result<Vec<InstalledWithSources<'a, S>>> {
    let installed = installed_with_lock_data(kind, scope, lock, fs, paths)?;
    Ok(installed
        .into_iter()
        .map(|ia| {
            let sources = source_map.get(&ia.name);
            (ia, sources)
        })
        .collect())
}

/// Search for an installed artifact on disk, checking global scope first then
/// local.  Returns the path and scope it was found in, or `None` if not found
/// in either scope.
///
/// ```
/// use cmx_core::config::find_installed_path;
/// use cmx_core::test_support::{TestContext, install_agent_on_disk};
/// use cmx_core::types::{ArtifactKind, InstallScope};
/// use std::path::PathBuf;
///
/// let t = TestContext::new();
/// let find = || find_installed_path("reviewer", ArtifactKind::Agent, &t.fs, &t.paths);
/// assert_eq!(find(), None);
///
/// install_agent_on_disk(
///     &t.fs,
///     &t.paths,
///     "reviewer",
///     "For this project.\n",
///     InstallScope::Local,
/// );
/// assert_eq!(
///     find(),
///     Some((PathBuf::from(".claude/agents/reviewer.md"), InstallScope::Local))
/// );
///
/// // With a copy in both scopes, the one of the user is found.
/// install_agent_on_disk(&t.fs, &t.paths, "reviewer", "For me.\n", InstallScope::Global);
/// assert_eq!(find().map(|(_, scope)| scope), Some(InstallScope::Global));
/// ```
pub fn find_installed_path(
    name: &str,
    kind: ArtifactKind,
    fs: &dyn Filesystem,
    paths: &ConfigPaths,
) -> Option<(PathBuf, InstallScope)> {
    for scope in InstallScope::ALL {
        let Some(path) = paths.installed_artifact_path(kind, name, scope) else {
            continue;
        };
        if fs.exists(&path) {
            return Some((path, scope));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::fakes::FakeFilesystem;
    use crate::test_support::{
        add_skill, install_skill_on_disk, make_lock_entry_versioned, skill_content, test_paths,
    };

    // --- installed_names_with ---

    #[test]
    fn installed_names_returns_empty_when_dir_absent() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let names =
            installed_names(ArtifactKind::Agent, InstallScope::Global, &fs, &paths).unwrap();
        assert!(names.is_empty(), "{names:?}");
    }

    #[test]
    fn installed_names_filters_md_files_for_agents() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let agent_dir = paths.install_dir(ArtifactKind::Agent, InstallScope::Global).unwrap();
        fs.add_file(agent_dir.join("alpha.md"), "# agent");
        fs.add_file(agent_dir.join("beta.md"), "# agent");
        fs.add_file(agent_dir.join("not-an-agent.txt"), "ignored");

        let names =
            installed_names(ArtifactKind::Agent, InstallScope::Global, &fs, &paths).unwrap();
        assert_eq!(names, vec!["alpha", "beta"]);
    }

    #[test]
    fn installed_names_returns_dirs_for_skills() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let skill_dir = paths.install_dir(ArtifactKind::Skill, InstallScope::Global).unwrap();
        // Skills are directories — add a file inside each to register the dir
        add_skill(&fs, &skill_dir, "my-skill", "");
        add_skill(&fs, &skill_dir, "other-skill", "");

        let names =
            installed_names(ArtifactKind::Skill, InstallScope::Global, &fs, &paths).unwrap();
        assert_eq!(names, vec!["my-skill", "other-skill"]);
    }

    #[test]
    fn installed_names_skips_hidden_entries() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let agent_dir = paths.install_dir(ArtifactKind::Agent, InstallScope::Global).unwrap();
        fs.add_file(agent_dir.join("visible.md"), "# agent");
        fs.add_file(agent_dir.join(".hidden.md"), "# hidden");

        let names =
            installed_names(ArtifactKind::Agent, InstallScope::Global, &fs, &paths).unwrap();
        assert_eq!(names, vec!["visible"]);
    }

    // --- find_installed_path ---

    #[test]
    fn find_installed_path_returns_none_when_not_installed() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let result = find_installed_path("nonexistent", ArtifactKind::Agent, &fs, &paths);
        assert!(result.is_none(), "expected None when artifact is not installed");
    }

    #[test]
    fn find_installed_path_finds_global_agent() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let agent_dir = paths.install_dir(ArtifactKind::Agent, InstallScope::Global).unwrap();
        fs.add_file(agent_dir.join("my-agent.md"), "# agent");

        let result = find_installed_path("my-agent", ArtifactKind::Agent, &fs, &paths);
        assert!(result.is_some(), "expected Some for installed global agent");
        let (_, scope) = result.unwrap();
        assert_eq!(scope, InstallScope::Global, "expected global scope");
    }

    #[test]
    fn find_installed_path_finds_local_agent() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let agent_dir = paths.install_dir(ArtifactKind::Agent, InstallScope::Local).unwrap();
        fs.add_file(agent_dir.join("my-agent.md"), "# agent");

        let result = find_installed_path("my-agent", ArtifactKind::Agent, &fs, &paths);
        assert!(result.is_some(), "expected Some for installed local agent");
        let (_, scope) = result.unwrap();
        assert_eq!(scope, InstallScope::Local, "expected local scope");
    }

    #[test]
    fn find_installed_path_prefers_global_over_local() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        // Install in both scopes
        fs.add_file(
            paths
                .install_dir(ArtifactKind::Agent, InstallScope::Global)
                .unwrap()
                .join("my-agent.md"),
            "global",
        );
        fs.add_file(
            paths
                .install_dir(ArtifactKind::Agent, InstallScope::Local)
                .unwrap()
                .join("my-agent.md"),
            "local",
        );

        let result = find_installed_path("my-agent", ArtifactKind::Agent, &fs, &paths);
        let (_, scope) = result.unwrap();
        assert_eq!(scope, InstallScope::Global, "expected global to be preferred over local");
    }

    #[test]
    fn find_installed_path_finds_skill_directory() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        install_skill_on_disk(&fs, &paths, "my-skill", &skill_content(""), InstallScope::Global);

        let result = find_installed_path("my-skill", ArtifactKind::Skill, &fs, &paths);
        assert!(result.is_some(), "expected Some for installed global skill");
        let (_, scope) = result.unwrap();
        assert_eq!(scope, InstallScope::Global, "expected global scope");
    }

    // --- installed_with_lock_data ---

    #[test]
    fn installed_with_lock_data_returns_name_and_lock_entry() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let agent_dir = paths.install_dir(ArtifactKind::Agent, InstallScope::Global).unwrap();
        fs.add_file(agent_dir.join("my-agent.md"), "# agent");

        let mut lock = LockFile::default();
        lock.packages.insert(
            "my-agent".to_string(),
            make_lock_entry_versioned(
                ArtifactKind::Agent,
                "1.0.0",
                "guidelines",
                "agents/my-agent.md",
            ),
        );

        let artifacts =
            installed_with_lock_data(ArtifactKind::Agent, InstallScope::Global, &lock, &fs, &paths)
                .unwrap();
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0].name, "my-agent");
        assert!(artifacts[0].lock_entry.is_some());
        assert_eq!(artifacts[0].installed_version.as_deref(), Some("1.0.0"));
    }

    #[test]
    fn installed_with_lock_data_absent_lock_entry_gives_none_version() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let agent_dir = paths.install_dir(ArtifactKind::Agent, InstallScope::Global).unwrap();
        fs.add_file(agent_dir.join("my-agent.md"), "# agent");

        let lock = LockFile::default();

        let artifacts =
            installed_with_lock_data(ArtifactKind::Agent, InstallScope::Global, &lock, &fs, &paths)
                .unwrap();
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0].name, "my-agent");
        assert!(artifacts[0].lock_entry.is_none());
        assert!(artifacts[0].installed_version.is_none());
    }

    #[test]
    fn an_entry_of_the_other_kind_gives_no_lock_data() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let agents = paths.install_dir(ArtifactKind::Agent, InstallScope::Global).unwrap();
        let skills = paths.install_dir(ArtifactKind::Skill, InstallScope::Global).unwrap();
        fs.add_file(agents.join("twin.md"), "# agent");
        add_skill(&fs, &skills, "twin", "");

        for (kind, other) in [
            (ArtifactKind::Agent, ArtifactKind::Skill),
            (ArtifactKind::Skill, ArtifactKind::Agent),
        ] {
            let mut lock = LockFile::default();
            lock.packages.insert(
                "twin".to_string(),
                make_lock_entry_versioned(other, "2.0.0", "guidelines", "twin"),
            );

            let found =
                installed_with_lock_data(kind, InstallScope::Global, &lock, &fs, &paths).unwrap();
            assert_eq!(found.len(), 1);
            assert!(found[0].lock_entry.is_none());
            assert_eq!(found[0].installed_version, None);
            assert!(installed_single_with_lock_data("twin", &lock, kind).is_none());
            assert!(installed_single_with_lock_data("twin", &lock, other).is_some());
        }
    }

    // --- installed_single_with_lock_data ---

    #[test]
    fn installed_single_with_lock_data_returns_entry_when_present() {
        let paths = test_paths();
        let _ = paths; // paths not needed for this pure function
        let mut lock = LockFile::default();
        lock.packages.insert(
            "my-agent".to_string(),
            make_lock_entry_versioned(
                ArtifactKind::Agent,
                "1.0.0",
                "guidelines",
                "agents/my-agent.md",
            ),
        );

        let result = installed_single_with_lock_data("my-agent", &lock, ArtifactKind::Agent);
        assert!(result.is_some(), "expected Some for present artifact");
        let ia = result.unwrap();
        assert_eq!(ia.name, "my-agent");
        assert_eq!(ia.installed_version.as_deref(), Some("1.0.0"));
        assert!(ia.lock_entry.is_some());
    }

    #[test]
    fn installed_single_with_lock_data_returns_none_when_absent() {
        let lock = LockFile::default();
        let result = installed_single_with_lock_data("missing-agent", &lock, ArtifactKind::Agent);
        assert!(result.is_none(), "expected None for absent artifact");
    }

    // --- match_installed_to_sources ---

    #[test]
    fn match_installed_to_sources_pairs_artifact_with_matching_sources() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let agent_dir = paths.install_dir(ArtifactKind::Agent, InstallScope::Global).unwrap();
        fs.add_file(agent_dir.join("my-agent.md"), "# agent");

        let mut lock = LockFile::default();
        lock.packages.insert(
            "my-agent".to_string(),
            make_lock_entry_versioned(
                ArtifactKind::Agent,
                "1.0.0",
                "guidelines",
                "agents/my-agent.md",
            ),
        );

        let mut source_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
        source_map.insert("my-agent".to_string(), vec!["source-entry".to_string()]);

        let pairs = match_installed_to_sources(
            ArtifactKind::Agent,
            InstallScope::Global,
            &lock,
            &source_map,
            &fs,
            &paths,
        )
        .unwrap();

        assert_eq!(pairs.len(), 1);
        let (ia, sources) = &pairs[0];
        assert_eq!(ia.name, "my-agent");
        assert_eq!(ia.installed_version.as_deref(), Some("1.0.0"));
        assert!(sources.is_some(), "expected source entries to be found");
        assert_eq!(sources.unwrap(), &["source-entry"]);
    }

    #[test]
    fn match_installed_to_sources_returns_none_when_no_matching_source() {
        let fs = FakeFilesystem::new();
        let paths = test_paths();
        let agent_dir = paths.install_dir(ArtifactKind::Agent, InstallScope::Global).unwrap();
        fs.add_file(agent_dir.join("orphan-agent.md"), "# agent");

        let lock = LockFile::default();
        let source_map: BTreeMap<String, Vec<String>> = BTreeMap::new();

        let pairs = match_installed_to_sources(
            ArtifactKind::Agent,
            InstallScope::Global,
            &lock,
            &source_map,
            &fs,
            &paths,
        )
        .unwrap();

        assert_eq!(pairs.len(), 1);
        let (ia, sources) = &pairs[0];
        assert_eq!(ia.name, "orphan-agent");
        assert!(sources.is_none(), "expected no source entries for orphan artifact");
    }

    // --- matches_external ---

    #[test]
    fn matches_external_by_directory_with_tilde() {
        let home = std::path::Path::new("/home/u");
        let rules = vec!["~/.hermes/skills".to_string()];
        // An artifact under the declared dir matches; one elsewhere does not.
        assert!(matches_external(
            &rules,
            "apple",
            std::path::Path::new("/home/u/.hermes/skills"),
            home
        ));
        assert!(!matches_external(
            &rules,
            "mine",
            std::path::Path::new("/home/u/.claude/skills"),
            home
        ));
    }

    #[test]
    fn matches_external_by_bare_name() {
        let home = std::path::Path::new("/home/u");
        let rules = vec!["apple".to_string()];
        // Name rule matches regardless of location.
        assert!(matches_external(&rules, "apple", std::path::Path::new("/anywhere"), home));
        assert!(!matches_external(&rules, "banana", std::path::Path::new("/anywhere"), home));
    }

    #[test]
    fn matches_external_empty_rules_never_match() {
        let home = std::path::Path::new("/home/u");
        assert!(!matches_external(
            &[],
            "apple",
            std::path::Path::new("/home/u/.hermes/skills"),
            home
        ));
    }
}
