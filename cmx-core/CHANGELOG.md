# Changelog — cmx-core

All notable changes to the `cmx-core` library will be documented in this file.
This covers **both** ports, which are released in lockstep at the same version:
the Rust crate (`cmx-core` on crates.io, tagged `cmx-core-v*`) and the
TypeScript port (`cmx-core` on npm, tagged `cmx-core-ts-v*`). See the repo
`AGENTS.md` § "cmx-core & cmx-core-ts" for the parity and release policy.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Rust: `gateway::fakes::FakeFilesystem::set_fail_on_read`, to make every read of one file
  or folder fail.
- Conformance: the `sharing` case `an-unparseable-sources-file-stops-it`, where `expected`
  has an `error` in place of the report, and `input` has the new optional field
  `sources_json`.
- Conformance: the `sharing` case `an-unparseable-lock-file-stops-it`. `input` has the new
  optional field `unparseable_locks`, which a port that runs the fixtures must read.
- Conformance: the category `source-registration`, which pins what `apply` writes in
  `sources.json` for an agent and for a skill.

### Changed

These change what a tool that embeds `cmx-core` can get back.

- `SkillInstaller::remove` and `remove_for_platform` (TypeScript: `remove` and
  `removeForPlatform`) fail when `sources.json` is there and cannot be read or parsed, also
  for a single platform. They check this first, so nothing is removed (SPEC §8.3).
  They used to remove the skill, leave its source registered, and report success. In
  TypeScript, a failure to delete the home copy or to save `sources.json` was hidden in the
  same way, and now rejects.
- Rust: `SkillInstaller::status` fails when a tracked copy cannot be read (SPEC §4.1). It
  used to report the copy as not drifted. The TypeScript port already rejected.
- The config at the time of `apply` decides whether the bundled source is registered, for
  both kinds (SPEC §8.2). For agents, and for skills in Rust, the plan could decide it. The
  plan fields `cmx_managed` and `cmx_present` stay, and say how the machine was at plan time.

### Fixed

- Installing a skill on a managed machine now always updates its `bundled:<name>` entry in
  `sources.json`, with the path of the home copy it wrote and the time (SPEC §8.2). An entry
  that was there stayed as it was, so after the artifact home moved it still named the old
  copy. Agents were already right. `remove` then deletes the current home copy, and a copy in
  an old home stays on disk.
- TypeScript: an agent install now records its time in the same form as a skill install, such
  as `2026-07-05T12:00:00+00:00`. With a clock that has milliseconds it wrote
  `2026-07-05T12:00:00.123Z`.
- A removal that fails while it moves the copies or clears the lock entries leaves both as
  they were (SPEC §8.3). It could clear the entries of some platforms and leave their files.
  This is so for `remove` and `remove_for_platform` (TypeScript: `removeForPlatform`), and in
  Rust for `artifact_remove::remove_artifact_across_platforms`.
- A removal no longer fails when two platforms reach one skill directory through a symlink
  (Rust).

## [0.9.0] - 2026-12-23

### Added

- Rust: `gateway::fakes::FakeFilesystem::set_current_dir`, so that relative paths resolve
  below a folder as they do on a disk.
- Rust, feature `test-support`: `conformance::conformance_drift`, and `--check` for
  `generate-conformance-fixtures`, which says how the committed fixtures differ from the
  generated ones and writes nothing.
- `LockFile::entry(name, kind)` in Rust, the entry of an artifact of that kind. Use it in
  place of `packages.get(name)`, which can give you the entry of the other kind.
  TypeScript: `entryOfKind(lockFile, name, kind)`.
- Rust: `error_summary::is_about_ollama` says whether an error is about an Ollama server.
- Conformance: the `target-resolve` case `explicit-platform-without-agents`, where
  `expected` has an `error` in place of `resolved_platforms`.

### Changed

- Rust: `FakeFilesystem` refuses what `RealFilesystem` refuses, with the same messages: to
  write, copy or rename into a folder that is missing or onto a folder, to list a file, to
  make a folder where a file is, and to remove or canonicalize what is not there. A test
  that relied on one of these must first make the folder with `add_dir`.

### Fixed

