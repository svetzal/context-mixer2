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

# Full build (with LLM diff support)
cargo clippy --all-targets --all-features -- -D warnings && \
cargo test --all-features
```

Note: `missing_docs` is a workspace-level `warn` that `-D warnings` turns into
an error for every crate; `cmx-core` and `intent-atlas` are fully documented
(`intent-atlas` additionally denies it at the crate root), and `cmx`/`cmf`/`cmv`
are documented at the module level with per-item docs still being filled in,
so this workspace-wide doc command may still fail on that backlog — track it as
a follow-up, not a regression.

Additional recommended checks:

```bash
cargo audit          # security vulnerability scanning
cargo tarpaulin      # code coverage (target >80%)
```

- `--all-targets` is mandatory (ensures examples, tests, and benchmarks are checked)
- If any check fails, STOP immediately, fix the root cause (don't suppress), and re-run all checks
- Never use `#[allow(clippy::lint_name)]` without documenting why
- The `llm` feature gates tokio and mojentic; default builds are lean with no RUSTSEC advisories
- The architecture map is enforced by `cmx/tests/architecture_doc.rs` — adding, moving, or deleting a module requires updating the Architecture section in the same commit

## Branching Workflow

Trunk-based development: `main` is the only long-lived branch. All work lands on `main` via direct commit. Feature branches are not pushed to `origin`. Pull requests are not used. Short-lived local working branches (e.g. hopper worktrees) are merged to `main` and deleted locally before work is considered complete.

## CI / Release

Two GitHub Actions workflows: `ci.yml` (on push/PR) and `release.yml` (on
pushing a `v*` tag). `release.yml` runs the quality gate, builds the cmx, cmf, and cmv
binaries for three targets (macOS arm64/x64, Linux x64), creates a GitHub
Release with the archives, and **overwrites the Homebrew tap formula**
(`svetzal/homebrew-tap`, `Formula/cmx.rb`, which installs all three) with the
tag's version. `release.yml` itself publishes
neither to crates.io nor npm — those are the `cmx-core` library channels (see
"cmx-core & cmx-core-ts" below).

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
   - Bump `version` in the root `Cargo.toml` (workspace version; `cmx`/`cmf`/`cmv`
     inherit it via `version.workspace = true`). `cmx-core` versions
     independently on its own tag channel — do not touch it in a cmx-only
     release. **If cmx-core's source has changed since its last `cmx-core-v*`
     tag, do not cut a cmx-only release at all** — use the coordinated
     cmx-core release process below so the crate, its TS twin, and the CLI move
     together.
   - Run a build so `Cargo.lock` picks up the new `cmx`/`cmf`/`cmv` versions.
   - Finalize `CHANGELOG.md` (date the new section, open a fresh
     `## [Unreleased]`).
2. **Tag** (the publish trigger): create a **lightweight** tag `vX.Y.Z` (match
   existing tag style — `git tag vX.Y.Z`, not `-a`) and push it. The push fires
   `release.yml`.
3. **Local install** (this machine): once the release is published, install the
   same version locally via `cargo install`, release profile, from the workspace
   member paths:

   ```bash
   cargo install --path cmx --features llm --force
   cargo install --path cmf --force
   cargo install --path cmv --force
   ```

   `cmx` is installed **with the `llm` feature** so the LLM-backed commands
   (`cmx skill info`'s summary, `cmx diff`) work locally; it pulls tokio +
   mojentic and needs the configured gateway's credentials (e.g.
   `OPENAI_API_KEY`) in the environment at runtime. `cmf` stays **lean**
   (default features, no `llm`). `cmv` has no features at all — it is
   deterministic by construction and never talks to a model — so it is
   installed lean too. Homebrew distribution remains lean for all three.

   Run from a checkout at the released version (the tagged commit, or `main` at
   the same `version`). `--force` overwrites the previously installed binaries.
   Verify with `cmx --version` / `cmf --version` / `cmv --version`.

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
  cmv's timeout path shelling out to `kill -KILL -<pid>`: the `kill` first on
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
- The tag's commit must pass the quality gate independently (the workflow re-runs
  fmt/clippy/test/deny on the tagged tree).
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
frontmatter, agent-transform, version-guard, paths, target-resolve, install-e2e)
define the
byte-for-byte behavior every port must satisfy. Both ports run these same
fixtures — the Rust crate via `cargo test` (`conformance.rs`), the TS port via
`bun test` (`cmx-core-ts/test/conformance.test.ts`, which reads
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
     minor, fixes → patch).
   - Add a dated entry to `cmx-core/CHANGELOG.md` (SPEC/fixture deltas, behavior
     fixes, refactors).
   - Bump the workspace `version` (`cmx`/`cmf`) per its own semver and add the
     matching `CHANGELOG.md` entry — a bare "picks up cmx-core X.Y.Z" is a valid
     patch when cmx has no other change. Reconcile `cmx/skill/SKILL.md` if the
     CLI surface moved (see the cmx release steps above).
   - `cargo build` to refresh `Cargo.lock`.
   - Run BOTH gate suites green before committing: the cmx quality gate above,
     AND `cd cmx-core-ts && bun run typecheck && bun run lint && bun test`.
   - Commit `chore(release): prepare cmx X.Y.Z + cmx-core A.B.C`.
