//! Test helpers shared across unit and integration tests.
//!
//! Available in two contexts:
//! - Within `cmx-core` itself: via `#[cfg(test)]`
//! - In downstream crates (e.g. `cmx`): via the `test-support` feature flag

/// The instant every test helper treats as "now".
///
/// [`TestContext::new`] fixes its clock here and [`setup_source`] stamps its
/// sources with it, so a source registered by a helper is always fresh under a
/// default test clock, whatever the real time is.
///
/// ```
/// use cmx_core::skill_install::{BundledSkill, Scope, SkillInstaller, ToolIdentity};
/// use cmx_core::test_support::{TestContext, fixed_now};
/// use cmx_core::timestamp::to_rfc3339;
/// use cmx_core::{lockfile, types::InstallScope};
///
/// let t = TestContext::new();
/// let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
/// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.0.0"));
/// let plan = installer.plan(&skill, Scope::Global, false, &t.ctx())?;
/// installer.apply(&skill, &plan, &t.ctx())?;
///
/// // A time that your tool records is known before the test runs.
/// let lock = lockfile::load(InstallScope::Global, &t.fs, &t.paths)?;
/// assert_eq!(lock.packages["mytool"].installed_at, to_rfc3339(fixed_now()));
/// # Ok::<(), anyhow::Error>(())
/// ```
pub fn fixed_now() -> jiff::Timestamp {
    "2026-07-05T12:00:00Z"
        .parse()
        .expect("the literal is a valid RFC 3339 timestamp")
}

/// Build minimal agent markdown content with a `name`/`description` frontmatter.
///
/// ```
/// use cmx_core::test_support::agent_content;
///
/// assert_eq!(
///     agent_content("reviewer", "Reviews code"),
///     "---\nname: reviewer\ndescription: Reviews code\n---\n# reviewer\n",
/// );
/// ```
pub fn agent_content(name: &str, desc: &str) -> String {
    format!("---\nname: {name}\ndescription: {desc}\n---\n# {name}\n")
}

/// Build minimal `SKILL.md` content with a `description` frontmatter.
///
/// ```
/// use cmx_core::test_support::skill_content;
///
/// // It has no `name`: a skill has the name of its directory.
/// assert_eq!(skill_content("Reviews code"), "---\ndescription: Reviews code\n---\n# skill\n");
/// ```
pub fn skill_content(desc: &str) -> String {
    format!("---\ndescription: {desc}\n---\n# skill\n")
}

/// Build `SKILL.md` content with a top-level `version:` key (the legacy,
/// shadowing form frontmatter reconciliation removes).
///
/// ```
/// use cmx_core::frontmatter::reconcile_document_version;
/// use cmx_core::test_support::versioned_skill_content;
///
/// let old_form = versioned_skill_content("Reviews code", "0.9.0");
/// assert!(old_form.contains("\nversion: 0.9.0\n"));
/// assert!(!reconcile_document_version(&old_form, "1.0.0").contains("0.9.0"));
/// ```
pub fn versioned_skill_content(desc: &str, version: &str) -> String {
    format!("---\ndescription: {desc}\nversion: {version}\n---\n# skill\n")
}

/// Build agent markdown content with a top-level `version:` key.
///
/// ```
/// use cmx_core::frontmatter::reconcile_document_version;
/// use cmx_core::test_support::versioned_agent_content;
///
/// // An agent of an earlier release, to test what an update makes of it.
/// let old = versioned_agent_content("reviewer", "Reviews code", "0.9.0");
/// assert!(old.contains("\nversion: 0.9.0\n"));
/// assert!(reconcile_document_version(&old, "1.0.0").contains("  version: \"1.0.0\"\n"));
/// ```
pub fn versioned_agent_content(name: &str, desc: &str, version: &str) -> String {
    format!("---\nname: {name}\ndescription: {desc}\nversion: {version}\n---\n# {name}\n")
}

/// Build agent markdown content with the version nested under `metadata.version`
/// (the community-standard, non-shadowing form).
///
/// ```
/// use cmx_core::test_support::metadata_versioned_agent_content;
///
/// let agent = metadata_versioned_agent_content("reviewer", "Reviews code", "1.0.0");
/// assert!(agent.contains("metadata:\n  version: \"1.0.0\"\n"));
/// assert!(!agent.contains("\nversion:"));
/// ```
pub fn metadata_versioned_agent_content(name: &str, desc: &str, version: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: {desc}\nmetadata:\n  version: \"{version}\"\n  author: Test\n---\n# {name}\n"
    )
}

