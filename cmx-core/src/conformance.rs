//! Generator and replay tests for the language-neutral conformance fixtures under
//! `cmx-core/conformance/` that pin the behavior described in `cmx-core/SPEC.md`
//! (checksum, frontmatter, agent-transform, declared-version, version-guard,
//! paths, sharing, target-resolve, install-e2e).
//!
//! This crate is the fixtures' oracle: [`generate_conformance_fixtures`] derives them
//! from the in-memory `test-support` implementation and writes them through the
//! [`Filesystem`] it is given. Two gates confirm that the reference stays a faithful
//! source of truth. The tests in this module replay committed cases in memory, under
//! `cargo test`. [`conformance_drift`] generates the whole tree again in memory and
//! compares it with the committed one, under `generate-conformance-fixtures --check`.
//! The `cmx-core-ts` port runs the same fixtures via `bun test` to prove behavioral
//! parity.

use anyhow::{Context, Result, bail, ensure};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::config;
use crate::declared_version;
use crate::error::CmxError;
use crate::frontmatter;
use crate::gateway::Filesystem;
use crate::gateway::fakes::FakeFilesystem;
use crate::lockfile;
use crate::platform::Platform;
use crate::sharing;
use crate::skill_fs::{self, SkillFile};
use crate::skill_install::{
    BundledSkill, InstallPlan, Report, Scope, SkillInstaller, TargetAction, ToolIdentity,
};
use crate::targets;
use crate::test_support::TestContext;
use crate::types::{ArtifactKind, CmxConfig, InstallScope, LockEntry, LockFile, LockSource};
use crate::{agent, checksum};

const FIXTURE_TOOL_NAME: &str = "fixture-tool";
const FIXTURE_VERSION: &str = "2.4.6";

/// Generate the committed language-neutral conformance fixtures under `out` in `fs`.
///
/// An existing `out` is deleted first. The observable behavior always comes from
/// the in-memory `test-support` oracle and a fixed injected clock. `fs` receives
/// the fixture files and nothing else.
///
/// ```
/// use cmx_core::conformance::generate_conformance_fixtures;
/// use cmx_core::gateway::fakes::FakeFilesystem;
/// use std::path::Path;
///
/// let (fs, out) = (FakeFilesystem::new(), Path::new("/repo/conformance"));
/// fs.add_file("/repo/conformance/retired.json", "{}");
/// generate_conformance_fixtures(out, &fs)?;
///
/// assert!(fs.file_exists(&out.join("README.md")));
/// // A fixture that is not generated any more does not stay behind.
/// assert!(!fs.file_exists(&out.join("retired.json")));
/// # Ok::<(), anyhow::Error>(())
/// ```
pub fn generate_conformance_fixtures(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    recreate_dir(out, fs)?;
    write_readme(&out.join("README.md"), fs)?;
    generate_checksum_fixtures(&out.join("checksum"), fs)?;
    generate_frontmatter_fixtures(&out.join("frontmatter"), fs)?;
    generate_agent_transform_fixtures(&out.join("agent-transform"), fs)?;
    generate_declared_version_fixtures(&out.join("declared-version"), fs)?;
    generate_version_guard_fixtures(&out.join("version-guard"), fs)?;
    generate_paths_fixtures(&out.join("paths"), fs)?;
    generate_sharing_fixtures(&out.join("sharing"), fs)?;
    generate_target_resolve_fixtures(&out.join("target-resolve"), fs)?;
    generate_install_e2e_fixtures(&out.join("install-e2e"), fs)?;
    Ok(())
}

/// The files of a tree and their content, by path relative to its root.
type FileTree = BTreeMap<PathBuf, Vec<u8>>;

/// Say how the fixtures committed under `committed` in `fs` differ from what
/// [`generate_conformance_fixtures`] writes now, with one line for each file.
///
/// The new ones are generated in memory, so `fs` is only read. No lines means that
/// the committed fixtures are up to date.
///
/// ```
/// use cmx_core::conformance::{conformance_drift, generate_conformance_fixtures};
/// use cmx_core::gateway::{Filesystem, fakes::FakeFilesystem};
/// use std::path::Path;
///
/// let (fs, committed) = (FakeFilesystem::new(), Path::new("/repo/conformance"));
/// generate_conformance_fixtures(committed, &fs)?;
/// assert!(conformance_drift(committed, &fs)?.is_empty());
///
/// fs.remove_file(&committed.join("README.md"))?;
/// assert_eq!(conformance_drift(committed, &fs)?, ["README.md is missing"]);
/// # Ok::<(), anyhow::Error>(())
/// ```
pub fn conformance_drift(committed: &Path, fs: &dyn Filesystem) -> Result<Vec<String>> {
    let (memory, out) = (FakeFilesystem::new(), Path::new("/conformance"));
    generate_conformance_fixtures(out, &memory)?;
    Ok(drift(&read_tree(committed, fs)?, &read_tree(out, &memory)?))
}

/// Read every file below `root`. A folder without files is not in the result: git
/// cannot track one, so it is in a tree that was just generated and not in a checkout.
fn read_tree(root: &Path, fs: &dyn Filesystem) -> Result<FileTree> {
    let mut files = FileTree::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs.read_dir(&folder)? {
            if entry.is_dir {
                folders.push(entry.path);
            } else {
                let content = fs.read(&entry.path)?;
                files.insert(entry.path.strip_prefix(root)?.to_path_buf(), content);
            }
        }
    }
    Ok(files)
}

/// Compare two trees of fixtures. JSON files are compared by value, because ports
/// read them that way, and every other file by its bytes.
fn drift(committed: &FileTree, generated: &FileTree) -> Vec<String> {
    let paths: BTreeSet<_> = committed.keys().chain(generated.keys()).collect();
    paths
        .into_iter()
        .filter_map(|path| {
            let what = match (committed.get(path), generated.get(path)) {
                (None, _) => "is missing",
                (_, None) => "is not generated any more",
                (Some(old), Some(new)) if path.extension().is_some_and(|ext| ext == "json") => {
                    json_drift(old, new)?
                }
                (Some(old), Some(new)) => (old != new).then_some("has different bytes")?,
            };
            Some(format!("{} {what}", path.display()))
        })
        .collect()
}

fn json_drift(committed: &[u8], generated: &[u8]) -> Option<&'static str> {
    let value = |bytes| serde_json::from_slice::<Value>(bytes).ok();
    match (value(committed), value(generated)) {
        (None, _) => Some("is not valid JSON"),
        (old, new) => (old != new).then_some("has a different JSON value"),
    }
}

#[derive(Serialize, Deserialize)]
struct AgentTransformManifest {
    schema_version: u32,
    cases: Vec<AgentTransformCase>,
}

#[derive(Serialize, Deserialize)]
struct AgentTransformCase {
    name: String,
    description: String,
    input: AgentTransformInput,
    expected: AgentTransformExpected,
}

#[derive(Serialize, Deserialize)]
struct AgentTransformInput {
    artifact_name: String,
    version: String,
    markdown: String,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
struct AgentTransformExpected {
    reconciled_markdown: String,
    codex_toml: String,
    source_checksum: String,
    codex_checksum: String,
    /// `agent::preserved_frontmatter(codex_toml)`: the YAML the Codex document
    /// carries in its comment block, or `null` when it carries none.
    preserved_frontmatter: Option<String>,
}

/// The two inputs the agent-transform fixtures pin: a block-scalar description
/// beside an existing `metadata:` block, and a plain description whose only
/// preserved frontmatter is the reconciled version.
fn agent_transform_inputs() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        (
            "block-description-with-metadata",
            "A literal-block description (with a blank line and quotes) becomes one TOML string; the metadata block, with the reconciled version added, is preserved as comments.",
            "---\nname: fixture-agent\ndescription: |\n  Reviews code.\n\n  Use when a \"why\" is needed.\nmodel: gpt-5\nmetadata:\n  author: Fixture Author\n---\nReview carefully.\nReport \"why\".\n",
        ),
        (
            "plain-description-version-only",
            "A plain single-line description; the only preserved frontmatter is the metadata block reconciliation appends.",
            "---\nname: fixture-agent\ndescription: Reviews code\n---\nReview carefully.\n",
        ),
    ]
}

/// Run the agent-transform pipeline for one fixture input: reconcile the
/// version, convert to Codex TOML, checksum both, and read the preserved
/// frontmatter back.
fn observe_agent_transform(input: &AgentTransformInput) -> AgentTransformExpected {
    let reconciled = frontmatter::reconcile_document_version(&input.markdown, &input.version);
    let codex = agent::markdown_to_codex_toml(&reconciled, &input.artifact_name);
    AgentTransformExpected {
        source_checksum: checksum::checksum_bytes(reconciled.as_bytes()),
        codex_checksum: checksum::checksum_bytes(codex.as_bytes()),
        preserved_frontmatter: agent::preserved_frontmatter(&codex),
        reconciled_markdown: reconciled,
        codex_toml: codex,
    }
}

fn generate_agent_transform_fixtures(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;
    let cases = agent_transform_inputs()
        .into_iter()
        .map(|(name, description, markdown)| {
            let input = AgentTransformInput {
                artifact_name: "fixture-agent".to_string(),
                version: FIXTURE_VERSION.to_string(),
                markdown: markdown.to_string(),
            };
            AgentTransformCase {
                name: name.to_string(),
                description: description.to_string(),
                expected: observe_agent_transform(&input),
                input,
            }
        })
        .collect();
    let manifest = AgentTransformManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

fn fixed_time() -> Timestamp {
    "2026-07-05T12:00:00Z".parse().expect("fixed conformance timestamp is valid")
}

fn fixed_timestamp() -> String {
    crate::timestamp::to_rfc3339(fixed_time())
}

fn recreate_dir(path: &Path, fs: &dyn Filesystem) -> Result<()> {
    if fs.exists(path) {
        fs.remove_dir_all(path)?;
    }
    fs.create_dir_all(path)?;
    Ok(())
}

fn write_bytes(path: &Path, bytes: &[u8], fs: &dyn Filesystem) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs.create_dir_all(parent)?;
    }
    fs.write_bytes(path, bytes)?;
    Ok(())
}

fn write_json<T>(path: &Path, value: &T, fs: &dyn Filesystem) -> Result<()>
where
    T: Serialize,
{
    let bytes = serde_json::to_vec_pretty(value)?;
    write_bytes(path, &bytes, fs)
}

