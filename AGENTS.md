# cmx — Context Mixer

Why this project exists and what problem does it solve: @CHARTER.md

A package manager for curated agentic context (agents and skills), written in Rust.

## Quality Gates

MANDATORY pre-commit quality checks — run ALL before committing:

```bash
# Default build (lean, no LLM)
cargo fmt --check && \
cargo clippy --all-targets -- -D warnings && \
cargo test && \
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --workspace && \
cargo deny check

# Rules of this repository, and drift of the conformance fixtures
cargo run -p xtask -- check && \
cargo run -p cmx-core --features test-support --bin generate-conformance-fixtures -- --check

# Full build (with LLM diff support)
cargo clippy --all-targets --all-features -- -D warnings && \
cargo test --all-features
```

Note: `missing_docs` is a workspace-level `warn` that `-D warnings` turns into
an error for every crate. Every public item needs a doc comment.

Additional recommended checks:

```bash
cargo audit          # security vulnerability scanning
cargo tarpaulin      # code coverage (target >80%)
assay check          # engineering intents; fails when an adopted one is not held
```

- `--all-targets` is mandatory (ensures examples, tests, and benchmarks are checked)
- If any check fails, STOP immediately, fix the root cause (don't suppress), and re-run all checks
- Never use `#[allow(clippy::lint_name)]` without documenting why
- The `llm` feature gates tokio and mojentic; default builds are lean with no RUSTSEC advisories
- The architecture map is enforced by `cargo run -p xtask -- check` — adding, moving, or deleting a module requires updating the Architecture section in the same commit

## Testing

No test that `cargo test` runs by default does any I/O: no disk, process, network,
environment, current folder or real clock. Use the fakes in
`cmx-core/src/gateway/fakes.rs`, and compile a file that a test needs into it with
`include_str!`.

- **Unit tests** are beside the code.
- **A whole command**, from the command line to its output, exit code and files, is
  tested in `cmx/tests/commands/`. Its `World` is a computer in memory. To prove that a
  command refuses or only plans, compare `fs.snapshot_files()` before and after it.
- **The gateways** have one set of cases in `cmx-core/tests/gateways.rs`. By default they
  run on `FakeFilesystem`. The same cases on `RealFilesystem` are ignored, and show that
  the fake behaves as a disk does. Add a case there when you rely on something new.
- **What only the real program shows** is in `cmx/tests/program.rs`: the environment, exit
  codes, the two outputs, a real disk and HTTP to a stand-in LLM. Those tests are ignored.

Every public function of `cmx-core` has a doctest that shows a caller how to use it. The
library of `cmx` is only for its own program, so its functions need none: `assay check` lists
them as a question for a person, and this is the answer.

An ignored test has `#[ignore = "integration: <what it needs>"]`, is in `tests/`, and is not
a quality gate. Prove its decisions in memory too. `nightly.yml` runs the ignored tests every
night, and opens an issue assigned to the owner when they do not pass. `release.yml` and
`publish-cmx-core.yml` run them before they publish. Run them yourself when you change a
gateway, `cmx/src/main.rs` or an LLM connection, and before a release:

```bash
cargo test --all-features -- --ignored
```

They need `git`. They use throwaway folders, never your own home folder, and send nothing to
a real LLM.

A rule about the sources themselves is not a test. It goes in `xtask/`, where a function
judges the sources in memory and has tests of its own.

## Branching Workflow

Trunk-based development: `main` is the only long-lived branch. All work lands on `main` via direct commit. Feature branches are not pushed to `origin`. Pull requests are not used. Short-lived local working branches (e.g. hopper worktrees) are merged to `main` and deleted locally before work is considered complete.

## CI / Release

The main GitHub Actions workflows are `ci.yml` (on push/PR; one job for the Rust
workspace and one for `cmx-core-ts`), `nightly.yml` (every night, or by hand; runs
the integration tests and reports a failure as an issue) and `release.yml` (on
pushing a `v*` tag). `integration.yml` is the one definition of the integration
tests in CI: `nightly.yml`, `release.yml` and `publish-cmx-core.yml` call it.
`release.yml` runs the quality gate and the integration tests, builds the `cmx`
binary for three targets (macOS arm64/x64, Linux x64), creates a GitHub
Release with the archives, and **overwrites the Homebrew tap formula**
(`svetzal/homebrew-tap`, `Formula/cmx.rb`) with the tag's version.
`release.yml` itself publishes neither to crates.io nor npm — those are the
`cmx-core` library channels (see "cmx-core & cmx-core-ts" below).

Homebrew is the **distribution** channel for end users. This **development
machine installs locally via `cargo install`**, not Homebrew — so after a
release, refresh the local install as an explicit extra step (see step 3).

Releasing is three distinct steps:

1. **Prep** (a normal commit on `main`). Do all of the following, then make one
   `chore(release): prepare X.Y.Z` commit — this does **not** tag, nothing
   publishes yet:
   - **Reconcile the embedded companion skill.** `cmx/skill/SKILL.md` is
     `include_str!`-embedded into the binary and installed to every user (and
     every driving agent) by `cmx init`, so a skill that lags the CLI ships
     wrong instructions to every consumer of the release. Diff the surface
     against the skill: `git log <last-vX.Y.Z-tag>..HEAD -- 'cmx/src/cli/**'
     'cmx/src/**'` shows what moved. For any command whose grammar, flags,
     defaults, deprecations, `--json` coverage, exit codes, or examples changed,
     rebuild and run `cmx --help` / `cmx <sub> --help`, and update the matching
     sections of `SKILL.md`. Do **not** hand-edit the skill's
     `metadata.version` — it is a `"0.0.0"` placeholder that `cmx init` stamps
     to the cmx binary version at install (`init::stamp_version`), so the skill
     version is locked to the workspace version automatically. **A release that
     changed the surface but not the skill's content is not ready to tag.**
   - **Reconcile the mdBook documentation.** The same `git log
     <last-vX.Y.Z-tag>..HEAD -- 'cmx/src/cli/**' 'cmx/src/**'` diff used for
     `SKILL.md` above must also be checked against `book/src/reference/commands.md`
     and the relevant `book/src/guide/*.md` pages. A new top-level command or
     `cmx set`-style subcommand family is covered by `cmx/tests/book_command_coverage.rs`,
     but flag/behavior changes to already-documented commands are not — update
     the matching table rows, grammar blocks, and worked examples by hand.
     **A release that changed the surface but not the book is not ready to tag.**
   - Bump `version` in the root `Cargo.toml` (workspace version; `cmx`
     inherits it via `version.workspace = true`). `cmx-core` versions
     independently on its own tag channel — do not touch it in a cmx-only
     release. **If cmx-core's source has changed since its last `cmx-core-v*`
     tag, do not cut a cmx-only release at all** — use the coordinated
     cmx-core release process below so the crate, its TS twin, and the CLI move
     together.
   - Run a build so `Cargo.lock` picks up the new `cmx` version.
   - Run the integration tests: `cargo test --all-features -- --ignored`.
   - Finalize `CHANGELOG.md` (date the new section, open a fresh
     `## [Unreleased]`).
2. **Tag** (the publish trigger): create a **lightweight** tag `vX.Y.Z` (match
   existing tag style — `git tag vX.Y.Z`, not `-a`) and push it. The push fires
   `release.yml`.
3. **Local install** (this machine): once the release is published, install the
   same version locally via `cargo install`, release profile, from the workspace
   member path:

   ```bash
   cargo install --path cmx --features llm --force
   ```

   `cmx` is installed **with the `llm` feature** so the LLM-backed commands
   (`cmx skill info`'s summary, `cmx diff`) work locally; it pulls tokio +
   mojentic and needs the configured gateway's credentials (e.g.
   `OPENAI_API_KEY`) in the environment at runtime. The release archives, and so
   Homebrew, are built with the `llm` feature too.

   Run from a checkout at the released version (the tagged commit, or `main` at
   the same `version`). `--force` overwrites the previously installed binary.
   Verify with `cmx --version`.

Conventions and gotchas:

- **The release quality gate is bounded and observable.** It restores the
  cache `ci.yml` saves on `main` (`Swatinem/rust-cache` `shared-key:
  quality-gate`, `save-if: false`), has `timeout-minutes: 30`, and runs the
  all-features tests under a 600s watchdog with the output streamed to a log
  that is uploaded as an artifact whatever the outcome.
- **A job that vanishes with no log means something killed the runner's own
  processes.** From v3.3.0 until 3.3.1, CI and release runs died that way
  ("lost communication", or the 30-minute limit, with no log even for steps
  that passed; watchdogs and memory/task caps never fired). The cause was
  a timeout path, since removed, that shelled out to `kill -KILL -<pid>`: the `kill` first on
  `PATH` on ubuntu runners read `-6771` as `-6`, so once pids passed 10000 (the
  second test pass on a runner) a pid starting with 1 became
  `kill(-1, SIGKILL)` and took the runner agent with it. If the symptom comes
  back, bisect with `gate-debug.yml` (push a `debug-*` tag) — split the work
  across jobs, since only the job that dies loses its log — and trace signals
  with `strace` running a second pass as another user, so the runner survives.
- **Sequence releases — never push two `v*` tags concurrently.** The Homebrew
  job overwrites the single tap formula with whichever run finishes last, so two
  in-flight releases can leave the tap pinned to the wrong (older) version. Push
  one tag, wait for its run to complete (`gh run watch <id> --exit-status`,
  including the Homebrew job), then push the next.
- The tag's commit must pass the quality gate and the integration tests
  independently (the workflow re-runs fmt/clippy/test/deny and the ignored tests
  on the tagged tree).
- `--generate-notes` builds the GitHub Release body from commits; no manual
  release notes needed.
- Semver: new backward-compatible commands/features → minor bump; fixes → patch.

### cmx-core & cmx-core-ts — one library, two ports, released in lockstep

`cmx-core` (Rust crate, published to **crates.io** via `cmx-core-v*` tags) and
`cmx-core-ts` (npm package `cmx-core`, published via `cmx-core-ts-v*` tags using
OIDC trusted publishing) are two ports of the **same** embeddable library. They
MUST stay behaviorally synchronized and share a version number.

**The conformance suite is the contract, not a suggestion.** `cmx-core/SPEC.md`
plus the shared golden fixtures under `cmx-core/conformance/` (checksum,
frontmatter, agent-transform, declared-version, version-guard, paths, sharing, target-resolve, source-registration, install-e2e)
define the
byte-for-byte behavior every port must satisfy. Both ports run these same
fixtures — the Rust crate via `cargo test` (`cmx-core/src/conformance/` and the
drift guard, `generate-conformance-fixtures --check`), the TS port via `bun test`
(`cmx-core-ts/src/conformance_spec.ts`, which reads
`../../cmx-core/conformance`). A behavior change to one port is only "done" when
(a) the shared SPEC/fixture is updated to encode the new behavior, and (b) BOTH
ports pass it. Never change behavior in one port without landing the fixture and
making the other port green — a port that lags the fixtures is a release blocker.

**Version lockstep.** The crates.io crate and the npm package carry the same
version; bump and release them together, even when only one port's source
changed — the matching version on the unchanged port asserts continued
conformance parity (its passing `cargo test` / `bun test` against the current
fixtures is the proof). Do not let the two ports drift to different versions.

**Coordinated release (whenever cmx-core has changed).** cmx depends on cmx-core
by path, so a cmx binary always compiles the current core source; but the
library's own consumers (crates.io, npm — e.g. hopper) only receive changes when
the library is published. When cmx-core's source has changed, release all three
artifacts in one coordinated pass instead of a cmx-only `v*` release:

1. **Prep (one commit on `main`).**
   - Bump `cmx-core/Cargo.toml` and `cmx-core-ts/package.json` to the **same**
     new version (semver on the library's observable behavior: new behavior →
     minor, fixes → patch), and the version in the dependency example of
     `cmx-core/README.md`.
   - Add a dated entry to `cmx-core/CHANGELOG.md` (SPEC/fixture deltas, behavior
     fixes, refactors).
   - Bump the workspace `version` (`cmx`) per its own semver and add the
     matching `CHANGELOG.md` entry — a bare "picks up cmx-core X.Y.Z" is a valid
     patch when cmx has no other change. Reconcile `cmx/skill/SKILL.md` if the
     CLI surface moved (see the cmx release steps above).
   - `cargo build` to refresh `Cargo.lock`.
   - Run BOTH gate suites green before committing: the cmx quality gate above,
     AND `cd cmx-core-ts && bun run typecheck && bun run lint && bun test`.
   - Run the integration tests: `cargo test --all-features -- --ignored`.
   - Commit `chore(release): prepare cmx X.Y.Z + cmx-core A.B.C`.
2. **Tag & publish one channel at a time — never fire two publishing tags
   concurrently.** Push each tag, watch its workflow to green
   (`gh run watch <id> --exit-status`) before pushing the next:
   - `cmx-core-vA.B.C` → `publish-cmx-core.yml` → **crates.io** (the job guards
     that the tag matches `cmx-core/Cargo.toml`'s version).
   - `cmx-core-ts-vA.B.C` → `publish-cmx-core-ts.yml` → **npm** (OIDC).
   - `vX.Y.Z` → `release.yml` → cmx binaries + Homebrew.

   crates.io and npm publishes cannot be overwritten (only yanked) — treat these
   two pushes as irreversible and confirm the prep is right before pushing.
3. **Local install** the new cmx exactly as in the cmx release steps
   above, and verify.

If cmx-core has **not** changed since its last `cmx-core-v*` tag, skip all of
this and cut a normal cmx-only `v*` release.

## Reference repositories

- **guidelines**: `~/Work/Projects/Personal/guidelines` — the reference source repository used for local testing of cmx features (artifact scanning, install, versioning, upgrades).
- **mojentic**: published crate (`mojentic` on crates.io), source at `~/Work/Projects/Personal/mojentic-unify/mojentic-ru` for reference. Used for LLM-powered analysis features (e.g. diff analysis between source and installed artifacts). Key usage patterns:
  - `OllamaGateway::new()` for local LLM access
  - `LlmBroker::new(model, gateway, None)` to create a broker
  - `broker.generate(&messages, None, None, None).await` for completions
  - `LlmMessage::system(...)` / `LlmMessage::user(...)` for message construction
  - Async-only (requires tokio runtime)

## Architecture

Each module's own `//!` header is the authoritative description of its purpose; the map below is an index, kept in sync with those headers and enforced by `cargo run -p xtask -- check`.

Entry points:

- `cmx/src/main.rs` — binary entry point; reads the command line and the environment, and has `cmx::dispatch` run the command with the real gateways and the process's own streams
- `cmx/src/lib.rs` — crate root; re-exports all public modules (including all `cmx-core` modules listed in the Re-exports section below)
- `cmx/src/cli/mod.rs` — clap CLI definition: imports, `COMPLETIONS_LONG_HELP`, `OutputArgs`, `Cli`, `Commands`; re-exports all action enums; submodules:
  `cmx/src/cli/source.rs`, `cmx/src/cli/set.rs`, `cmx/src/cli/artifact.rs`,
  `cmx/src/cli/home.rs`, `cmx/src/cli/config.rs`
- `cmx/src/dispatch/run.rs` — `run`: one parsed command line in, the exit code out; hands each command to its handler
- `cmx/src/dispatch/session.rs` — `Session`: what a command works with (its `AppContext`, the two outputs it writes to, and how to connect to an LLM). No command prints to the process's own streams
- `cmx/src/dispatch/mod.rs` — command dispatch; one submodule per command family:
  `cmx/src/dispatch/adopt.rs`, `cmx/src/dispatch/artifact.rs`, `cmx/src/dispatch/config.rs`,
  `cmx/src/dispatch/diff.rs`, `cmx/src/dispatch/info.rs`, `cmx/src/dispatch/set.rs`,
  `cmx/src/dispatch/source.rs`, `cmx/src/dispatch/test_support.rs`
- `cmx/src/completions.rs` — shell-completion generation
- `cmx/src/suggestions.rs` — suggestion helpers for commands
- `cmx/src/init.rs` — `cmx init`: install/remove cmx's own companion skill (embedded `skill/SKILL.md`) via `cmx-core`'s `SkillInstaller`, following the `<tool> init` convention

Source management:

- `cmx/src/source/mod.rs` — `cmx source` subcommands (add, list, browse, update, remove)
- `cmx/src/source/browse.rs` — `cmx source browse` interactive browsing
- `cmx/src/source_update.rs` — source update logic (git pull for registered sources)
- `cmx/src/source_iter.rs` — iterator over configured sources
- `cmx/src/scope_alias.rs` — cmx-local suppression of the `$HOME` local/global install-dir alias case for inventory/survey commands, keeping the physical-path dedupe decision out of `cmx-core`

Artifact scanning:

- `cmx/src/scan/mod.rs` — artifact detection (walks source repos, matches agents/skills by frontmatter)
- `cmx/src/scan/frontmatter.rs` — YAML frontmatter parsing for artifact detection
- `cmx/src/scan/yaml_repair.rs` — frontmatter normalization (tabs→spaces, quoting stray `>`/`|` values) applied before YAML parsing to tolerate real-world non-spec artifacts
- `cmx/src/scan_marketplace.rs` — scans marketplace-structured plugin repos

Install/uninstall:

- `cmx/src/install.rs` — `cmx agent install` / `cmx skill install`
- `cmx/src/install/tests.rs` — install integration tests
- `cmx/src/uninstall.rs` — `cmx agent uninstall` / `cmx skill uninstall`
- `cmx/src/sync.rs` — `cmx skill sync`: reconcile a skill that diverged across platforms by copying one copy (newest version, or `--from <platform>`) over the others; works for external/source-less skills
- `cmx/src/sync/tests.rs` — sync integration tests
- `cmx/src/promote.rs` — `cmx skill promote` / `cmx agent promote`: the mirror of `install::update` — copy the in-place-edited installed copy back into the canonical home and refresh `home`-provenance lock baselines (home target only; git-sourced and reformatted-agent copies rejected)
- `cmx/src/promote/tests.rs` — promote integration tests
- `cmx/src/copy.rs` — file copy helpers used by install
- `cmx/src/platform_copies.rs` — shared primitives `gather_platform_copies` (iterates managed platforms filtered by `supports(kind)`, deduplicates by physical install path — collapsing e.g. Codex+Pi that share `.agents/skills` — and invokes a closure once per distinct copy, with every platform that reads it and the ones to name; used by diff discovery, sync, promote, and set deactivation) and `representative_platform` (which platform to name in a reconcile command's suggested `--from <platform>` for a copy shared by several platforms; used by diff, sync, and promote)
- `cmx/src/lock_baseline.rs` — shared primitive `refresh_baseline` that rewrites a lock entry's `installed_checksum`/`version`/`installed_at` (and, when given, `source_checksum`) across a set of platforms, skipping platforms with no existing entry; used by `promote::refresh_home_baselines` (which also refreshes `source_checksum`) and `sync::apply_winner` (which refreshes `source_checksum` only for entries tracking the same source repo)
- `cmx/src/home_provenance.rs` — shared primitives `lock_entries_for`/`home_tracked_entries` and the `HOME_SOURCE` constant answering one decision, "which platforms track this artifact from the canonical home?"; used by `promote`, `sync`, and `adopt`'s `unadopt` so the answer (and its error-handling policy) can't drift between call sites
- `cmx/src/local_modification.rs` — shared primitives `for_artifact`/`for_path` answering one decision, "has this installed copy been hand-edited since it was installed?" (existence guard, then lock-entry-absent-is-clean, then checksum comparison, in that order); consolidates three call sites (`install.rs`, `outdated.rs`, `info/mod.rs`) that previously applied the same guard checks in inconsistent orders

Query & display:

- `cmx/src/list.rs` — `cmx agent list` / `cmx skill list` / `cmx list`
- `cmx/src/outdated.rs` — `cmx outdated` (compare installed vs source)
- `cmx/src/search.rs` — `cmx search` (full-text search across sources)
- `cmx/src/info/mod.rs` — `cmx info` (artifact detail view)
- `cmx/src/info/summary.rs` — LLM-backed prose summary for `cmx info` (feature-gated)
- `cmx/src/diff/mod.rs` — `cmx diff` orchestration: entry point, gather loop, source lookup, copy-focus selection; public result types (`DiffOutput`, `CopyStatus`, `FileStatus`, `FileChange`, `Reconciliation`, `FocusedComparison`); also the one definition of `changed_target_path`, the shared "which on-disk path does this file change touch" decision used by both `install.rs` (discarding local edits) and `sets/activation.rs` (reporting a set deactivation's discarded paths)
- `cmx/src/diff/discovery.rs` — installed-copy discovery: `InstalledCopy`, `CopyEval`, `discover_copies`, `gather_skill_copies`, `evaluate_copies`
- `cmx/src/diff/structural.rs` — per-file structural diff: `ArtifactDiff`, `diff_artifact`, `diff_files`, `diff_dirs`, `modified_file_block`, `collect_relative_files_with`
- `cmx/src/diff/reconcile.rs` — lock-state reconciliation: `focus_lock_state`, `reconciliations`
- `cmx/src/diff/analyze.rs` — LLM-powered analysis (feature-gated path): `analyze_focus`
- `cmx/src/text_diff.rs` — general line-oriented LCS text differ (`split_lines`/`lcs_ops`/`render_hunks`); pure, no coupling to the artifact model
- `cmx/src/display/mod.rs` — output formatting for all commands; one submodule per command:
  `cmx/src/display/adopt.rs`, `cmx/src/display/config.rs`, `cmx/src/display/diff.rs`,
  `cmx/src/display/doctor/mod.rs`, `cmx/src/display/doctor/json.rs`,
  `cmx/src/display/info.rs`, `cmx/src/display/init.rs`,
  `cmx/src/display/install.rs`, `cmx/src/display/json.rs`, `cmx/src/display/list.rs`,
  `cmx/src/display/outdated.rs`, `cmx/src/display/promote.rs`, `cmx/src/display/search.rs`,
  `cmx/src/display/sets.rs`, `cmx/src/display/source.rs`, `cmx/src/display/sync.rs`,
  `cmx/src/display/uninstall.rs`, `cmx/src/display/util.rs`
- Tests for a `Display` impl live in the same `display/<command>.rs` module as the impl; core modules (`install.rs`, `uninstall.rs`, etc.) must not contain `Display`-formatting tests.
- `cmx/src/table.rs` — table rendering helpers

Sets:

- `cmx/src/sets/mod.rs` — `cmx set` subcommands (create, list, show, add, remove, activate, deactivate, delete, rename): locally-defined named groups of installed artifacts with a desired activation state (see `SETS.md`). `activate`/`deactivate` compose `install`/`uninstall` with reference-counting and a drift guard; `create --from-plugin <source>:<plugin>` seeds membership from a marketplace plugin's declared agents/skills (via `scan_marketplace::scan_marketplace_plugin`) without installing anything; `list`/`show` report context-footprint, and `doctor` checks set consistency
- `cmx/src/sets/types.rs` — set data types
- `cmx/src/sets/members.rs` — set membership management
- `cmx/src/sets/activation.rs` — set activation and deactivation logic

System survey / adoption:

- `cmx/src/doctor.rs` — `cmx doctor`: read-only system-wide survey of installed artifacts across platforms
- `cmx/src/doctor/survey.rs` — thin orchestrator: wires `locations`/`classify`/`aggregate`/`set_consistency` into the read-only `survey()` entry point
- `cmx/src/doctor/locations.rs` — resolves unique install locations across platforms/scopes and pre-loads lock files and source-provided artifact names
- `cmx/src/doctor/classify.rs` — classifies each installed artifact's state from its content checksum, records each copy's on-disk representation (portable, or generated Codex TOML) and the Codex projection checksum of a portable agent, and assembles the raw per-location rows
- `cmx/src/doctor/aggregate.rs` — folds per-location rows into logical artifacts, deciding representation-aware divergence (a Codex TOML copy is compared through the Codex projection of its portable siblings, not by raw bytes), consolidates state severity, sorts rows, and finds missing lock entries
- `cmx/src/doctor/divergence.rs` — detects divergence between installed artifacts and sources
- `cmx/src/doctor/set_consistency.rs` — set consistency checks used by `cmx doctor`
- `cmx/src/doctor/types.rs` — doctor result/report types
- `cmx/src/doctor/tests.rs` — doctor integration tests
- `cmx/src/adopt.rs` — `cmx adopt`: brings orphaned hand-authored artifacts under management

Config & persistence:

- `cmx/src/cmx_config.rs` — `cmx config` subcommands (show, set, external, platforms — the managed-platform allowlist that scopes install/uninstall/doctor)

Types:

- `cmx/src/error.rs` — `CliError` typed enum and `Result<T>` alias for all cmx command-core modules; transparent pass-through to `CmxError`; `Message(String)` escape hatch for runtime-built messages
- `cmx/src/flags.rs` — intent-revealing flag enums (`Force`, `RunMode`, `Purge`, `Selection`, `SurveyScope`) that replace positional `bool` parameters at internal call sites; each carries a `from_flag(bool)` constructor used exactly once at the clap dispatch boundary, and the enum itself (not a bool unwrapped from it) is threaded through core function signatures. `xtask/src/flag_boundary.rs` is the architectural guard that enforces this — the check fails if `force`/`purge`/`apply`/`local`/`include_local` reappears as a bare `bool` function parameter outside `cmx/src/cli/` or a report struct field
- `cmx/src/plugin_types.rs` — serde types for plugin.json and marketplace.json (the one place their shape is described)
- `cmx/src/codex_agent.rs` — compatibility re-export of cmx-core's Markdown-to-Codex-TOML transform

Re-exports from cmx-core:

`cmx/src/lib.rs` re-exports the following modules from `cmx-core` so that `crate::` paths in cmx modules and tests resolve unchanged: `artifact_status`, `checksum`, `config`, `context`, `error_summary`, `fs_util`, `gateway`, `json_file`, `lockfile`, `paths`, `platform`, `platform_iter`, `sharing`, `targets`, `timestamp`, `types`. Any edits to these modules belong in `cmx-core/src/`, not `cmx/src/`. Creating a file in `cmx/src/` with the same name as one of these re-exports (e.g. a new paths module) would shadow the re-export and is a mistake.

## cmx-core — Embeddable Core Library

The embeddable library; a path-dependency of `cmx`, published to crates.io on the `cmx-core-v*` tag channel, and twinned with the TypeScript port `cmx-core-ts` (npm). Both ports share a version number and must satisfy the same conformance suite.

**Behavioral contract:** `cmx-core/SPEC.md` and the shared golden fixtures under `cmx-core/conformance/` (categories: `checksum`, `frontmatter`, `agent-transform`, `declared-version`, `version-guard`, `paths`, `sharing`, `target-resolve`, `source-registration`, `install-e2e`) define byte-for-byte behavior every port must satisfy. The Rust port runs these via `cmx-core/src/conformance/` (`cargo test`) and the drift guard, `generate-conformance-fixtures --check`; the TS port via `cmx-core-ts/src/conformance_spec.ts` (`bun test`). A behavior change to one port is only complete when the shared SPEC/fixture is updated and both ports pass it.

### cmx-core Architecture

Types and platform:

- `cmx-core/src/lib.rs` — crate root; exports all public modules
- `cmx-core/src/types.rs` — shared types (SourceEntry, Artifact, ArtifactKind, LockFile, etc.)
- `cmx-core/src/platform.rs` — target AI-coding-assistant platform enum used for install-directory resolution
- `cmx-core/src/platform_iter.rs` — iterator over supported platforms
- `cmx-core/src/targets.rs` — target resolution helpers
- `cmx-core/src/sharing.rs` — platforms that read the same install directory are one group: who is in it, the one record they share (`load_group_lock`), who holds it (`holders`), and which members to name (`seen_platforms`: managed, recorded, or with a config folder). Being seen affects names only, never where files go or which entries change

Paths and persistence:

- `cmx-core/src/paths.rs` — ConfigPaths: global/local install dir resolution
- `cmx-core/src/checksum.rs` — SHA-256 checksums for files and directories
- `cmx-core/src/lockfile.rs` — lock file read/write, and `LockRollback` to undo lock writes when a later step fails
- `cmx-core/src/config/mod.rs` — config dir paths, sources.json read/write
- `cmx-core/src/config/installed.rs` — installed-artifact config records
- `cmx-core/src/replace.rs` — puts a new agent file or skill directory in place: `Replacements` stages it as a hidden sibling, swaps it in, and restores the previous copy unless committed. A removal sets the copy aside in the same way. Every writer of installed or home copies in both crates goes through it
- `cmx-core/src/json_file.rs` — generic JSON file load/save helpers
- `cmx-core/src/fs_util.rs` — filesystem utility functions
- `cmx-core/src/timestamp.rs` — `to_rfc3339`, the one on-disk timestamp format (`installed_at`, `last_updated`): UTC with a `+00:00` offset and 0/3/6/9 fractional digits, unchanged from the chrono-era output

Artifact lifecycle:

- `cmx-core/src/agent.rs` — tool-neutral Markdown-agent to Codex-TOML transformation
- `cmx-core/src/artifact_install.rs` — generated agent/skill plan-and-apply API for embedding tools
- `cmx-core/src/declared_version.rs` — reads the version an installed file declares, and the guard that refuses to overwrite one newer than the bundle and the lock entry; shared by the skill and agent planners
- `cmx-core/src/version_guard.rs` — what to do with a target: the declared-version guard, then the entry of a platform that shares the directory, then the target's own entry, by the SPEC §7 decision table; shared by the skill and agent planners
- `cmx-core/src/bundled_source.rs` — the cmx source that stands for a bundled artifact: its name (`bundled:<name>`), the lock entry that refers to it, and its registration (the home copy and the `sources.json` entry, always together); shared by the skill and agent installers
- `cmx-core/src/bundled_apply.rs` — applying the plan of a bundled artifact: the blocked and drift checks, and the order of install, registration, `locks.keep()` and `copies.commit()`; shared by the skill and agent installers, which pass in how their own kind is installed
- `cmx-core/src/frontmatter.rs` — YAML frontmatter parsing and version stamping (the shared behavior the conformance suite gates)
- `cmx-core/src/skill_fs.rs` — skill filesystem helpers
- `cmx-core/src/skill_install/mod.rs` — `SkillInstaller` struct and `new()`; declares submodules; re-exports all public types
- `cmx-core/src/skill_install/plan.rs` — `plan()` method and the planning helper `prepare_writes`
- `cmx-core/src/skill_install/apply.rs` — `apply()` and `write_target_outcomes()` methods
- `cmx-core/src/skill_install/status.rs` — `status()` method
- `cmx-core/src/skill_install/remove.rs` — `remove()` method
- `cmx-core/src/skill_install/types.rs` — skill install data types
- `cmx-core/src/skill_install/display.rs` — output formatting for skill install operations
- `cmx-core/src/skill_install/test_support.rs` — shared test helpers (`make_file`, `sample_skill`, `installer`, `plan_with_locked_version`); `#[cfg(test)]`-gated

Status and errors:

- `cmx-core/src/error.rs` — typed domain errors (`CmxError`, `LlmError`, `GitOp`, `Result<T>`) returned by all public cmx-core APIs; stable `.code()` discriminants mirror in the TypeScript port
- `cmx-core/src/artifact_status.rs` — artifact status determination: `source_outdated` (current/outdated/drifted logic) and `installed_is_newer` (semver guard for RefuseNewer behavior)
- `cmx-core/src/artifact_remove.rs` — shared primitive `remove_artifact_across_platforms` that collects distinct physical paths to delete (deduping shared dirs) and clears the lock entry of every platform that reads one of them, all or nothing: a failure puts the copies and lock files back; used by both `cmx/src/uninstall.rs` and `cmx-core/src/skill_install/remove.rs`
- `cmx-core/src/error_summary.rs` — structured error summary types

Gateway (DI for testability):

- `cmx-core/src/context.rs` — AppContext: bundles all I/O gateway dependencies for command invocations
- `cmx-core/src/production.rs` — production AppContext construction with real gateways
- `cmx-core/src/gateway/mod.rs` — gateway module; re-exports traits and real implementations
- `cmx-core/src/gateway/filesystem.rs` — Filesystem trait for file I/O abstraction
- `cmx-core/src/gateway/git.rs` — GitClient trait for git operations
- `cmx-core/src/gateway/clock.rs` — Clock trait for time abstraction
- `cmx-core/src/gateway/llm.rs` — LlmClient trait for LLM access (feature-gated)
- `cmx-core/src/gateway/real.rs` — production implementations (RealFilesystem, RealGitClient, SystemClock, MojenticLlmClient)
- `cmx-core/src/gateway/fakes.rs` — in-memory fakes for tests (FakeFilesystem, FakeGitClient, etc.)

Test support and conformance:

- `cmx-core/src/test_support.rs` — test helpers shared across integration tests
- `cmx-core/src/conformance/mod.rs` — `generate_conformance_fixtures`, which writes every category of conformance fixtures through the `Filesystem` it is given; declares the submodules and re-exports `conformance_drift`. The in-memory replay tests sit beside the category they cover
- `cmx-core/src/conformance/drift.rs` — `conformance_drift`: generates the fixtures in memory and says how the committed ones differ
- `cmx-core/src/conformance/output.rs` — writes fixture files, and puts paths and platform names in the form the fixtures use
- `cmx-core/src/conformance/fixture_tool.rs` — the tool and bundled skill the fixtures install, and the installed states they start from
- `cmx-core/src/conformance/action.rs` — `ActionSnapshot`: the planned action for one target, shared by version-guard and install-e2e
- `cmx-core/src/conformance/readme.rs` — the README of the fixture tree
- `cmx-core/src/conformance/checksum.rs` — checksum fixtures
- `cmx-core/src/conformance/frontmatter.rs` — frontmatter fixtures
- `cmx-core/src/conformance/agent_transform.rs` — agent-transform fixtures and their replay test
- `cmx-core/src/conformance/declared_version.rs` — declared-version fixtures and their test
- `cmx-core/src/conformance/version_guard.rs` — version-guard fixtures and their test
- `cmx-core/src/conformance/paths.rs` — paths fixtures, and the `PathInput` that sharing uses too
- `cmx-core/src/conformance/sharing.rs` — sharing fixtures
- `cmx-core/src/conformance/target_resolve.rs` — target-resolve fixtures and their replay tests
- `cmx-core/src/conformance/source_registration.rs` — source-registration fixtures, for both kinds, and their replay test
- `cmx-core/src/conformance/install_e2e.rs` — install-e2e fixtures: files, locks and report before and after a whole install
- `cmx-core/src/bin/generate_conformance_fixtures.rs` — binary for regenerating conformance golden fixtures; with `--check` it writes nothing and fails when the committed ones have drifted

TypeScript port additions mirror the Rust artifact API:

- `cmx-core-ts/src/agent.ts` — Markdown-agent to Codex-TOML transformation
- `cmx-core-ts/src/declared-version.ts` — the version an installed file declares, and whether it is the newest
- `cmx-core-ts/src/sharing.ts` — platforms that read the same skills directory, and which of them to name
- `cmx-core-ts/src/artifact-installer.ts` — generated agent/skill plan-and-apply API
- `cmx-core-ts/src/bundled-source.ts` — the name, lock entry and registration of a bundled source (not exported)
- `cmx-core-ts/src/bundled-apply.ts` — the one apply workflow that both installers use (not exported)

TypeScript port specs and linting:

- The spec of a module sits beside it as `<module>_spec.ts` (`cmx-core-ts/src/agent_spec.ts`). `cmx-core-ts/src/conformance_spec.ts` runs the shared fixtures over the whole package. `tsconfig.build.json` keeps `*_spec.ts` out of the published `dist/`
- `cmx-core-ts/test-support/` — helpers the specs share. It is outside `src/`, so the build fails if library code imports it
- Biome lints and formats, and a warning fails the check: `bun run lint`

## xtask — Rules of This Repository

A program that no one installs: `cargo run -p xtask -- check` fails, and names every violation, when the sources break a rule that no compiler or linter knows. Each rule is a function over the sources in memory.

- `xtask/src/main.rs` — reads the repository, applies every rule, prints the violations
- `xtask/src/tree.rs` — the sources in memory; also fails when there is nothing to check
- `xtask/src/architecture_doc.rs` — the architecture map here names every module and no file that is gone, and every module has its `//!` header
- `xtask/src/core_errors.rs` — `anyhow` stays in `main.rs`, `dispatch/` and `error.rs` of `cmx`
- `xtask/src/flag_boundary.rs` — no bare `bool` for a command-line flag past the dispatch boundary
- `xtask/src/canonical_helpers.rs` — decisions of `cmx` with one home (version label, apply hint, managed platforms, home provenance, path kinds) are not written again somewhere else

## Spec

See `SPEC.md` for the full design spec.

<!-- smelt:start Generated by smelt. Do not edit this section. To write it again, run: smelt write --apply -->
## Engineering intents

This codebase has adopted these intents. Keep to them in every change.

- Put gateway traits at effect boundaries. Wrap third-party effects in gateway traits and keep concrete gateway structs thin.
- Compile public documentation as a quality gate. Run cargo doc --no-deps as an independent documentation build gate.
- Centralize a curated lint policy. Declare lint policy in Cargo.toml through lints and workspace.lints and curate groups instead of enabling clippy::restriction wholesale.
- Prefer fakes and mock only boundaries. Prefer in-memory fakes; when mocking is necessary, mock only gateway traits after wrapping third-party crates.
- Use purpose-specific Rust test layers. Use inline unit tests for pure logic, tests/*.rs for wiring and cross-module behavior, and a doctest on every public function of a library to show how to call it. Mark an example no_run where it would do I/O. No test that cargo test runs by default does I/O, in src or in tests/. A test that needs a real tool, process or file system is in tests/*.rs, carries #[ignore = "integration: <what it needs>"], and runs on purpose with cargo test -- --ignored, never in the gates.

Before you design or review a change that one of these touches, read `.intent/guidance.md`. It has the reasons, the costs and how each intent is judged.
<!-- smelt:end -->
