//! The README of the fixture tree: what each category holds and how a port replays it.

use anyhow::Result;
use std::path::Path;

use super::output::write_bytes;
use crate::gateway::Filesystem;

pub(super) fn write_readme(path: &Path, fs: &dyn Filesystem) -> Result<()> {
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
  source-registration/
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

The machine in `input`: `config_platforms` is the managed list, `sources_json` is the text of `sources.json` when there is one, `home_dirs` are empty folders under the home directory, `skill_dirs` are the folders under the home directory that hold a copy of `fixture-tool`, `records` are the lock files that have a version 1.0.0 entry named `fixture-tool`, and `unparseable_locks`, when there are any, are the platforms whose global lock file has the text `not JSON`.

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

### `source-registration/manifest.json`

Pins what `apply` writes in `sources.json` for a bundled agent or skill.

Schema:

```json
{
  "schema_version": 1,
  "cases": [
    {
      "name": "skill-managed-entry-at-an-old-home",
      "description": "human-readable note",
      "input": {
        "kind": "skill",
        "artifact_name": "fixture-tool",
        "version": "2.4.6",
        "markdown": "---\nname: fixture-tool\n...",
        "config_platforms": ["claude"],
        "home": "/home/testuser/new-home",
        "sources": { "version": 1, "sources": { "bundled:fixture-tool": { } } }
      },
      "expected": {
        "source_registered": true,
        "sources": { "version": 1, "sources": { "bundled:fixture-tool": { } } }
      }
    }
  ]
}
```

The artifact is installed at global scope, without force and without a selector, through
the artifact installer. `markdown` is the agent, or the `SKILL.md` of the skill. `home` is
the artifact home that `config.json` names, or `null` for the default one. `sources` is the
content of `sources.json`, or `null` when there is no such file. Compare it as a JSON value:
the order of the keys is not part of the contract. When `source_registered` is true, there
must also be a copy of the artifact at the `path` of its entry.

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