fn normalized_path_string(path: &Path) -> String {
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

fn bundle() -> BundledSkill {
    BundledSkill::from_files(vec![
        SkillFile::text(
            "SKILL.md",
            "---\nname: fixture-tool\ndescription: Fixture skill\nmetadata:\n  author: Fixture Bot\n---\n# Fixture skill\n",
        ),
        SkillFile::text("scripts/tool.py", "print('fixture tool')\n"),
    ])
}

fn tool_identity(version: &str) -> ToolIdentity {
    ToolIdentity::new(FIXTURE_TOOL_NAME, version)
}

fn installer(version: &str) -> SkillInstaller {
    SkillInstaller::new(tool_identity(version))
}

fn reconciled_files(skill: &BundledSkill, version: &str) -> Vec<SkillFile> {
    frontmatter::reconcile_skill_version(&skill.files, version)
}

fn bundled_checksum(skill: &BundledSkill, version: &str) -> String {
    skill_fs::checksum_bundled(&reconciled_files(skill, version))
}

fn skill_dest(paths: &crate::paths::ConfigPaths, scope: InstallScope) -> PathBuf {
    paths
        .with_platform(Platform::Claude)
        .require_install_dir(ArtifactKind::Skill, scope)
        .expect("claude supports skill installs")
        .join(FIXTURE_TOOL_NAME)
}

fn bundled_lock_entry(version: Option<&str>, checksum: &str) -> LockEntry {
    LockEntry {
        artifact_type: ArtifactKind::Skill,
        version: version.map(str::to_string),
        installed_at: fixed_timestamp(),
        source: LockSource {
            repo: format!("bundled:{FIXTURE_TOOL_NAME}"),
            path: format!("skills/{FIXTURE_TOOL_NAME}"),
        },
        source_checksum: checksum.to_string(),
        installed_checksum: checksum.to_string(),
    }
}

fn save_bundled_lock(
    test: &TestContext,
    scope: InstallScope,
    version: Option<&str>,
    checksum: &str,
) -> Result<()> {
    let mut packages = BTreeMap::new();
    packages.insert(FIXTURE_TOOL_NAME.to_string(), bundled_lock_entry(version, checksum));
    let lock = LockFile {
        version: 1,
        packages,
    };
    let paths = test.paths.with_platform(Platform::Claude);
    Ok(lockfile::save(&lock, scope, &test.fs, &paths)?)
}

fn write_bundle_version(
    test: &TestContext,
    scope: InstallScope,
    skill: &BundledSkill,
    version: &str,
) -> Result<String> {
    let files = reconciled_files(skill, version);
    let checksum = skill_fs::checksum_bundled(&files);
    skill_fs::write_skill_files(&skill_dest(&test.paths, scope), &files, &test.fs)?;
    Ok(checksum)
}

fn write_drifted_bundle_version(
    test: &TestContext,
    scope: InstallScope,
    skill: &BundledSkill,
    version: &str,
) -> Result<String> {
    let mut files = reconciled_files(skill, version);
    let checksum = skill_fs::checksum_bundled(&files);
    let drifted = files
        .iter_mut()
        .find(|file| file.rel_path == Path::new("scripts/tool.py"))
        .context("bundle contains scripts/tool.py")?;
    drifted.bytes = b"print('drifted local edit')\n".to_vec();
    skill_fs::write_skill_files(&skill_dest(&test.paths, scope), &files, &test.fs)?;
    Ok(checksum)
}

fn all_lock_paths(paths: &crate::paths::ConfigPaths, scope: InstallScope) -> BTreeSet<PathBuf> {
    Platform::ALL
        .iter()
        .map(|platform| paths.with_platform(*platform).lock_path(scope))
        .collect()
}

fn normalized_fixture_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.strip_prefix(Path::new("/"))
            .expect("absolute path always strips root")
            .to_path_buf()
    } else {
        PathBuf::from("project").join(path)
    }
}

fn snapshot_tree(test: &TestContext, scope: InstallScope) -> BTreeMap<PathBuf, Vec<u8>> {
    let lock_paths = all_lock_paths(&test.paths, scope);
    test.fs
        .snapshot_files()
        .into_iter()
        .filter(|(path, _)| !lock_paths.contains(path))
        .map(|(path, bytes)| (normalized_fixture_path(&path), bytes))
        .collect()
}

fn snapshot_locks(test: &TestContext, scope: InstallScope) -> Result<BTreeMap<String, Value>> {
    let mut locks = BTreeMap::new();
    for platform in Platform::ALL {
        let path = test.paths.with_platform(platform).lock_path(scope);
        if let Some(bytes) = test.fs.get_file_content(&path) {
            let name = path
                .file_name()
                .context("lock path has file name")?
                .to_string_lossy()
                .to_string();
            let value = serde_json::from_slice::<Value>(&bytes)
                .with_context(|| format!("parse fake lock {}", path.display()))?;
            locks.insert(name, value);
        }
    }
    Ok(locks)
}

fn write_tree_snapshot(
    root: &Path,
    files: &BTreeMap<PathBuf, Vec<u8>>,
    fs: &dyn Filesystem,
) -> Result<()> {
    fs.create_dir_all(root)?;
    for (rel_path, bytes) in files {
        write_bytes(&root.join(rel_path), bytes, fs)?;
    }
    Ok(())
}

fn write_lock_snapshot(
    root: &Path,
    locks: &BTreeMap<String, Value>,
    fs: &dyn Filesystem,
) -> Result<()> {
    fs.create_dir_all(root)?;
    for (name, value) in locks {
        write_json(&root.join(name), value, fs)?;
    }
    Ok(())
}

fn action_kind(action: &TargetAction) -> &'static str {
    match action {
        TargetAction::Install => "install",
        TargetAction::Update { .. } => "update",
        TargetAction::Skip => "skip",
        TargetAction::DriftedSkip { .. } => "drifted-skip",
        TargetAction::RefuseNewer { .. } => "refuse-newer",
        TargetAction::Downgrade { .. } => "downgrade",
    }
}

#[derive(Serialize)]
struct ActionSnapshot {
    kind: String,
    from: Option<String>,
    installed: Option<String>,
    will_write: bool,
    blocked: bool,
}

fn snapshot_action(action: &TargetAction) -> ActionSnapshot {
    match action {
        TargetAction::Install | TargetAction::Skip => ActionSnapshot {
            kind: action_kind(action).to_string(),
            from: None,
            installed: None,
            will_write: action.will_write(),
            blocked: action.is_blocked(),
        },
        TargetAction::Update { from } => ActionSnapshot {
            kind: action_kind(action).to_string(),
            from: from.clone(),
            installed: None,
            will_write: action.will_write(),
            blocked: action.is_blocked(),
        },
        TargetAction::DriftedSkip { installed } | TargetAction::RefuseNewer { installed } => {
            ActionSnapshot {
                kind: action_kind(action).to_string(),
                from: None,
                installed: Some(installed.clone()),
                will_write: action.will_write(),
                blocked: action.is_blocked(),
            }
        }
        TargetAction::Downgrade { from } => ActionSnapshot {
            kind: action_kind(action).to_string(),
            from: Some(from.clone()),
            installed: None,
            will_write: action.will_write(),
            blocked: action.is_blocked(),
        },
    }
}

#[derive(Serialize)]
struct ChecksumManifest {
    schema_version: u32,
    cases: Vec<ChecksumCase>,
}

#[derive(Serialize)]
struct ChecksumCase {
    name: String,
    description: String,
    input: InlineFilesInput,
    expected: ChecksumExpected,
}

#[derive(Serialize)]
struct InlineFilesInput {
    files: Vec<TextFixtureFile>,
}

#[derive(Serialize)]
struct TextFixtureFile {
    path: String,
    content_utf8: String,
}

#[derive(Serialize)]
struct ChecksumExpected {
    sha256: String,
    canonical_order: Vec<String>,
    canonical_included_paths: Vec<String>,
}

fn checksum_case(name: &str, description: &str, files: Vec<(&str, &str)>) -> ChecksumCase {
    let skill_files = files
        .iter()
        .map(|(path, content)| SkillFile::text(path, content))
        .collect::<Vec<_>>();
    let canonical = skill_fs::canonical_files(&skill_files);
    let canonical_order = canonical
        .iter()
        .map(|file| normalized_path_string(&file.rel_path))
        .collect::<Vec<_>>();
    let checksum = skill_fs::checksum_bundled(&skill_files);

    ChecksumCase {
        name: name.to_string(),
        description: description.to_string(),
        input: InlineFilesInput {
            files: files
                .into_iter()
                .map(|(path, content)| TextFixtureFile {
                    path: path.to_string(),
                    content_utf8: content.to_string(),
                })
                .collect(),
        },
        expected: ChecksumExpected {
            sha256: checksum,
            canonical_order: canonical_order.clone(),
            canonical_included_paths: canonical_order,
        },
    }
}