2. **Tag & publish one channel at a time — never fire two publishing tags
   concurrently.** Push each tag, watch its workflow to green
   (`gh run watch <id> --exit-status`) before pushing the next:
   - `cmx-core-vA.B.C` → `publish-cmx-core.yml` → **crates.io** (the job guards
     that the tag matches `cmx-core/Cargo.toml`'s version).
   - `cmx-core-ts-vA.B.C` → `publish-cmx-core-ts.yml` → **npm** (OIDC).
   - `vX.Y.Z` → `release.yml` → cmx/cmf/cmv binaries + Homebrew.

   crates.io and npm publishes cannot be overwritten (only yanked) — treat these
   two pushes as irreversible and confirm the prep is right before pushing.
3. **Local install** the new cmx/cmf/cmv exactly as in the cmx release steps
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

Each module's own `//!` header is the authoritative description of its purpose; the map below is an index, kept in sync with those headers and enforced by `cmx/tests/architecture_doc.rs`.

Entry points:

- `cmx/src/main.rs` — binary entry point; constructs AppContext with real gateways and dispatches CLI commands
- `cmx/src/lib.rs` — crate root; re-exports all public modules (including all `cmx-core` modules listed in the Re-exports section below)
- `cmx/src/cli/mod.rs` — clap CLI definition: imports, `COMPLETIONS_LONG_HELP`, `OutputArgs`, `Cli`, `Commands`; re-exports all action enums; submodules:
  `cmx/src/cli/source.rs`, `cmx/src/cli/set.rs`, `cmx/src/cli/artifact.rs`,
  `cmx/src/cli/home.rs`, `cmx/src/cli/config.rs`
- `cmx/src/dispatch/mod.rs` — command dispatch from `main.rs`; one submodule per command family:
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
- `cmx/src/platform_copies.rs` — shared primitives `gather_platform_copies` (iterates managed platforms filtered by `supports(kind)`, deduplicates by physical install path — collapsing e.g. Codex+Pi that share `.agents/skills` — and invokes a closure once per distinct copy; used by diff discovery, sync, promote, and set deactivation) and `representative_platform` (which platform to name in a reconcile command's suggested `--from <platform>` for a copy shared by several platforms; used by diff, sync, and promote)
- `cmx/src/lock_baseline.rs` — shared primitive `refresh_baseline` that rewrites a lock entry's `installed_checksum`/`version`/`installed_at` (and, when given, `source_checksum`) across a set of platforms, skipping platforms with no existing entry; used by `promote::refresh_home_baselines` (which also refreshes `source_checksum`), `install`'s shared-directory sibling refresh and `sync::apply_winner` (which refresh `source_checksum` only for entries tracking the same source repo)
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
- `cmx/src/partition.rs` — batch classification of artifact names during adoption/partitioning

Config & persistence:

- `cmx/src/cmx_config.rs` — `cmx config` subcommands (show, set, external, platforms — the managed-platform allowlist that scopes install/uninstall/doctor)

Types:

- `cmx/src/error.rs` — `CliError` typed enum and `Result<T>` alias for all cmx command-core modules; transparent pass-through to `CmxError`; `Message(String)` escape hatch for runtime-built messages
- `cmx/src/flags.rs` — intent-revealing flag enums (`Force`, `RunMode`, `Purge`, `Selection`, `SurveyScope`) that replace positional `bool` parameters at internal call sites; each carries a `from_flag(bool)` constructor used exactly once at the clap dispatch boundary, and the enum itself (not a bool unwrapped from it) is threaded through core function signatures. `cmx/tests/flag_boundary.rs` is the architectural guard that enforces this — it fails the build if `force`/`purge`/`apply`/`local`/`include_local` reappears as a bare `bool` function parameter outside `cmx/src/cli/` or a report struct field
- `cmx/src/plugin_types.rs` — serde types for plugin.json and marketplace.json (single source of truth lifted from cmf)
- `cmx/src/codex_agent.rs` — compatibility re-export of cmx-core's Markdown-to-Codex-TOML transform

Re-exports from cmx-core:

`cmx/src/lib.rs` re-exports the following modules from `cmx-core` so that `crate::` paths in cmx modules and tests resolve unchanged: `artifact_status`, `checksum`, `config`, `context`, `error_summary`, `fs_util`, `gateway`, `json_file`, `lockfile`, `paths`, `platform`, `platform_iter`, `targets`, `timestamp`, `types`. Any edits to these modules belong in `cmx-core/src/`, not `cmx/src/`. Creating a file in `cmx/src/` with the same name as one of these re-exports (e.g. a new paths module) would shadow the re-export and is a mistake.

## cmx-core — Embeddable Core Library

The embeddable library; a path-dependency of `cmx`, published to crates.io on the `cmx-core-v*` tag channel, and twinned with the TypeScript port `cmx-core-ts` (npm). Both ports share a version number and must satisfy the same conformance suite.

**Behavioral contract:** `cmx-core/SPEC.md` and the shared golden fixtures under `cmx-core/conformance/` (categories: `checksum`, `frontmatter`, `agent-transform`, `version-guard`, `paths`, `target-resolve`, `install-e2e`) define byte-for-byte behavior every port must satisfy. The Rust port runs these via `cmx-core/src/conformance.rs` (`cargo test`); the TS port via `cmx-core-ts/test/conformance.test.ts` (`bun test`). A behavior change to one port is only complete when the shared SPEC/fixture is updated and both ports pass it.

### cmx-core Architecture

Types and platform:

- `cmx-core/src/lib.rs` — crate root; exports all public modules
- `cmx-core/src/types.rs` — shared types (SourceEntry, Artifact, ArtifactKind, LockFile, etc.)
- `cmx-core/src/platform.rs` — target AI-coding-assistant platform enum used for install-directory resolution
- `cmx-core/src/platform_iter.rs` — iterator over supported platforms
- `cmx-core/src/targets.rs` — target resolution helpers

Paths and persistence:

- `cmx-core/src/paths.rs` — ConfigPaths: global/local install dir resolution
- `cmx-core/src/checksum.rs` — SHA-256 checksums for files and directories
- `cmx-core/src/lockfile.rs` — lock file read/write, and `LockRollback` to undo lock writes when a later step fails
- `cmx-core/src/config/mod.rs` — config dir paths, sources.json read/write
- `cmx-core/src/config/installed.rs` — installed-artifact config records
- `cmx-core/src/replace.rs` — puts a new agent file or skill directory in place: `Replacements` stages it as a hidden sibling, swaps it in, and restores the previous copy unless committed. Every writer of installed or home copies in both crates goes through it
- `cmx-core/src/json_file.rs` — generic JSON file load/save helpers
- `cmx-core/src/fs_util.rs` — filesystem utility functions
- `cmx-core/src/timestamp.rs` — `to_rfc3339`, the one on-disk timestamp format (`installed_at`, `last_updated`, `compiled_at`): UTC with a `+00:00` offset and 0/3/6/9 fractional digits, unchanged from the chrono-era output

Artifact lifecycle:

- `cmx-core/src/agent.rs` — tool-neutral Markdown-agent to Codex-TOML transformation
- `cmx-core/src/artifact_install.rs` — generated agent/skill plan-and-apply API used by materializers such as cmf
- `cmx-core/src/frontmatter.rs` — YAML frontmatter parsing and version stamping (the shared behavior the conformance suite gates)
- `cmx-core/src/skill_fs.rs` — skill filesystem helpers
- `cmx-core/src/skill_install/mod.rs` — `SkillInstaller` struct and `new()`; declares submodules; re-exports all public types
- `cmx-core/src/skill_install/plan.rs` — `plan()` method and planning helpers (`decide_action_for_entry`, `prepare_writes`, `build_lock_entry`)
- `cmx-core/src/skill_install/apply.rs` — `apply()`, `write_target_outcomes()`, `register_bundled_source()` methods
- `cmx-core/src/skill_install/status.rs` — `status()` method
- `cmx-core/src/skill_install/remove.rs` — `remove()` method
- `cmx-core/src/skill_install/types.rs` — skill install data types
- `cmx-core/src/skill_install/display.rs` — output formatting for skill install operations
- `cmx-core/src/skill_install/test_support.rs` — shared test helpers (`make_file`, `sample_skill`, `installer`, `plan_with_locked_version`); `#[cfg(test)]`-gated

Status and errors:

- `cmx-core/src/error.rs` — typed domain errors (`CmxError`, `LlmError`, `GitOp`, `Result<T>`) returned by all public cmx-core APIs; stable `.code()` discriminants mirror in the TypeScript port
- `cmx-core/src/artifact_status.rs` — artifact status determination: `source_outdated` (current/outdated/drifted logic) and `installed_is_newer` (semver guard for RefuseNewer behavior)
- `cmx-core/src/artifact_remove.rs` — shared primitive `remove_artifact_across_platforms` that collects distinct physical paths to delete (deduping shared dirs) and clears per-platform lock entries; used by both `cmx/src/uninstall.rs` and `cmx-core/src/skill_install/remove.rs`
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
- `cmx-core/src/conformance.rs` — conformance test runner (reads golden fixtures from `cmx-core/conformance/` and drives the Rust port)
- `cmx-core/src/bin/generate_conformance_fixtures.rs` — binary for regenerating conformance golden fixtures

TypeScript port additions mirror the Rust artifact API:

- `cmx-core-ts/src/agent.ts` — Markdown-agent to Codex-TOML transformation
- `cmx-core-ts/src/artifact-installer.ts` — generated agent/skill plan-and-apply API

## intent-atlas — the shared reader of the intent atlas

The intent atlas is the externally maintained knowledge base cmf composes from and cmv verifies against: the ecosystems it supports (declared, with how to recognize each, in `ecosystems.toml` at its root), the intent records placed in the directory hierarchy that names their ecosystem, the validators beside those records, and the profiles that name a slice of it for a delivery surface (see `CMV.md`, "Three responsibilities"). This crate is the one reader of the atlas's shape that cmf and cmv share — catalog scanning and the ecosystem qualifiers a key carries, profile loading, selection, the sensors, and the compile-manifest types — so cmv does not depend on cmf and neither binary duplicates the other's reading of it. It sits beside `cmx-core` rather than inside it because cmx has no use for it and cmx-core's TypeScript twin and lockstep release would make every atlas change pay for a port and a coordinated release for a consumer that does not exist; it stays `publish = false` until a second consumer appears. It is a library, so it denies `missing_docs` at the crate root.

### intent-atlas Architecture

- `intent-atlas/src/lib.rs` — crate root; states what the atlas is and exports `catalog`, `profile`, `selection`, `sensors`, and `manifest`
- `intent-atlas/src/catalog.rs` — read-only recursive discovery, parsing, and schema validation of TOML intent records, including `static-check` validator evidence entries, plus the ecosystem qualifiers a record's catalog key carries (the segments between collection root and slug)
- `intent-atlas/src/profile.rs` — materialization-profile schema (including `[select] ecosystems`), loading, and scope guards
- `intent-atlas/src/selection.rs` — deterministic selection, ecosystem eligibility (a record is eligible when every key qualifier is a declared ecosystem; applied to category/tag selection, graph expansion, and explicit keys), graph expansion, and downward specialization expansion (when `prefer_specializations` holds and ecosystems are declared, pull every eligible record that `specializes` a selected one to a fixpoint before shadowed parents are removed; pulled records' own `follow` edges are not expanded); `select` runs those passes in that order and returns the selected key set with its traversal provenance
- `intent-atlas/src/sensors.rs` — the atlas's ecosystem sensors, `ecosystems.toml` at its root: a table per ecosystem with `signatures` (predicate kinds `{ file }`, `{ file, contains }`, `{ glob }` — the extension point; an unrecognized predicate is a parse error naming the ecosystem and signature) and optional `implies`; `load` (`None` when the file is absent), `validate` against the scanned catalog (every declared name is a directory some record uses below `intents/`, every `implies` target is declared, and a declared nested ecosystem implies its parent), `load_validated` (the combination cmf and cmv call right after `catalog::scan`), `detect` (any signature holds → detected, `implies` added transitively, sorted and deduplicated; pure over the `Filesystem` gateway, reading only the project root), `Detection` (keeps "the atlas declares no sensors" apart from "nothing was detected"), and `undetected` (declared minus detected — the one comparison behind cmf's mismatch warning and cmv's `profile_mismatch`)
- `intent-atlas/src/manifest.rs` — the compile manifest, cmf's second output artifact: records which intent records were composed into a delivered artifact (profile, artifact checksum, per-record checksums, atlas path/source/revision) so a verifier can hold the project to exactly those intents; built and written by cmf (`cmf assemble --manifest <path>`, and `cmf install --local --apply` to `.context-mixer/cmf-manifest.json`), read by cmv

## cmf — Context Mixer Forge

Read-only materializer for an externally maintained TOML intent atlas, read through `intent-atlas`.

### cmf Architecture

- `cmf/src/main.rs` — binary entry point; reads the atlas (catalog, then its sensors validated against that catalog), assembles, previews, and applies installs through cmx-core; at `install --local` (preview and apply) senses the current directory's ecosystems and prints the `warning: profile <id> targets <a, b> but this project shows <c, d>` line `mismatch` decides on; `status` prints `Sensors: N ecosystems` (or `none declared`)
- `cmf/src/lib.rs` — crate root; exports `assembly`, `cli`, `mismatch`, and `validate`, and re-exports `intent_atlas::{catalog, profile, manifest, sensors}` so cmf's own `cmf::catalog::…` paths keep resolving (cmv must not use these re-exports)
- `cmf/src/cli.rs` — clap grammar for `assemble`, `install`, `status`, and `validate`
- `cmf/src/validate.rs` — read-only whole-atlas validation; uses catalog, sensors, profile loading, and assembly, then checks declared validator paths without running them; reports deterministic human or JSON diagnostics using catalog-supplied paths for malformed records
- `cmf/src/mismatch.rs` — the pure decision behind `install --local`'s ecosystem mismatch warning: the profile's declared `[select] ecosystems` against the atlas's `Detection` at the project root; no warning when the profile declares nothing or every declared ecosystem was detected, and the `… but the atlas declares no sensors` / `… but nothing was detected` variants when there was nothing to compare against
- `cmf/src/assembly.rs` — delivery-surface shaping and budget enforcement: `assemble` calls `intent_atlas::selection::select`, renders the selected records into a Markdown agent or `SKILL.md`, fails when the estimate exceeds `budget_tokens`, and returns `Assembly` (content, selected keys, traversal provenance, exclusion counts, estimated tokens)

### cmf Assembly Benchmarks

Measure the assembled artifact: what was selected, what survived rendering, how large it is.

- `benchmark/run.sh` — scenario runner; assembles fixed inputs and writes ignored results
- `benchmark/score.py` — deterministic corpus, selection, retention, size, and vocabulary metrics
- `benchmark/scenarios/<name>/input/` — copied original artifact, complete intent catalogue, and profile
- `benchmark/scenarios/<name>/{expected,baseline,provenance}.json` — integrity targets, comparison baseline, and source revision

Scenario inputs are fixtures. Never let automated maintenance edit
`benchmark/scenarios/*/input/` — changing a profile silently redefines what the
benchmark means, and the resulting metric movement looks like an algorithm
regression.

### cmf Behavioural Exercises

Measure what the assembled artifact *does*: an agent performs a real task with
and without the guidance, and the difference is the result. Size and lexical
overlap say nothing about whether guidance changes work; these do.

- `benchmark/exercises/run.sh` — wrapper over `runner.py`
- `benchmark/exercises/aggregate.py` — reads every `metrics.json` and reports rates with Wilson intervals, lift with Newcombe intervals, and per-model cost; analysis never re-runs an agent
- `benchmark/exercises/runner.py` — takes agent parameters, a scenario skeleton, and the AGENTS.md cmf assembles from the intent atlas (`--atlas <path>`, or `CMF_ATLAS`) through the scenario's profile; runs both arms and scores each finished workspace with cmv
- `benchmark/exercises/scoring.py` — the benchmark as a consumer of cmf and cmv: builds both once per invocation (`cargo build -p cmf -p cmv`, binaries located through `cargo metadata`), guards that the scenario's intent snapshot still matches the atlas byte for byte, runs `cmf assemble --manifest`, stages `.context-mixer/cmf-manifest.json` and `cmv.toml` into a trial workspace, runs `cmv check --json`, and maps the report onto the `adherence`/`principles` blocks `aggregate.py` reads; an `unchecked` or `unguided` intent is a harness fault that invalidates the trial
- `benchmark/exercises/rescore.py` — `cmv check` over each archived workspace against the current atlas; `--dry-run` writes nothing, `--compare` prints per-trial verdict deltas against the stored `metrics.json`
- `benchmark/exercises/agents.toml` — argv, guidance file locations, and isolation flags per agent CLI
- `benchmark/exercises/scenarios/<name>/` — `TASK.md`, neutral `input/skeleton/`, intent snapshot and profile, hidden `acceptance/`, and a `reference/` solution that proves the targets are jointly reachable

The harness owns no adherence checks. The validators live in the intent atlas
beside the records they verify, and cmv runs them. Scenario-specific knowledge
lives in `expected.json` under `check_config` — which literals mark the
business rules, which symbols count as blocking — and the runner renders it into
the trial's `cmv.toml` as one `[intent."<key>"]` table per scored intent (plus
`baseline_root`, the untouched skeleton). A constant that would have to change
per scenario belongs to the exercise that knows it, never to a validator.

Validate harness changes against both ends of *every* scenario before trusting
a run: `--implementation reference` must score full marks and `--skip-agent`
must score zero, both through cmv. A validator that cannot fail is not
measuring anything.

Three scenarios: `fx-settlement` (Python; structure, naming, typing),
`probe-fanout` (Python; concurrency and resource lifetime), and `rate-card`
(Rust; errors, effect boundaries, test layers, lint policy). Intent sets are
disjoint. A scenario names its `language` in `expected.json`.

`benchmark/exercises` is in the root `workspace.exclude` list. The Rust scenario
skeleton, its reference solution, and every generated run workspace are
fixtures — they must stay out of `--workspace` builds, the rustdoc gate, and
`cargo deny`.

## cmv — Context Mixer Verify

Deterministic verifier for the intents cmf compiled into a project. It reads the
compile manifest cmf wrote, resolves the intent atlas through the cmx source
registry (`--atlas` override, then the manifest's `source`, then its
`path`), verifies at the pinned revision when the checkout has moved past it (a
`git archive` of the pin, unpacked into the run's scratch directory), resolves
each record, runs the `static-check` validators matching the workspace's
languages, and exits nonzero when a required intent is not held. Stale is always
computed against the working tree. No `llm` feature, no clock, no project code
executed: the same inputs render byte-identical output. It reads the atlas —
the compile manifest and the catalog — through the `intent-atlas` crate it
shares with cmf, and does not depend on cmf.

### cmv Architecture

- `cmv/src/main.rs` — binary entry point: the imperative shell that resolves the project, manifest, and atlas (through the cmx source registry), loads them through the real gateways, materializes the pinned revision when the checkout has moved past it, reads the verified tree's catalog and its sensors (validated against that catalog, so they are pinned with the records), hands everything to the pure core, prints the report, and exits per `CMV.md`'s table (`2` for anything that stops the run before a verdict)
- `cmv/src/lib.rs` — crate root; exports all public modules and states the dependency on `intent-atlas` (not on cmf)
- `cmv/src/cli.rs` — clap grammar for `cmv check`, `cmv status`, and `cmv explain`, with the shared `--root`/`--manifest`/`--atlas`/`--at-head` location arguments (`--knowledge-base` parses as a hidden alias of `--atlas`)
- `cmv/src/resolve.rs` — atlas resolution in a fixed order — `--atlas` override, the manifest's `source` looked up in the cmx sources registry, the manifest's recorded `path` — reporting which step answered (`resolved_by`) and warning, rather than failing, on a source name the registry does not know
- `cmv/src/pin.rs` — honouring the pinned revision: when the manifest pins a commit the checkout's `HEAD` has moved past, materialize that tree through the `ProcessRunner` gateway (`git archive` into a tar, `tar -xf` into scratch) and verify there; `--at-head` (`PinPolicy`) bypasses it; owns the `atlas` report block (`resolved_by`, pins, `verified_against`, `moved`, and `sensors` — whether the verified tree declares any)
- `cmv/src/explain.rs` — `cmv explain <intent>`: how one manifest entry resolves to a record (by `key`, by a moved record's unique `id`, not found — naming the records that share the id when that blocked the fallback), its title and status, every declared validator, which would run for the workspace's ecosystems and with exactly which argv and `--config` document (or why it is skipped, including the no-sensors reason), the stale flag, and whether the manifest dropped it; shares its resolution, stale, and argv decisions with `dispatch` and runs nothing
- `cmv/src/config.rs` — the hand-authored `cmv.toml` at the project root: `ecosystems` override, validator timeout, and per-intent tables handed to validators as JSON; a missing file means defaults
- `cmv/src/ecosystems.rs` — the ecosystems a run verifies as and where the answer came from (`Ecosystems`: `Overridden` by `cmv.toml`, `Detected` by the atlas's sensors at the project root, or `Undetectable` when the atlas declares no sensors and there is no override); serializes as the plain name list, decides which validators `admits`, and owns the reason strings — `no validator for ecosystems [..]`, the skip reason, and `atlas declares no sensors; set ecosystems in cmv.toml to override`; there is no built-in table of build files
- `cmv/src/verdict.rs` — the validator output contract (`Verdict`, `Location`), the per-intent `State`, the `IntentOutcome` cmv reports, and the `Summary` whose exit code gates the run; pure data and arithmetic
- `cmv/src/dispatch.rs` — the verification core: `check` resolves every compiled intent (by `key`, the compile-time locator; then by `id` only when the key is gone and exactly one record carries the id, since ids recur across collections by design), runs the validators the workspace's `Ecosystems` admit per the invocation protocol from the verified tree, combines several matches all-must-pass, maps each run onto one `IntentOutcome`, and computes `stale` against the working tree (record bytes at `HEAD`, plus validator `run` files differing between `HEAD` and a materialized pinned tree); `status` answers the same resolution questions without running anything
- `cmv/src/process.rs` — the `ProcessRunner` gateway (run an executable with args, cwd, and a timeout): `RealProcessRunner` over `std::process::Command` (own process group on unix; on timeout the group is sent `SIGKILL` through `kill(2)` via `rustix`, never an external `kill(1)`, with pid 0/1 refused so the signal cannot widen beyond the child's group) and the scripted `FakeProcessRunner`; kept out of `cmx-core` to avoid a coordinated release
- `cmv/src/report.rs` — output rendering for `check`, `status`, and `explain`: deterministic JSON (`--json`) and the human listings, including the informational `atlas has moved` line and `check`'s `profile_mismatch` (the manifest profile's ecosystems detection did not find, with its `manifest profile targets … but the workspace shows …` line); `Display` impls and their tests live here

## Spec

See `SPEC.md` for the full design spec.

<!-- smelt:start Generated by smelt. Do not edit this section. To write it again, run: smelt write --apply -->
## Engineering intents

This codebase has adopted these intents. Keep to them in every change.

- Put gateway traits at effect boundaries. Wrap third-party effects in gateway traits and keep concrete gateway structs thin.
- Compile public documentation as a quality gate. Run cargo doc --no-deps as an independent documentation build gate.
- Centralize a curated lint policy. Declare lint policy in Cargo.toml through lints and workspace.lints and curate groups instead of enabling clippy::restriction wholesale.
- Prefer fakes and mock only boundaries. Prefer in-memory fakes; when mocking is necessary, mock only gateway traits after wrapping third-party crates.
- Use purpose-specific Rust test layers. Use inline unit tests for pure logic, tests/*.rs for wiring and cross-module behavior, and doctests for compilable examples.

Before you design or review a change that one of these touches, read `.intent/guidance.md`. It has the reasons, the costs and how each intent is judged.
<!-- smelt:end -->
