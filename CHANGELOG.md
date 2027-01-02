# Changelog

All notable changes to Context Mixer will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed

- `cmx init`, on a machine with managed platforms, now always updates the `bundled:cmx` entry in
  `sources.json`. After the artifact home moved, the entry still named the copy in the old
  home, so `cmx` read the companion skill from there.
- `skill install <name>`, `agent install <name>` and `set activate --apply` said nothing
  about a platform that failed when the artifact was installed on another one, for example
  because the copy on that platform has local edits. They now name each platform that
  failed and the reason, and exit 1. `set activate` shows such a member as
  `partially installed`, and the set still becomes active. A script that got exit 0 for
  such a mixed outcome now gets 1.
- `install --all` and `update --all` stopped at the first artifact that failed, for example
  because it has local edits, and did not say what they had already written. They now go on
  with the other artifacts and report each one that failed and the reason. For scripts: the
  exit code is still 1, the refusal is now a `Failed:` line on stdout and not an `Error:` on
  stderr, and the artifacts after the failed one are now written.
- `uninstall` stopped at the first artifact that failed, for example because a lock file is
  malformed, and did not say what it had already removed. It now goes on with the other
  names and reports each one that failed and the reason. For scripts: the exit code is still
  1, the failure is now a `Failed:` line on stdout and not an `Error:` on stderr, and the
  names after the failed one are now removed.
- An uninstall that failed could leave files without a lock entry, or remove the artifact for
  some platforms only. It now puts back every copy and lock file of that artifact.
- `set deactivate --apply` stopped at the first member that failed, and did not say what it
  had already uninstalled. It now shows that member as `failed` with the reason, uninstalls
  the others, and keeps the set active. `set delete --purge` keeps the definition then. For
  scripts: the exit code is still 1, and the failure is now on stdout and not on stderr.
- `set activate` failed with only an error when a registered source no longer had a member,
  also after it had installed the others. It now shows the member as `unresolvable`, installs
  the others and marks the set active. The exit code is still 1. When it cannot find out
  where to install, for example because of a malformed lock file, it now installs nothing.
- When an artifact fails on every platform for different reasons, `install` and
  `set activate` give all the reasons. They gave only the last one.
- An agent or skill in a source that `cmx` could not read, or whose frontmatter is
  malformed, was left out without a word, as if the source did not have it. `cmx` now
  names the file and the reason. `source add` and `source update` print it with the result.
  `install`, `update`, `list`, `info`, `diff`, `outdated`, `search`, `doctor`,
  `source browse` and `set create --from-plugin` print it to stderr. Their stdout, `--json`
  output and exit codes stay the same.
- `source update` dropped the warnings that `source add` gives, such as the one for a
  plugin with a remote source. It now prints them.
- A folder inside a source that cannot be listed gives a warning, and the rest of the source
  is still scanned. A source whose own folder cannot be listed is now an error. It
  counted as an empty source.
- `init --remove` fails, and removes nothing, when `sources.json` cannot be read or parsed.
  It removed the skill and left its source registered.

### Changed

- Building `cmx` or `cmx-core` requires Rust 1.101, the current stable version (was 1.85).
  Development, CI and release builds use 1.101.0.

## [4.2.1] - 2026-12-23

### Fixed

- An agent and a skill with the same name no longer get each other's data. The lock file
  has room for one of them, the one you installed last, and the other is untracked. `info`,
  `outdated`, `list`, `diff` and `update` compared the untracked one with the lock file
  entry or the source of the other, and showed the wrong version and "locally modified" or
  "outdated". `outdated` also left one of the two out when both were behind.
- `install` puts an untracked one of such a pair back in the lock file when it is
  what the source has. If it is not, `install` still asks for `--force`, so it does not
  overwrite your edits.
- `outdated` and `diff` advised `update` for untracked copies, and `diff` also `promote`,
  which both refuse them. They now give the `install` command that replaces the copy with
  the one of the source and tracks it. The status `untracked` in `outdated` now
  means that no lock entry records the copy. It was also given to a tracked copy without a
  version, and not to an untracked one when the source has no version.
- When `cmx` cannot reach Ollama, the message names the server in `OLLAMA_HOST`. It always
  said `localhost:11434`, or did not mention Ollama at all.

### Changed

- Picks up cmx-core 0.9.0.

## [4.2.0] - 2026-12-21

### Changed

- Tools that read the same skills directory are now one group. opencode, Codex, Pi,
  Crush, Zed, OpenHands and Devin read `~/.agents/skills`, and Amp and Hermes also read
  `.agents/skills` in a project. If you install, update or uninstall a skill for one of
  them, it is done for all of them. `list`, `info`, `outdated` and `diff` find the skill
  with any of them.
- Output names only the tools in the group that cmx has seen on your machine: the ones
  with a configuration folder, a lock file entry, or a place in `cmx config platforms`. If
  there are none, it shows the directory. This includes the `platform` and `platforms`
  fields in `--json` output.
- `cmx skill install` and `cmx init` report a shared copy once, not once for each tool.
- `cmx adopt` records a skill in a shared directory only for the tools it has seen, not for
  every tool that reads the directory.
- An update of a shared skill replaces the lock file entry of every tool in the group that
  has one, also when an older entry names a different source.

### Fixed

- `cmx skill uninstall --platform` no longer leaves lock file entries behind for the other
  tools that shared the copy. `cmx doctor` then reported the skill as missing for them.
- `cmx init --platform <tool>` installs the companion skill for that tool. It ignored the
  option and used the default tools. `cmx init --remove --platform <tool>` ignored it too, and
  removed the skill from all of them.

## [4.1.0] - 2026-12-19

### Changed

- Upgraded Mojentic from 3.0.2 to 4.0.0. With the OpenAI gateway, `cmx` now uses the
  Responses API. If `OPENAI_API_ENDPOINT` points to another server, that server must
  support the Responses API.

### Fixed

- `cmx init` no longer overwrites a companion skill newer than its own when the lock
  file has no entry for it, or an older one. It refuses and exits non-zero, and
  `--force` downgrades it. Until now `cmx init` only looked at the lock file.
- `cmx init` no longer overwrites local edits to the companion skill when you add a
  platform that shares its directory with one already in use, such as Pi with Codex.

## [4.0.0] - 2026-12-12

### Removed