fn generate_checksum_fixtures(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;

    let string_sort = checksum_case(
        "string-sort-a-dot-slash",
        "Pins SPEC §11.4 string sorting for `a`, `a.b`, and `a/b` using an inline file set that cannot exist on disk.",
        vec![("a/b", "nested\n"), ("a.b", "dotted\n"), ("a", "bare\n")],
    );
    ensure!(
        string_sort.expected.canonical_order == vec!["a", "a.b", "a/b"],
        "checksum oracle no longer sorts `a`, `a.b`, `a/b` as SPEC §11.4 requires"
    );

    let filter = checksum_case(
        "canonical-filter",
        "Exercises dotfile, dotdir, transient-name, and `.pyc` filtering while leaving canonical files intact.",
        vec![
            ("SKILL.md", "# skill\n"),
            ("scripts/tool.py", "print('ok')\n"),
            (".hidden", "secret\n"),
            ("scripts/.env", "TOKEN=1\n"),
            ("node_modules/pkg/index.js", "vendored\n"),
            ("scripts/node_modules/pkg/index.js", "nested vendored\n"),
            ("__pycache__/tool.cpython-313.pyc", "compiled\n"),
            ("scripts/tool.pyc", "compiled\n"),
            (".DS_Store", "mac metadata\n"),
            ("nested/.git/config", "[core]\n"),
        ],
    );

    let manifest = ChecksumManifest {
        schema_version: 1,
        cases: vec![string_sort, filter],
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

#[derive(Serialize)]
struct FrontmatterManifest {
    schema_version: u32,
    cases: Vec<FrontmatterCase>,
}

#[derive(Serialize)]
struct FrontmatterCase {
    name: String,
    description: String,
    input: FrontmatterInput,
    expected: FrontmatterExpected,
}

#[derive(Serialize)]
struct FrontmatterInput {
    version: String,
    skill_md_path: String,
}

#[derive(Serialize)]
struct FrontmatterExpected {
    skill_md_path: String,
    byte_exact: bool,
    idempotent_second_pass: bool,
}

struct FrontmatterFixture<'a> {
    name: &'a str,
    description: &'a str,
    version: &'a str,
    input: Vec<u8>,
    idempotent_second_pass: bool,
}

fn reconcile_skill_md_bytes(input: &[u8], version: &str) -> Result<Vec<u8>> {
    let files = vec![SkillFile {
        rel_path: PathBuf::from("SKILL.md"),
        bytes: input.to_vec(),
    }];
    let reconciled = frontmatter::reconcile_skill_version(&files, version);
    reconciled
        .into_iter()
        .find(|file| file.rel_path == Path::new("SKILL.md"))
        .map(|file| file.bytes)
        .context("reconciled bundle still contains SKILL.md")
}

fn generate_frontmatter_fixtures(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;

    let fixtures = vec![
        FrontmatterFixture {
            name: "no-fence",
            description: "Leaves SKILL.md unchanged when no leading frontmatter fence exists.",
            version: FIXTURE_VERSION,
            input: b"# No frontmatter\n\nBody only.\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "empty-metadata-block",
            description: "Adds `metadata.version` using the default two-space indent when the metadata block is empty.",
            version: FIXTURE_VERSION,
            input: b"---\nname: Empty metadata\nmetadata:\n---\n# Body\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "existing-metadata-version",
            description: "Replaces an existing `metadata.version` value in place.",
            version: FIXTURE_VERSION,
            input: b"---\nname: Existing\nmetadata:\n  version: \"0.0.0\"\n  author: Test\n---\n# Body\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "shadowing-top-level-version",
            description: "Removes a shadowing top-level `version:` key and writes `metadata.version` instead.",
            version: FIXTURE_VERSION,
            input: b"---\nname: Shadow\nversion: 9.9.9\nmetadata:\n  author: Test\n---\n# Body\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "crlf-line-endings",
            description: "Captures the reference output for CRLF frontmatter input exactly as emitted by the Rust oracle.",
            version: FIXTURE_VERSION,
            input: b"---\r\nname: CrLf\r\nmetadata:\r\n  version: \"0.0.0\"\r\n---\r\n# Body\r\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "metadata-indent-four-spaces",
            description: "Inserts `metadata.version` using the indentation of the metadata block's first child.",
            version: FIXTURE_VERSION,
            input: b"---\nmetadata:\n    author: Test\n---\n# Body\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "folded-description-before-version",
            description: "Updates `metadata.version` without disturbing a folded `description:` block above it.",
            version: FIXTURE_VERSION,
            input: b"---\nmetadata:\n  description: >\n    line one\n    line two\n  version: \"0.0.0\"\n---\n# Body\n".to_vec(),
            idempotent_second_pass: false,
        },
        FrontmatterFixture {
            name: "idempotent-already-reconciled",
            description: "Re-running reconciliation against already-correct bytes yields the same byte stream.",
            version: FIXTURE_VERSION,
            input: format!(
                "---\nmetadata:\n  version: \"{FIXTURE_VERSION}\"\n  author: Test\n---\n# Body\n"
            )
            .into_bytes(),
            idempotent_second_pass: true,
        },
    ];

    let mut manifest_cases = Vec::new();
    for fixture in fixtures {
        let case_dir = out.join(fixture.name);
        let input_path = case_dir.join("input").join("SKILL.md");
        let expected_path = case_dir.join("expected").join("SKILL.md");
        let expected_bytes = reconcile_skill_md_bytes(&fixture.input, fixture.version)?;

        write_bytes(&input_path, &fixture.input, fs)?;
        write_bytes(&expected_path, &expected_bytes, fs)?;

        if fixture.idempotent_second_pass {
            let second_pass = reconcile_skill_md_bytes(&expected_bytes, fixture.version)?;
            ensure!(
                second_pass == expected_bytes,
                "frontmatter idempotency fixture `{}` no longer round-trips byte-for-byte",
                fixture.name
            );
        }

        manifest_cases.push(FrontmatterCase {
            name: fixture.name.to_string(),
            description: fixture.description.to_string(),
            input: FrontmatterInput {
                version: fixture.version.to_string(),
                skill_md_path: format!("{}/input/SKILL.md", fixture.name),
            },
            expected: FrontmatterExpected {
                skill_md_path: format!("{}/expected/SKILL.md", fixture.name),
                byte_exact: true,
                idempotent_second_pass: fixture.idempotent_second_pass,
            },
        });
    }

    let manifest = FrontmatterManifest {
        schema_version: 1,
        cases: manifest_cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

#[derive(Serialize)]
struct DeclaredVersionManifest {
    schema_version: u32,
    cases: Vec<DeclaredVersionCase>,
}

#[derive(Serialize)]
struct DeclaredVersionCase {
    name: String,
    description: String,
    input: DeclaredVersionInput,
    expected: DeclaredVersionExpected,
}

#[derive(Serialize)]
struct DeclaredVersionInput {
    document: String,
}

#[derive(Serialize)]
struct DeclaredVersionExpected {
    declared_version: Option<String>,
}

fn declared_version_inputs() -> Vec<(&'static str, &'static str, String)> {
    let cases = [
        (
            "metadata-version",
            "The version cmx-core itself writes.",
            "---\nname: a\nmetadata:\n  author: A\n  version: \"1.2.3\"\n---\n# A\n",
        ),
        (
            "top-level-version",
            "Without metadata.version, the top-level key counts.",
            "---\nname: a\nversion: 1.2.3 # ours\n---\n# A\n",
        ),
        (
            "metadata-wins-over-top-level",
            "metadata.version is read before a top-level version.",
            "---\nversion: 1.0.0\nmetadata:\n    version: '2.0.0'\n---\n# A\n",
        ),
        (
            "empty-metadata-version",
            "An empty metadata.version counts as absent.",
            "---\nversion: 1.0.0\nmetadata:\n  version:\n---\n# A\n",
        ),
        (
            "deeper-version-is-not-metadata-version",
            "Only a direct child of metadata counts.",
            "---\nmetadata:\n  requires:\n    version: 9.0.0\n---\n# A\n",
        ),
        (
            "crlf",
            "CRLF line endings.",
            "---\r\nmetadata:\r\n  version: \"1.2.3\"\r\n---\r\n# A\r\n",
        ),
        (
            "not-semver",
            "The value is returned as written; the version guard decides whether it can compare it.",
            "---\nversion: nightly\n---\n# A\n",
        ),
        (
            "no-version",
            "Frontmatter without a version.",
            "---\nname: a\n---\nversion: 9.0.0\n",
        ),
        ("no-frontmatter", "No frontmatter fence.", "# A\nversion: 9.0.0\n"),
        (
            "unclosed-frontmatter",
            "A frontmatter fence that never closes.",
            "---\nversion: 9.0.0\n# A\n",
        ),
        (
            "flow-metadata",
            "The reader is a YAML subset: a flow mapping is not read.",
            "---\nmetadata: {version: 9.0.0}\n---\n# A\n",
        ),
        (
            "codex-toml-without-preserved-frontmatter",
            "A Codex agent that cmx did not generate declares no version.",
            "name = \"a\"\nversion = \"9.0.0\"\n",
        ),
    ];
    let mut inputs: Vec<_> = cases
        .into_iter()
        .map(|(name, description, document)| (name, description, document.to_string()))
        .collect();
    inputs.push((
        "codex-toml",
        "A generated Codex agent declares the version in its preserved frontmatter.",
        agent::markdown_to_codex_toml(
            "---\nname: a\nmetadata:\n  version: \"1.2.3\"\n---\nHelp.\n",
            "a",
        ),
    ));
    inputs
}

fn generate_declared_version_fixtures(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;
    let cases = declared_version_inputs()
        .into_iter()
        .map(|(name, description, document)| DeclaredVersionCase {
            name: name.to_string(),
            description: description.to_string(),
            expected: DeclaredVersionExpected {
                declared_version: declared_version::read(&document),
            },
            input: DeclaredVersionInput { document },
        })
        .collect();
    let manifest = DeclaredVersionManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

#[derive(Serialize)]
struct VersionGuardManifest {
    schema_version: u32,
    cases: Vec<VersionGuardCase>,
}

#[derive(Serialize)]
struct VersionGuardCase {
    name: String,
    description: String,
    input: VersionGuardInput,
    expected: ActionSnapshot,
}

#[derive(Serialize)]
struct VersionGuardInput {
    bundled_version: String,
    tracked: bool,
    installed_version: Option<String>,
    /// The version in the installed `SKILL.md`, when it is not the bundled one.
    #[serde(skip_serializing_if = "Option::is_none")]
    declared_version: Option<String>,
    disk_state: String,
    force: bool,
}

fn observe_version_guard(input: &VersionGuardInput) -> Result<ActionSnapshot> {
    let test = TestContext::at(fixed_time());
    let skill = bundle();
    let bundled_version = input.bundled_version.as_str();
    let checksum = bundled_checksum(&skill, bundled_version);

    if input.tracked {
        let installed_version = input.installed_version.as_deref();
        save_bundled_lock(&test, InstallScope::Global, installed_version, &checksum)?;
    }

    match (input.disk_state.as_str(), input.declared_version.as_deref()) {
        ("missing", None) => {}
        ("matches-source", None) => {
            write_bundle_version(&test, InstallScope::Global, &skill, bundled_version)?;
        }
        ("drifted", None) => {
            write_drifted_bundle_version(&test, InstallScope::Global, &skill, bundled_version)?;
        }
        ("drifted", Some(declared)) => {
            write_bundle_version(&test, InstallScope::Global, &skill, declared)?;
        }
        (other, declared) => {
            bail!("unknown version-guard disk state `{other}` with declared version {declared:?}")
        }
    }

    let plan = installer(bundled_version).plan(&skill, Scope::Global, input.force, &test.ctx())?;
    ensure!(
        plan.targets.len() == 1,
        "version-guard fixtures expect a single target, got {}",
        plan.targets.len()
    );
    Ok(snapshot_action(&plan.targets[0].action))
}

fn version_guard_semver_install_inputs() -> Vec<(&'static str, &'static str, VersionGuardInput)> {
    vec![
        (
            "untracked-install",
            "No lock entry always plans an install.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: false,
                installed_version: None,
                declared_version: None,
                disk_state: "missing".to_string(),
                force: false,
            },
        ),
        (
            "tracked-version-absent-update",
            "A tracked entry with no installed version compares as Less and updates.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: None,
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: false,
            },
        ),
        (
            "older-update",
            "An older installed semver version updates.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some("1.9.0".to_string()),
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: false,
            },
        ),
        (
            "equal-missing-disk-install",
            "An equal tracked version with no on-disk copy installs again.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some(FIXTURE_VERSION.to_string()),
                declared_version: None,
                disk_state: "missing".to_string(),
                force: false,
            },
        ),
        (
            "equal-same-skip",
            "An equal tracked version with matching bytes skips.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some(FIXTURE_VERSION.to_string()),
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: false,
            },
        ),
        (
            "equal-drifted-skip",
            "An equal tracked version with local edits drift-skips when force is false.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some(FIXTURE_VERSION.to_string()),
                declared_version: None,
                disk_state: "drifted".to_string(),
                force: false,
            },
        ),
        (
            "equal-drifted-force-update",
            "An equal tracked version with local edits updates when force is true.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some(FIXTURE_VERSION.to_string()),
                declared_version: None,
                disk_state: "drifted".to_string(),
                force: true,
            },
        ),
    ]
}

fn version_guard_semver_newer_inputs() -> Vec<(&'static str, &'static str, VersionGuardInput)> {
    vec![
        (
            "newer-refuse",
            "A newer installed semver version blocks the plan without force.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some("9.0.0".to_string()),
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: false,
            },
        ),
        (
            "newer-force-downgrade",
            "A newer installed semver version downgrades when force is true.",
            VersionGuardInput {
                bundled_version: FIXTURE_VERSION.to_string(),
                tracked: true,
                installed_version: Some("9.0.0".to_string()),
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: true,
            },
        ),
    ]
}

fn version_guard_non_semver_inputs() -> Vec<(&'static str, &'static str, VersionGuardInput)> {
    vec![
        (
            "non-semver-equal-fallback",
            "Equal non-semver strings fall back to string equality and then to normal equal-version handling.",
            VersionGuardInput {
                bundled_version: "dev-build".to_string(),
                tracked: true,
                installed_version: Some("dev-build".to_string()),
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: false,
            },
        ),
        (
            "non-semver-unequal-fallback",
            "Unequal non-semver strings fall back to Less and update.",
            VersionGuardInput {
                bundled_version: "dev-build".to_string(),
                tracked: true,
                installed_version: Some("nightly".to_string()),
                declared_version: None,
                disk_state: "matches-source".to_string(),
                force: false,
            },
        ),
    ]
}