/// Build `SKILL.md` content with the version nested under `metadata.version`.
///
/// ```
/// use cmx_core::frontmatter::reconcile_document_version;
/// use cmx_core::test_support::metadata_versioned_skill_content;
///
/// // The form that an install writes, so to write the same version changes nothing.
/// let skill = metadata_versioned_skill_content("Reviews code", "1.0.0");
/// assert_eq!(reconcile_document_version(&skill, "1.0.0"), skill);
/// ```
pub fn metadata_versioned_skill_content(desc: &str, version: &str) -> String {
    format!(
        "---\ndescription: {desc}\nmetadata:\n  version: \"{version}\"\n  author: Test\n---\n# skill\n"
    )
}

/// Build agent markdown content marked deprecated, with a reason and replacement.
///
/// ```
/// use cmx_core::test_support::deprecated_agent_content;
///
/// let agent =
///     deprecated_agent_content("reviewer", "Reviews code", "Too strict", "kind-reviewer");
/// assert!(agent.contains("deprecated: true\n"));
/// assert!(agent.contains("deprecated_replacement: kind-reviewer\n"));
/// ```
pub fn deprecated_agent_content(name: &str, desc: &str, reason: &str, replacement: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: {desc}\ndeprecated: true\ndeprecated_reason: {reason}\ndeprecated_replacement: {replacement}\n---\n"
    )
}

/// Build a [`crate::types::SourceEntry`] for a local-directory source.
///
/// ```
/// use cmx_core::config::resolve_local_path;
/// use cmx_core::test_support::make_local_entry;
/// use std::path::Path;
///
/// let source = make_local_entry("/repos/team", None);
/// assert_eq!(resolve_local_path(&source)?, Path::new("/repos/team"));
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn make_local_entry(
    path: impl Into<std::path::PathBuf>,
    last_updated: Option<String>,
) -> crate::types::SourceEntry {
    use crate::types::{SourceEntry, SourceType};
    SourceEntry {
        source_type: SourceType::Local,
        path: Some(path.into()),
        url: None,
        local_clone: None,
        branch: None,
        last_updated,
    }
}

/// Build a [`crate::types::SourceEntry`] for a git-remote source.
///
/// ```
/// use cmx_core::config::resolve_local_path;
/// use cmx_core::test_support::make_git_entry;
/// use std::path::Path;
///
/// let source = make_git_entry("https://example.com/team.git", "/clones/team", "main", None);
/// assert_eq!(source.url.as_deref(), Some("https://example.com/team.git"));
/// // It is read from the clone.
/// assert_eq!(resolve_local_path(&source)?, Path::new("/clones/team"));
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn make_git_entry(
    url: &str,
    clone_path: impl Into<std::path::PathBuf>,
    branch: &str,
    last_updated: Option<String>,
) -> crate::types::SourceEntry {
    use crate::types::{SourceEntry, SourceType};
    SourceEntry {
        source_type: SourceType::Git,
        path: None,
        url: Some(url.to_string()),
        local_clone: Some(clone_path.into()),
        branch: Some(branch.to_string()),
        last_updated,
    }
}

/// Build a [`crate::types::LockEntry`] with placeholder checksums and no version.
///
/// ```
/// use cmx_core::artifact_status::source_outdated;
/// use cmx_core::test_support::make_lock_entry_builder;
/// use cmx_core::types::ArtifactKind;
///
/// // Change the fields that your test is about.
/// let mut entry =
///     make_lock_entry_builder(ArtifactKind::Skill, "guidelines", "skills/reviewer");
/// entry.source_checksum = "sha256:aaa".to_string();
/// assert!(!source_outdated(Some(&entry), "sha256:aaa", None));
///
/// // A source that starts to declare a version is an update.
/// assert!(source_outdated(Some(&entry), "sha256:aaa", Some("1.0.0")));
/// ```
pub fn make_lock_entry_builder(
    kind: crate::types::ArtifactKind,
    repo: &str,
    path: &str,
) -> crate::types::LockEntry {
    use crate::types::{LockEntry, LockSource};
    LockEntry {
        artifact_type: kind,
        version: None,
        installed_at: "2024-01-01T00:00:00Z".to_string(),
        source: LockSource {
            repo: repo.to_string(),
            path: path.to_string(),
        },
        source_checksum: "sha256:placeholder".to_string(),
        installed_checksum: "sha256:placeholder".to_string(),
    }
}

