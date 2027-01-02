# cmx-core — Behavioral Specification

**Status: REVIEWED (2026-07-05).** Distilled from the stable Rust
reference implementation (`cmx-core` 0.2.0). This is the contract every port
(Python, TypeScript, …) must satisfy, byte-for-byte where noted. It is the input
to the conformance fixtures (EMBEDDING.md "What remains" #1) — ports are ports,
not divergent cousins, only because they pass the same fixtures derived from this
spec.

Companion to [EMBEDDING.md](../EMBEDDING.md) (the *why* and the roadmap) and
[cmx-core/README.md](README.md) (the Rust API surface). This document is
language-neutral: it describes observable behavior, not Rust types.

> **Contract-vs-detail decisions are settled** (Stacey, 2026-07-05). The five
> judgment calls EMBEDDING.md flagged are resolved inline below (marked
> **✅ DECIDED**) and collected in §11. Everything else is contract: ports must
> match it and fixtures pin it.

---

## 1. Scope

cmx-core answers one request: *"Here is my agent or skill (name, version,
content). Install it at this scope. Tell me what you did."* The original
`SkillInstaller` implements four operations:

| Operation | Purpose |
| --------- | ------- |
| `plan`   | Compute a dry-run install plan; write nothing. |
| `apply`  | Execute a plan: write files, update lock entries, optionally register a cmx source. |
| `status` | Report install/tracked/drift state per platform. |
| `remove` | Delete installed files and clear lock entries. |

The integration contract is **the lockfile format** (§3), not any binary. A tool
writes lock entries even on machines that have never seen cmx, so a later cmx
arrival finds everything tracked. No port may depend on the `cmx` binary being
present.

The artifact-generic API accepts generated Markdown agents and skills for
`plan` and `apply`. Skill operations delegate to `SkillInstaller`. Agent
operations use the same target resolution, version guard, lock format, and
plan/apply parity guard; `status` and `remove` remain on the skill-specific API.

**Out of scope for cmx-core** (stays in the `cmx` CLI): marketplace/manifest
machinery (`plugin_types`), git-source cloning, and resolving named artifacts
from configured sources.

### 1.1 Generated agent adaptation

The portable generated-agent source is Markdown with optional YAML
frontmatter. Before checksumming, cmx-core reconciles `metadata.version` exactly
as it does for `SKILL.md`. Markdown-agent platforms receive those reconciled
bytes. Codex receives a subagent TOML document
(`agent::markdown_to_codex_toml`); strings use escaped single-line TOML basic
strings.

Codex parses its agent files with `deny_unknown_fields`, so the TOML carries
only keys Codex defines. Five frontmatter keys are **mapped** to TOML keys, in
this order: `name` (falls back to the artifact name when absent or empty),
`description` (defaults to `""`), then `model`, `model_reasoning_effort`, and
`sandbox_mode` (each omitted when absent or empty). `developer_instructions` —
the Markdown body with trailing newlines trimmed — is always last.

Everything else in the frontmatter (`metadata.version` above all) is
**preserved**: the frontmatter inner text with the mapped keys' top-level
entries removed (an entry is a column-0 line plus its blank and indented
continuation lines), then leading and trailing blank lines trimmed. When
anything remains, the document opens with two fixed prose header lines,
`# ---`, each preserved line prefixed with `# ` (a blank line becomes a bare
`#`), and `# ---`. When nothing remains, or the source has no frontmatter,
there is no header and no block — the document starts at `name =`. Frontmatter
lines are split on `\n` with one trailing `\r` stripped; the output uses `\n`
only.

Mapped values are read by a dependency-free frontmatter *subset* reader, not a
YAML parser: `|` literal and `>` folded block scalars (indentation taken from
the first non-blank line, chomping indicators accepted and ignored, folded
lines joined with a space, blank lines kept as newlines, more-indented lines
keeping their breaks); double-quoted scalars (YAML escapes, line breaks
folded, an escaped break joining with nothing); single-quoted scalars (`''` is
the only escape); and plain scalars (a `#` comment stripped per line,
continuation lines folded). Every value is finally trimmed of surrounding
whitespace. The `agent-transform` fixtures pin the exact bytes.