/// Name, description, bundled version, lock entry's version, declared version, force.
type DeclaredGuardCase = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
    &'static str,
    bool,
);

/// The installed `SKILL.md` declares a version other than the bundled one, as a
/// copy that another installer or another machine wrote does.
const DECLARED_GUARD_CASES: [DeclaredGuardCase; 15] = [
    (
        "untracked-declared-newer-refuse",
        "An untracked copy that declares a newer version blocks the plan without force.",
        FIXTURE_VERSION,
        None,
        "9.0.0",
        false,
    ),
    (
        "untracked-declared-newer-force-downgrade",
        "An untracked copy that declares a newer version downgrades when force is true.",
        FIXTURE_VERSION,
        None,
        "9.0.0",
        true,
    ),
    (
        "untracked-declared-older-install",
        "An untracked copy that declares an older version is installed over.",
        FIXTURE_VERSION,
        None,
        "1.9.0",
        false,
    ),
    (
        "untracked-declared-prerelease-install",
        "A pre-release of the bundled version is older than it.",
        FIXTURE_VERSION,
        None,
        "2.4.6-rc.1",
        false,
    ),
    (
        "untracked-declared-newer-than-bundled-prerelease-refuse",
        "The release is newer than a bundled pre-release of it.",
        "2.4.6-rc.1",
        None,
        "2.4.6",
        false,
    ),
    (
        "untracked-declared-build-metadata-install",
        "Build metadata does not make a version newer.",
        FIXTURE_VERSION,
        None,
        "2.4.6+local",
        false,
    ),
    (
        "untracked-declared-not-semver-install",
        "A declared version that is not strict semver is ignored.",
        FIXTURE_VERSION,
        None,
        "v9.0.0",
        false,
    ),
    (
        "untracked-declared-bundled-not-semver-install",
        "A bundled version that is not semver cannot be compared, so the declared version is ignored.",
        "dev-build",
        None,
        "9.0.0",
        false,
    ),
    (
        "stale-lock-declared-newer-refuse",
        "The lock entry is older than the bundle but the file is newer than both.",
        FIXTURE_VERSION,
        Some("1.9.0"),
        "9.0.0",
        false,
    ),
    (
        "stale-lock-declared-newer-force-downgrade",
        "Force downgrades from the version the file declares, not from the lock's.",
        FIXTURE_VERSION,
        Some("1.9.0"),
        "9.0.0",
        true,
    ),
    (
        "equal-lock-declared-newer-refuse",
        "The lock entry equals the bundle but the file is newer than both.",
        FIXTURE_VERSION,
        Some(FIXTURE_VERSION),
        "9.0.0",
        false,
    ),
    (
        "newer-lock-declared-newest-refuse",
        "The newer of the lock's version and the declared one is reported.",
        FIXTURE_VERSION,
        Some("9.0.0"),
        "10.0.0",
        false,
    ),
    (
        "newer-lock-declared-less-new-refuse",
        "A declared version below the lock's does not replace it.",
        FIXTURE_VERSION,
        Some("10.0.0"),
        "9.0.0",
        false,
    ),
    (
        "stale-lock-declared-below-bundled-update",
        "A file newer than the lock but older than the bundle updates from the lock's version.",
        FIXTURE_VERSION,
        Some("1.0.0"),
        "1.9.0",
        false,
    ),
    (
        "equal-lock-declared-older-drifted-skip",
        "A declared version below an equal lock entry is an ordinary local edit.",
        FIXTURE_VERSION,
        Some(FIXTURE_VERSION),
        "1.9.0",
        false,
    ),
];

fn version_guard_declared_inputs() -> Vec<(&'static str, &'static str, VersionGuardInput)> {
    DECLARED_GUARD_CASES
        .into_iter()
        .map(|(name, description, bundled, locked, declared, force)| {
            let input = VersionGuardInput {
                bundled_version: bundled.to_string(),
                tracked: locked.is_some(),
                installed_version: locked.map(str::to_string),
                declared_version: Some(declared.to_string()),
                disk_state: "drifted".to_string(),
                force,
            };
            (name, description, input)
        })
        .collect()
}

fn version_guard_inputs() -> Vec<(&'static str, &'static str, VersionGuardInput)> {
    let mut inputs = version_guard_semver_install_inputs();
    inputs.extend(version_guard_semver_newer_inputs());
    inputs.extend(version_guard_non_semver_inputs());
    inputs.extend(version_guard_declared_inputs());
    inputs
}

fn generate_version_guard_fixtures(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;
    let mut cases = Vec::new();
    for (name, description, input) in version_guard_inputs() {
        let expected = observe_version_guard(&input)?;
        cases.push(VersionGuardCase {
            name: name.to_string(),
            description: description.to_string(),
            input,
            expected,
        });
    }

    let manifest = VersionGuardManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

#[derive(Serialize)]
struct PathsManifest {
    schema_version: u32,
    cases: Vec<PathCase>,
}

#[derive(Serialize)]
struct PathCase {
    name: String,
    input: PathInput,
    expected: PathExpected,
}

#[derive(Serialize)]
struct PathInput {
    platform: String,
    kind: String,
    scope: String,
}

#[derive(Serialize)]
struct PathExpected {
    subpath: String,
    lockname: String,
}

fn generate_paths_fixtures(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;

    let mut cases = Vec::new();
    for scope in InstallScope::ALL {
        for platform in Platform::ALL {
            let paths = crate::paths::ConfigPaths::for_test_with_platform(
                PathBuf::from("/home/testuser"),
                PathBuf::from("/home/testuser/.config/context-mixer"),
                platform,
            );
            let subpath = platform
                .install_subpath(ArtifactKind::Skill, scope)
                .expect("every platform supports skills");
            let lockname = paths
                .lock_path(scope)
                .file_name()
                .context("lock path has file name")?
                .to_string_lossy()
                .to_string();

            cases.push(PathCase {
                name: format!("{}-{}", platform, scope.label()),
                input: PathInput {
                    platform: platform.to_string(),
                    kind: "skill".to_string(),
                    scope: scope.label().to_string(),
                },
                expected: PathExpected {
                    subpath: normalized_path_string(&subpath),
                    lockname,
                },
            });
        }
    }

    let manifest = PathsManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

#[derive(Serialize)]
struct SharingManifest {
    schema_version: u32,
    groups: Vec<GroupCase>,
    seen: Vec<SeenCase>,
    install: Vec<SharedInstallCase>,
    remove: Vec<RemoveCase>,
}

#[derive(Serialize)]
struct SharedInstallCase {
    name: String,
    description: String,
    selector: String,
    input: MachineInput,
    expected: SharedInstallExpected,
}

#[derive(Serialize)]
struct SharedInstallExpected {
    named_platforms: Vec<String>,
    recorded_versions: BTreeMap<String, Option<String>>,
}

#[derive(Serialize)]
struct GroupCase {
    name: String,
    input: PathInput,
    expected: GroupExpected,
}

#[derive(Serialize)]
struct GroupExpected {
    platforms: Vec<String>,
}

#[derive(Serialize)]
struct SeenCase {
    name: String,
    description: String,
    input: MachineInput,
    expected: SeenExpected,
}

#[derive(Serialize)]
struct SeenExpected {
    seen_platforms: Vec<String>,
}

#[derive(Serialize)]
struct RemoveCase {
    name: String,
    description: String,
    selector: Option<String>,
    input: MachineInput,
    expected: RemoveExpected,
}

/// Either what the remove did, or the message of the error that stopped it.
#[derive(Serialize)]
#[serde(untagged)]
enum RemoveExpected {
    Removed(RemovedExpected),
    Refused { error: String },
}

#[derive(Serialize)]
struct RemovedExpected {
    removed_dirs: Vec<String>,
    platforms_cleared: Vec<String>,
    removed_for: Vec<String>,
    remaining_records: Vec<String>,
}

/// What a machine looks like before the behavior under test runs.
#[derive(Serialize)]
struct MachineInput {
    config_platforms: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sources_json: Option<String>,
    home_dirs: Vec<String>,
    skill_dirs: Vec<String>,
    records: Vec<RecordInput>,
}

#[derive(Serialize)]
struct RecordInput {
    platform: String,
    kind: String,
    scope: String,
}

struct Machine {
    managed: &'static [Platform],
    /// The text of `sources.json`, or `None` when there is no such file.
    sources_json: Option<&'static str>,
    home_dirs: &'static [&'static str],
    skill_dirs: &'static [&'static str],
    records: &'static [(Platform, ArtifactKind, InstallScope)],
}

impl Machine {
    fn input(&self) -> MachineInput {
        let strings = |dirs: &[&str]| dirs.iter().map(ToString::to_string).collect();
        MachineInput {
            config_platforms: platform_names(self.managed),
            sources_json: self.sources_json.map(ToString::to_string),
            home_dirs: strings(self.home_dirs),
            skill_dirs: strings(self.skill_dirs),
            records: self
                .records
                .iter()
                .map(|(platform, kind, scope)| RecordInput {
                    platform: platform.to_string(),
                    kind: kind.to_string(),
                    scope: scope.label().to_string(),
                })
                .collect(),
        }
    }

    fn build(&self) -> Result<TestContext> {
        let test = TestContext::at(fixed_time());
        if !self.managed.is_empty() {
            let cfg = CmxConfig {
                platforms: self.managed.to_vec(),
                ..Default::default()
            };
            config::save_config(&cfg, &test.fs, &test.paths)?;
        }
        if let Some(text) = self.sources_json {
            test.fs.add_file(test.paths.sources_path(), text);
        }
        for dir in self.home_dirs {
            test.fs.create_dir_all(&test.paths.home_dir.join(dir))?;
        }
        for dir in self.skill_dirs {
            let copy = test.paths.home_dir.join(dir).join(FIXTURE_TOOL_NAME);
            skill_fs::write_skill_files(&copy, &bundle().files, &test.fs)?;
        }
        for &(platform, kind, scope) in self.records {
            let mut entry = bundled_lock_entry(Some("1.0.0"), "sha256:existing");
            entry.artifact_type = kind;
            let lock = LockFile {
                version: 1,
                packages: BTreeMap::from([(FIXTURE_TOOL_NAME.to_string(), entry)]),
            };
            lockfile::save(&lock, scope, &test.fs, &test.paths.with_platform(platform))?;
        }
        Ok(test)
    }
}

fn platform_names(platforms: &[Platform]) -> Vec<String> {
    platforms.iter().map(ToString::to_string).collect()
}