/// Like [`make_lock_entry_builder`], with an explicit version set.
///
/// ```
/// use cmx_core::artifact_status::installed_is_newer;
/// use cmx_core::test_support::make_lock_entry_versioned;
/// use cmx_core::types::ArtifactKind;
///
/// let entry = make_lock_entry_versioned(
///     ArtifactKind::Skill,
///     "2.0.0",
///     "guidelines",
///     "skills/reviewer",
/// );
/// assert!(installed_is_newer(entry.version.as_deref(), Some("1.0.0")));
/// ```
pub fn make_lock_entry_versioned(
    kind: crate::types::ArtifactKind,
    version: &str,
    repo: &str,
    path: &str,
) -> crate::types::LockEntry {
    let mut entry = make_lock_entry_builder(kind, repo, path);
    entry.version = Some(version.to_string());
    entry
}

/// Like [`make_lock_entry_builder`], with an explicit version and matching
/// source/installed checksum.
///
/// ```
/// use cmx_core::checksum::{checksum_bytes, is_locally_modified};
/// use cmx_core::test_support::{
///     TestContext, install_agent_on_disk, make_lock_entry_with_checksum,
/// };
/// use cmx_core::types::{ArtifactKind, InstallScope};
/// use std::path::Path;
///
/// let t = TestContext::new();
/// let text = "Review carefully.\n";
/// install_agent_on_disk(&t.fs, &t.paths, "reviewer", text, InstallScope::Global);
///
/// // The entry of a copy that nobody edited has the checksum of its content.
/// let entry = make_lock_entry_with_checksum(
///     ArtifactKind::Agent,
///     Some("1.0.0"),
///     "guidelines",
///     "agents/reviewer.md",
///     &checksum_bytes(text.as_bytes()),
/// );
/// let installed = Path::new("/home/testuser/.claude/agents/reviewer.md");
/// assert!(!is_locally_modified(installed, ArtifactKind::Agent, &entry, &t.fs)?);
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn make_lock_entry_with_checksum(
    kind: crate::types::ArtifactKind,
    version: Option<&str>,
    repo: &str,
    path: &str,
    checksum: &str,
) -> crate::types::LockEntry {
    let mut entry = make_lock_entry_builder(kind, repo, path);
    entry.version = version.map(str::to_string);
    entry.source_checksum = checksum.to_string();
    entry.installed_checksum = checksum.to_string();
    entry
}

/// Save a lock file for `scope` containing a single `name` → `entry` package.
///
/// ```
/// use cmx_core::lockfile::find_entry;
/// use cmx_core::test_support::{TestContext, sample_lock_entry, save_lock_with_entry};
/// use cmx_core::types::InstallScope;
///
/// let t = TestContext::new();
/// save_lock_with_entry(&t.fs, &t.paths, "first", sample_lock_entry(), InstallScope::Global);
/// assert!(find_entry("first", &t.fs, &t.paths)?.is_some());
///
/// // Each call replaces the whole lock file.
/// save_lock_with_entry(&t.fs, &t.paths, "second", sample_lock_entry(), InstallScope::Global);
/// assert!(find_entry("first", &t.fs, &t.paths)?.is_none());
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn save_lock_with_entry(
    fs: &crate::gateway::fakes::FakeFilesystem,
    paths: &crate::paths::ConfigPaths,
    name: &str,
    entry: crate::types::LockEntry,
    scope: crate::types::InstallScope,
) {
    use crate::types::LockFile;
    use std::collections::BTreeMap;
    let mut packages = BTreeMap::new();
    packages.insert(name.to_string(), entry);
    let lock = LockFile {
        version: 1,
        packages,
    };
    crate::lockfile::save(&lock, scope, fs, paths).unwrap();
}