`agent::preserved_frontmatter(toml)` reads the block back: the lines between
the first `# ---` and the next, with `# ` (or a bare `#`) stripped, joined with
`\n` plus a trailing `\n` — the frontmatter inner text, ready for a version
reader. It yields nothing when there is no block, no closing `# ---`, or a
non-comment line inside the block.

The prefix removal consumes exactly one separator space after `#`, when
present. Further spaces are significant: `#  nested: value` becomes
` nested: value`, while `#` becomes an empty line. This preserves indentation
in nested frontmatter rather than normalizing it.

Agent lock entries use `type = "agent"` and
`source.path = "agents/<name>.md"`. `source_checksum` hashes the reconciled
portable Markdown. `installed_checksum` hashes the actual platform bytes, so
it differs for Codex TOML and remains suitable for drift detection.

---

## 2. Config root and path layout

The **config root** is `$HOME/.config/context-mixer/`, always — independent of
platform and of scope. It holds the global lockfiles, `config.json`,
`sources.json`, `sets.json`, and the default artifact home (`home/`).

Path resolution depends on **scope**:

| Artifact | Global scope | Local scope |
| -------- | ------------ | ----------- |
| Skill install dir | `$HOME/<platform-subpath>` | `<project-root>/<platform-subpath>` |
| Lockfile | `$HOME/.config/context-mixer/<lockname>` | `<project-root>/.context-mixer/<lockname>` |
| `config.json`, `sources.json` | `$HOME/.config/context-mixer/` | (same — config is global only) |

Where `<platform-subpath>` comes from the platform matrix (§4) and `<lockname>`
from the lock naming rule (§3.2). Local install subpaths are relative to the
project root (CWD); global subpaths are anchored at `$HOME`.

⚖️ **`$HOME` / CWD resolution.** The Rust impl uses `dirs::home_dir()` and
process CWD. Ports must resolve the OS home the same way (`os.homedir()` in
Node, `Path.home()` in Python). Proposed contract: home = OS home dir; project
root = process CWD at call time. Fixtures inject both, so this only bites real
runs.

---

## 3. Lockfile format

### 3.1 Schema

A lockfile is JSON:

```json
{
  "version": 1,
  "packages": {
    "<artifact-name>": {
      "type": "skill",
      "version": "1.2.0",
      "installed_at": "2026-07-05T12:00:00+00:00",
      "source": { "repo": "bundled:mytool", "path": "skills/mytool" },
      "source_checksum": "sha256:<hex>",
      "installed_checksum": "sha256:<hex>"
    }
  }
}
```

Field rules (contract):

- **`version`** (top level): integer, currently `1`.
- **`packages`**: object keyed by artifact name. **Serialized in sorted key
  order** (Rust uses `BTreeMap`; ports must sort keys on write — see §3.3).
  The key does not have the kind, so an agent and a skill with the same name share
  one entry, and the last one installed has it. A reader compares `type` first: an
  entry of the other kind counts as no entry, and the artifact as untracked.
- **`type`**: `"skill"` or `"agent"`, lowercase. cmx-core writes `"skill"` for
  `SkillInstaller` and `"agent"` for generated-agent installs.
- **`version`** (per entry): optional string. **Omitted entirely when absent**
  (not `null`). For a bundled-skill install it is always present (the tool's
  version).
- **`installed_at`**: RFC 3339 timestamp string. **✅ DECIDED (§11.1)** — any
  valid RFC 3339 string is *accepted* on read; the exact emitted precision is
  **implementation detail** (it is a timestamp, not a checksum input). Fixtures
  pin it exactly by injecting a **fixed clock** so runs are fully deterministic
  (§10), rather than masking the field.