fn seen_inputs() -> Vec<(&'static str, &'static str, Machine)> {
    vec![
        (
            "config-folders",
            "A tool's own configuration folder is a trace of it.",
            Machine {
                managed: &[],
                sources_json: None,
                home_dirs: &[".codex", ".local/share/opencode", ".config/devin"],
                skill_dirs: &[],
                records: &[],
            },
        ),
        (
            "managed-and-recorded",
            "The managed list and a lock entry at either scope are traces too.",
            Machine {
                managed: &[Platform::Zed],
                sources_json: None,
                home_dirs: &[],
                skill_dirs: &[],
                records: &[
                    (Platform::Pi, ArtifactKind::Skill, InstallScope::Global),
                    (Platform::Crush, ArtifactKind::Skill, InstallScope::Local),
                ],
            },
        ),
        (
            "shared-folders-are-no-trace",
            "A folder that several tools read does not say which of them is present.",
            Machine {
                managed: &[],
                sources_json: None,
                home_dirs: &[],
                skill_dirs: &[".agents/skills", ".config/agents/skills"],
                records: &[],
            },
        ),
    ]
}

fn remove_inputs() -> Vec<(&'static str, &'static str, Option<Platform>, Machine)> {
    vec![
        (
            "every-reader-loses-its-entry",
            "Only Pi is managed, but Codex reads the same copy and recorded it.",
            None,
            Machine {
                managed: &[Platform::Pi],
                sources_json: None,
                home_dirs: &[".config/zed"],
                skill_dirs: &[".agents/skills", ".claude/skills"],
                records: &[
                    (Platform::Codex, ArtifactKind::Skill, InstallScope::Global),
                    (Platform::Claude, ArtifactKind::Skill, InstallScope::Global),
                ],
            },
        ),
        (
            "an-agent-of-the-same-name-stays-recorded",
            "The opencode entry is for an agent, so removing the skill leaves it.",
            None,
            Machine {
                managed: &[Platform::Codex],
                sources_json: None,
                home_dirs: &[],
                skill_dirs: &[".agents/skills"],
                records: &[
                    (Platform::Opencode, ArtifactKind::Agent, InstallScope::Global),
                    (Platform::Codex, ArtifactKind::Skill, InstallScope::Global),
                ],
            },
        ),
        (
            "a-selector-leaves-the-other-directories",
            "Pi is asked for, so Codex loses the copy it shares. Claude keeps its own.",
            Some(Platform::Pi),
            Machine {
                managed: &[Platform::Claude],
                sources_json: None,
                home_dirs: &[],
                skill_dirs: &[".agents/skills", ".claude/skills"],
                records: &[
                    (Platform::Codex, ArtifactKind::Skill, InstallScope::Global),
                    (Platform::Claude, ArtifactKind::Skill, InstallScope::Global),
                ],
            },
        ),
        (
            "an-unparseable-sources-file-stops-it",
            "Whether the bundled source is registered is unknown, so nothing is deleted.",
            Some(Platform::Claude),
            Machine {
                managed: &[],
                sources_json: Some("not JSON"),
                home_dirs: &[],
                skill_dirs: &[".claude/skills"],
                records: &[(Platform::Claude, ArtifactKind::Skill, InstallScope::Global)],
            },
        ),
    ]
}

fn shared_install_inputs() -> Vec<(&'static str, &'static str, Platform, Machine)> {
    vec![
        (
            "other-reader-with-an-entry-gets-the-new-one",
            "Pi recorded the older copy that Codex's install replaces. Zed only reads it.",
            Platform::Codex,
            Machine {
                managed: &[],
                sources_json: None,
                home_dirs: &[".config/zed"],
                skill_dirs: &[".agents/skills"],
                records: &[(Platform::Pi, ArtifactKind::Skill, InstallScope::Global)],
            },
        ),
        (
            "an-agent-entry-of-the-same-name-is-kept",
            "The opencode entry is for an agent, so installing the skill leaves it.",
            Platform::Codex,
            Machine {
                managed: &[],
                sources_json: None,
                home_dirs: &[],
                skill_dirs: &[],
                records: &[(Platform::Opencode, ArtifactKind::Agent, InstallScope::Global)],
            },
        ),
    ]
}

fn observe_shared_install(selector: Platform, machine: &Machine) -> Result<SharedInstallExpected> {
    let test = machine.build()?;
    let (skill, installer, ctx) = (bundle(), installer(FIXTURE_VERSION), test.ctx());
    let plan = installer.plan_for_platform(&skill, Scope::Global, false, Some(selector), &ctx)?;
    installer.apply(&skill, &plan, &ctx)?;
    let mut recorded_versions = BTreeMap::new();
    for platform in Platform::ALL {
        let paths = test.paths.with_platform(platform);
        let mut lock = lockfile::load(InstallScope::Global, &test.fs, &paths)?;
        if let Some(entry) = lock.packages.remove(FIXTURE_TOOL_NAME) {
            recorded_versions.insert(platform.to_string(), entry.version);
        }
    }
    Ok(SharedInstallExpected {
        named_platforms: platform_names(&plan.targets[0].named_platforms),
        recorded_versions,
    })
}

fn observe_remove(selector: Option<Platform>, machine: &Machine) -> Result<RemoveExpected> {
    let test = machine.build()?;
    let tool = installer(FIXTURE_VERSION);
    let report = match tool.remove_for_platform(Scope::Global, selector, &test.ctx()) {
        Ok(report) => report,
        // What a JSON parser says about the fault differs between the ports.
        Err(CmxError::Json { context, .. }) => {
            return Ok(RemoveExpected::Refused { error: context });
        }
        Err(error) => return Err(error.into()),
    };
    let mut remaining = Vec::new();
    for platform in Platform::ALL {
        let paths = test.paths.with_platform(platform);
        let lock = lockfile::load(InstallScope::Global, &test.fs, &paths)?;
        if lock.packages.contains_key(FIXTURE_TOOL_NAME) {
            remaining.push(platform);
        }
    }
    Ok(RemoveExpected::Removed(RemovedExpected {
        removed_dirs: report.removed_dirs.iter().map(|dir| normalized_path_string(dir)).collect(),
        platforms_cleared: platform_names(&report.platforms_cleared),
        removed_for: platform_names(&report.removed_for),
        remaining_records: platform_names(&remaining),
    }))
}