/// Write `sources.json` registering a single local source named `source_name`.
///
/// ```
/// use cmx_core::config::load_sources;
/// use cmx_core::test_support::{TestContext, setup_source};
/// use std::path::{Path, PathBuf};
///
/// let t = TestContext::new();
/// setup_source(&t.fs, &t.paths, "guidelines", "/repos/guidelines");
///
/// let sources = load_sources(&t.fs, &t.paths)?;
/// let path = &sources.get_source("guidelines")?.path;
/// assert_eq!(*path, Some(PathBuf::from("/repos/guidelines")));
/// // Only the registration is made. Add the files of the source yourself.
/// assert!(!t.fs.file_exists(Path::new("/repos/guidelines")));
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn setup_source(
    fs: &crate::gateway::fakes::FakeFilesystem,
    paths: &crate::paths::ConfigPaths,
    source_name: &str,
    source_path: &str,
) {
    use crate::types::SourcesFile;
    use std::collections::BTreeMap;

    let sources = SourcesFile {
        version: 1,
        sources: {
            let mut m = BTreeMap::new();
            m.insert(
                source_name.to_string(),
                make_local_entry(source_path, Some(crate::timestamp::to_rfc3339(fixed_now()))),
            );
            m
        },
    };
    let sources_json = serde_json::to_string_pretty(&sources).unwrap();
    fs.add_file(paths.sources_path(), sources_json);
}

/// Write `sources.json` registering multiple local sources from `(name, path)` pairs.
///
/// ```
/// use cmx_core::config::load_sources;
/// use cmx_core::test_support::{TestContext, setup_sources};
///
/// let t = TestContext::new();
/// setup_sources(
///     &t.fs,
///     &t.paths,
///     &[("team", "/repos/team"), ("guidelines", "/repos/guidelines")],
/// );
///
/// let names: Vec<String> = load_sources(&t.fs, &t.paths)?.sources.into_keys().collect();
/// assert_eq!(names, ["guidelines", "team"]);
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn setup_sources(
    fs: &crate::gateway::fakes::FakeFilesystem,
    paths: &crate::paths::ConfigPaths,
    entries: &[(&str, &str)],
) {
    use crate::types::SourcesFile;
    use std::collections::BTreeMap;

    let sources = SourcesFile {
        version: 1,
        sources: {
            let mut m = BTreeMap::new();
            for &(name, path) in entries {
                m.insert(
                    name.to_string(),
                    make_local_entry(path, Some(crate::timestamp::to_rfc3339(fixed_now()))),
                );
            }
            m
        },
    };
    let sources_json = serde_json::to_string_pretty(&sources).unwrap();
    fs.add_file(paths.sources_path(), sources_json);
}

/// Register a local source and write one versioned agent file into it.
///
/// ```
/// use cmx_core::test_support::{TestContext, setup_source_with_versioned_agent};
/// use std::path::Path;
///
/// let t = TestContext::new();
/// let repo = "/repos/guidelines";
/// setup_source_with_versioned_agent(&t.fs, &t.paths, "guidelines", repo, "reviewer", "1.1.0");
///
/// assert!(t.fs.file_exists(&t.paths.sources_path()));
/// assert!(t.fs.file_exists(Path::new("/repos/guidelines/agents/reviewer.md")));
/// ```
pub fn setup_source_with_versioned_agent(
    fs: &crate::gateway::fakes::FakeFilesystem,
    paths: &crate::paths::ConfigPaths,
    source_name: &str,
    source_path: &str,
    agent_name: &str,
    version: &str,
) {
    setup_source(fs, paths, source_name, source_path);
    fs.add_file(
        format!("{source_path}/agents/{agent_name}.md"),
        versioned_agent_content(agent_name, "A test agent", version),
    );
}

/// Register a local source and write one versioned skill into it.
///
/// ```
/// use cmx_core::test_support::{TestContext, setup_source_with_skill};
/// use std::path::Path;
///
/// let t = TestContext::new();
/// setup_source_with_skill(
///     &t.fs,
///     &t.paths,
///     "guidelines",
///     "/repos/guidelines",
///     "reviewer",
///     "1.1.0",
/// );
///
/// assert!(t.fs.file_exists(&t.paths.sources_path()));
/// // The skill is directly in the source, not below a `skills` folder.
/// assert!(t.fs.file_exists(Path::new("/repos/guidelines/reviewer/SKILL.md")));
/// ```
pub fn setup_source_with_skill(
    fs: &crate::gateway::fakes::FakeFilesystem,
    paths: &crate::paths::ConfigPaths,
    source_name: &str,
    source_path: &str,
    skill_name: &str,
    skill_version: &str,
) {
    setup_source(fs, paths, source_name, source_path);
    fs.add_file(
        format!("{source_path}/{skill_name}/SKILL.md"),
        versioned_skill_content("A test skill", skill_version),
    );
}