- **`source`**: object with `repo` and `path` strings. For a bundled skill:
  `repo = "bundled:<name>"`, `path = "skills/<name>"`.
- **`source_checksum`** / **`installed_checksum`**: `sha256:<lowercase-hex>`
  (§5). For a fresh bundled install the two are **equal** (both the just-computed
  source checksum).

### 3.2 Lockfile naming (per platform)

Each platform writes its own lockfile, named by the platform **slug**:

- Claude (slug `""`): **`cmx-lock.json`** (no slug — backward compatibility).
- All others: **`cmx-lock-<slug>.json`**, e.g. `cmx-lock-codex.json`.

Slugs are the lowercase platform names (§4). A single install that targets N
platforms writes N lockfiles (one per platform), even when several platforms
**share** an install directory (e.g. codex + pi both use `.agents/skills`). The
files are written once per shared directory. An entry in any one of those
lockfiles is a record of the copy for every platform that shares it (§4.1).

### 3.3 Serialization

- **Pretty-printed JSON** (`serde_json::to_string_pretty` — 2-space indent).
  **✅ DECIDED (§11.2)** — **contract** = valid JSON with sorted package keys;
  **whitespace/indentation is implementation detail**, ports may differ. Fixtures
  compare *parsed values*, not bytes, for lockfiles (unlike SKILL.md, §6, which
  *is* byte-compared).
- **Atomic write**: serialize to a sibling `<name>.tmp` in the same directory,
  then rename onto the target. A failed write never corrupts an existing
  lockfile. ⚖️ Proposed **contract** (matters for crash-safety on real runs);
  fixtures can't easily observe it. Ports should implement it regardless.
- **Absent file** loads as the default empty lockfile (`{version:1, packages:{}}`),
  never an error. Malformed JSON *is* an error.

---

## 4. Platform matrix

14 platforms. Skill install subpaths below (agents omitted — cmx-core installs
skills only, but the matrix is the same table the reference uses):

| Platform | Slug | Skill subpath (local) | Skill subpath (global, under `$HOME`) |
| -------- | ---- | --------------------- | ------------------------------------- |
| claude    | *(empty)* | `.claude/skills` | `.claude/skills` |
| copilot   | copilot | `.github/skills` | `.copilot/skills` |
| cursor    | cursor | `.cursor/skills` | `.cursor/skills` |
| windsurf  | windsurf | `.windsurf/skills` | `.codeium/windsurf/skills` |
| gemini    | gemini | `.gemini/skills` | `.gemini/skills` |
| opencode  | opencode | `.agents/skills` | `.agents/skills` |
| codex     | codex | `.agents/skills` | `.agents/skills` |
| pi        | pi | `.agents/skills` | `.agents/skills` |
| crush     | crush | `.agents/skills` | `.agents/skills` |
| amp       | amp | `.agents/skills` | `.config/agents/skills` |
| zed       | zed | `.agents/skills` | `.agents/skills` |
| openhands | openhands | `.agents/skills` | `.agents/skills` |
| hermes    | hermes | `.agents/skills` | `.hermes/skills` |
| devin     | devin | `.agents/skills` | `.agents/skills` |

Notes that are **contract**:

- Copilot diverges by scope (`.github` local vs `.copilot` global).
- Windsurf global nests under `.codeium/windsurf`.
- Amp and Hermes diverge **only at global scope**; local is the shared
  `.agents/skills`.
- The nine `.agents`-standard tools share `.agents/skills` — a single physical
  directory. Installing to two of them writes the dir once, both lockfiles. They
  are one group (§4.1).
- A skill installs to a **directory named after the artifact** under the subpath:
  `<subpath>/<name>/` containing `SKILL.md` and any bundled files.

Platform name serializes lowercase and round-trips with the `--platform` token
and the `config.json` `platforms` list.

### 4.1 Platforms that share a directory

The platforms that install a kind into the same directory at a scope are a
**group**. The directory decides who is in it: Amp and Hermes are in the
`.agents/skills` group at local scope only. No two platforms share an agent
directory, so this matters for skills only.