- **Breaking:** `cmf` and `cmv` are gone. Context Mixer is a package manager
  only, and `cmx` is its one command. [Alloy](https://github.com/svetzal/alloy)
  has the replacements: `smelt` writes guidance for coding agents from intents,
  and `assay` checks code against intents. Alloy is proprietary and has no
  public release yet. If you still need the old commands, release 3.4.1 is the
  last one that has them, and it stays available.
  - With Homebrew, `brew upgrade cmx` removes the two commands.
  - If you used `install.sh` or `cargo install`, run `cargo uninstall cmf cmv`.
  - If you unpacked a release archive, delete the two files.
  - Agents and skills that you installed with `cmf` stay installed, and `cmx`
    lists, surveys and uninstalls them as before.
- The release archives hold only `cmx`.
- The `intent-atlas` crate, the reference atlas and the `cmf` benchmarks, which
  were never published, left the repository with them.

## [3.4.1] - 2026-12-12

### Changed

- Picks up cmx-core 0.6.0, which installs through a hidden copy beside the old
  one.

### Deprecated

- `cmf` and `cmv` will be removed in the next major release. Context Mixer
  becomes a package manager only. This release does not change them.

### Fixed

- A failed install, update, `sync`, `promote` or `adopt` no longer damages what
  was there. `cmx` deleted the installed copy before it wrote the new one, so a
  full disk or a source file it could not copy was enough to lose a working
  skill, and a failed first install left half a skill that assistants would load.
  The new copy is now written completely beside the old one and swapped in, and
  the old copy is kept until the lock files are written. Any failure restores both. If `cmx` is killed
  in the middle, the next install of the same artifact repairs it; until then the
  hidden `.<name>.cmx-new` and `.<name>.cmx-old` are ignored by every command.
- When the lock file cannot be written after an update, the previous copy is
  restored. Before, the new files stayed with the old lock entry and then read as
  locally modified.
- A source whose `marketplace.json` is malformed is now reported with the
  file's path. `cmx` scans every registered source, and the bare JSON error
  (`expected ident at line 1 column 2`) did not say which one to fix.

## [3.4.0] - 2026-11-20

### Added

- Local cmf installs retain independent agent and skill compilation records in
  schema-2 manifests. Default cmv checks every artifact at its own atlas pin,
  attributes verdicts by artifact, and fails if any required intent fails.
  Schema-1 manifests and the legacy `knowledge_base` key remain readable.

- `cmf validate` checks the complete atlas read-only, including profiles,
  selection budgets, sensors, and executable validator paths. Human and JSON
  diagnostics name the file and field; invalid input exits with status 2.
- A project-owned reference atlas for developing the cmf/cmv contract without an
  external guidelines checkout. It includes source-sensitive Rust and Python
  validators, compliant and violating source cases, and the existing golden
  protocol fixtures.
- An end-to-end CLI test for Codex installation and verification. It proves
  preview performs no writes, source violations fail, corrections pass, invalid
  source is unchecked, and verification retains a pinned atlas after HEAD moves.
  CI runs the same loop.

### Changed

- Picks up cmx-core 0.5.0 (timestamps on jiff instead of chrono; no change to
  what cmx writes or reads).
- Development, CI and release builds use Rust 1.100.0 (was 1.94.0), so CI
  installs the current cargo-deny again. The minimum supported Rust version
  stays 1.85.

### Fixed

- `cmv status` reports every schema-2 compilation at its own atlas pin.
  `cmv explain` selects an artifact explicitly when several are present and
  includes its identity in human and JSON output. The real-binary lifecycle
  check now distinguishes different validators for the same intent key across
  pinned revisions.
- `cmf validate` continues across malformed records and profiles, reporting
  deterministic source paths and fields, including the scanned file path and
  missing field for malformed intent TOML; sensor tests use the atlas's actual
  schema. `cmv check`, `status`, and `explain` reject unsupported compile
  manifest schemas with exit 2 before atlas resolution or validation, while
  schema 1 and the `knowledge_base` alias remain readable.
- Codex preview tests now inspect the isolated project and home paths. The
  frontmatter contract preserves the separator spaces used in Codex TOML.

### Security

- cmx, cmf and cmv no longer depend on chrono, which is unmaintained
  ([RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543)).
  Timestamps now come from jiff and are written exactly as before, so existing
  lock files, `sources.json` and cmf compile manifests stay valid and source
  staleness checks are unchanged. The `llm` feature moves to mojentic 3.0.2,
  which also dropped chrono, so no build of cmx, cmf or cmv contains it.
- Frontmatter YAML is now parsed with `saphyr`, a YAML 1.2 parser in safe Rust, replacing `serde_yaml_ng`. `serde_yaml_ng` depended on `unsafe-libyaml`, which is unmaintained ([RUSTSEC-2024-0449](https://rustsec.org/advisories/RUSTSEC-2024-0449), which lists no fixed release). Parsing results are unchanged: duplicate keys still fall back to the lenient parser, and floats keep their fractional part (`version: 1.0` reads as `1.0`).

## [3.3.1] - 2026-09-27

### Fixed

- **A cmv validator timeout can no longer kill every process you own.** On
  timeout cmv killed the validator's process group by running the external
  `kill -KILL -<pid>`. Implementations of `kill(1)` parse that argument
  differently: the one first on `PATH` on GitHub's ubuntu runners read
  `-6771` as `-6`, so once pids reached five digits a child pid starting with
  1 became `kill(-1, SIGKILL)` — every process of the user, the CI runner
  agent included, which is why CI and release runs died without a log. cmv
  now signals the group through the `kill(2)` syscall (via `rustix`, still
  without `unsafe`), and refuses any process-group id of 0 or 1, or one that
  does not fit a positive `i32`, so a bad value can never widen the signal
  beyond the validator's own group.

- **`cmx {skill,agent} update` now prunes files the source dropped.** A
  non-forced update over a tracked copy overlaid the source onto it, so a file
  the source had removed (and anything generated beside it, such as an
  npm-installed `node_modules/`) stayed on disk, and the lock's
  `installed_checksum` was computed over the leftovers — after hand-deleting
  them, `cmx info` reported the copy as locally modified. An install or update
  over a copy the lock tracks (one that passed the local-modification check
  against a real baseline) now replaces it, exactly as `--force` did, so the
  result equals the source and the lock checksums only what was installed. An
  untracked copy that happens to be on disk is still overlaid without
  `--force`: with no baseline, cmx cannot prove its extra files are safe to
  delete.
- **Platforms that share an install directory no longer trip each other's
  local-modification guard.** Codex and Hermes (and, globally, Codex, Pi and
  the other `.agents`-standard tools) install skills into the same directory
  but keep separate lock files, so `cmx --platform codex skill update X`
  rewrote the shared files and only codex's baseline, and a following
  `cmx --platform hermes skill update X` refused with "has local
  modifications" although `diff` said it matched the source. Two fixes: an
  installed copy whose bytes already equal what the install would write (the
  source's checksum, or its Codex TOML projection for a Codex agent) is no
  longer treated as locally modified — the install proceeds and refreshes the
  stale baseline, which also repairs lock files already in that state; and a
  successful install or update now refreshes the baseline of every other
  managed platform that reads the same physical copy and tracks it from the
  same source, so it is not reported as a drifted sibling either. A sibling
  tracking the copy from a different source is left alone, and still reported
  as drifted.
- **The not-installed hint no longer suggests the very name you typed.**
  `cmx --platform codex agent update uv-python-craftsperson`, for an agent
  installed only for Claude, printed `Did you mean
  'uv-python-craftsperson'?`, because the "did you mean" candidates spanned
  every managed platform's lock files. When the exact name is tracked on other
  platforms the hint now names them and gives a re-run that finds it —
  `It is installed for claude. Re-run with '--platform claude'.` Commands that
  look in one scope chosen by `--local` (`uninstall`, `sync`) also account for
  scope: a copy only at the other scope reads `It is installed for codex at
  local scope. Re-run with '--platform codex --local'.` (or `Re-run with
  '--local'.` / `Re-run without '--local'.` when it is the active platform's
  copy). Commands that search both scopes themselves (`update`, `promote`,
  `diff`, `info`, `set add`) never mention scope. Near-miss suggestions are
  unchanged.
- **Replacing a Codex agent removes the installed `.toml`, not a `.md` beside
  it.** The replace step of `install --force` (and of an update over a tracked
  copy) looked for the existing copy under the canonical `.md` name, so on
  Codex it deleted a `<name>.md` in `~/.codex/agents` that cmx never installed
  there, while the `.toml` was merely overwritten. It now resolves the
  platform's own installed path. `cmx set activate`'s plan likewise names
  the `.toml` a Codex agent will be written to instead of a `.md`.
- **`cmx list` no longer reports a skill `outdated` that `cmx outdated`
  omits.** `list` judged staleness from one `source_checksum` aggregated
  across platforms, which is dropped whenever the platforms' lock baselines
  disagree — and a missing baseline read as untracked, so `outdated`. It now
  judges each tracking platform's own lock entry and reports `outdated` only
  when one of them is really behind. Both `list` and `outdated` also share one
  staleness rule: an entry whose recorded `installed_checksum` equals the
  source's current checksum is current, since what it installed already is
  the source's current content — a stale `source_checksum` beside it (from an
  older install) is bookkeeping, not staleness. Relatedly, `cmx skill sync
  --apply` now carries the winning copy's `source_checksum` to every entry
  tracking the same source repo, since those copies now descend from the
  winner's source state; it carries nothing when the winner's own baselines
  disagree.

## [3.3.0] - 2026-09-08

### Added

- **The intent atlas declares its ecosystems, and how to recognize them, in
  `ecosystems.toml`.** A new `intent_atlas::sensors` module reads a table per
  ecosystem at the atlas root — `signatures` (predicate kinds `{ file }`,
  `{ file, contains }`, and `{ glob }`, matched against the project root
  only, through the filesystem gateway) and optional `implies` — validates it
  against the scanned records (every name is a directory some record uses
  below `intents/`, every `implies` target is declared, a declared nested
  ecosystem implies its parent), and detects a project's ecosystems from it.
  `cmf install --local` (preview and apply) now senses the current directory
  and warns on stderr, `warning: profile <id> targets <a, b> but this project
  shows <c, d>` (or `… but the atlas declares no sensors` / `… but nothing
  was detected`), when the profile declares an ecosystem that was not
  detected; `cmf status` prints `Sensors: N ecosystems`. cmv drops its
  built-in table of build files (`Cargo.toml` → rust, …) and detects with the
  sensors of the tree it verifies; an atlas with no sensor file leaves every
  validator-bearing intent `unchecked` with `atlas declares no sensors; set
  ecosystems in cmv.toml to override`, which `status` and `explain` echo.
  Renamed accordingly: `cmv.toml`'s `languages` is now `ecosystems` (no
  alias kept: `languages` still parses), the `check`/`status`/`explain` reports carry
  `ecosystems` where they carried `languages`, and the unchecked reason
  reads `no validator for ecosystems [..]`. `check` gains `profile_mismatch`
  (the manifest profile's ecosystems detection did not find) with an
  informational `manifest profile targets … but the workspace shows …` line,
  and every report's `atlas` block gains `sensors: bool`.
- **cmf profiles can declare the ecosystems they target.** `[select]
  ecosystems = ["python", "uv"]` filters selection by the realization
  hierarchy the intent atlas already encodes in its directory layout: a
  record's ecosystem qualifiers are the catalog-key segments between the
  collection root and the slug, and a record is eligible when it has none or
  every one is declared. Category/tag selection never picks an ineligible
  record (so `quality`/`testing` no longer pulls every language's testing
  records into one artifact), graph expansion skips edges to ineligible targets
  and records them in `--explain` as `(skipped: ecosystem)`, and an explicit
  key outside the declared ecosystems is an error naming the key and the
  qualifier. A profile declaring no ecosystems behaves exactly as before.
  `--explain` prints the declared ecosystems and the excluded count; the
  compile manifest gains `profile.ecosystems` (always present, empty when
  none) for cmv to compare against detected languages later.
- **cmf assembly walks `specializes` edges downward to find the declared
  ecosystems' own version of selected general advice.** Graph expansion only
  followed `specializes` upward, so a profile selecting general records by
  category and tag never reached the ecosystem's specialization of them. Now,
  when `[graph] prefer_specializations` is true and `[select] ecosystems` is
  non-empty, every eligible record that `specializes` a selected one is pulled
  in, transitively to a fixpoint (a general record pulls `python/…`, which
  pulls `python/uv/…` when `uv` is declared), after `follow` expansion and
  before shadowed-parent removal — so the specialization replaces the general
  advice rather than duplicating it. Pulled records' own `follow` edges are not
  expanded. Each pull is recorded in `--explain`'s traversal as
  `<general-key> <--specializes-- <specialization-key>`, and `--explain` prints
  `specialized downward: N`. Without declared ecosystems the walk is a no-op,
  since it would otherwise pull every language's version of every general
  record. The compile manifest schema is unchanged.

### Changed

- **The behavioural-exercise benchmark scores through cmv against the intent
  atlas.** `benchmark/exercises/runner.py` and `run.sh` take `--atlas <path>`
  (or `CMF_ATLAS`); cmf assembles each scenario's own profile against that
  atlas with `--manifest`, every trial workspace receives the manifest at
  `.context-mixer/cmf-manifest.json` and a `cmv.toml` rendered from the
  scenario's `check_config` (one `[intent."<key>"]` table per scored intent,
  plus `baseline_root`), and `cmv check --json` after the agent finishes is
  the scorer. The new `scoring.py` maps cmv's report onto the `metrics.json`
  shape `aggregate.py` already reads (`aggregate.py` is unchanged) and
  additionally records `atlas_revision`, `atlas_moved`, `cmv_exit_code`, and
  the full `cmv_report`; an `unchecked` or `unguided` intent marks the trial
  invalid as a harness fault rather than counting as a violation. Before any
  trial the runner checks every scored record in the scenario's
  `input/knowledge-base/` snapshot against the atlas byte for byte and aborts,
  naming the keys, on drift. `rescore.py` is now cmv over each archived
  workspace (un-staging the Rust hidden suite first), keeps `--dry-run`, and
  gains `--compare`, which writes nothing and prints per-trial verdict deltas.
  cmf and cmv are built once per invocation and run as binaries.
- **The three exercise profiles declare their ecosystem** (`[select]
  ecosystems = ["python"]` for fx-settlement and probe-fanout, `["rust"]` for
  rate-card). The explicit keys already fix the selection, so the assembled
  AGENTS.md is byte-identical; the declaration only lets cmf's mismatch warning
  and cmv's `profile_mismatch` fire.
- **The intent atlas has its own crate.** Catalog scanning, profile loading,
  selection (`intent_atlas::selection::select`), and the compile-manifest
  types moved out of cmf into the new `intent-atlas` workspace member — the
  one reader of the atlas's shape that cmf and cmv share (see `CMV.md`, "The
  `intent-atlas` crate"). cmv now depends on `intent-atlas` instead of on cmf,
  and cmf keeps only rendering and the budget. A pure move: the assembled
  artifact and every golden fixture are byte-identical apart from the rename
  below.
- **`knowledge_base` is now `atlas`.** The compile manifest's `knowledge_base`
  block is written and read as `atlas` (fields unchanged: `source`, `path`,
  `revision`); cmv's `check`, `status`, and `explain` reports carry an `atlas`
  block where they carried `knowledge_base` (and `manifest.atlas` in place of
  `manifest.knowledge_base`); and human output says "atlas" where it said
  "knowledge base" — `atlas has moved: …`, the `Atlas:` line in `cmv status`,
  `cmv explain`, and `cmf status`, and `record not in atlas`. `cmv
  --knowledge-base <path>` is renamed `--atlas <path>`; the old spelling still
  parses as a hidden alias for one release, and a manifest written by cmf 3.2.x
  with the old `knowledge_base` key still loads (read-side alias); cmf writes
  `atlas` from now on.

### Removed

- **The benchmark's own adherence scorer and check library.**
  `benchmark/exercises/adherence.py`, `checks.py`, `predicates.py`, and the
  `rustfacts/` fact-extractor crate are gone; the validators live in the
  intent atlas beside the records they verify (with their own calibration
  gate) and cmv runs them. The harness no longer builds the extractor — the
  atlas's validators locate or build it through their own content-addressed
  cache.

### Fixed

- **`prefer_specializations` now defaults to `true` inside an explicit
  `[graph]` table too.** A profile with a `[graph]` table that omitted the flag
  silently got `false` (serde's `bool` default) while a profile without the
  table got `true` (`Graph::default()`), contradicting the documented default.

## [3.2.1] - 2026-09-06

### Fixed

- **`cmx doctor` no longer reports an agent installed for both a Markdown
  platform and Codex as `(diverged)` merely because the Codex copy is
  generated TOML.** Divergence is now representation-aware: copies in the same
  representation are still compared by content checksum, while a Codex TOML
  copy is compared against the Codex *projection* of its portable Markdown
  sibling — exactly what `cmx agent install` would write for Codex from that
  Markdown today. Reformatting alone is never divergence; a Codex TOML that has
  been hand-edited, or that was generated from a different version of the
  Markdown, still is. Note that a Codex agent file written by a cmx before
  3.2.0 (which carries no preserved frontmatter block) is not what current cmx
  would generate and so reports `diverged` until `cmx agent install <name>
  --force` rewrites it. `DoctorRow` gains `representation` and
  `projected_codex_checksum` to carry the decision.

## [3.2.0] - 2026-09-06

### Removed

- **Removed cmf's entire authoring and publishing surface.** `intent`, `plugin`,
  `manifest`, `marketplace`, and `validate` are gone alongside the already
  removed facet/recipe system. There are no compatibility aliases: cmf was not
  deployed, and retaining the old product model would create forked truth.

### Added

- **cmv resolves the knowledge base through the cmx source registry and
  verifies at the pinned revision.** Phase 3 of `CMV.md`, second half. The
  knowledge-base root now resolves in a fixed order, recorded in every report
  as `knowledge_base.resolved_by`: `--knowledge-base <path>` (`override`), the
  manifest's `source` looked up in `sources.json` (`source`), then the
  manifest's recorded `path` (`path`); a recorded source name the registry does
  not know falls through to the path with a stderr warning suggesting `cmx
  source add`. When the manifest pins a `revision` and the checkout's `HEAD`
  has moved past it, cmv materializes the pinned tree into its scratch
  directory (`git -C <kb> archive --format=tar -o <scratch>/kb.tar <rev>`,
  then `tar -xf`) and reads records from, and runs validators in, that tree;
  an unreachable revision exits `2` naming it and suggesting `cmx source
  update <name>` or `git fetch`. `--at-head` on `check`, `status`, and
  `explain` bypasses the pin for validator authors. Stale is now computed
  against the working tree: a record whose bytes at `HEAD` differ from the
  manifest checksum, or a validator whose `run` file differs between `HEAD` and
  the pinned tree. Reports gain a `knowledge_base` block (`path`,
  `resolved_by`, `source`, `pinned_revision`, `head_revision`,
  `verified_against`, `moved`), and human output adds one informational line
  when `moved` — `knowledge base has moved: HEAD <short> vs pinned <short>; N
  compiled records or validators changed; re-run cmf install to recompile` —
  which never affects the exit code.
- **`cmv explain <intent>`.** Shows, for one compiled intent (by catalog key,
  or by record id when the argument contains a `.`), how the manifest entry
  resolved (by key, by id, not found), the record's title and status, every
  declared validator with its language, `run`, `required` flag, and
  description, which of them would run for the detected languages, the exact
  argv `check` would use, the `--config` JSON handed over from `cmv.toml`, the
  stale flag, and whether the manifest dropped it. Runs nothing. `--json`
  variant; exit `2` when the intent is not in the manifest at all.
- **cmv ships with cmx and cmf.** `release.yml` packages `cmv` in every
  archive, the Homebrew formula installs and tests all three binaries, and the
  charter now describes three complementary CLIs.
- **New binary: `cmv`, the verifier.** Phase 3 of `CMV.md`, first half. `cmv
  check` reads the compile manifest cmf wrote for a project
  (`.context-mixer/cmf-manifest.json` by default), resolves each compiled
  intent's record in the knowledge base (by `key`, the compile-time locator;
  then by `id` only when the key is gone and exactly one record carries the
  id — ids recur across collections by design, so an id shared by several
  records never stands in for a missing key, and the unchecked reason names
  those records and points at `cmf install`), detects the
  workspace's languages from its root-level build manifests (overridable in
  `cmv.toml`), runs every `static-check` validator whose `language` matches as
  `<kb>/<run> --workspace <root> --config <json>`, and reports one of `pass`,
  `fail`, `not applicable`, `unchecked` (no validator, could not start, crash,
  timeout, or unparseable stdout — with the reason), or `unguided` (dropped by
  the manifest) per intent, plus `stale` when the record's bytes changed since
  compile. Exit `0` when every required intent held, `1` when a required
  validator failed (or, with `--strict`, anything was unchecked), `2` for a
  missing manifest, unreadable knowledge base, or bad usage; an optional
  validator's failure never gates. `--json` emits a deterministic report with no
  timestamps; the human listing is linter-style with `path:line` diagnostics.
  `cmv status` summarizes the manifest, pin, languages, and validator coverage
  without running anything. Several validators matching one intent combine
  all-must-pass.
- **Intent records may declare executable validators.** An evidence entry of
  type `static-check` (`CMV.md`, "Intent record: validator evidence entries")
  now carries `language`, the source language the validator reads, and `run`,
  the validator executable relative to the knowledge-base root; `description`
  stays required on every entry because it is what renders into the guidance.
  The catalog exposes them as `Evidence::validator()` and
  `IntentRecord::validators()`. A `static-check` entry with neither field is
  ordinary descriptive evidence — an expectation a validator may later make
  executable, as several existing records already use it — and declares no
  validator; `catalog::scan` refuses a knowledge base, naming the record and
  entry, when a `static-check` entry carries only one of the two fields (both
  are needed to declare a validator), when either field appears on any other
  evidence type, or when `run` is absolute or contains `..`. Rendering is
  unchanged: `run` and `language` never
  reach the assembled artifact. cmf records and renders validators; running
  them is `cmv`'s job.
- **cmf records what it compiled.** cmf now has a second output artifact, the
  compile manifest (`CMV.md`, "The manifest"): JSON with a `schema` version,
  the `compiled_at` instant, the knowledge base's path plus its cmx source name
  and git `HEAD` revision when available, the profile id and version, the
  delivered artifact's name, surface, and content checksum, and one entry per
  retained intent — `id`, catalog `key`, and the `sha256:` checksum of the
  record file — in `Assembly.selected` order. `dropped` is present and empty,
  because assembly still fails rather than drops on budget overrun. Two write
  paths: `cmf assemble --manifest <path>` writes it wherever asked, and
  `cmf install --local --apply` writes `.context-mixer/cmf-manifest.json` beside
  the local lock file (the preview announces it; global installs write none).
  Every effect goes through the cmx-core gateways, so the manifest is pinned
  byte-for-byte by a golden fixture under `cmf/tests/fixtures/manifest-kb/`.
- **Behavioural exercises now measure distributions, and compare models.**
  Collecting and analysing split apart: `runner.py` only gathers trials, and the
  new `aggregate.py` reads every `metrics.json` under `results/` and reports
  rates with Wilson score intervals, lift as a Newcombe interval on the
  difference of two proportions, and per-model cost — so re-analysis never costs
  another agent invocation, which matters because the scoring rules have changed
  more often than the evidence has. Trials now accumulate rather than overwrite,
  so a sweep resumes by repeating its command and a sample can be deepened;
  `--concurrency` runs independent trials in parallel; results are keyed by agent
  so one model's sweep no longer overwrites another's; calibration runs are
  marked and filtered out of every rate; and each trial records the model the CLI
  says it actually served, with tokens and cost, because `--model sonnet` is an
  alias whose target moves. Applied to the runs already collected, the aggregator
  reports what one trial per arm was always worth: every lift measured so far has
  a confidence interval that includes zero.
- **A Rust behavioural exercise, and a fact extractor to make it possible.**
  `rate-card` prices parcels against a rate card read from the filesystem, and
  scores eight Rust intents disjoint from both Python exercises. Python's `ast`
  does not reach Rust, so `benchmark/exercises/rustfacts/` — a standalone `syn`
  binary, excluded from the cmx workspace — emits the same facts as JSON. The
  four question forms survived the language change intact, as did the check
  signature, the three-state verdict, the `check_config` split, and the
  calibration discipline. The traversals did not survive at all, and three
  assumptions turned out to be Python's rather than the intents': test scope is
  an attribute in Rust rather than a directory, so the production/test partition
  is per item; panicking is a macro rather than a call; and substituting a
  collaborator is implementing a trait rather than patching a name.
- **A second behavioural exercise, and the check library that generalizing
  produced.** `probe-fanout` scores eight concurrency, cancellation, and
  resource-lifetime intents, disjoint from `fx-settlement`'s eight. Where the
  first exercise asked mostly whether a name was present or a symbol absent,
  these ask whether a call sits *inside* a construct and what shape an argument
  has — so the checks moved into `checks.py` over a shared `predicates.py`
  offering symbol use, syntactic containment, construct shape, and merged tool
  configuration. Scenario-specific constants moved out of the scorer into each
  scenario's `expected.json` under `check_config`; while the first scenario's
  fee-tier regex sat in the shared code, the scorer was not shared.
- **Adherence verdicts have three states.** Conditional intents — ones that bind
  only code doing the thing they govern, such as mocking — report
  `applicable: false` when their condition never arose, and leave the
  denominator rather than failing. The first `probe-fanout` run found this the
  hard way: an agent that tested against a live HTTP server and used no doubles
  was scored as violating "mock only owned boundaries", which is not a true
  statement about its work. Rates now read "of the intents this work had
  occasion to exhibit", and `not_applicable` is reported alongside them.
- **Behavioural exercises for assembled guidance.** `benchmark/exercises/`
  measures what an assembled artifact *does* rather than how large it is. The
  harness takes agent and model parameters, a scenario skeleton, and an
  `AGENTS.md` that cmf assembles at run time, then runs the same task with and
  without the guidance. Each trial reports task completion against a hidden
  acceptance suite the agent never sees, and a per-intent adherence verdict
  derived by parsing the finished code — never by asking a model and never by
  reading the agent's transcript. The first scenario, `fx-settlement`, scores
  eight Python intents whose behaviour is observable in code, and ships a
  reference solution proving acceptance and adherence are jointly reachable.
- **Repeatable cmf assembly benchmarks.** Self-contained scenarios snapshot an
  original guidance artifact, the full intent catalogue, and an assembly
  profile. The runner records selection precision and recall, exact strategy
  retention, vocabulary overlap, context size, corpus integrity, and deltas
  from a checked-in algorithm baseline. The first scenario targets
  `elixir-phoenix-craftsperson` across 989 intents.
- **cmf is now a focused intent materializer.** `cmf assemble <profile>` scans
  TOML intent records, applies deterministic selection and graph traversal,
  shapes an agent or skill, and enforces a context budget. `--explain` writes
  selection provenance separately from agent-facing output. `cmf install`
  previews by default and applies through cmx-core with `--apply`; `cmf status`
  reports the knowledge-base inventory.
- **cmx-core installs generated agents and skills.** The new
  `artifact_install` API generalizes the embeddable plan/apply lifecycle and
  owns Markdown-to-Codex-TOML conversion, lock tracking, version guards, and
  managed-source registration for generated artifacts.
- **Version guard in `cmx install`:** installing an older source over a newer-installed artifact now fails with a clear error (`InstalledNewerThanSource`) unless `--force` is passed. Matches the `RefuseNewer` behavior already present in `cmx-core`'s `SkillInstaller`.

### Fixed

- **`cmx agent list` and `cmx doctor` no longer report a Codex-installed agent as unversioned or outdated.** The Codex TOML cmx generated carried no version at all, so the survey read the Codex copy as unversioned, collapsed "1.3.0 vs none" to none, and `list` reported `outdated` straight after `install`. The transform now preserves the source frontmatter (`metadata.version` included) in a `# ---`-fenced comment block Codex ignores, and `scan::extract_version_from_content` reads it back through `cmx_core::agent::preserved_frontmatter` when a file has no YAML fence. When a copy carries no version at all — a Codex agent installed by an older cmx — `doctor` falls back to the version recorded in its lock entry: the artifact is the primary truth, the lock is the backup. The same transform rewrite stops `description: |` block scalars installing as `description = "|"`.
- **`cmx skill promote` / `cmx agent promote` / `cmx skill sync` plans now report `+`/`-` in the diff direction.** The per-file counts were inverted: `+` showed lines that were about to *disappear* from the target and `-` showed lines about to *arrive*, so a purely additive promote of a 220-line skill that gained 44 lines rendered as `SKILL.md  modified (+0 -44)` — indistinguishable from a plan about to delete 44 lines. The cause was `diff::file_changes_between` returning `cmx diff`'s orientation (`+` is the installed copy) for callers whose first argument is the *before* side, with `display/util.rs` half-compensating by reading `change.added` for the `-` count on whole-file adds and deletes. `file_changes_between` now returns plan-oriented counts (`+` is what applying adds to the target, `-` what it removes) and the renderer reads them straight, matching `diff(1)` and every package manager. `cmx diff`'s own output is unchanged — it labels its direction explicitly. `cmx set activate`/`deactivate` were never affected; they report per-member actions and discarded paths, not line counts.
- **`cmx doctor`, `cmx info`, and the "did you mean" hints now respect `cmx config platforms`.** `doctor/survey.rs` inlined its own re-implementation of the managed-or-all-platforms fallback instead of calling `config::managed_or_all_platforms`, while `suggestions.rs` and `info/mod.rs` iterated `Platform::ALL` directly with no allowlist check at all — the third recurrence of the same class of bug as the `promote`/`unadopt` fixes below. This meant `cmx info <name>` could describe a skill living only on a platform excluded via `cmx config platforms`, and the did-you-mean hints could suggest names from unmanaged platforms. All three now resolve platforms via `config::managed_or_all_platforms` like every other cross-platform command; `info`'s active-platform-first search moved onto a generalized `platform_iter::active_first_of` that takes its candidate set from the caller instead of hardcoding `Platform::ALL`. The `cross_platform_commands_never_bypass_the_managed_platform_allowlist` guard test is now scope-wide (scans every production file under `cmx/src`, matches both `platform_iter::all()` and `Platform::ALL`) rather than a fixed path list, so a new module bypassing the allowlist a different way can't slip through unnoticed again.
- **`cmx skill promote` / `cmx agent promote` now respect `cmx config platforms`.** Promote previously iterated every supported platform (`platform_iter::all()`) instead of the configured managed-platform allowlist, unlike every sibling command (`install`/`uninstall`/`sync`/`diff`/`sets`). This meant a platform explicitly excluded from `cmx config platforms` could still have its lock baseline refreshed, or be reported as "still divergent," by `promote`. `promote.rs` now resolves platforms via `config::managed_or_all_platforms` like the rest of the command set.
- **`cmx <kind> unadopt` no longer clears lock entries on platforms excluded via `cmx config platforms`.** Like the `promote` bug above, `unadopt` hand-rolled its own platform loop (`platform_iter::all()`) instead of the managed-platform allowlist, so it could untrack a home-provenance lock entry on a platform the user had explicitly excluded from management. Fixed by routing through the new shared `home_provenance` module.

### Changed

- Picks up `cmx-core` 0.4.0 (released in lockstep with its TypeScript port): the
  Codex agent transform now preserves frontmatter and reads block-scalar
  descriptions. See `cmx-core/CHANGELOG.md`.
- **cmf now renders intents as compact semantic blocks.** Each selected intent
  keeps capability, threat, expectation, preferred strategy, evidence, and
  accepted trade-off together. Repeated section headings, per-section intent
  titles, and evidence-type labels no longer consume installed context; intent
  keys remain available through `assemble --explain`.
- **DRY refactoring (no behavior change except where noted):**
  - Collapsed `version_label`, `change_counts`, and `write_change_lines` display helpers from `sync.rs` and `promote.rs` display modules into `cmx/src/display/util.rs`.
  - Extracted `gather_platform_copies` primitive in `cmx/src/platform_copies.rs` — encodes the "iterate managed platforms → filter `supports(kind)` → dedup by physical install path" loop; used by diff discovery, `sync`, and set deactivation.
  - Migrated `gather_skill_copies` (diff/discovery.rs), `gather_copies` (sync.rs), and `member_deactivate_targets` (sets/activation.rs) onto the primitive. `MemberDeactivateTarget.platform: Platform` → `platforms: Vec<Platform>` to correctly represent platforms sharing a directory.
  - Added `LockEntry::new()` and `LockSource::new()` canonical constructors in `cmx-core/src/types.rs`; both `build_lock_entry` call sites updated.
  - Added `installed_is_newer(installed, source) -> bool` to `cmx-core/src/artifact_status.rs` (semver comparison, returns `false` for non-semver or absent versions).
  - Extracted `remove_artifact_across_platforms` shared primitive in `cmx-core/src/artifact_remove.rs`; `cmx/src/uninstall.rs::uninstall_one` and `cmx-core/src/skill_install/remove.rs::SkillInstaller::remove` both delegate to it.

## [3.1.3] - 2026-07-06

### Changed

- Picks up `cmx-core` 0.3.0 (released in lockstep with its TypeScript port). The
  library gains the shared conformance suite as its cross-port parity contract
  and a canonical path-ordering/checksum fix at the `.`-vs-`/` boundary; normal
  paths and existing checksums are unaffected, so `cmx`/`cmf` behavior is
  unchanged. See `cmx-core/CHANGELOG.md`.

## [3.1.2] - 2026-07-06

### Fixed

- `cmx {skill,agent} update <name>` now warns on stderr when a bare update only refreshes the default platform while sibling managed-platform copies of the same artifact remain out of sync. The success line still reports the platform that was updated, exit codes are unchanged, and the note points to the right follow-up: `cmx skill sync <name>` for skills, or per-platform `cmx agent update <name> --platform <platform> --force` for agents.
- `cmx skill sync` no longer claims a home-tracked artifact is "managed by another tool" just because one install location matches an `external` path rule. The note now says exactly what the check means: a copy matched an external rule at that location.

## [3.1.1] - 2026-07-05

### Changed

- `cmx-core` (0.2.0) now reconciles the installed `SKILL.md`'s `metadata.version` to the embedding tool's `ToolIdentity` version automatically at install time, on the agent-skills community-standard `metadata.version` key. Embedders no longer hand-roll their own frontmatter stampers — a source of divergence (three tools, three different keys, one of them — `parite-version` — invisible to `cmx`'s own reader). `cmx init` now delegates version stamping to `cmx-core` and its bespoke `stamp_version` has been deleted; the installed skill still declares the correct version, but via the shared, tested reconciliation path.
- `cmx doctor` now renders a single `Platforms` column in both the default needs-attention table and `--all`, attributing each surveyed copy as `platform@version` (or `platform@unversioned`) instead of splitting versions from platforms or leaving external/source-less rows blank. The `Source` column now says `none` instead of `-`, and `cmx doctor --json` adds `locations[].platform` while preserving the existing `tools`, `version`, `versions`, and `locations` fields.

## [3.1.0] - 2026-07-05

### Added

- `--json` now covers every read-only data-reporting `cmx` command, not just `doctor` and `init`: `list`, kind-scoped `agent|skill list`, `outdated`, `search`, `info`, `source list`, `source browse`, `set list`, `set show`, `config show`, and `home path` all emit machine-readable JSON to stdout while preserving their existing human output as the default.
- `cmx completions <shell>` now generates shell completion scripts for `bash`, `zsh`, `fish`, `elvish`, and `powershell`, writing the script to stdout so it can be redirected into the target shell's completion directory.

### Changed

- The global `--platform` help is now compact on subcommands and keeps the full annotated platform roster only in top-level `cmx --help`, so command-specific help is no longer drowned by the repeated platform enum block.
- `cmx {skill,agent} promote`, `cmx skill sync`, `cmx set activate`, and `cmx set deactivate` now show a concrete reconciliation plan by default and only mutate when re-run with `--apply`. The plan names the source and target paths and ends with `Re-run with --apply to make these changes.` `cmx set delete --purge` now follows the same preview/apply flow for its deactivation step.
- `cmx {skill,agent} install --force` and `cmx {skill,agent} update --force` still execute immediately, but now print the exact local file paths whose edits are being discarded before the normal success output.
- `cmx {skill,agent} promote <name>` now accepts `--from <platform>` to choose which installed copy wins, matching `sync`. The global `--platform` selector still works as a fallback, but `promote` now documents and prefers `--from` for winner selection.
- `cmx set create <name>` now uses `--from-plugin <source>:<plugin>` for marketplace-plugin seeding, replacing the overloaded `--from`.
- `cmx {skill,agent} adopt --all` now uses `--from-dir <dir>` for install-directory filtering, replacing the overloaded `--from`.
- `cmx list`, `cmx {skill,agent} list`, and `cmx outdated` now use explicit human table labels: the `Tools` header is now `Platforms`, version gaps read as `unversioned` or `source missing` instead of `-`, list rows include a named `Status` column, and `cmx outdated` ends with an update hint while still printing `Everything is up to date.` on an empty result.
- JSON for `cmx list`, `cmx {skill,agent} list`, `cmx outdated`, and `cmx search` now emits semantic machine values instead of human placeholders: absent versions are `null` instead of `"-"`, list rows use `platforms` instead of `tools`, and status fields are enum strings such as `outdated`, `unversioned`, or `source_missing`.
- `install.sh` now refreshes zsh completions at `~/.zfunc/_cmx` when `~/.zfunc/` exists, and otherwise prints a manual `cmx completions zsh` hint without failing the install.

### Deprecated

- `cmx skill sync --dry-run`, `cmx set activate --dry-run`, and `cmx set deactivate --dry-run` still work for one release as hidden aliases, but now print a one-line stderr warning steering to the default preview plus `--apply`.
- `cmx set create --from <source>:<plugin>` and `cmx {skill,agent} adopt --all --from <dir>` still work for one release as hidden aliases, but now print a one-line stderr warning steering to `--from-plugin` and `--from-dir` respectively.

### Fixed

- `cmx init` now reports companion-skill outcomes accurately when installed copies have local edits: plain `cmx init` skips drifted same-version copies with an explicit overwrite-or-promote hint and exits non-zero when every target was skipped, while `cmx init --force` now overwrites those drifted copies (matching its help and newer-version override semantics). `cmx init --json` now exposes per-target statuses such as `installed`, `updated`, `skipped_drifted`, and `skipped_newer`.
- `cmx init` now detects companion-skill drift from the on-disk copy's checksum instead of trusting the lockfile checksum alone, so in-place edits are surfaced even when `cmx-lock.json` still matches the bundled skill.
- LLM-backed degradation paths (`cmx info` summaries and compact `cmx diff`) now collapse provider failures to one-line, action-oriented notes instead of leaking raw upstream JSON payloads.
- Argument-validation failures now include a `try:` line with the next command to run, and unknown-artifact failures now suggest a close match when one exists or point at the relevant discovery command.
- Artifact pin parsing is now source-aware: names are only treated as `source:name` pins when the source prefix matches a registered source, so bundled companion skills from `bundled:cmx` update normally and explicit pins with colon-containing source names still work.

## [3.0.0] - 2026-07-05

### Added

- **Sets — consumer-side activation groups.** A new top-level noun, `cmx set`, for grouping installed skills and agents into named units that can be **activated** and **deactivated** together — a lever for managing the standing context cost of an installation (every installed artifact's trigger description is loaded into an assistant's context whether or not it fires; a set lets you switch the cost of unrelated bodies of work on and off as a unit). Sets are local, user-composed state, distinct from publisher-side marketplace plugins. See `SETS.md` for the full design.
  - **Definitions and curation:** `cmx set create <name> [--desc <text>] [--from <source>:<plugin>] [--local]`, plus `list`, `show`, `add`, `remove`, `delete`, and `rename`. Membership is stored in a `sets.json` state file — global at `~/.config/context-mixer/sets.json`, project-local at `.context-mixer/sets.json`. `set add` snapshots each member's source from the lockfile so reactivation is deterministic.
  - **Activation lifecycle:** `cmx set activate <name>` installs every member from its pinned source (idempotent — doubles as a repair); `cmx set deactivate <name>` uninstalls them while **retaining the set definition**. Deactivation is reference-count-aware (a member also held by another active set is retained, not removed) and drift-guarded (a member with local edits blocks its own uninstall unless `--force`). Both verbs support `--dry-run`. `cmx set delete --purge` deactivates before deleting.
  - **Context-footprint reporting:** `set list` and `set show` report the character footprint of each set's trigger descriptions, annotating inactive sets as not-currently-loaded — so the cost of a set is visible before you activate it.
  - **`--from <source>:<plugin>` seeding:** `set create` can pre-populate a set from an existing marketplace plugin's declared agents and skills, pinning their source. The set is created inactive; the artifacts need not be installed yet.
  - **doctor integration:** `cmx doctor` now surveys set consistency — flagging active sets missing a member, and inactive sets whose members linger installed (reference-count-aware) — under the existing issue model and exit-code-2 contract.

## [2.12.1] - 2026-07-04

### Fixed

- The **embedded companion agent skill** (baked into the binary and installed by `cmx init`) is refreshed to match the current surface. It no longer points at the deprecated `cmx doctor --adopt-all` — orphan adoption now steers to the canonical `cmx skill adopt --all` / `cmx agent adopt --all` — and it documents `cmx doctor --json`. The `2.12.0` binary shipped the pre-reconciliation skill; installing `2.12.1` (then re-running `cmx init`) picks up the corrected guidance.

### Internal

- CI workflows bump `actions/checkout`, `actions/upload-artifact`, and `actions/download-artifact` from their deprecated Node 20 majors (`@v4`) to Node 24 (`@v5`), clearing the GitHub deprecation warnings on CI and release runs. No user-visible change.

## [2.12.0] - 2026-07-04

### Added

- **`cmx doctor --json`** emits the full survey as machine-readable JSON to stdout (human table and prose suppressed; warnings still go to stderr). The schema mirrors the human output: `scope`, `platforms_surveyed`, `showing` (`"needs_attention"` or `"all"`, matching `--all`), a `summary` object with the same seven counts as the human "Summary:" line, and an `artifacts` array with structured `locations` (`path`/`version`/`state`) for diverged artifacts in place of the free-text "diverges: ..." prose. Exit codes are unchanged: `2` when there are actionable issues, `0` when clean.

### Changed

- **`cmx doctor`'s diverged-artifact guidance** is now scannable and case-directed — short branches by situation (source-/home-backed edited in place → `promote`; source-backed restore → `update --force`; external/source-less → `sync`; not sure → `diff`) instead of one dense paragraph. The underlying `promote`/`update`/`sync` commands are unchanged; this is wording only.

### Deprecated

- **`cmx doctor --adopt-all` / `--from`** are soft-deprecated: still functional this release, but now print a stderr warning steering to the canonical `cmx skill adopt --all` / `cmx agent adopt --all` (with `--from <dir>`), and will be removed in the next major version. `doctor`'s own orphaned-artifact hint no longer advertises `--adopt-all`.

## [2.11.0] - 2026-07-04

### Added

- **`cmx init`** — cmx now installs its own companion agent skill through the shared `cmx-core` library, the same embeddable installer other fleet tools (parite, foundry) use. Global scope by default (a companion skill describes the tool, not the project); `--local` installs into the current project instead; `--force` overrides the newer-installed refusal; `--remove` uninstalls; `--json` emits a machine-readable report (the first `cmx` command to do so — every other command is human-text only); `--global` is a no-op alias kept for one release. cmx becomes a dogfooding consumer of its own embeddable installer.
- **Devin** (Cognition's cloud software engineer) joins the supported platforms (`--platform devin`), bringing the roster to fourteen. Devin is skills-only — it has no file-droppable agent concept (its knowledge base and playbooks live platform-side) — and follows the open Agent Skills standard, so it slots into the shared `.agents/skills` cohort alongside Pi, Crush, Zed, and OpenHands. Its skill discovery is repository-scoped (it scans repos connected to it, recommending `.agents/skills/`), so project-scoped installs are the ones Devin actually reads; a global install lands in the shared `~/.agents/skills/` for cohort consistency but reaches Devin only once committed to a repo it can see.

### Documentation

- `CHARTER.md` is brought current with where the project actually went, correcting charter drift. It is now the **Context Mixer** charter covering both binaries — cmf (facets, recipes, plugin/marketplace tooling) previously wasn't chartered at all — with an explicit consumer (cmx) / publisher (cmf) split replacing the "single CLI" promise. Cross-platform curation and reconciliation (canonical home, `doctor`, `adopt`, `promote`, `sync`, drift detection) is elevated to a pillar of equal weight with marketplace distribution, and the hone non-goal now draws the line explicitly: recipe assembly is deterministic composition of hand-curated facets, not derivation from repository structure.

### Changed

- **`cmx skill promote <name>` now selects the copy to canonicalize by drift**, and honors `--platform <name>` to break ties. It previously promoted whichever copy path resolution landed on — always the default platform (Claude), blind to which copy was actually edited. Because agents edit their own installed copy without knowing cmx's canonical home, an in-place edit on a non-default platform (e.g. the shared `.agents/skills` copy Codex reads) could be silently discarded when a stale Claude copy got promoted instead. Promotion now chooses the copy that was **edited in place**: exactly one drifted copy is promoted regardless of platform; an explicit `--platform <name>` always wins (matching the `--platform` target `cmx skill diff` already suggests); no drifted copy is a no-op (or a refusal when the home diverged elsewhere); and two or more copies that disagree are refused with a pointer to `cmx skill diff <name>` and `--platform <name>` to pick the winner. Agents remain single-copy on the active platform — they're reformatted per platform, so a cross-platform byte comparison is meaningless.

## [2.10.2] - 2026-06-23

### Fixed

- **`cmx {skill,agent} adopt <name>`** now homes a skill that exists in several install locations at once (a copy diverged across platforms) under the **highest-priority configured platform**, instead of whichever install directory sorted first alphabetically. Because the shared `.agents/skills` directory sorts before `~/.claude/skills`, adopting a skill present in both could silently track it for Codex even when Claude was listed first in `config platforms` — and then report `now tracked for: codex`. Adoption now follows the configured `platforms` order (falling back to the default platform order when no managed set is declared), preferring an adoptable orphaned copy.
- **`cmx doctor` divergence detection is now content-based.** It previously flagged an artifact as diverged when its copies differed in *version or tracking state*, never comparing actual content. That was wrong in both directions: two byte-identical copies that merely differed in tracking state (e.g. tracked for one tool, untracked for another) were reported as "diverged" and pointed at `cmx skill sync` — which would do nothing, since the bytes already matched; and two genuinely different **unversioned** copies that shared a tracking state were reported as **not diverged at all** (a silent miss). Doctor now hashes each copy and flags divergence only when the content actually differs — catching edited-but-unversioned skills that drift apart, and no longer crying wolf over pure tracking asymmetry (which surfaces through the per-copy state and the `untracked`/`install` hint instead).

## [2.10.1] - 2026-06-23

### Fixed

- `cmf validate` (and `cmf facet validate`, `cmf plugin validate`, `cmf marketplace validate`) now **exit non-zero** when validation surfaces an error-level issue, instead of always exiting `0`. The report was printed either way, but a publisher running validation in CI couldn't gate on the exit status — a failing validation looked like success. Error-level issues now map to exit code `2` (matching `cmx doctor`); warnings-only and clean runs still exit `0`.

### Documentation

- The mdBook documentation site is brought current with the 2.10.0 feature set, which had drifted behind the code. New guide pages for **Promoting Local Edits** (`promote`) and **Reconciling Across Platforms** (`skill sync`); the command reference gains `promote`, `skill sync`, and `config platforms`, documents multi-platform `install`/`uninstall` and `--platform` scoping, and lists all 13 platform values. Corrected stale pages: directional `diff` (with `--full`), multi-platform-by-default install, optional marketplace `metadata`, and the `cmf validate` exit-code note above.

### Internal

- Consolidated duplicated platform-set handling (a shared `platforms_label` helper and a `managed_or_all_platforms` config helper) and fixed two spots that silently swallowed config-load I/O errors. Made `ArtifactKind::installed_path` platform-aware via an explicit agent extension, removing a latent path-construction mismatch for Codex agents. No user-visible behaviour change.

## [2.10.0] - 2026-06-22

### Added

- **`cmx {skill,agent} promote <name>`** — the mirror of `update`: push in-place edits of an installed artifact back into the canonical **home**. Where `update` pulls the home copy over the installed one (discarding local edits), `promote` copies the *installed* copy into the home and refreshes the `home`-provenance lock baselines so the artifact reads as tracked again. This supports the common authoring loop — an assistant edits its own skill where it's installed, then you promote those edits to the canonical home. Promotes the copy `cmx diff` shows (global scope preferred, then project). Home target only for now: a git-sourced artifact is rejected with guidance (edit the source clone, or `update --force` to discard the edits), as is an untracked one (steered to `adopt`/`install`); agents on a platform that reformats them to TOML are rejected too (the installed copy is no longer canonical markdown). Other home-tracked platforms whose copy still differs from the promoted content are reported as drifted afterwards and pointed at `sync`.
- **`cmx skill sync <name>`** — reconcile a skill that has diverged across platforms by copying one copy over the others, so every platform carries the same content. Unlike `update` (which pulls from a registered *source*), `sync` works **between install locations**, so it also reconciles `external` skills and any skill with no source. By default the **newest version wins**; pass `--from <platform>` to force the direction, or `--dry-run` to preview. When copies are unversioned (or tie) and differ, it asks for `--from` rather than guessing. `cmx doctor`'s divergence hint now points here (and to `cmx skill diff`). Skills only for now — agents are reformatted per platform (e.g. Codex TOML), so cross-platform agent reconciliation needs format-aware handling.
- **`cmx config platforms add|remove|list`** — declare the platforms cmx manages instead of letting it infer. When the list is non-empty it becomes authoritative: a default (no `--platform`) `install`/`uninstall` acts on exactly those platforms, and `cmx doctor` surveys only those — so cmx ignores tools you don't use rather than scanning all thirteen. When the list is empty (the default), behaviour is unchanged: install infers from platforms in use, while uninstall and doctor consider every supported platform. The set is stored as lowercase names in `config.json` (`"platforms": ["claude", "codex"]`) and shown by `cmx config show` (as `(inferred)` when unset). Onboard a tool before any install with `cmx config platforms add codex`.
- `cmx skill info <name>` / `cmx agent info <name>` — kind-scoped detail for an installed artifact, alongside the existing (both-kinds) `cmx info <name>`. On top of the usual metadata, `info` now shows **Activates when** (for a skill, its `description` frontmatter — precisely the activation trigger the assistant reads to decide whether to load it; for an agent, its role description) and **What it does**, a short LLM-generated paragraph produced via the configured gateway (`cmx config gateway`/`model`). The summary requires a build with the **`llm` feature**; a lean build prints a one-line hint instead, and generation is best-effort so an unreachable provider never fails the command.

### Changed

- **`cmx {skill,agent} diff` is now directional and offers both reconciliation paths.** Previously the output couldn't tell you which copy held which change, dumped both files in full, and only ever suggested `update` (source → installed) — which silently overwrites in-place edits when the installed copy is the newer, authoritative one. Now it names both sides with their paths (flagging the installed copy as locally edited), prints a per-file change summary (M/A/D with +added/−removed counts) under a stated convention (− source, + installed), and shows a real directional unified diff (with context and collapsed unchanged runs) instead of the full-content dump. The LLM analysis now also recommends a direction. Crucially, the footer offers **both** reconciliation directions and picks neither: `promote` (keep the installed edits → home) when the source is the home, and `update [--force]` (discard the installed edits) with its overwrite caveat. The unified diff is produced by a small self-contained line diff — no new dependency. By default the output stays **compact** — header, file summary, analysis, and reconcile directions — and the line-by-line diff prints only with `--full` (a one-line hint points there), so a large change reads in ~20 lines instead of hundreds. `diff` is now also **multi-platform aware**, so it agrees with `cmx doctor`: it surveys every installed copy of a skill across the managed platforms instead of only the active platform's, shows a per-platform matrix (which copies match the source, which differ) when more than one copy exists, and focuses the detailed diff on a copy that actually differs — so it never reports "matches home" while another platform's copy has drifted. The reconcile commands are qualified with `--platform <p>` for the focused copy (preferring a managed platform, e.g. `--platform codex` over `opencode`), and a fully-consistent skill reports "matches … on all N installed copies". Agents stay single-copy (they're reformatted per platform, so a cross-platform byte comparison is meaningless). The output now also uses **one vocabulary** end to end: the two copies are named concretely — the source name (`home`, or the repo) and the platform name (`codex`) — and the LLM summary is instructed to use those same names, so it no longer says "source"/"installed copy" while the UI says "home"/"codex". The diff convention is stated once ("− lines are home, + lines are codex") and the file table, `--full` diff, and reconcile directions all speak it ("keep codex's edits — copy codex into home", "only in codex").
- **`cmx skill sync`'s ambiguity failure is now actionable, and divergence guidance steers to the right tool.** When `sync` can't auto-pick a winner (the differing copies are unversioned or share a version) it no longer bails with a bare "use `--from`": it lists each diverging copy (platforms, location, size), prints the exact per-copy `--from` command — scoped to a managed platform, so a shared `.agents/skills` copy reads as `--from codex` rather than `--from opencode` — and, when the skill is tracked from the home, points at `cmx skill promote` as the make-one-copy-canonical-then-re-project alternative. `cmx doctor`'s divergence hint now matches that model: `promote`/`update` for source- or home-tracked skills, `sync` for source-less or external ones.
- **`install` and `uninstall` are now multi-platform by default.** With no `--platform`, `cmx {skill,agent} install` lands the artifact on every platform already **in use** — those with tracked artifacts at the target scope — so a new install joins the tools you actually use (e.g. Claude + Codex + Hermes) and stays in sync across them; it falls back to Claude when nothing is tracked yet. Pass `--platform <tool>` to constrain the install to one platform (which also onboards a new tool). Previously a bare install only ever targeted Claude. Each landing is reported on its own line, naming the platform.
- **`cmx {skill,agent} uninstall` now honours `--platform`.** Without it, uninstall still sweeps every platform (removing the artifact wherever it's tracked); with `--platform <tool>` it removes only from that platform, leaving the others intact. Previously `--platform` was ignored on uninstall, so there was no way to remove an artifact from just one tool. Together these make it possible to reconcile a divergent set of skills between, say, Claude and Codex.
- Artifact frontmatter is now parsed with `serde_yaml_ng` — a real YAML library — instead of hand-rolled line-prefix matching. This correctly handles single-quoted strings, inline comments, numeric/bool scalars, and flow-style mapping blocks that the previous implementation silently mishandled.

### Fixed

- `cmx doctor`'s header now reports the number of platforms it **actually** surveyed (the managed set when one is configured, e.g. "2 managed platform(s) surveyed") instead of always claiming all 13. The count was hardcoded and became misleading once `doctor` could be scoped to a managed-platform set.
- `marketplace.json` `metadata` fields (`version`, `description`) are now optional. Both are optional in the Claude Code marketplace spec, but cmx required them, so any source whose `metadata` block omitted either field failed to parse with `missing field \`version\``. Because the parse happens during the survey that backs`cmx list`,`cmx doctor`, and related commands, a single such source aborted the whole command. Partial or absent`metadata` blocks are now tolerated.
- `scan::extract_field` now reads YAML **block scalars** (`description: >` folded and `description: |` literal). Previously a multi-line `description` collapsed to just the `>`/`|` indicator, so e.g. `cmx info` showed an activation trigger of `>`. Folded scalars join with spaces, literal scalars keep newlines; an inline value that merely starts with `>` (like `>= 2.0`) is still taken verbatim.
- The source scanner no longer **silently drops** a skill or agent whose frontmatter is accepted by Claude Code but is not strictly valid YAML — most commonly an unquoted, multi-paragraph `description:` broken by a blank line (a plain scalar can't resume after a blank line at column 0). Such artifacts vanished from `cmx search`, `cmx {skill,agent} diff`, `cmx outdated`, and the `Available` column of `cmx list`, while `cmx doctor` — which reads files against lock entries rather than scanning — still listed them and pointed at `cmx skill diff <name>`, which then dead-ended with "No skill named … found in any registered source." Frontmatter that fails a strict YAML parse now falls back to a lenient line scan that recovers the top-level fields (whitespace-joining multi-line/multi-paragraph values); well-formed frontmatter is untouched and keeps its exact YAML semantics.

## [2.9.0] - 2026-05-30

### Changed

- `cmx doctor` now shows **only artifacts that need attention** by default (drifted, untracked, orphaned, missing, diverged) — it's a doctor, for fixing broken things. Healthy `tracked` and `external` artifacts are tallied in the summary but not listed. Pass `--all` for the full inventory. When nothing's wrong it reports "everything cmx manages is healthy."
- `cmx list` / `cmx {skill,agent} list` exclude external artifacts by default (the cmx-managed inventory); pass `--all` to include external ones too.
- `cmx {skill,agent} install <name>...` now accepts **multiple names** in one command (e.g. `cmx skill install frontend-design pptx xlsx`). Best-effort: each is installed independently; failures (not found, ambiguous source, locally modified without `--force`) are collected with their reason rather than aborting the batch. Exits non-zero if any failed. `--all` is unchanged.
- `cmx list` and `cmx {skill,agent} list` are now **cross-platform** and built from the same grouped survey as `cmx doctor`: one row per logical artifact across every platform, instead of only the active `--platform`'s view. Previously, after projecting skills to (say) codex, a bare `cmx list` (defaulting to Claude) silently omitted skills that lived only in codex's `.agents/skills`. The listing now also shows a **Tools** column (the tools each artifact is tracked for, e.g. `claude, codex`) and a **Source** column with just the source repo name (no install path). `cmx list` **excludes external artifacts** (those declared managed by another tool) — they were appearing as empty-everything rows; they remain visible in `cmx doctor`'s full audit.
- `cmx {skill,agent} uninstall <name>...` now accepts **multiple names** in one command (e.g. `cmx skill uninstall webapp-testing web-artifacts-builder`). Best-effort: each name is removed everywhere it's tracked; names that aren't installed anywhere are listed as "not found" rather than aborting the batch. Exits non-zero only when nothing at all was removed.
- `cmx {skill,agent} uninstall <name>` is now **cross-platform**: it removes the artifact everywhere cmx tracks it (every platform's lock entry) and deletes every physical copy, rather than only acting on the active `--platform`. Previously a skill projected to (say) codex and living in the shared `.agents/skills` directory couldn't be removed with a bare `cmx skill uninstall <name>` — it failed with "not on disk, no lock entry" because the command defaulted to Claude, even though `cmx doctor` clearly listed it. The shared `.agents/skills` copy is deleted once (it's one physical directory read by the whole cohort), and each platform that tracked it has its lock entry cleared. The result reports which platforms it was removed from.
- `cmx doctor` now presents **one logical artifact per skill**, with a `Tools` column listing every tool it's installed for, instead of one row per install location. A skill projected to several tools is no longer reported as N "duplicates" — that's the intended "curate once, project to many" outcome. The old `duplicated` flag is replaced by `diverged`, which fires only when a skill's copies actually **disagree** across locations (different version or state); `cmx <kind> update <name> --force` re-syncs them. Counts in the summary are now per logical artifact.

### Added

- `cmx {skill,agent} unadopt <name>...` — the inverse of `adopt`. Removes the artifact's canonical copy from the home and clears every `home`-provenance lock entry for it (un-tracking it across platforms), while **leaving the on-disk originals in place** (they revert to orphaned). Useful when a skill was adopted by mistake — e.g. one a tool creates for itself (`gilt`, `hone`, `mailctl`) that belongs to that tool, not your curated home. Accepts multiple names; a `--external` flag also marks each as external in one step, so `doctor` reports them as managed-by-another-tool rather than orphaned.
- **External artifacts.** Declare artifacts that another tool manages — e.g. a tool's bundled/stock skills in its own directory — so `cmx doctor` reports them as `external` (a steady state, not flagged) instead of flagging them as orphaned, and so `adopt`/`--adopt-all` never sweep them into your home. Manage the list with `cmx config external add|remove|list`; `cmx config show` displays it. Each rule is either a **directory** (an install location, `~` expands to home — covers everything under it) or a bare **artifact name**. A directory rule like `~/.hermes/skills` lets `doctor` reach a clean (zero-exit) resting point while a tool's stock bundle stays acknowledged but unflagged.
- `cmx doctor` **names a divergence** instead of leaving it opaque. When a diverged artifact's copies are at different versions, the `Version` column shows the skew (e.g. `3.2.0 / 3.3.0`) rather than `-`, and a detail line under the summary names which copy is where: `• hopper-coordinator diverges: ~/.agents/skills @ 3.2.0, ~/.claude/skills @ 3.3.0` (with each location's state appended when copies disagree on state, not just version). So a skew reads at a glance as "this copy is stale."

### Fixed

- `cmx doctor` no longer reports "everything healthy · 0 diverged" while an artifact is visibly diverged. A divergence is a real anomaly worth surfacing *whoever* owns the artifact, so it's now flagged (shown in the default view, counted in the tally, exit code `2`) even for `external` artifacts — cmx just can't be the one to re-sync an external one, so the hint points at the owning tool instead of `cmx update --force`. A *consistent* `external` or `tracked` artifact is still healthy and unflagged; only a genuine divergence surfaces.

## [2.8.0] - 2026-05-30

### Added

- `cmx doctor` now distinguishes two kinds of no-lock-entry artifact: **`untracked`** (a registered source provides it — installed out-of-band, fix by `install`) versus **`orphaned`** (no source provides it — hand-authored, the `adopt` candidate). Previously both were lumped as "orphaned".
- `cmx {skill,agent} adopt <name>...` now accepts **multiple names** in one call (all-or-nothing: an invalid name aborts the batch before anything is adopted).
- `cmx {skill,agent} adopt --all [--from <dir>]` and `cmx doctor --adopt-all [--from <dir>]` — bulk-adopt orphans, optionally restricted to a single install location. `--from ~/.claude/skills`, for example, adopts your own skills while leaving another tool's bundled-skill directory untouched.

### Changed

- `cmx {skill,agent} adopt` and `cmx doctor --adopt-all` now act **only on orphaned** artifacts. An untracked (source-available) artifact is no longer adopted as if it were private — `adopt <name>` steers it to `cmx <kind> install <name>` instead, and `--adopt-all` skips it. This prevents adopting a tool's bundled/stock skills, or any source-backed artifact, into the personal canonical home.
- Skill checksums and copies now ignore transient/generated content: `node_modules/`, `__pycache__/`, `*.pyc`, `.git/`, and `.DS_Store`. Previously a skill carrying runnable scripts would show as `drifted` the moment its dependencies or bytecode appeared (e.g. after `npm install` or running a Python script), because the directory checksum hashed every file. Ignoring these regenerable paths keeps the drift signal honest and keeps the canonical home and projected installs lean (no vendored `node_modules` dragged along on adopt/install). Authored content — including `package.json`/`package-lock.json` — is still tracked and copied.

### Fixed

- `cmx {agent,skill} uninstall <name>` now reconciles a tracked-but-absent artifact instead of bailing. Previously it errored `No <kind> named '<name>' found` whenever the file was already gone — which is exactly the "missing" state `cmx doctor` reports and tells you to fix, so the stale lock entry could not be cleared through the CLI. It now removes the stale lock entry and reports that the file was already absent. The `doctor` footer hint for missing entries is corrected accordingly (uninstall clears the entry; reinstall only works if the source still has it).

## [2.7.0] - 2026-05-30

### Added

- `cmx doctor` — a read-only survey of the whole system installation across every supported platform. It cross-references each platform's install directories and per-platform lock files and classifies every artifact as `tracked`, `drifted` (locally edited after install), `orphaned` (on disk but untracked — e.g. hand-authored skills), or `missing` (in a lock file but gone from disk), and flags artifacts duplicated across distinct install locations. Skills in the shared `.agents/skills` directory are reported once for the whole cohort rather than once per tool. `cmx doctor --local` also includes project scope. Exits non-zero (`2`) when drift, orphans, or missing entries are found, so it can gate a hook or CI check.
- `cmx::platform::Platform::ALL` — the exhaustive slice of platform variants, so cross-platform operations (like the survey) automatically cover every platform.
- `ConfigPaths::with_platform` — derive a path view bound to a different platform from a single base, reusing all platform-aware path resolution.
- **Canonical home** for hand-authored private artifacts — a tool-neutral source of truth that survives switching coding assistants. Defaults to `~/.config/context-mixer/home` (inside cmx's existing config root, alongside `sources.json` and the lockfiles), overridable via the `home` field in `config.json`. `cmx home init` creates it and registers it as a visible local source named `home`; `cmx home path` prints the resolved location.
- `cmx skill adopt <name>` / `cmx agent adopt <name>` and `cmx doctor --adopt-all` — bring orphaned, hand-authored artifacts under management. Adoption copies the artifact **verbatim** into the canonical home, auto-registers the `home` source, and records `home` provenance (with the artifact's checksum) in the lock file of every platform that reads the orphan's location, so it reclassifies from `orphaned` to `tracked`. The original on-disk copy is never moved or rewritten. Once adopted, projecting the set to another tool is just `cmx skill install --all --platform <tool>` — the home is a normal registered source.
- `home` field on `CmxConfig` for overriding the canonical home location.

## [2.6.0] - 2026-05-29

### Added

- `--platform` global flag (and `CMX_PLATFORM` env var) for selecting the target AI coding assistant: `claude` (default), `copilot`, `cursor`, `windsurf`, `gemini`. All install, uninstall, update, list, outdated, info, and search commands respect the platform setting.
- Platform-aware install paths: agents and skills now install to the correct directory for each platform (e.g. `.cursor/agents/` for Cursor, `~/.codeium/windsurf/skills/` for Windsurf globally).
- Per-platform lock files: non-Claude platforms use `cmx-lock-<platform>.json` so installations for different tools remain independent. Claude keeps `cmx-lock.json` for backward compatibility.
- `cmx::platform::Platform` is now a public type in the `cmx` crate; `cmf` imports it from there rather than defining its own copy.
- `cmf manifest generate` now emits `.windsurf-plugin/` manifests, so marketplaces built with cmf no longer silently exclude Windsurf users.
- Three additional `--platform` targets: `opencode`, `codex`, and `pi`. Skills for all three install to the shared cross-tool `.agents/skills/` (project) and `~/.agents/skills/` (user) convention that opencode, Codex, and Pi all read.
- opencode agents install as markdown to `.opencode/agent/` (project) and `~/.config/opencode/agent/` (user).
- Codex agents are transformed from cmx markdown into Codex subagent TOML (`<name>.toml`) on install, mapping `name`, `description`, the markdown body (`developer_instructions`), and an optional `model` field. Installed to `.codex/agents/` / `~/.codex/agents/`.
- Per-platform support gating: platforms declare which artifact kinds they support. Pi supports skills only, so `cmx agent install --platform pi` (and uninstall/update) fails with a clear, actionable error rather than installing into a directory Pi never reads.
- Five additional skills-only `--platform` targets: `crush`, `amp`, `zed`, `openhands`, and `hermes`. All consume the cross-tool `.agents/skills/` standard, so a single skill install serves the whole cohort (plus opencode/codex/pi) at once. None has a file-droppable agent concept, so `cmx agent install` for these fails with a clear error. Two have user-scope path nuances: Amp resolves user skills under `~/.config/agents/skills/` (XDG), and Hermes under `~/.hermes/skills/` (its global source of truth).

### Notes

- opencode, Codex, and Pi have no Claude-style plugin/marketplace manifest format, so `cmf manifest generate` intentionally does not emit manifest directories for them.
- Because opencode/Codex/Pi share the `.agents/skills/` directory, uninstalling a skill under one of these platforms removes it for all tools that read `.agents/`.

### Changed

- Renamed the `Codex` platform variant to `Copilot` and its generated manifest directory from `.codex-plugin/` to `.copilot-plugin/`, matching the documented platform name (GitHub Copilot). Re-run `cmf manifest generate` to refresh manifest directories.

### Fixed

- `cmx agent install` and `cmx skill install` now roll back a freshly copied artifact when the lockfile write fails, eliminating the ghost-install state where an artifact exists on disk with no lockfile entry
- `json_file::save_json` now writes atomically via a sibling `.tmp` file followed by a rename, preventing partial writes from corrupting an existing JSON file

## [2.5.3] - 2026-04-11

### Changed

- Extracted `find_entry_with` helper in lockfile module for reusable lock entry lookup across scopes
- Extracted `split_frontmatter_str` helper in scan module to DRY up frontmatter parsing
- Refactored `update_with` in install module to use the new `find_entry_with` helper

## [2.5.2] - 2026-04-10

### Fixed

- `cmx list` now only shows the installed version on the row matching the source from which the artifact was actually installed, leaving the column blank for other sources offering the same artifact
- Disambiguated "not installed from this source" (blank) from "installed but unversioned" (`-`) in the Installed column

## [2.5.1] - 2026-04-09

### Fixed

- Agent scanner no longer recurses into skill directories — `.md` reference files inside skills were being falsely detected as agents
- Agent scanner now requires `.md` files to live in an `agents/` directory to be recognized as agents, preventing false positives from documentation or other markdown files with similar frontmatter

## [2.5.0] - 2026-04-05

### Added

- **cmf (context mixer forge)** — new publisher/authoring tool for managing agentic context artifacts, shipped alongside cmx in the same distribution
  - `cmf status` — repo overview dashboard showing plugins, agents, skills, facets, validation summary
  - `cmf validate` — aggregate validation across plugins, marketplace, and facets
  - `cmf plugin list` — list all plugins with agent/skill counts per plugin
  - `cmf plugin init <name>` — scaffold new plugin directory with plugin.json, agents/, skills/
  - `cmf plugin validate` — check plugin structure and frontmatter integrity
  - `cmf marketplace validate` — check marketplace.json consistency against plugin directories
  - `cmf marketplace generate` — regenerate marketplace.json from plugin directory structure, preserving owner metadata and categories
  - `cmf facet list` — list facets grouped by category and recipes
  - `cmf facet validate` — validate facet frontmatter, scope fields, and recipe references
  - `cmf recipe list` — list available recipes with target paths
  - `cmf recipe assemble <name>` / `--all` — assemble agents from facets via naive concatenation
  - `cmf recipe diff <name>` — compare assembled output against current agent file
  - `cmf manifest generate` — generate multi-platform manifests for Codex, Cursor, and Gemini from Claude plugin sources

### Changed

- Converted project to Cargo workspace with `cmx` and `cmf` as separate binaries sharing the cmx library crate
- Unified versioning via `[workspace.package]` — both binaries share the same version
- Promoted `json_file` module from `pub(crate)` to `pub` for cross-crate use
- Release archives now include both `cmx` and `cmf` binaries
- Homebrew formula (`brew install svetzal/tap/cmx`) now installs both `cmx` and `cmf`
- mdbook documentation expanded with pages for plugins, facets, recipes, and cmf command reference

## [2.4.2] - 2026-03-28

### Fixed

- Show all sources when the same artifact exists in multiple registered repos

## [2.4.1] - 2026-03-27

### Fixed

- Show installed version from disk for untracked artifacts in `cmx list`

## [2.4.0] - 2026-03-27

### Added

- Support metadata-nested version extraction (`metadata.version` in frontmatter)

## [2.3.0] - 2026-03-25

### Added

- Display source repository version for skills in `cmx source browse`
- Gate `tokio` and `mojentic` behind optional `llm` feature for lean default builds

### Changed

- Refactored tests to eliminate knowledge duplication

### Security

- Updated `sha2` and transitive cryptographic dependencies
- Updated `uuid` to 1.23.0

## [2.2.0] - 2026-03-24

### Fixed

- Marketplace scanning now discovers agents and skills from plugins that use `source` paths without explicit `agents`/`skills` arrays (e.g. `anthropics/claude-code` bundled plugin format)
- Remote source objects (`url`, `github`, `git-subdir`, `npm`) now emit a clear warning instead of being silently ignored

## [2.1.1] - 2026-03-23

### Security

- Updated transitive dependency `iri-string` to 0.7.11 to address security vulnerabilities

## [2.1.0] - 2026-03-20

### Added

- `cmx search <keyword>` command — searches all registered sources for agents and skills by name and description
- mdbook documentation site deployed to GitHub Pages
- Artifact descriptions extracted from frontmatter for search matching

## [2.0.0] - 2026-03-20

### Added

- `cmx source add/list/browse/update/remove` for managing plugin marketplace sources
- `cmx agent install/update/list/diff` for managing agents
- `cmx skill install/update/list/diff` for managing skills
- `cmx list` aggregate view of all installed artifacts with status indicators (✅ ⚠️ ⛔)
- `cmx outdated` to show artifacts needing attention (untracked, changed, deprecated)
- `cmx config show/gateway/model` for LLM configuration
- `--all` flag for `install` and `update` commands
- `--local` flag for project-scoped installation
- Lock file tracking with SHA-256 checksums and version metadata
- LLM-powered diff analysis via mojentic (OpenAI and Ollama gateways)
- Plugin marketplace format support (`.claude-plugin/marketplace.json`)
- Fallback tree-walking scanner for repos without marketplace.json
- Auto-update for stale git-backed sources (>60 min)
- Deprecation support in frontmatter (`deprecated`, `deprecated_reason`, `deprecated_replacement`)
- Versioning support in frontmatter with semver
- Source cleanup on remove (deletes cloned git repos)
- GitHub Actions CI (fmt, clippy, tests) and release pipeline
- Homebrew tap distribution via `brew tap svetzal/tap && brew install cmx`
- Cross-platform builds (macOS ARM64, macOS x64, Linux x64)