/// A representative, fully-populated agent [`crate::types::LockEntry`] for tests.
///
/// ```
/// use cmx_core::test_support::sample_lock_entry;
/// use cmx_core::types::ArtifactKind;
///
/// let entry = sample_lock_entry();
/// assert_eq!(entry.artifact_type, ArtifactKind::Agent);
/// assert_eq!(entry.version.as_deref(), Some("1.0.0"));
/// // They differ, as for an agent that was converted when it was installed.
/// assert_ne!(entry.source_checksum, entry.installed_checksum);
/// ```
pub fn sample_lock_entry() -> crate::types::LockEntry {
    use crate::types::{ArtifactKind, LockEntry, LockSource};
    LockEntry {
        artifact_type: ArtifactKind::Agent,
        version: Some("1.0.0".to_string()),
        installed_at: "2024-01-01T00:00:00Z".to_string(),
        source: LockSource {
            repo: "guidelines".to_string(),
            path: "agents/my-agent.md".to_string(),
        },
        source_checksum: "sha256:abc123".to_string(),
        installed_checksum: "sha256:def456".to_string(),
    }
}

/// A [`crate::types::LockFile`] containing one [`sample_lock_entry`].
///
/// ```
/// use cmx_core::test_support::{TestContext, sample_lock_file};
/// use cmx_core::{lockfile, types::InstallScope};
///
/// let t = TestContext::new();
/// lockfile::save(&sample_lock_file(), InstallScope::Global, &t.fs, &t.paths)?;
///
/// let lock = lockfile::load(InstallScope::Global, &t.fs, &t.paths)?;
/// assert!(lock.packages.keys().eq(["my-agent"]));
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn sample_lock_file() -> crate::types::LockFile {
    use crate::types::LockFile;
    use std::collections::BTreeMap;
    let mut packages = BTreeMap::new();
    packages.insert("my-agent".to_string(), sample_lock_entry());
    LockFile {
        version: 1,
        packages,
    }
}

/// Write `content` to disk at the path an agent named `name` would install to.
///
/// ```
/// use cmx_core::platform::Platform;
/// use cmx_core::test_support::{TestContext, install_agent_on_disk};
/// use cmx_core::types::InstallScope;
/// use std::path::Path;
///
/// let t = TestContext::for_platform(Platform::Codex);
/// let toml = "name = \"reviewer\"\n";
/// install_agent_on_disk(&t.fs, &t.paths, "reviewer", toml, InstallScope::Global);
///
/// // The content is written as it is given, and no lock file is made.
/// let path = Path::new("/home/testuser/.codex/agents/reviewer.toml");
/// assert_eq!(t.fs.get_file_content(path).as_deref(), Some(toml.as_bytes()));
/// assert_eq!(t.fs.snapshot_files().len(), 1);
/// ```
pub fn install_agent_on_disk(
    fs: &crate::gateway::fakes::FakeFilesystem,
    paths: &crate::paths::ConfigPaths,
    name: &str,
    content: &str,
    scope: crate::types::InstallScope,
) {
    let path = paths
        .installed_artifact_path(crate::types::ArtifactKind::Agent, name, scope)
        .expect("install_agent_on_disk: caller uses platform that supports Agent");
    fs.add_file(path, content);
}

/// Write a `SKILL.md` with `content` at the path a skill named `name` would install to.
///
/// ```
/// use cmx_core::skill_install::{Scope, SkillInstaller, ToolIdentity};
/// use cmx_core::test_support::{TestContext, install_skill_on_disk};
/// use cmx_core::types::InstallScope;
///
/// // A skill that somebody copied there by hand, before your tool knew about it.
/// let t = TestContext::new();
/// install_skill_on_disk(&t.fs, &t.paths, "mytool", "# mytool\n", InstallScope::Global);
///
/// let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.0.0"));
/// let claude = &installer.status(Scope::Global, &t.ctx())?.targets[0];
/// assert!(claude.installed && !claude.tracked);
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn install_skill_on_disk(
    fs: &crate::gateway::fakes::FakeFilesystem,
    paths: &crate::paths::ConfigPaths,
    name: &str,
    content: &str,
    scope: crate::types::InstallScope,
) {
    let dir = paths
        .installed_artifact_path(crate::types::ArtifactKind::Skill, name, scope)
        .expect("install_skill_on_disk: caller uses platform that supports Skill");
    fs.add_file(dir.join("SKILL.md"), content);
}