A copy in a shared directory is a copy for the whole group, whichever platform
was asked for:

- **One record.** An entry of any member speaks for the copy. A reader looks at
  its own entry first, then at the others in the order of §4. When the entry found
  that way does not match the copy on disk and another member's does, the matching
  entry is the record. The `status` operation reads entries this way. It compares
  the copy with that entry, so it fails when a tracked copy cannot be read. It does
  not report such a copy as unedited.
- **Install.** `apply` writes the lock entry of each targeted platform, and
  replaces the entry of each other member that already has one. It does not add
  entries for members that were neither targeted nor recorded.
- **Remove.** Removing the copy clears the entry of every member (§8.3).
- An entry counts only when its `type` is the kind in question.

**Names.** A report does not list the whole group, because most of its members are
tools the person does not use. It names the members that were **seen** on the
machine. A platform is seen when any of these is true:

- it is in the `platforms` list in `config.json`;
- its lockfile at either scope has an entry;
- one of its own configuration folders exists under `$HOME`:

| Platform | Folders |
| -------- | ------- |
| claude | `.claude` |
| copilot | `.copilot` |
| cursor | `.cursor` |
| windsurf | `.codeium/windsurf` |
| gemini | `.gemini` |
| opencode | `.config/opencode`, `.local/share/opencode` |
| codex | `.codex` |
| pi | `.pi` |
| crush | `.config/crush`, `.local/share/crush` |
| amp | `.config/amp` |
| zed | `.config/zed`, `.local/share/zed` |
| openhands | `.openhands` |
| hermes | `.hermes` |
| devin | `.config/devin` |

An unreadable lockfile counts as no trace. Being seen affects names only. It never
decides where a file goes, or which lock entry is read, written or cleared.

A plan or report names, in `named_platforms`, the members that were seen or
targeted. A remove report names, in `removed_for`, the platforms whose entry was
cleared, and the seen ones that read a deleted copy.

---

## 5. Checksum algorithm

**This is the highest-stakes parity surface.** A checksum computed by the TS port
must equal the one the Rust reference wrote, or every cross-tool install shows
spurious drift.

Algorithm (`sha256:` + lowercase hex of a SHA-256 over a byte stream):

1. Take the skill's files as `(rel_path, bytes)` pairs.
2. **Filter to canonical files** (§5.1).
3. **Sort by `rel_path`** (byte/lexicographic order of the path string).
4. For each file, in order, feed the hasher: **the rel_path as UTF-8 bytes**,
   then **the file content bytes**. No separators, no length prefixes.
5. Output `"sha256:" + lowercase_hex(digest)`.

The in-memory checksum of a bundle and the on-disk checksum after writing it
**must be identical** — this is what lets `plan` detect drift.

### 5.1 Canonical-file filter

Exclude a file if **any component** of its `rel_path`:

- starts with `.` (dotfiles/dotdirs at any depth — `.env`, `scripts/.hidden`), or
- is a **transient** name: `node_modules`, `__pycache__`, `.git`, `.DS_Store`, or
- has a `.pyc` extension (case-insensitive).

Excluded files are **still written to disk** on install (a normal copy), but are
**never** included in a checksum. Ports must apply the identical filter on both
the write path and the checksum path.