fn generate_sharing_fixtures(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;

    let mut groups = Vec::new();
    for kind in [ArtifactKind::Agent, ArtifactKind::Skill] {
        for scope in InstallScope::ALL {
            for platform in Platform::ALL {
                groups.push(GroupCase {
                    name: format!("{platform}-{kind}-{}", scope.label()),
                    input: PathInput {
                        platform: platform.to_string(),
                        kind: kind.to_string(),
                        scope: scope.label().to_string(),
                    },
                    expected: GroupExpected {
                        platforms: platform_names(&sharing::sharing(platform, kind, scope)),
                    },
                });
            }
        }
    }

    let mut seen = Vec::new();
    for (name, description, machine) in seen_inputs() {
        let test = machine.build()?;
        seen.push(SeenCase {
            name: name.to_string(),
            description: description.to_string(),
            input: machine.input(),
            expected: SeenExpected {
                seen_platforms: platform_names(&sharing::seen_platforms(&test.ctx())),
            },
        });
    }

    let mut install = Vec::new();
    for (name, description, selector, machine) in shared_install_inputs() {
        install.push(SharedInstallCase {
            name: name.to_string(),
            description: description.to_string(),
            selector: selector.to_string(),
            input: machine.input(),
            expected: observe_shared_install(selector, &machine)?,
        });
    }

    let mut remove = Vec::new();
    for (name, description, selector, machine) in remove_inputs() {
        remove.push(RemoveCase {
            name: name.to_string(),
            description: description.to_string(),
            selector: selector.map(|platform| platform.to_string()),
            input: machine.input(),
            expected: observe_remove(selector, &machine)?,
        });
    }

    let manifest = SharingManifest {
        schema_version: 1,
        groups,
        seen,
        install,
        remove,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

#[derive(Serialize)]
struct TargetResolveManifest {
    schema_version: u32,
    cases: Vec<TargetResolveCase>,
}

#[derive(Serialize)]
struct TargetResolveCase {
    name: String,
    description: String,
    input: TargetResolveInput,
    expected: TargetResolveExpected,
}

#[derive(Serialize)]
struct TargetResolveInput {
    scope: String,
    kind: String,
    selector: Option<String>,
    config_platforms: Vec<String>,
    non_empty_locks: Vec<String>,
}

/// Either the platforms, or the message of the error that refuses the selector.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum TargetResolveExpected {
    ResolvedPlatforms(Vec<String>),
    Error(String),
}

fn observe_target_resolution(
    kind: ArtifactKind,
    selector: Option<Platform>,
    config_platforms: &[Platform],
    non_empty_locks: &[Platform],
) -> Result<TargetResolveExpected> {
    let test = TestContext::at(fixed_time());
    if !config_platforms.is_empty() {
        let cfg = CmxConfig {
            platforms: config_platforms.to_vec(),
            ..Default::default()
        };
        config::save_config(&cfg, &test.fs, &test.paths)?;
    }

    for platform in non_empty_locks {
        let mut packages = BTreeMap::new();
        packages.insert(
            "existing-skill".to_string(),
            bundled_lock_entry(Some("1.0.0"), "sha256:existing"),
        );
        let lock = LockFile {
            version: 1,
            packages,
        };
        let paths = test.paths.with_platform(*platform);
        lockfile::save(&lock, InstallScope::Global, &test.fs, &paths)?;
    }

    match targets::resolve_targets(selector, kind, InstallScope::Global, &test.ctx()) {
        Ok(resolved) => Ok(TargetResolveExpected::ResolvedPlatforms(
            resolved.into_iter().map(|platform| platform.to_string()).collect(),
        )),
        Err(refused @ CmxError::UnsupportedArtifact { .. }) => {
            Ok(TargetResolveExpected::Error(refused.to_string()))
        }
        Err(error) => Err(error.into()),
    }
}

fn generate_target_resolve_fixtures(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;

    let fixtures = vec![
        (
            "fresh-machine",
            "With no managed set and no non-empty locks, installs target Claude only.",
            vec![],
            vec![],
            ArtifactKind::Skill,
            None,
        ),
        (
            "explicit-config-set",
            "A non-empty managed config set overrides inferred locks.",
            vec![Platform::Codex, Platform::Gemini],
            vec![Platform::Claude, Platform::Hermes],
            ArtifactKind::Skill,
            None,
        ),
        (
            "unmanaged-nonempty-lock-inference",
            "Without a managed config, installs target every platform whose lockfile is already non-empty.",
            vec![],
            vec![Platform::Codex, Platform::Hermes],
            ArtifactKind::Skill,
            None,
        ),
        (
            "explicit-codex-agent",
            "Explicit Codex agent target overrides a managed Claude set.",
            vec![Platform::Claude],
            vec![],
            ArtifactKind::Agent,
            Some(Platform::Codex),
        ),
        (
            "explicit-codex-skill",
            "Explicit Codex skill target overrides a managed Claude set.",
            vec![Platform::Claude],
            vec![],
            ArtifactKind::Skill,
            Some(Platform::Codex),
        ),
        (
            "explicit-platform-without-agents",
            "An explicit target that does not support the kind is an error; the managed set does not replace it.",
            vec![Platform::Claude],
            vec![],
            ArtifactKind::Agent,
            Some(Platform::Pi),
        ),
        (
            "implicit-agent-keeps-config",
            "Without a selector, agent installation retains managed Claude resolution.",
            vec![Platform::Claude],
            vec![],
            ArtifactKind::Agent,
            None,
        ),
        (
            "implicit-skill-keeps-config",
            "Without a selector, skill installation retains managed Claude resolution.",
            vec![Platform::Claude],
            vec![],
            ArtifactKind::Skill,
            None,
        ),
    ];

    let mut cases = Vec::new();
    for (name, description, config_platforms, non_empty_locks, kind, selector) in fixtures {
        let expected =
            observe_target_resolution(kind, selector, &config_platforms, &non_empty_locks)?;
        cases.push(TargetResolveCase {
            name: name.to_string(),
            description: description.to_string(),
            input: TargetResolveInput {
                scope: InstallScope::Global.label().to_string(),
                kind: kind.to_string(),
                selector: selector.map(|platform| platform.to_string()),
                config_platforms: config_platforms
                    .into_iter()
                    .map(|platform| platform.to_string())
                    .collect(),
                non_empty_locks: non_empty_locks
                    .into_iter()
                    .map(|platform| platform.to_string())
                    .collect(),
            },
            expected,
        });
    }

    let manifest = TargetResolveManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

#[derive(Serialize)]
struct InstallE2eManifest {
    schema_version: u32,
    cases: Vec<InstallE2eCase>,
}

#[derive(Serialize)]
struct InstallE2eCase {
    name: String,
    description: String,
    input: InstallE2eInput,
    expected: InstallE2eExpectedPaths,
}

#[derive(Serialize)]
struct InstallE2eInput {
    tool_name: String,
    tool_version: String,
    scope: String,
    force: bool,
    bundle_dir: String,
    pre_tree_dir: String,
    pre_locks_dir: String,
}

#[derive(Serialize)]
struct InstallE2eExpectedPaths {
    tree_dir: String,
    locks_dir: String,
    report_path: String,
}

#[derive(Serialize)]
struct PlanSnapshot {
    blocked: bool,
    cmx_present: bool,
    scope: String,
    source_checksum: String,
    targets: Vec<PlanTargetSnapshot>,
}

#[derive(Serialize)]
struct PlanTargetSnapshot {
    platform: String,
    dest_dir: String,
    action: ActionSnapshot,
    cmx_managed: bool,
    named_platforms: Vec<String>,
}

#[derive(Serialize)]
struct ReportSnapshot {
    tool_name: String,
    scope: String,
    source_registered: bool,
    targets: Vec<ReportTargetSnapshot>,
}

#[derive(Serialize)]
struct ReportTargetSnapshot {
    platform: String,
    dest_dir: String,
    action: ActionSnapshot,
    files_written: usize,
    installed_checksum: Option<String>,
    discarded_paths: Vec<String>,
    named_platforms: Vec<String>,
}

#[derive(Serialize)]
struct ApplySnapshot {
    status: String,
    error: Option<String>,
    report: Option<ReportSnapshot>,
}

#[derive(Serialize)]
struct InstallE2eReport {
    plan: PlanSnapshot,
    apply: ApplySnapshot,
}

fn snapshot_plan(plan: &InstallPlan) -> PlanSnapshot {
    PlanSnapshot {
        blocked: plan.is_blocked(),
        cmx_present: plan.cmx_present,
        scope: plan.scope.label().to_string(),
        source_checksum: plan.source_checksum.clone(),
        targets: plan
            .targets
            .iter()
            .map(|target| PlanTargetSnapshot {
                platform: target.platform.to_string(),
                dest_dir: normalized_path_string(&target.dest_dir),
                action: snapshot_action(&target.action),
                cmx_managed: target.cmx_managed,
                named_platforms: platform_names(&target.named_platforms),
            })
            .collect(),
    }
}

fn snapshot_report(report: &Report) -> ReportSnapshot {
    ReportSnapshot {
        tool_name: report.tool.name.clone(),
        scope: report.scope.label().to_string(),
        source_registered: report.source_registered,
        targets: report
            .targets
            .iter()
            .map(|target| ReportTargetSnapshot {
                platform: target.platform.to_string(),
                dest_dir: normalized_path_string(&target.dest_dir),
                action: snapshot_action(&target.action),
                files_written: target.files_written,
                installed_checksum: target.installed_checksum.clone(),
                discarded_paths: target
                    .discarded_paths
                    .iter()
                    .map(|path| normalized_path_string(path))
                    .collect(),
                named_platforms: platform_names(&target.named_platforms),
            })
            .collect(),
    }
}

struct InstallE2eFixture<'a> {
    name: &'a str,
    description: &'a str,
    tool_version: &'a str,
    force: bool,
    setup: fn(&TestContext, &BundledSkill) -> Result<()>,
}

fn setup_fresh_install(test: &TestContext, _skill: &BundledSkill) -> Result<()> {
    let _ = snapshot_locks(test, InstallScope::Global)?;
    Ok(())
}

fn setup_skip_identical(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    let checksum = write_bundle_version(test, InstallScope::Global, skill, FIXTURE_VERSION)?;
    save_bundled_lock(test, InstallScope::Global, Some(FIXTURE_VERSION), &checksum)
}

fn setup_drifted_skip(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    let checksum = bundled_checksum(skill, FIXTURE_VERSION);
    save_bundled_lock(test, InstallScope::Global, Some(FIXTURE_VERSION), &checksum)?;
    let _ = write_drifted_bundle_version(test, InstallScope::Global, skill, FIXTURE_VERSION)?;
    Ok(())
}

fn setup_update_from_older(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    let checksum = write_bundle_version(test, InstallScope::Global, skill, "1.0.0")?;
    save_bundled_lock(test, InstallScope::Global, Some("1.0.0"), &checksum)
}

fn setup_refuse_newer(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    let checksum = write_bundle_version(test, InstallScope::Global, skill, "9.0.0")?;
    save_bundled_lock(test, InstallScope::Global, Some("9.0.0"), &checksum)
}

fn setup_untracked_newer(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    write_bundle_version(test, InstallScope::Global, skill, "9.0.0").map(|_| ())
}

fn setup_untracked_older(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    write_bundle_version(test, InstallScope::Global, skill, "1.0.0").map(|_| ())
}

fn setup_untracked_unversioned(test: &TestContext, _skill: &BundledSkill) -> Result<()> {
    let files = [SkillFile::text(
        "SKILL.md",
        "---\nname: fixture-tool\n---\n# Hand-installed\n",
    )];
    let dest = skill_dest(&test.paths, InstallScope::Global);
    Ok(skill_fs::write_skill_files(&dest, &files, &test.fs)?)
}

fn setup_stale_lock_newer_file(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    let checksum = bundled_checksum(skill, "1.0.0");
    save_bundled_lock(test, InstallScope::Global, Some("1.0.0"), &checksum)?;
    setup_untracked_newer(test, skill)
}

/// Codex and Pi share `.agents/skills`. Codex has an entry for the edited copy;
/// Pi is in use, but has no entry for it.
fn setup_shared_dir_drifted(test: &TestContext, skill: &BundledSkill) -> Result<()> {
    let mut files = reconciled_files(skill, FIXTURE_VERSION);
    let entry = bundled_lock_entry(Some(FIXTURE_VERSION), &skill_fs::checksum_bundled(&files));
    let edited = files
        .iter_mut()
        .find(|file| file.rel_path == Path::new("scripts/tool.py"))
        .context("bundle contains scripts/tool.py")?;
    edited.bytes = b"print('drifted local edit')\n".to_vec();

    let codex = test.paths.with_platform(Platform::Codex);
    let dest = codex.require_install_dir(ArtifactKind::Skill, InstallScope::Global)?;
    skill_fs::write_skill_files(&dest.join(FIXTURE_TOOL_NAME), &files, &test.fs)?;
    for (paths, name) in [
        (codex, FIXTURE_TOOL_NAME),
        (test.paths.with_platform(Platform::Pi), "other-tool"),
    ] {
        let lock = LockFile {
            version: 1,
            packages: BTreeMap::from([(name.to_string(), entry.clone())]),
        };
        lockfile::save(&lock, InstallScope::Global, &test.fs, &paths)?;
    }
    Ok(())
}

fn run_install_e2e_case(
    root: &Path,
    fixture: &InstallE2eFixture<'_>,
    fs: &dyn Filesystem,
) -> Result<InstallE2eCase> {
    let test = TestContext::at(fixed_time());
    let skill = bundle();

    (fixture.setup)(&test, &skill)?;

    let pre_tree = snapshot_tree(&test, InstallScope::Global);
    let pre_locks = snapshot_locks(&test, InstallScope::Global)?;

    let case_dir = root.join(fixture.name);
    write_tree_snapshot(&case_dir.join("bundle"), &bundle_snapshot(&skill), fs)?;
    write_tree_snapshot(&case_dir.join("pre").join("tree"), &pre_tree, fs)?;
    write_lock_snapshot(&case_dir.join("pre").join("locks"), &pre_locks, fs)?;

    let installer = installer(fixture.tool_version);
    let plan = installer.plan(&skill, Scope::Global, fixture.force, &test.ctx())?;
    let plan_snapshot = snapshot_plan(&plan);

    let apply = match installer.apply(&skill, &plan, &test.ctx()) {
        Ok(report) => ApplySnapshot {
            status: "applied".to_string(),
            error: None,
            report: Some(snapshot_report(&report)),
        },
        Err(error) => ApplySnapshot {
            status: "blocked".to_string(),
            error: Some(error.to_string()),
            report: None,
        },
    };

    let expected_tree = snapshot_tree(&test, InstallScope::Global);
    let expected_locks = snapshot_locks(&test, InstallScope::Global)?;

    write_tree_snapshot(&case_dir.join("expected").join("tree"), &expected_tree, fs)?;
    write_lock_snapshot(&case_dir.join("expected").join("locks"), &expected_locks, fs)?;
    write_json(
        &case_dir.join("expected").join("report.json"),
        &InstallE2eReport {
            plan: plan_snapshot,
            apply,
        },
        fs,
    )?;

    Ok(InstallE2eCase {
        name: fixture.name.to_string(),
        description: fixture.description.to_string(),
        input: InstallE2eInput {
            tool_name: FIXTURE_TOOL_NAME.to_string(),
            tool_version: fixture.tool_version.to_string(),
            scope: InstallScope::Global.label().to_string(),
            force: fixture.force,
            bundle_dir: format!("{}/bundle", fixture.name),
            pre_tree_dir: format!("{}/pre/tree", fixture.name),
            pre_locks_dir: format!("{}/pre/locks", fixture.name),
        },
        expected: InstallE2eExpectedPaths {
            tree_dir: format!("{}/expected/tree", fixture.name),
            locks_dir: format!("{}/expected/locks", fixture.name),
            report_path: format!("{}/expected/report.json", fixture.name),
        },
    })
}

fn bundle_snapshot(skill: &BundledSkill) -> BTreeMap<PathBuf, Vec<u8>> {
    skill
        .files
        .iter()
        .map(|file| (file.rel_path.clone(), file.bytes.clone()))
        .collect()
}

fn install_e2e_fixtures() -> Vec<InstallE2eFixture<'static>> {
    vec![
        InstallE2eFixture {
            name: "fresh-install",
            description: "Fresh unmanaged install onto a machine with no existing locks.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_fresh_install,
        },
        InstallE2eFixture {
            name: "skip-identical",
            description: "Tracked current install with matching bytes skips cleanly.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_skip_identical,
        },
        InstallE2eFixture {
            name: "drifted-skip",
            description: "Tracked current install with local edits preserves those edits when force is false.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_drifted_skip,
        },
        InstallE2eFixture {
            name: "update-from-older",
            description: "Tracked older install updates to the bundled version.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_update_from_older,
        },
        InstallE2eFixture {
            name: "refuse-newer",
            description: "Tracked newer install blocks the plan without force.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_refuse_newer,
        },
        InstallE2eFixture {
            name: "force-downgrade",
            description: "Tracked newer install downgrades when force is true.",
            tool_version: FIXTURE_VERSION,
            force: true,
            setup: setup_refuse_newer,
        },
        InstallE2eFixture {
            name: "untracked-newer-refuse",
            description: "An untracked copy that declares a newer version blocks the plan and is left as it was.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_untracked_newer,
        },
        InstallE2eFixture {
            name: "untracked-newer-force-downgrade",
            description: "An untracked copy that declares a newer version is replaced when force is true.",
            tool_version: FIXTURE_VERSION,
            force: true,
            setup: setup_untracked_newer,
        },
        InstallE2eFixture {
            name: "untracked-older-install",
            description: "An untracked copy that declares an older version is installed over without force.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_untracked_older,
        },
        InstallE2eFixture {
            name: "untracked-unversioned-install",
            description: "An untracked copy that declares no version is installed over without force.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_untracked_unversioned,
        },
        InstallE2eFixture {
            name: "stale-lock-newer-file-refuse",
            description: "The lock names an older version but the installed file declares a newer one than the bundle.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_stale_lock_newer_file,
        },
        InstallE2eFixture {
            name: "shared-dir-drifted-skip",
            description: "Local edits to a directory that two platforms share are kept when only one of them has a lock entry.",
            tool_version: FIXTURE_VERSION,
            force: false,
            setup: setup_shared_dir_drifted,
        },
        InstallE2eFixture {
            name: "shared-dir-drifted-force",
            description: "Force replaces local edits to a shared directory and both platforms report what was discarded.",
            tool_version: FIXTURE_VERSION,
            force: true,
            setup: setup_shared_dir_drifted,
        },
    ]
}