/// Write a `SKILL.md` for `name` directly under `dir` (outside any install-dir
/// resolution — for building an arbitrary source-repo tree in tests).
///
/// ```
/// use cmx_core::test_support::{TestContext, add_skill};
/// use std::path::Path;
///
/// let t = TestContext::new();
/// add_skill(&t.fs, "/repos/team/plugins/writing/skills", "editor", "Edits articles");
///
/// let path = Path::new("/repos/team/plugins/writing/skills/editor/SKILL.md");
/// assert!(t.fs.file_exists(path));
/// ```
pub fn add_skill(
    fs: &crate::gateway::fakes::FakeFilesystem,
    dir: impl AsRef<std::path::Path>,
    name: &str,
    desc: &str,
) {
    fs.add_file(dir.as_ref().join(name).join("SKILL.md"), skill_content(desc));
}

/// Register a local source and write one unversioned agent file into it.
///
/// ```
/// use cmx_core::gateway::Filesystem;
/// use cmx_core::test_support::{TestContext, setup_source_with_agent};
/// use std::path::Path;
///
/// let t = TestContext::new();
/// setup_source_with_agent(&t.fs, &t.paths, "guidelines", "/repos/guidelines", "reviewer");
///
/// let agent = t.fs.read_to_string(Path::new("/repos/guidelines/agents/reviewer.md"))?;
/// assert!(!agent.contains("version:"));
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn setup_source_with_agent(
    fs: &crate::gateway::fakes::FakeFilesystem,
    paths: &crate::paths::ConfigPaths,
    source_name: &str,
    source_path: &str,
    agent_name: &str,
) {
    setup_source(fs, paths, source_name, source_path);
    fs.add_file(
        format!("{source_path}/agents/{agent_name}.md"),
        agent_content(agent_name, "A test agent"),
    );
}

/// A [`crate::paths::ConfigPaths`] rooted at fake `/home/testuser` directories,
/// bound to [`crate::platform::Platform::Claude`].
///
/// ```
/// use cmx_core::platform::Platform;
/// use cmx_core::test_support::test_paths;
/// use std::path::Path;
///
/// let paths = test_paths();
/// assert_eq!(paths.home_dir, Path::new("/home/testuser"));
/// assert_eq!(paths.config_dir, Path::new("/home/testuser/.config/context-mixer"));
/// assert_eq!(paths.platform, Platform::Claude);
/// ```
pub fn test_paths() -> crate::paths::ConfigPaths {
    use std::path::PathBuf;
    crate::paths::ConfigPaths::for_test(
        PathBuf::from("/home/testuser"),
        PathBuf::from("/home/testuser/.config/context-mixer"),
    )
}

/// Like [`test_paths`], bound to an explicit `platform`.
///
/// ```
/// use cmx_core::platform::Platform;
/// use cmx_core::test_support::test_paths_for;
/// use cmx_core::types::{ArtifactKind, InstallScope};
/// use std::path::PathBuf;
///
/// let skills =
///     test_paths_for(Platform::Hermes).install_dir(ArtifactKind::Skill, InstallScope::Global);
/// assert_eq!(skills, Some(PathBuf::from("/home/testuser/.hermes/skills")));
/// ```
pub fn test_paths_for(platform: crate::platform::Platform) -> crate::paths::ConfigPaths {
    use std::path::PathBuf;
    crate::paths::ConfigPaths::for_test_with_platform(
        PathBuf::from("/home/testuser"),
        PathBuf::from("/home/testuser/.config/context-mixer"),
        platform,
    )
}

/// Write an empty (default) `sources.json`.
///
/// ```
/// use cmx_core::config::load_sources;
/// use cmx_core::test_support::{TestContext, setup_empty_sources};
///
/// // A machine where cmx was used and no source is left.
/// let t = TestContext::new();
/// setup_empty_sources(&t.fs, &t.paths);
/// assert!(t.fs.file_exists(&t.paths.sources_path()));
/// assert!(load_sources(&t.fs, &t.paths)?.sources.is_empty());
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn setup_empty_sources(
    fs: &crate::gateway::fakes::FakeFilesystem,
    paths: &crate::paths::ConfigPaths,
) {
    let sources = crate::types::SourcesFile::default();
    fs.add_file(paths.sources_path(), serde_json::to_string_pretty(&sources).unwrap());
}