**✅ DECIDED (§11.3) — Path-separator in the hash.** `rel_path` is **normalized
to `/`-separated before hashing** (and before sorting). Rust hashes
`rel_path.to_string_lossy()`, which is already `/`-separated on the macOS/Linux
platforms cmx-core runs; mandating normalization means a Windows port (or a Node
path built with `\`) cannot silently diverge. Ports must replace the OS separator
with `/` on every `rel_path` before it enters the sort or the hash.

**✅ DECIDED (§11.4) — Sort collation.** Sort by the `/`-joined path **string**,
plain byte/lexicographic comparison (not Rust's component-wise `PathBuf` order).
A fixture with files like `a`, `a/b`, `a.b` pins the ordering, since string sort
and component-wise sort differ at the `/`-vs-`.` boundary. Ports sort the
normalized path strings directly.

> **Reference implementation — done (2026-07-05).** `checksum_dir` and
> `canonical_files` now sort on a shared `rel_path_key` (components joined with
> `/`), and `checksum_in_memory` hashes that same key, so the reference is a
> faithful oracle for §11.3–§11.4. Regression tests
> `canonical_files_string_sort_orders_dot_before_slash` and
> `checksum_bundled_matches_after_write_with_dot_slash_paths` pin the ordering and
> the in-memory/on-disk parity. Normal single/nested paths are unchanged, so no
> existing skill checksum moved.

---

## 6. Frontmatter version reconciliation

Before checksumming or writing, cmx-core rewrites the bundled `SKILL.md`'s
`metadata.version` to the tool's declared version (the one string the embedder
passes). This keeps the lockfile and the readable frontmatter in lockstep, so
`cmx doctor` / `cmx list` (which parse `metadata.version` back out) report the
right version. The reconciled bytes are what gets checksummed **and** written, so
the algorithm must match across ports byte-for-byte.

Rules (contract — applies only to the file whose rel_path is exactly `SKILL.md`
at the bundle root):

1. If the content does not start with a `---\n` or `---\r\n` frontmatter fence,
   return it **unchanged**.
2. Find the closing fence — the first subsequent line equal to `---` (ignoring a
   trailing `\r`). If none, return unchanged.
3. Within the frontmatter block:
   - **Remove any top-level `version:` line** (a top-level key shadows
     `metadata.version` for community readers).
   - If a top-level `metadata:` block exists, set or insert its `version:` child.
     Insert at the indentation of the block's first child; default to **2 spaces**
     if the block is empty.
   - If no `metadata:` block exists, append (after ensuring a trailing newline):

     ```yaml
     metadata:
       version: "<version>"
     ```

4. The written value is **quoted**: `version: "1.2.0"`.
5. Reconciliation is **idempotent** — running it on already-reconciled content
   yields byte-identical output (so a re-install is a clean `Skip`, not drift).

⚖️ This is intricate string surgery (preserving key order, folded blocks,
comments). It is **contract** and needs a rich fixture set: no-fence, empty
metadata block, existing `metadata.version`, shadowing top-level `version`,
CRLF line endings, 4-space-indented metadata, metadata with a folded
`description:` above `version:`. I propose we generate these from the Rust impl
as the oracle (§9).

---

## 7. Version-guard decision table

Given the bundled version `B`, the lock entry's installed version `I` (may be
absent), whether the skill dir exists on disk, the on-disk checksum vs the source
checksum, and the `force` flag — `plan` assigns each target one action:

**Version comparison** `cmp(I, B)`:

- `I` absent → `Less`.
- Both parse as semver → semver comparison.
- Otherwise → string equality: equal → `Equal`, else `Less`.

**Action.** The declared-version guard (§7.1) comes first. When it does not
apply, no lock entry ⇒ always `Install`, whether or not a dir is on disk, and a
lock entry decides by this table:

| `cmp` | on disk? | disk == source? | force | Action |
| ----- | -------- | --------------- | ----- | ------ |
| Less    | — | — | — | **Update** (from `I`) |
| Equal   | no | — | — | **Install** |
| Equal   | yes | yes | — | **Skip** |
| Equal   | yes | no | false | **DriftedSkip** (local edits preserved) |
| Equal   | yes | no | true  | **Update** |
| Greater | — | — | false | **RefuseNewer** (blocks the plan) |
| Greater | — | — | true  | **Downgrade** |

- A plan is **blocked** if any target is `RefuseNewer`. `apply` on a blocked plan
  is an error (`force` is required to override).
- `will_write` = `Install | Update | Downgrade`. `Skip | DriftedSkip |
  RefuseNewer` write nothing.
- **`DriftedSkip`** is rendered distinctly ("local edits preserved"), not as a
  silent skip — a UX contract, though the exact wording is ⚖️ detail.

### 7.1 The version that the installed file declares

A lock entry can be missing, or older than the copy on disk: another installer
wrote the copy, or a teammate updated a committed project skill. So `plan` also
reads the **declared version** `D` from the installed file. When `D` is newer
than `B`, and newer than `I` or there is no comparable `I`, the action is:

- **RefuseNewer** (`installed` = `D`) without `force`.
- **Downgrade** (`from` = `D`) with `force`. As for every forced downgrade, the
  directory is replaced whole.

In every other case `D` has no effect. An untracked copy that is older, equal, or
declares no version is installed over without `force`, and an `Update` still
reports the lock's version.

- **Where it is read.** For a skill, the installed `SKILL.md`. For an agent, the
  installed file. A Codex agent declares its version in the preserved frontmatter
  (§1.1). A Codex agent without that block declares none.
- **What is read.** `metadata.version`, or a top-level `version` when the former
  is absent or empty. The reader is the frontmatter subset reader of §1.1, so a
  flow mapping (`metadata: {version: …}`) is not read.
- **Comparison.** Semver precedence, in which build metadata does not count. `D`
  and `B` must both be strict semver (`v1.2.0` is not), or the guard does not
  apply. An `I` that is not strict semver counts as older than `D`.
- **Failure.** A file that is missing, unreadable, not UTF-8, or malformed
  declares no version. It never makes `plan` fail.

`status` is not changed by this: its installed version is that of the record
(§4.1).

### 7.2 Platforms that share a skill directory

Several platforms read one skill directory (§4), but each has its own lockfile.
So a platform's own entry does not always describe the copy. When §7.1 does not
apply, and a target has no lock entry or its `I` is older than `B`, `plan` looks
at the entries of **every other platform** with the same destination at this
scope, targeted or not:

1. It takes the first entry, in the order of §4, that is newer than `B`. If there
   is none, it takes the first one equal to `B`. Older entries are ignored.
2. It applies the table in §7 to that entry. When the result is **DriftedSkip**,
   **RefuseNewer**, **Downgrade**, or the forced **Update** of a drifted copy,
   that is the target's action.
3. Otherwise the target's own entry decides, as in §7. So a platform that is added
   to an unedited, current copy gets **Install**, which records its lock entry.

Without this, adding a platform installs over edits that another platform reports
as preserved. A **DriftedSkip** writes no lock entry for the added platform.
Agents are not affected: no two platforms share an agent file.

---

## 8. Target resolution and cmx-detection

### 8.1 Which platforms an install targets

`ArtifactInstaller::plan_for_platform` (Rust) and
`ArtifactInstaller.planForPlatform` (TypeScript) accept an optional platform for
both agent and skill bundles. An explicit Codex selector targets Codex alone,
even when the configured managed set names other platforms. Planning does not
write files; applying that plan installs a Codex agent as TOML or a Codex skill
under `.agents/skills`. It records the selected platform's lock entry, and
replaces the entry of each platform in its group that already has one (§4.1).
The same version, drift, and source-checksum guards apply to explicit plans.
A selector for a platform that does not support the kind (Pi, for example, has
no agents) is an error, not an empty plan.

When the selector is omitted, `plan` and `plan_for_platform` / `planForPlatform`
use the existing resolution order:

1. If `config.json` has a **non-empty** `platforms` list → target exactly those
   (filtered to those supporting skills = all of them).
2. Else, target every platform whose lockfile for this scope is **non-empty**
   (i.e. already in use).
3. Else (fresh machine) → target **Claude only**.

**✅ DECIDED (§11.5)** — the asymmetry is **deliberate contract**: `install`
infers "platforms already in use" when unmanaged, whereas `remove` (§8.3) falls
back to **all** platforms. Rationale: install should not spray a skill onto
platforms the user never adopted, but remove should leave nothing behind. Ports
must preserve both behaviors.

### 8.2 cmx-detection and source registration

- **`cmx_managed`** = `config.json` has a non-empty `platforms` list.
- **`cmx_present`** = `cmx_managed` OR any platform lockfile (this scope) is
  non-empty.
- On `apply`, a **cmx source is registered** for a skill or an agent **only when
  `cmx_managed`** is true. The `config.json` at the time of `apply` decides this, not
  the one that `plan` read. Registration does two things, always together:
  1. It writes the artifact in the artifact home (`home` in `config.json`, or
     `<config>/home` by default): `skills/<name>/` for a skill, and `agents/<name>.md`
     for an agent.
  2. It writes the entry `bundled:<name>` in `sources.json`, with the path of that home
     copy and the time of the `apply`. An entry that is already there is replaced,
     because the artifact home can have moved. A copy in the old home stays on disk.
- The source name does not have the kind, so an agent and a skill with the same name
  share one entry, and the last one installed has it (as in a lockfile, §3.1).
- On an unmanaged machine, files + lock entries are written but no source is
  registered (`source_registered = false`).

This is what makes the artifact a first-class tracked one on a cmx machine
while still "just working" without cmx.

### 8.3 Remove

`remove` considers the **managed-or-all** platform set (managed set if
configured, else all 14), filtered to skill-supporting, plus every platform that
shares a directory with one of them (§4.1). For each: delete the skill directory
if present, and clear the tool's entry from that platform's lockfile. So a managed
set that names one member of a group leaves no entry behind for the others. It **leaves `cmx-lock.json` (the
Claude/shared lock file) on disk** even when emptied — that file is shared with
other tools and cmx itself. It also unregisters the `bundled:<name>` source and
removes the materialized home copy if present. Siblings left by an interrupted install (§9.1) go as well.

`remove_for_platform` (Rust) and `removeForPlatform` (TypeScript) accept an
optional platform. With one, the managed set is not used: only that platform, and
the platforms that share its directory, lose the skill. The `bundled:<name>` source
and its home copy stay while any platform's lockfile, at either scope, still has a
skill entry for the tool. Without one, the operation is `remove`.

Both read `sources.json` before they delete or clear anything. When that file is
there and cannot be read or parsed, the operation fails and changes nothing, also
for a single platform. A missing file counts as one without sources.

A failure while the copies are removed or the lockfile entries are cleared leaves
both as they were. This includes a lockfile that cannot be parsed, of any platform
that `remove` considers. The operation reads every lockfile before it changes one, and
renames each copy to `.<name>.cmx-old` (§9.1). It deletes them only after the last
lockfile is written. A failure before that renames them back and restores the
lockfiles. A copy that then cannot be deleted is an error, but the removal stands:
only the hidden sibling is left, and a second `remove` deletes it. The source and its
home copy are unregistered after that. A failure there leaves the skill removed, and a
second `remove` finishes the work.

---

## 9. Plan → apply parity guard

`apply` takes both the bundle and the plan. It **re-reconciles and re-checksums**
the bundle and compares against the plan's `source_checksum`; a mismatch is an
error ("the bundle changed since plan()"). This guarantees `apply` writes exactly
what `plan` previewed. Ports must implement this guard.

`apply` also, under `force`, computes the set of **discarded paths** (files that
differ between the on-disk skill and the bundle) before replacing an
`Update`/`Downgrade` target directory, and reports them so a user sees what
`--force` overwrote.

### 9.1 A failed apply changes nothing

When `apply` fails at any step, every installed copy, the materialized home copy
and every lockfile are as they were before, and a fresh install leaves no files.

- Each new copy is written completely to a hidden sibling of its destination,
  `.<name>.cmx-new`. Then the previous copy is renamed to `.<name>.cmx-old` and
  the new one is renamed into place. `<name>` is the full file or directory name,
  so an agent's sibling is `.helper.md.cmx-new` and does not match `*.md`.
- The previous copies are deleted only after the last lockfile and
  `sources.json` are written. A failure before that renames them back and
  restores the lockfiles that were already written.
- `Update`/`Downgrade` under `force` replaces the directory whole. Every other
  write lays the bundle over a copy of the previous directory, so files that the
  bundle does not ship stay (hidden and generated files too).
- If the destination is a symlink, a whole replacement replaces the link and does
  not touch its target. A write that keeps files follows the link.
- The siblings can outlive a crash. They are never artifacts. The next `apply`
  for the same destination deletes them, but first renames `.<name>.cmx-old` back
  if the destination is missing. `remove` deletes them. A crash in the middle of
  `remove` can leave a copy at `.<name>.cmx-old` too. A second `remove` deletes it,
  and an `apply` puts it back first, as after a crash in `apply`.

Fixtures pin the successful end state, which has no siblings in it. They cannot
inject a failure, so each port proves the failure cases in its own tests.

---

## 10. Conformance fixtures (the deliverable this spec feeds)

Proposed structure — language-neutral, generated from the Rust reference as
oracle (`test-support` feature), re-run by each port:

```text
cmx-core/conformance/
  checksum/        # (files[]) → expected "sha256:…"  — pins §5 incl. filter+sort
  frontmatter/     # (skill_md_in, version) → skill_md_out  — byte-compared, §6
  agent-transform/ # (markdown, version, name) → reconciled md, Codex TOML, checksums, read-back  — §1.1
  declared-version/ # (document) → version or null  — §7.1
  version-guard/   # (I, D, B, on_disk?, disk==source?, force) → action  — §7
  paths/           # (platform, kind, scope) → subpath + lockname  — §4, §3.2
  sharing/         # groups, seen platforms, and install/remove in a group  — §4.1
  target-resolve/  # (config, existing locks) → [platforms]  — §8.1
  source-registration/ # (kind, config, sources.json) → sources.json after apply  — §8.2
  install-e2e/     # (bundle, pre-state tree, pre-lock) → (post tree, post locks, report)
```

Fixture rules:

- **Checksums and SKILL.md**: byte/string exact.
- **Lockfiles**: compared as **parsed values** (whitespace is detail, §11.2) with
  an **injected fixed clock** (§11.1) so `installed_at` is pinned exactly and
  every fixture is fully deterministic. The Rust reference already injects a clock
  in tests; ports must expose the same seam. Package keys sorted.
- **`sources.json`**: compared as **parsed values**, as for lockfiles.
- **Directory trees**: exact file set + contents.

---

## 11. Decisions (reviewed with Stacey, 2026-07-05)

1. **`installed_at` (§3.1)** — accept any valid RFC 3339 on read; emitted
   precision is implementation detail. Fixtures pin it via an **injected fixed
   clock**, not by masking the field.
2. **Lockfile serialization (§3.3)** — contract is parsed-value equality with
   **sorted package keys**; **whitespace/indentation is implementation detail**.
   Lockfile fixtures compare parsed values, not bytes.
3. **Checksum path separator (§5.1)** — `rel_path` is **normalized to `/`** before
   sorting and hashing. Closes a latent cross-platform (Windows-port) divergence.
4. **Checksum sort collation (§5.1)** — **string sort** of the `/`-joined path,
   plain byte comparison — *not* component-wise. **Reference fix landed
   2026-07-05:** `checksum_dir` / `canonical_files` / `checksum_in_memory` now key
   on a shared `rel_path_key`, with regression tests; oracle is faithful.
5. **install-vs-remove platform asymmetry (§8.1)** — **kept deliberate**: install
   infers platforms-in-use, remove falls back to all.

The §11.4 Rust sort fix **landed 2026-07-05**, so the reference is now a faithful
oracle. The one remaining build step before the ports is **the fixture generator**
against that oracle (§10), after which the TS port queues with the friction-report
gate (EMBEDDING.md #3).