fn generate_install_e2e_fixtures(out: &Path, fs: &dyn Filesystem) -> Result<()> {
    fs.create_dir_all(out)?;

    let mut cases = Vec::new();
    for fixture in &install_e2e_fixtures() {
        cases.push(run_install_e2e_case(out, fixture, fs)?);
    }

    let manifest = InstallE2eManifest {
        schema_version: 1,
        cases,
    };
    write_json(&out.join("manifest.json"), &manifest, fs)
}

fn write_readme(path: &Path, fs: &dyn Filesystem) -> Result<()> {
    write_bytes(path, README.as_bytes(), fs)
}

const README: &str = r#"# cmx-core conformance fixtures

These fixtures are the language-neutral correctness contract for `cmx-core` ports.
Every case is generated from the Rust reference implementation with:

```bash
cargo run -p cmx-core --features test-support --bin generate-conformance-fixtures
```

The generator is a dedicated `test-support` binary so regeneration is explicit and reproducible, while the drift guard reuses the same library function in CI.

## Fixed environment

- Fixed clock: `2026-07-05T12:00:00+00:00`
- Virtual home: `/home/testuser`
- Global config root: `/home/testuser/.config/context-mixer`
- Local project root mapping: relative install paths are stored under `project/` in fixture trees

Tree snapshots use real files on disk. Absolute paths are stored without the leading `/`, so `/home/testuser/.claude/skills/fixture-tool/SKILL.md` appears as `home/testuser/.claude/skills/fixture-tool/SKILL.md`.

Lockfile expectations are stored as parsed JSON values, not byte-for-byte serialized text. Future ports must compare lockfiles as JSON values with sorted package keys.

## Layout

```text
cmx-core/conformance/
  README.md
  checksum/
  frontmatter/
  agent-transform/
  declared-version/
  version-guard/
  paths/
  sharing/
  target-resolve/
  install-e2e/
```

Each category has one `manifest.json` that defines the schema for its cases. Inputs and expected outputs are separated explicitly.

## Category schemas

### `checksum/manifest.json`

Schema:

```json
{
  "schema_version": 1,
  "cases": [
    {
      "name": "string-sort-a-dot-slash",
      "description": "human-readable note",
      "input": {
        "files": [
          { "path": "a", "content_utf8": "bare\n" }
        ]
      },
      "expected": {
        "sha256": "sha256:...",
        "canonical_order": ["a", "a.b", "a/b"],
        "canonical_included_paths": ["a", "a.b", "a/b"]
      }
    }
  ]
}
```

Notes:

- Checksum cases use inline UTF-8 file sets because some parity cases, such as `a` plus `a/b`, cannot exist simultaneously on a real filesystem tree.
- `canonical_order` and `canonical_included_paths` are the reference's filtered, sorted input to the hash.

### `frontmatter/manifest.json`

Schema:

```json
{
  "schema_version": 1,
  "cases": [
    {
      "name": "existing-metadata-version",
      "description": "human-readable note",
      "input": {
        "version": "2.4.6",
        "skill_md_path": "existing-metadata-version/input/SKILL.md"
      },
      "expected": {
        "skill_md_path": "existing-metadata-version/expected/SKILL.md",
        "byte_exact": true,
        "idempotent_second_pass": false
      }
    }
  ]
}
```

The `input/` and `expected/` files are real `SKILL.md` byte fixtures. Ports must compare the expected output byte-for-byte.

### `agent-transform/manifest.json`

Pins the generated-agent path: version reconciliation in the source markdown,
Codex TOML transformation, separate checksums for the portable source and
platform-specific installed bytes, and the frontmatter read back from the
Codex document's preserved comment block.

Schema:

```json
{
  "schema_version": 1,
  "cases": [
    {
      "name": "plain-description-version-only",
      "description": "human-readable note",
      "input": {
        "artifact_name": "fixture-agent",
        "version": "2.4.6",
        "markdown": "---\nname: fixture-agent\n..."
      },
      "expected": {
        "reconciled_markdown": "---\nname: fixture-agent\n...",
        "codex_toml": "name = \"fixture-agent\"\ndescription = \"Reviews code\"\n...",
        "source_checksum": "sha256:...",
        "codex_checksum": "sha256:...",
        "preserved_frontmatter": "metadata:\n  version: \"2.4.6\"\n"
      }
    }
  ]
}
```

`reconciled_markdown` is `reconcile_document_version(markdown, version)`;
`codex_toml` is `markdown_to_codex_toml(reconciled_markdown, artifact_name)`;
the checksums hash those two strings' bytes; `preserved_frontmatter` is
`preserved_frontmatter(codex_toml)` — a string, or `null` when the TOML has no
`# ---` block. All five are compared exactly.

### `declared-version/manifest.json`

Pins the version that an installed `SKILL.md` or agent file declares about
itself, as the version guard reads it.

Schema:

```json
{
  "schema_version": 1,
  "cases": [
    {
      "name": "metadata-version",
      "description": "human-readable note",
      "input": {
        "document": "---\nname: a\nmetadata:\n  version: \"1.2.3\"\n---\n# A\n"
      },
      "expected": {
        "declared_version": "1.2.3"
      }
    }
  ]
}
```

`declared_version` is `null` when the document declares none.

### `version-guard/manifest.json`

Schema:

```json
{
  "schema_version": 1,
  "cases": [
    {
      "name": "equal-drifted-skip",
      "description": "human-readable note",
      "input": {
        "bundled_version": "2.4.6",
        "tracked": true,
        "installed_version": "2.4.6",
        "disk_state": "drifted",
        "force": false
      },
      "expected": {
        "kind": "drifted-skip",
        "from": null,
        "installed": "2.4.6",
        "will_write": false,
        "blocked": false
      }
    }
  ]
}
```

`disk_state` is one of `missing`, `matches-source`, or `drifted`. `input` also has
`declared_version` when the installed `SKILL.md` declares a version other than the
bundled one.

### `paths/manifest.json`

Schema:

```json
{
  "schema_version": 1,
  "cases": [
    {
      "name": "copilot-global",
      "input": {
        "platform": "copilot",
        "kind": "skill",
        "scope": "global"
      },
      "expected": {
        "subpath": ".copilot/skills",
        "lockname": "cmx-lock-copilot.json"
      }
    }
  ]
}
```

This category covers every platform in `Platform::ALL` at both scopes.

### `sharing/manifest.json`

Four lists of cases:

- `groups`: for a platform, kind, and scope, `expected.platforms` is every platform that installs into the same directory, itself included, in platform order. Empty when the platform does not support the kind.
- `seen`: `expected.seen_platforms` is the platforms there is a trace of on the machine in `input`.
- `install`: `fixture-tool` 2.4.6 is installed for the `selector` platform at global scope, without force. `expected` is the platforms its plan names and the version each lock file then records for `fixture-tool`.
- `remove`: `fixture-tool` is removed at global scope for the `selector` platform, or for the default targets when it is `null`. `expected` is what the installer reports, and the platforms that still have an entry for `fixture-tool` afterwards. When the operation fails, `expected` has only `error`, the start of the message of the error, and every file must be as it was before. The rest of the message is the fault as the JSON parser of the port describes it.

The machine in `input`: `config_platforms` is the managed list, `sources_json` is the text of `sources.json` when there is one, `home_dirs` are empty folders under the home directory, `skill_dirs` are the folders under the home directory that hold a copy of `fixture-tool`, and `records` are the lock files that have a version 1.0.0 entry named `fixture-tool`.

### `target-resolve/manifest.json`

Schema:

```json
{
  "schema_version": 1,
  "cases": [
    {
      "name": "fresh-machine",
      "description": "human-readable note",
      "input": {
        "scope": "global",
        "kind": "skill",
        "selector": null,
        "config_platforms": [],
        "non_empty_locks": []
      },
      "expected": {
        "resolved_platforms": ["claude"]
      }
    }
  ]
}
```

`selector` is `null` for inferred targets or a platform name for an explicit
target. `kind` is `agent` or `skill`. `non_empty_locks` lists the platforms
whose scope-specific lockfiles were pre-populated before resolution. When the
explicit target does not support the kind, `expected` has only `error`, the
message of the error, and no `resolved_platforms`. The explicit and implicit
Codex cases are also replayed through both artifact installers' plan/apply APIs.

### `install-e2e/manifest.json`

Schema:

```json
{
  "schema_version": 1,
  "cases": [
    {
      "name": "fresh-install",
      "description": "human-readable note",
      "input": {
        "tool_name": "fixture-tool",
        "tool_version": "2.4.6",
        "scope": "global",
        "force": false,
        "bundle_dir": "fresh-install/bundle",
        "pre_tree_dir": "fresh-install/pre/tree",
        "pre_locks_dir": "fresh-install/pre/locks"
      },
      "expected": {
        "tree_dir": "fresh-install/expected/tree",
        "locks_dir": "fresh-install/expected/locks",
        "report_path": "fresh-install/expected/report.json"
      }
    }
  ]
}
```

Case contents:

- `bundle/` is the original bundled skill file set before frontmatter reconciliation.
- `pre/tree/` is the non-lock virtual filesystem tree before `plan`/`apply`.
- `pre/locks/` stores any pre-existing lockfiles as JSON values, keyed by lock filename.
- `expected/tree/` and `expected/locks/` are the post-apply filesystem state.
- `expected/report.json` contains:
  - `plan`: the observed plan snapshot from the Rust oracle
  - `apply.status`: `applied` or `blocked`
  - `apply.error`: present only for blocked runs
  - `apply.report`: the normalized Rust `Report` snapshot for successful applies

Ports should materialize `bundle/`, `pre/tree/`, and `pre/locks/` into an isolated test root, execute the equivalent operation, then compare the resulting tree, lock JSON values, and normalized report against `expected/`.

## Drift guard

The same command with `-- --check` at its end changes nothing. It generates this entire tree again in memory, compares it with the committed fixtures, and fails when they differ. JSON files are compared by parsed value; all other files are compared byte-for-byte. It is one of the quality gates.
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifact_install::{
        ArtifactIdentity, ArtifactInstallPlan, ArtifactInstaller, BundledArtifact,
    };

    fn file_tree(files: &[(&str, &str)]) -> FileTree {
        files
            .iter()
            .map(|(path, content)| (PathBuf::from(path), content.as_bytes().to_vec()))
            .collect()
    }

    #[test]
    fn equal_trees_have_no_drift() {
        let tree = file_tree(&[("a/case.json", "{\"a\": 1}"), ("README.md", "# Cases\n")]);
        assert_eq!(drift(&tree, &tree), Vec::<String>::new());
    }

    #[test]
    fn a_file_that_only_one_tree_has_is_drift() {
        let (one, both) =
            (file_tree(&[("a.md", "")]), file_tree(&[("a.md", ""), ("cases/b.md", "")]));
        assert_eq!(drift(&one, &both), ["cases/b.md is missing"]);
        assert_eq!(drift(&both, &one), ["cases/b.md is not generated any more"]);
    }

    #[test]
    fn json_is_compared_by_value() {
        let generated = file_tree(&[("case.json", "{\"a\": 1, \"b\": [2]}")]);
        let against = |text| drift(&file_tree(&[("case.json", text)]), &generated);
        assert_eq!(against("{\n  \"b\": [2],\n  \"a\": 1\n}\n"), Vec::<String>::new());
        assert_eq!(against("{\"a\": 1, \"b\": []}"), ["case.json has a different JSON value"]);
        assert_eq!(against("{\"a\": 1"), ["case.json is not valid JSON"]);
    }

    #[test]
    fn other_files_are_compared_by_their_bytes() {
        let (unix, dos) = (file_tree(&[("SKILL.md", "a\n")]), file_tree(&[("SKILL.md", "a\r\n")]));
        assert_eq!(drift(&unix, &dos), ["SKILL.md has different bytes"]);
    }

    #[test]
    fn the_committed_tree_is_compared_with_a_new_one_and_left_alone() {
        let (fs, committed) = (FakeFilesystem::new(), Path::new("/repo/conformance"));
        generate_conformance_fixtures(committed, &fs).unwrap();
        fs.remove_dir_all(&committed.join("checksum")).unwrap();
        fs.add_file(committed.join("install-e2e/old/case.json"), "{}");
        fs.add_file(committed.join("paths/manifest.json"), "{}");
        fs.add_dir(committed.join("empty"));
        let before = fs.snapshot_files();

        assert_eq!(
            conformance_drift(committed, &fs).unwrap(),
            [
                "checksum/manifest.json is missing",
                "install-e2e/old/case.json is not generated any more",
                "paths/manifest.json has a different JSON value",
            ]
        );
        assert_eq!(fs.snapshot_files(), before);
    }

    #[test]
    fn committed_fixtures_that_cannot_be_found_are_an_error_or_drift() {
        let fs = FakeFilesystem::new();
        conformance_drift(Path::new("/nowhere"), &fs).unwrap_err();
        fs.add_dir("/empty");
        let drift = conformance_drift(Path::new("/empty"), &fs).unwrap();
        assert!(drift.contains(&"README.md is missing".to_string()), "{drift:?}");
    }

    #[test]
    fn agent_transform_cases_replay_against_the_committed_manifest() {
        let manifest: AgentTransformManifest =
            serde_json::from_str(include_str!("../conformance/agent-transform/manifest.json"))
                .unwrap();
        assert_eq!(manifest.schema_version, 1);
        assert_eq!(manifest.cases.len(), 2, "both fixture inputs are pinned");
        for case in &manifest.cases {
            assert_eq!(
                observe_agent_transform(&case.input),
                case.expected,
                "case `{}` drifted from the committed expectation",
                case.name
            );
        }
    }

    #[test]
    fn declared_versions_are_what_each_document_says() {
        let read: Vec<_> = declared_version_inputs()
            .into_iter()
            .map(|(name, _, document)| (name, declared_version::read(&document)))
            .collect();
        let expected = [
            ("metadata-version", Some("1.2.3")),
            ("top-level-version", Some("1.2.3")),
            ("metadata-wins-over-top-level", Some("2.0.0")),
            ("empty-metadata-version", Some("1.0.0")),
            ("deeper-version-is-not-metadata-version", None),
            ("crlf", Some("1.2.3")),
            ("not-semver", Some("nightly")),
            ("no-version", None),
            ("no-frontmatter", None),
            ("unclosed-frontmatter", None),
            ("flow-metadata", None),
            ("codex-toml-without-preserved-frontmatter", None),
            ("codex-toml", Some("1.2.3")),
        ]
        .map(|(name, version)| (name, version.map(str::to_string)));
        assert_eq!(read, expected);
    }

    #[test]
    fn a_newer_declared_version_is_guarded_and_nothing_else_changes() {
        let decided: Vec<_> = version_guard_declared_inputs()
            .into_iter()
            .map(|(name, _, input)| {
                let action = observe_version_guard(&input).unwrap();
                let version = action.from.or(action.installed);
                (name, action.kind, version)
            })
            .collect();
        let expected = [
            ("untracked-declared-newer-refuse", "refuse-newer", Some("9.0.0")),
            ("untracked-declared-newer-force-downgrade", "downgrade", Some("9.0.0")),
            ("untracked-declared-older-install", "install", None),
            ("untracked-declared-prerelease-install", "install", None),
            (
                "untracked-declared-newer-than-bundled-prerelease-refuse",
                "refuse-newer",
                Some("2.4.6"),
            ),
            ("untracked-declared-build-metadata-install", "install", None),
            ("untracked-declared-not-semver-install", "install", None),
            ("untracked-declared-bundled-not-semver-install", "install", None),
            ("stale-lock-declared-newer-refuse", "refuse-newer", Some("9.0.0")),
            ("stale-lock-declared-newer-force-downgrade", "downgrade", Some("9.0.0")),
            ("equal-lock-declared-newer-refuse", "refuse-newer", Some("9.0.0")),
            ("newer-lock-declared-newest-refuse", "refuse-newer", Some("10.0.0")),
            ("newer-lock-declared-less-new-refuse", "refuse-newer", Some("10.0.0")),
            ("stale-lock-declared-below-bundled-update", "update", Some("1.0.0")),
            ("equal-lock-declared-older-drifted-skip", "drifted-skip", Some("2.4.6")),
        ]
        .map(|(name, kind, version)| (name, kind.to_string(), version.map(str::to_string)));
        assert_eq!(decided, expected);
    }

    #[test]
    fn a_refused_target_replays_shared_fixtures() {
        let manifest: Value =
            serde_json::from_str(include_str!("../conformance/target-resolve/manifest.json"))
                .unwrap();
        let mut replayed = 0;
        for case in manifest["cases"].as_array().unwrap() {
            let Some(expected) = case["expected"]["error"].as_str() else {
                continue;
            };
            let name = case["name"].as_str().unwrap();
            assert_eq!(case["input"]["kind"], "agent", "{name}");
            let selector = case["input"]["selector"].as_str().unwrap();
            let selector = Platform::ALL.into_iter().find(|p| p.slug() == selector).unwrap();
            let refused = ArtifactInstaller::new(ArtifactIdentity::new("helper", "1.0.0"))
                .plan_for_platform(
                    &BundledArtifact::agent("---\ndescription: Helps\n---\nBe helpful.\n"),
                    Scope::Global,
                    false,
                    Some(selector),
                    &TestContext::at(fixed_time()).ctx(),
                )
                .err()
                .unwrap();
            assert_eq!(refused.to_string(), expected, "{name}");
            replayed += 1;
        }
        assert_eq!(replayed, 1);
    }

    #[test]
    fn explicit_and_implicit_installer_targets_replay_shared_fixtures() {
        let manifest: Value =
            serde_json::from_str(include_str!("../conformance/target-resolve/manifest.json"))
                .unwrap();
        for case in manifest["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            if !name.starts_with("explicit-codex-") && !name.starts_with("implicit-") {
                continue;
            }
            let test = TestContext::at(fixed_time());
            config::save_config(
                &CmxConfig {
                    platforms: vec![Platform::Claude],
                    ..Default::default()
                },
                &test.fs,
                &test.paths,
            )
            .unwrap();
            let kind = case["input"]["kind"].as_str().unwrap();
            let selector = case["input"]["selector"].as_str().map(|_| Platform::Codex);
            let bundle = if kind == "agent" {
                BundledArtifact::agent("---\nname: helper\ndescription: Helps\n---\nBe helpful.\n")
            } else {
                BundledArtifact::skill_md("---\nname: helper\ndescription: Helps\n---\n# Helper\n")
            };
            let installer = ArtifactInstaller::new(ArtifactIdentity::new("helper", "1.0.0"));
            let plan = installer
                .plan_for_platform(&bundle, Scope::Global, false, selector, &test.ctx())
                .unwrap();
            let platforms: Vec<String> = match &plan {
                ArtifactInstallPlan::Agent(plan) => {
                    plan.targets.iter().map(|t| t.platform.to_string()).collect()
                }
                ArtifactInstallPlan::Skill(plan) => {
                    plan.targets.iter().map(|t| t.platform.to_string()).collect()
                }
            };
            assert_eq!(
                platforms,
                vec![case["expected"]["resolved_platforms"][0].as_str().unwrap()],
                "{name}"
            );
            installer.apply(&bundle, &plan, &test.ctx()).unwrap();
            let platform = selector.unwrap_or(Platform::Claude);
            let kind = if kind == "agent" {
                ArtifactKind::Agent
            } else {
                ArtifactKind::Skill
            };
            let dest = test
                .paths
                .with_platform(platform)
                .require_installed_artifact_path(kind, "helper", InstallScope::Global)
                .unwrap();
            assert!(test.fs.exists(&dest), "{name}");
            if kind == ArtifactKind::Agent && platform == Platform::Codex {
                assert!(
                    test.fs
                        .read_to_string(&dest)
                        .unwrap()
                        .contains("developer_instructions = \"Be helpful.\"")
                );
            }
            let lock =
                lockfile::load(InstallScope::Global, &test.fs, &test.paths.with_platform(platform))
                    .unwrap();
            assert!(lock.packages.contains_key("helper"), "{name}");
        }
    }
}