/// Write `sources.json` registering a single git-remote source.
///
/// ```
/// use cmx_core::config::load_sources;
/// use cmx_core::test_support::{TestContext, setup_source_git};
///
/// let t = TestContext::new();
/// let url = "https://example.com/team.git";
/// // `None`: the source was never updated.
/// setup_source_git(&t.fs, &t.paths, "team", url, "/clones/team", "main", None);
///
/// let sources = load_sources(&t.fs, &t.paths)?;
/// assert_eq!(sources.get_source("team")?.url.as_deref(), Some(url));
/// assert!(sources.get_source("team")?.last_updated.is_none());
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn setup_source_git(
    fs: &crate::gateway::fakes::FakeFilesystem,
    paths: &crate::paths::ConfigPaths,
    source_name: &str,
    url: &str,
    clone_path: impl Into<std::path::PathBuf>,
    branch: &str,
    last_updated: Option<String>,
) {
    let mut sources = crate::types::SourcesFile::default();
    sources
        .sources
        .insert(source_name.to_string(), make_git_entry(url, clone_path, branch, last_updated));
    fs.add_file(paths.sources_path(), serde_json::to_string_pretty(&sources).unwrap());
}

/// Write `sources.json` from a slice of pre-built `(name, entry)` pairs.
///
/// ```
/// use cmx_core::config::load_sources;
/// use cmx_core::test_support::{
///     TestContext, make_git_entry, make_local_entry, setup_sources_from_entries,
/// };
///
/// // For a test with sources of more than one type.
/// let t = TestContext::new();
/// let entries = [
///     ("mine", make_local_entry("/repos/mine", None)),
///     (
///         "team",
///         make_git_entry("https://example.com/team.git", "/clones/team", "main", None),
///     ),
/// ];
/// setup_sources_from_entries(&t.fs, &t.paths, &entries);
///
/// let sources = load_sources(&t.fs, &t.paths)?;
/// assert!(sources.get_source("mine")?.url.is_none());
/// assert!(sources.get_source("team")?.url.is_some());
/// # Ok::<(), cmx_core::error::CmxError>(())
/// ```
pub fn setup_sources_from_entries(
    fs: &crate::gateway::fakes::FakeFilesystem,
    paths: &crate::paths::ConfigPaths,
    entries: &[(&str, crate::types::SourceEntry)],
) {
    let mut sources = crate::types::SourcesFile::default();
    for (name, entry) in entries {
        sources.sources.insert(name.to_string(), entry.clone());
    }
    fs.add_file(paths.sources_path(), serde_json::to_string_pretty(&sources).unwrap());
}

/// Build an [`crate::context::AppContext`] from fake gateways and `paths`, with
/// no LLM client.
///
/// ```
/// use cmx_core::gateway::fakes::{FakeClock, FakeFilesystem, FakeGitClient};
/// use cmx_core::sharing::seen_platforms;
/// use cmx_core::test_support::{fixed_now, make_ctx, test_paths};
///
/// // For a test that prepares one of the fakes itself. `TestContext` does the rest.
/// let git = FakeGitClient {
///     should_fail: true,
///     ..FakeGitClient::new()
/// };
/// let (fs, clock, paths) = (FakeFilesystem::new(), FakeClock::at(fixed_now()), test_paths());
///
/// let ctx = make_ctx(&fs, &git, &clock, &paths);
/// assert!(ctx.git.pull(std::path::Path::new("/clones/team")).is_err());
/// assert!(seen_platforms(&ctx).is_empty());
/// ```
pub fn make_ctx<'a>(
    fs: &'a crate::gateway::fakes::FakeFilesystem,
    git: &'a crate::gateway::fakes::FakeGitClient,
    clock: &'a crate::gateway::fakes::FakeClock,
    paths: &'a crate::paths::ConfigPaths,
) -> crate::context::AppContext<'a> {
    crate::context::AppContext {
        fs,
        git,
        clock,
        paths,
        llm: None,
    }
}

