# Platform Paths

cmx can install agents and skills to any supported AI coding assistant platform.
With no `--platform`, `install`/`uninstall` act across every platform already in
use (falling back to Claude Code when nothing is tracked yet), and single-target
commands default to Claude Code. Use the `--platform` flag or the `CMX_PLATFORM`
environment variable to target one specific platform — Claude Code's unsuffixed
lock file (below) preserves backward compatibility with installs made before
platform selection existed.

## Selecting a platform

```bash
# Install to Cursor globally
cmx agent install python-craftsperson --platform cursor

# Install to Windsurf locally
cmx skill install skill-creator --platform windsurf --local

# Set the platform via environment variable
export CMX_PLATFORM=copilot
cmx agent install python-craftsperson
```

The `--platform` flag is global — it applies to all subcommands.

## Supported platforms

| Platform | Value | Project agents | User agents | Project skills | User skills |
|----------|-------|---------------|-------------|----------------|-------------|
| Claude Code | `claude` (default) | `.claude/agents/` | `~/.claude/agents/` | `.claude/skills/` | `~/.claude/skills/` |
| GitHub Copilot | `copilot` | `.github/agents/` | `~/.copilot/agents/` | `.github/skills/` | `~/.copilot/skills/` |
| Cursor | `cursor` | `.cursor/agents/` | `~/.cursor/agents/` | `.cursor/skills/` | `~/.cursor/skills/` |
| Windsurf | `windsurf` | `.windsurf/agents/` | `~/.codeium/windsurf/agents/` | `.windsurf/skills/` | `~/.codeium/windsurf/skills/` |
| Gemini CLI | `gemini` | `.gemini/agents/` | `~/.gemini/agents/` | `.gemini/skills/` | `~/.gemini/skills/` |
| opencode | `opencode` | `.opencode/agent/` | `~/.config/opencode/agent/` | `.agents/skills/` | `~/.agents/skills/` |
| Codex CLI | `codex` | `.codex/agents/` ¹ | `~/.codex/agents/` ¹ | `.agents/skills/` | `~/.agents/skills/` |
| Pi | `pi` | *(not supported)* ² | *(not supported)* ² | `.agents/skills/` | `~/.agents/skills/` |
| Crush | `crush` | *(not supported)* ² | *(not supported)* ² | `.agents/skills/` | `~/.agents/skills/` |
| Amp | `amp` | *(not supported)* ² | *(not supported)* ² | `.agents/skills/` | `~/.config/agents/skills/` ³ |
| Zed | `zed` | *(not supported)* ² | *(not supported)* ² | `.agents/skills/` | `~/.agents/skills/` |
| OpenHands | `openhands` | *(not supported)* ² | *(not supported)* ² | `.agents/skills/` | `~/.agents/skills/` |
| Hermes | `hermes` | *(not supported)* ² | *(not supported)* ² | `.agents/skills/` ⁴ | `~/.hermes/skills/` ⁴ |
| Devin | `devin` | *(not supported)* ² | *(not supported)* ² | `.agents/skills/` ⁵ | `~/.agents/skills/` ⁵ |

¹ **Codex agents are TOML, not markdown.** cmx agents are markdown files with
YAML frontmatter; the Codex CLI defines subagents as standalone TOML files. When
you install an agent with `--platform codex`, cmx transforms the source markdown
into a Codex subagent document (`<name>.toml`): `name`, `description`,
`developer_instructions` (the markdown body), and `model`,
`model_reasoning_effort`, and `sandbox_mode` when the frontmatter sets them.
Codex rejects any key it does not define, so every other frontmatter entry —
including `metadata.version` — is kept at the top of the file as a
`# ---`-fenced comment block; Codex ignores it, and `cmx agent list` and
`cmx doctor` read the version back from it.

² **Skills-only platforms.** Pi, Crush, Amp, Zed, OpenHands, Hermes, and Devin
have no file-droppable agent concept (their "agents" are tool-gating profiles,
runtime delegations, executable plugins, or trigger-activated skills), so
`cmx agent install --platform <tool>` fails with a clear error. They support
skills only.

³ **Amp resolves user-scoped skills under XDG** (`~/.config/agents/skills/`)
rather than `~/.agents/skills/`. Project skills still use `.agents/skills/`.