- An agent and a skill with the same name share one lock file entry, and the one installed
  last has it. The entry is now used only for an artifact of its own kind (SPEC §3.1), and
  the other is untracked. `ArtifactInstaller` and `SkillInstaller` took its version for
  that of the other, and could refuse, skip or update for the wrong reason. In Rust this is
  also fixed in `installed_with_lock_data`, `installed_single_with_lock_data` and
  `match_installed_to_sources`. The file format is the same.
- `targets::resolve_targets` (TypeScript `resolveTargets`) refuses an explicit platform that
  does not support the kind (SPEC §8.1), in Rust with `CmxError::UnsupportedArtifact`. It
  returned the platform.
- Rust: `summarize_gateway_error` and `classify_mojentic_error` name an unreachable Ollama
  server by the host and port in the URL that was called. They said `localhost:11434` for
  every server, or did not see that it was Ollama. When the error has no address,
  `LlmError::Unreachable` has an empty `endpoint` and reads "Ollama unreachable".

### Documentation

- Rust: every public function and method has an example. The examples run in memory, except
  those that need the real environment, which are only compiled.
- Rust: corrected what the documentation says about `InstalledArtifact::installed_version`
  (the version in the lock entry, not one read from the file), `gateway::fakes` and
  `LlmClient` (available without a feature), and the platforms without agents (Devin is one).

## [0.8.0] - 2026-12-21

### Added

- `sharing` module: which platforms read the same install directory, the one record they
  share, and which of them to name (SPEC §4.1). `Platform::config_dirs()` gives the
  configuration folders that show a platform is in use. TypeScript has the same in
  `sharing`, `withSharing`, `seenPlatforms`, `loadGroupLock`, `holders` and
  `platformConfigDirs`.
- `named_platforms` on `TargetPlan` and `TargetOutcome`, `removed_for` on `RemoveReport`, in
  both ports. They name only the platforms that were targeted, recorded or seen.
- `SkillInstaller::remove_for_platform` (TypeScript `removeForPlatform`) removes a skill from
  one platform and leaves the copies of the others (SPEC §8.3).
- Rust: `InstallPlan::copies()` and `Report::copies()` give one target for each copy on disk.
- Conformance: a new `sharing` category, and `named_platforms` in the `install-e2e` reports.

### Changed

- Platforms that read the same skills directory are one group. `apply` also replaces the
  entry of each other member that has one, and `status` accepts an entry of any member.
- The `Display` output of plans, reports and removals shows a shared copy once.
- Rust: `TargetPlan`, `TargetOutcome`, `RemoveReport` and `RemoveArtifactResult` have a new
  public field, so code that builds them with a struct literal must set it.

### Fixed

- `remove` clears the entry of every platform that read the deleted copy. It used to leave the
  entries of platforms outside the managed set, which then looked like missing skills.

## [0.7.0] - 2026-12-19

### Changed

- `test-support` feature: `conformance::generate_conformance_fixtures` takes the
  `Filesystem` to write through as a second argument. Pass `&RealFilesystem` for
  what it did before.
- Conformance: a new `declared-version` category, an optional `declared_version`
  input in `version-guard`, and new `version-guard` and `install-e2e` cases. The
  earlier cases are unchanged.
- TypeScript: `decideVersionGuardAction` accepts an optional `declaredVersion`.

### Fixed

- `plan` no longer overwrites a newer copy that the lock file does not know about.
  It compared the bundle with the lock entry only, so an untracked skill or agent
  was always installed over, and a stale lock entry let an update replace a newer
  file. It now also reads the version that the installed file declares
  (`metadata.version`, or else a top-level `version`). If that is newer than both
  the bundle and the lock entry, the action is `RefuseNewer`, or `Downgrade` with
  `force`. This includes generated Codex agents. An untracked copy that is older,
  equal, or declares no readable version is still installed over without `force`.
- `plan` no longer overwrites local edits when a platform is added that shares a
  skill directory with one already in use, such as Pi with Codex in
  `.agents/skills`. The added platform had no lock entry, so the edited copy was
  installed over while the report said it was kept for the other platform. The
  lock entries of every platform that shares the directory now count, and the
  edits are kept for all of them unless `force` is set.

## [0.6.0] - 2026-12-12

### Added

- `test-support` feature: `test_support::fixed_now()`, the instant the test
  helpers treat as "now", and `FakeFilesystem::add_dir_alias`, which makes
  `canonicalize` resolve one directory to another as a symlink does.