/// An in-memory context for exercising an embedding tool's integration without
/// touching the real filesystem — bundles fake gateways with test paths, ready to
/// hand to [`TestContext::ctx`].
pub struct TestContext {
    /// The in-memory fake filesystem.
    pub fs: crate::gateway::fakes::FakeFilesystem,
    /// The fake git client (records calls without running git).
    pub git: crate::gateway::fakes::FakeGitClient,
    /// The fake clock, fixed at construction time.
    pub clock: crate::gateway::fakes::FakeClock,
    /// Fake config/install paths rooted under `/home/testuser`.
    pub paths: crate::paths::ConfigPaths,
}

impl TestContext {
    /// Build a `TestContext` bound to [`crate::platform::Platform::Claude`], with
    /// the clock fixed at [`fixed_now`].
    ///
    /// ```
    /// use cmx_core::skill_install::{BundledSkill, Scope, SkillInstaller, ToolIdentity};
    /// use cmx_core::test_support::TestContext;
    /// use std::path::Path;
    ///
    /// // Your own `init` command, or whatever installs the skill of your tool.
    /// fn init(ctx: &cmx_core::context::AppContext<'_>) -> anyhow::Result<String> {
    ///     let skill = BundledSkill::single_md("---\nname: mytool\n---\n# How to use mytool\n");
    ///     let installer = SkillInstaller::new(ToolIdentity::new("mytool", "1.0.0"));
    ///     let plan = installer.plan(&skill, Scope::Global, false, ctx)?;
    ///     Ok(installer.apply(&skill, &plan, ctx)?.to_string())
    /// }
    ///
    /// let t = TestContext::new();
    /// assert!(init(&t.ctx())?.starts_with("Installed mytool v1.0.0"));
    /// assert!(t.fs.file_exists(Path::new("/home/testuser/.claude/skills/mytool/SKILL.md")));
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn new() -> Self {
        Self::build(test_paths(), crate::gateway::fakes::FakeClock::at(fixed_now()))
    }

    /// Build a `TestContext` bound to an explicit `platform`, with the clock
    /// fixed at [`fixed_now`].
    ///
    /// ```
    /// use cmx_core::platform::Platform;
    /// use cmx_core::test_support::TestContext;
    /// use cmx_core::types::{ArtifactKind, InstallScope};
    /// use std::path::PathBuf;
    ///
    /// let t = TestContext::for_platform(Platform::Cursor);
    /// let skills = t.ctx().paths.install_dir(ArtifactKind::Skill, InstallScope::Global);
    /// assert_eq!(skills, Some(PathBuf::from("/home/testuser/.cursor/skills")));
    /// ```
    pub fn for_platform(platform: crate::platform::Platform) -> Self {
        Self::build(test_paths_for(platform), crate::gateway::fakes::FakeClock::at(fixed_now()))
    }

    /// Build a `TestContext` with the clock fixed at an explicit `time`.
    ///
    /// ```
    /// use cmx_core::gateway::Clock;
    /// use cmx_core::test_support::{TestContext, fixed_now};
    ///
    /// // For a tool that acts on the age of something, such as a source.
    /// let next_year = "2027-07-05T12:00:00Z".parse()?;
    /// let t = TestContext::at(next_year);
    /// assert_eq!(t.ctx().clock.now(), next_year);
    /// assert!(next_year > fixed_now());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn at(time: jiff::Timestamp) -> Self {
        Self::build(test_paths(), crate::gateway::fakes::FakeClock::at(time))
    }

    fn build(paths: crate::paths::ConfigPaths, clock: crate::gateway::fakes::FakeClock) -> Self {
        Self {
            fs: crate::gateway::fakes::FakeFilesystem::new(),
            git: crate::gateway::fakes::FakeGitClient::new(),
            clock,
            paths,
        }
    }

    /// Borrow an [`crate::context::AppContext`] backed by this context's fakes.
    ///
    /// ```
    /// use cmx_core::config::managed_platforms;
    /// use cmx_core::test_support::TestContext;
    ///
    /// let t = TestContext::new();
    /// let ctx = t.ctx();
    ///
    /// // What the fake is given now, the context reads.
    /// t.fs.add_file(t.paths.config_path(), r#"{"version": 1, "platforms": ["claude"]}"#);
    /// assert!(managed_platforms(ctx.fs, ctx.paths)?.is_some());
    /// # Ok::<(), cmx_core::error::CmxError>(())
    /// ```
    pub fn ctx(&self) -> crate::context::AppContext<'_> {
        make_ctx(&self.fs, &self.git, &self.clock, &self.paths)
    }
}

impl Default for TestContext {
    fn default() -> Self {
        Self::new()
    }
}