⁴ **Hermes is global-centric.** Its auto-read source of truth is
`~/.hermes/skills/`, so cmx installs user-scoped skills there. Project skills use
the shared `.agents/skills/`, which Hermes reads only if you add it to
`skills.external_dirs` in `~/.hermes/config.yaml`.

⁵ **Devin's skill discovery is repository-scoped.** Devin (Cognition's cloud
software engineer) discovers `SKILL.md` files in the repositories connected to
it, with `.agents/skills/` as its recommended location — so **project-scoped
installs are the ones Devin actually reads**. It has no user-global discovery on
your machine; a global install lands in the shared `~/.agents/skills/` for
consistency with the cohort, but only reaches Devin once committed to a repo it
can see.

## The shared `.agents` skills convention

The `.agents/skills/` directory (project) and `~/.agents/skills/` (user) is an
emerging cross-tool standard — the [agentskills.io](https://agentskills.io)
`SKILL.md` format. opencode, Codex, Pi, Crush, Zed, OpenHands, and Devin all read
it natively, so cmx installs skills there for the whole cohort. (Amp and Hermes read
the project `.agents/skills/` too but resolve user-scoped skills elsewhere — see
notes ³ and ⁴.)

Because they read one directory, cmx treats these tools as **one group**. If one
of them gets a skill, they all get it:

- `cmx skill install <name> --platform codex` installs it for all of them.
- `update`, `list`, `info`, `diff` and `outdated` work with any of them, whichever
  one you installed it with.
- `cmx skill uninstall <name> --platform pi` removes it for all of them. There is
  no way to keep the shared copy for only some of the tools.

Output does not list all of these tools. It names only the ones that cmx has seen
on your machine. cmx has seen a tool when any of these is true:

- The configuration folder of the tool exists, such as `~/.codex` or
  `~/.config/zed`.
- cmx has a lock file entry for the tool.
- The tool is in your [managed platforms](commands.md#managed-platforms).

If cmx has seen none of them, output shows the directory instead. This affects
names only. The skill still works in a tool that you install later.

## Per-platform lock files

Each platform maintains its own lock file so installations for different tools
do not interfere with each other. For a skill in a [shared
directory](#the-shared-agents-skills-convention), an entry in any one of the
group's lock files counts for the whole group.

| Platform | Global lock file | Local lock file |
|----------|-----------------|-----------------|
| Claude Code | `~/.config/context-mixer/cmx-lock.json` | `.context-mixer/cmx-lock.json` |
| Copilot | `~/.config/context-mixer/cmx-lock-copilot.json` | `.context-mixer/cmx-lock-copilot.json` |
| Cursor | `~/.config/context-mixer/cmx-lock-cursor.json` | `.context-mixer/cmx-lock-cursor.json` |
| Windsurf | `~/.config/context-mixer/cmx-lock-windsurf.json` | `.context-mixer/cmx-lock-windsurf.json` |
| Gemini CLI | `~/.config/context-mixer/cmx-lock-gemini.json` | `.context-mixer/cmx-lock-gemini.json` |
| opencode | `~/.config/context-mixer/cmx-lock-opencode.json` | `.context-mixer/cmx-lock-opencode.json` |
| Codex CLI | `~/.config/context-mixer/cmx-lock-codex.json` | `.context-mixer/cmx-lock-codex.json` |
| Pi | `~/.config/context-mixer/cmx-lock-pi.json` | `.context-mixer/cmx-lock-pi.json` |
| Crush | `~/.config/context-mixer/cmx-lock-crush.json` | `.context-mixer/cmx-lock-crush.json` |
| Amp | `~/.config/context-mixer/cmx-lock-amp.json` | `.context-mixer/cmx-lock-amp.json` |
| Zed | `~/.config/context-mixer/cmx-lock-zed.json` | `.context-mixer/cmx-lock-zed.json` |
| OpenHands | `~/.config/context-mixer/cmx-lock-openhands.json` | `.context-mixer/cmx-lock-openhands.json` |
| Hermes | `~/.config/context-mixer/cmx-lock-hermes.json` | `.context-mixer/cmx-lock-hermes.json` |
| Devin | `~/.config/context-mixer/cmx-lock-devin.json` | `.context-mixer/cmx-lock-devin.json` |

Claude Code keeps `cmx-lock.json` (no suffix) for backward compatibility with
installations made before platform selection was introduced.
