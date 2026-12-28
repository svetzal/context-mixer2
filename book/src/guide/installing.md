# Installing Artifacts

## Install a single artifact

```bash
cmx agent install python-craftsperson
cmx skill install skill-creator
```

If the artifact exists in multiple sources, cmx will ask you to disambiguate:

```bash
cmx agent install guidelines:python-craftsperson
```

## Install all available

```bash
cmx agent install --all
cmx skill install --all
```

This installs every artifact from registered sources that isn't already tracked in the lock file with a matching version. If one fails, for example because you edited the installed copy, cmx still installs the others. It then lists each failure with its reason and exits non-zero.

## Local vs global install

By default, artifacts install globally (e.g. `~/.claude/agents/` or `~/.claude/skills/` for Claude Code).

Use `--local` to install into the current project:

```bash
cmx agent install python-craftsperson --local
```

This installs to the platform's project-scoped directory (e.g. `.claude/agents/` for Claude Code).

## An agent and a skill with the same name

You can install both, but the lock file has one entry for each name. The one you install
last is tracked, and the other becomes untracked: `cmx outdated` lists it, and
`cmx agent update` or `cmx skill update` leaves it alone. To track it again, install it
again, which makes the first one untracked. If its files are not the same as in the source,
`install` asks for `--force`, because it can no longer tell whether you edited them.

## Choosing a platform

By default — with no `--platform` — cmx installs to **every platform already in
use**, i.e. those with tracked artifacts at the target scope. A new install
joins the tools you actually run (e.g. Claude + Codex + Hermes) and stays in sync
across them; when nothing is tracked yet it falls back to Claude. Each copy is
reported on its own line, naming the tools that read it.

Use `--platform` to constrain the install to one tool (which also onboards a new
one):

```bash
cmx agent install python-craftsperson --platform cursor
cmx skill install skill-creator --platform windsurf --local
```

Several tools, such as Codex, Pi and Zed, read one skills directory. A skill that
you install for one of them is installed for [all of them](../reference/platforms.md#the-shared-agents-skills-convention).
Output names only the ones that cmx has seen on your machine.

You can also set the platform via environment variable:

```bash
export CMX_PLATFORM=copilot
cmx agent install python-craftsperson
```

Supported platform values: `claude`, `copilot`, `cursor`, `windsurf`, `gemini`,
`opencode`, `codex`, `pi`, `crush`, `amp`, `zed`, `openhands`, `hermes`, `devin`.

To make the in-use set explicit rather than inferred, declare a managed set with
[`cmx config platforms`](../reference/commands.md#managed-platforms). See
[Platform Paths](../reference/platforms.md) for the full directory table.

## What happens on install

1. The artifact is copied to the appropriate platform directory
2. A SHA-256 checksum is computed
3. The version (if present in frontmatter) is recorded
4. An entry is written to the platform's lock file with source, checksum, version, and timestamp