- `replace::Replacements` (Rust) and `Replacements` (TypeScript): put one or more
  agent files or skill directories in place through a hidden sibling, and restore
  the previous copies unless the whole operation completes.
  `lockfile::LockRollback` / `LockRollback` does the same for lock files.
- TypeScript: two optional `Filesystem` methods, `canonicalize` and `copyFile`.
  `NodeFilesystem` has both. A file system without them still works: an update of
  an installed copy that is a symlink then replaces the link, and files kept from
  the previous copy lose their mode.
- `test-support` feature: `FakeFilesystem::set_fail_on_rename_once`.

### Fixed

- `apply` no longer loses the installed copy when it fails. With `force` it
  deleted the installed skill before it wrote the new one, so a failed write left
  no skill or half of one. A failure after the files were written left new files
  with old lock entries. Now any failure leaves the installed copies and the lock
  files of every platform as they were (SPEC §9.1). What a successful `apply`
  leaves on disk is unchanged.
- `remove` also deletes what an interrupted install left beside the artifact.

### Changed

- TypeScript: `apply` now calls `Filesystem.removeDirAll` for single files as
  well, as `NodeFilesystem` already supported. An implementation that rejects
  files leaves a hidden `.<name>.cmx-old` beside an updated agent file.
- `test-support` feature: `FakeFilesystem::rename` moves directories, and
  `set_fail_on_write` also applies to `write_bytes`.
- `test-support` feature: `TestContext::new` and `TestContext::for_platform` fix
  their clock at `fixed_now()` instead of the real time at construction, and
  `setup_source`/`setup_sources` stamp `last_updated` with it, so tests no
  longer depend on when they run. Use `TestContext::at` for another instant.

## [0.5.0] - 2026-11-20

### Added

- **`timestamp::to_rfc3339(jiff::Timestamp) -> String`**, the single writer of
  the timestamps cmx-core records (`installed_at`, `last_updated`). The output
  is byte-for-byte what earlier releases wrote: UTC with a `+00:00` offset, and
  fractional seconds only when present, as 3, 6 or 9 digits. Existing lock
  files and `sources.json` read and re-write unchanged; the `install-e2e`
  conformance fixtures are untouched.

### Changed

- **Breaking: time is a `jiff::Timestamp`, not a chrono `DateTime<Utc>`.**
  chrono is unmaintained
  ([RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543)), so
  cmx-core now builds on [jiff](https://crates.io/crates/jiff) 1.x (timestamps
  only, no time-zone database). `Clock::now` returns `jiff::Timestamp`, and
  `FakeClock::at`, the public `FakeClock::now` field and
  `test_support::TestContext::at` take one. An embedder that implements `Clock`
  or builds a fixed clock must switch to jiff (for example
  `"2026-07-05T12:00:00Z".parse::<jiff::Timestamp>()`); an embedder that only
  uses `TestContext::new`, `ProductionContext` or `SystemClock` needs no
  change. cmx-core no longer pulls chrono with any feature set.

- **`llm` feature builds on mojentic 3.0.2** (was 2.1.0), the first mojentic
  release without chrono. No call-site changes
  were needed: `LlmBroker::generate` keeps its signature and provider errors keep
  the `<Provider> API error: …` shape `classify_mojentic_error` parses. Because
  `MojenticLlmClient` passes no `CompletionConfig`, requests now leave
  temperature and output limits unset (mojentic 3 no longer injects defaults).

- **TypeScript port builds on TypeScript 7.** The `typescript` devDependency in
  `cmx-core-ts` moves from `^6.0.3` to `^7.0.2`. No source changes were needed:
  `tsc --noEmit`, the declaration-emitting build, Biome, and `bun test` are all
  green on 7.0.2.

## [0.4.0] - 2026-09-06

### Added

- **Codex agents preserve their frontmatter.** `agent::markdown_to_codex_toml`
  now keeps every frontmatter entry Codex has no key for — `metadata.version`
  above all — in a `# ---`-fenced comment block at the top of the generated
  TOML, so the installed copy still declares its version. Codex parses its
  agent files with `deny_unknown_fields` (an unknown key makes it skip the
  whole agent), so comments are the only safe carrier. `model_reasoning_effort`
  and `sandbox_mode` join `model` as pass-through keys, emitted when set.
- **`agent::preserved_frontmatter(toml) -> Option<String>`** reads that block
  back as frontmatter inner text, ready for a version reader.
- The `agent-transform` conformance fixture gains a second case and an
  `expected.preserved_frontmatter` field; both ports assert it.
- **Generated artifact installation.** `artifact_install` adds a shared
  plan/apply API for in-memory agents and skills. Agent installs preserve the
  same target resolution, version guards, lock tracking, and managed-source
  registration as bundled skills, and transform Markdown to Codex TOML inside
  cmx-core rather than forcing embedders to duplicate platform logic.
- **Tool-neutral agent conversion.** `agent::markdown_to_codex_toml` is now the
  canonical Markdown-to-Codex adapter used by both cmx and cmf.
- **Agent transformation conformance.** A shared fixture pins Rust and
  TypeScript output and checksum parity for generated agents.
- **`error_summary::truncate_summary(text: &str) -> String`.** Collapses three
  independent copies of "truncate this error message to a short CLI-note
  length" (`error_summary`'s own 120-char `MAX_LEN`, `gateway::real`'s
  200-char `truncate`, and `cmx`'s 200-char `MAX` in `dispatch/info.rs`) into
  one canonical definition at 120 chars, the value `error_summary` already
  used for its CLI degradation notes. `LlmError::Other`'s message and the
  `cmx info` "summary unavailable" note both now elide at 120 chars instead
  of 200. Additive to the public API (minor bump).

### Changed

- `error_summary::looks_like_ollama_unreachable` and `strip_wrappers` (plus the
  `WRAPPER_PREFIXES` list) are now `pub(crate)` so `gateway::real`'s
  `classify_mojentic_error` calls the same predicates `error_summary` uses for
  CLI degradation notes, instead of maintaining byte-identical copies of both.
  No behavior change — same classification rules, one definition each.

### Fixed

- **Block-scalar descriptions no longer install as `description = "|"`.** The
  Codex transform read only the text after `description:` on its own line, so
  a `description: |` (or `>`) block — the common form in curated agent
  repositories — lost its content. The transform now reads literal and folded
  block scalars, double- and single-quoted scalars (across lines), and plain
  scalars with trailing comments, with the folding rules pinned by the
  `agent-transform` conformance fixture. Ports must match byte-for-byte.

### Documentation

- Crate-level and module-level rustdoc coverage brought to zero `missing_docs`
  warnings: a crate overview (plan→apply lifecycle, gateway/`AppContext` DI seam,
  `llm`/`test-support` feature flags, and the SPEC/conformance contract binding
  this port to `cmx-core-ts`), `//!` headers on every public module, and doc
  comments on previously-undocumented public items (including the stable
  `.code()` discriminants on `CmxError`, which the TypeScript port mirrors).
  `missing_docs` is now denied at the crate level. Documentation-only — no
  SPEC or conformance fixture changes, no behavior delta.

## [0.3.0] - 2026-07-06

### Added

- **Conformance suite as the cross-port parity contract.** `SPEC.md` plus shared
  golden fixtures under `conformance/` (checksum, frontmatter, version-guard,
  paths, target-resolve, install-e2e) now define the byte-for-byte behavior every
  port must satisfy. The Rust crate runs them via `cargo test` (`conformance.rs`);
  the TypeScript port runs the same fixtures via `bun test`. A port that lags the
  fixtures is a release blocker.

### Fixed

- **Canonical path ordering and checksum keying now use the `/`-joined
  relative-path string** (`rel_path_key`) rather than component-wise `Path`
  ordering. The two only differ at the `.`-vs-`/` boundary (`a` < `a.b` < `a/b`),
  where component-wise ordering diverged; keying both the sort and the hash stream
  on the same string keeps a skill's in-memory (bundled) checksum and its on-disk
  checksum in agreement, and normalizes `\`-separated paths a Windows port might
  produce (SPEC §5.1 / §11.3 / §11.4). Normal single/nested paths are unchanged,
  so existing checksums are unaffected.

### Changed

- Internal refactor: `skill_install` split into `plan`, `types`, and `display`
  submodules. No observable behavior change (covered by the install-e2e fixtures).

## [0.2.0] and earlier

Pre-changelog. `0.2.0` introduced the TypeScript port (`cmx-core-ts`) and the
`metadata.version` reconciliation delegated from `cmx init`; `0.1.0` was the
initial extraction of the embeddable installer core from the cmx CLI. See
`git log` and the `cmx-core-v0.1.0` / `cmx-core-v0.2.0` tags for detail.
