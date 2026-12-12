# Installation

## Homebrew (macOS and Linux)

```bash
brew tap svetzal/tap
brew install cmx
```

## From GitHub Releases

Download the latest binary for your platform from [GitHub Releases](https://github.com/svetzal/context-mixer2/releases).

| Platform | Archive |
|----------|---------|
| macOS (Apple Silicon) | `cmx-darwin-arm64.tar.gz` |
| macOS (Intel) | `cmx-darwin-x64.tar.gz` |
| Linux (x64) | `cmx-linux-x64.tar.gz` |

Extract the archive and place `cmx` somewhere on your `PATH`:

```bash
tar xzf cmx-darwin-arm64.tar.gz
sudo mv cmx /usr/local/bin/
```

## From source

```bash
git clone https://github.com/svetzal/context-mixer2.git
cd context-mixer2
./install.sh
```

`install.sh` installs `cmx` with the `llm` feature, and refreshes zsh
completions at `~/.zfunc/_cmx` when `~/.zfunc/` already exists.

## Shell completions

`cmx completions <shell>` writes the generated completion script to stdout.
Supported shells are `bash`, `zsh`, `fish`, `elvish`, and `powershell`.

Zsh:

```bash
mkdir -p ~/.zfunc
cmx completions zsh > ~/.zfunc/_cmx
```

Then add `~/.zfunc` to `fpath` and run `autoload -Uz compinit && compinit`.

Bash:

```bash
cmx completions bash | sudo tee /etc/bash_completion.d/cmx >/dev/null
```

## Verify installation

```bash
cmx --version
```

## Upgrading from a release with cmf and cmv

Releases up to 3.4.1 also installed `cmf` and `cmv`. Their work moved to
[Alloy](https://github.com/svetzal/alloy):

| To do this | Before | Now |
| --- | --- | --- |
| Write guidance for coding agents from intents | `cmf` | [`smelt`](https://github.com/svetzal/alloy/tree/main/apps/smelt) |
| Check code against intents | `cmv` | [`assay`](https://github.com/svetzal/alloy/tree/main/apps/assay) |

Alloy is proprietary and has no public release yet.

`smelt` writes a section in the project's `AGENTS.md`. It does not install an
agent or a skill, as `cmf` did.

The last release with `cmf` and `cmv` is
[3.4.1](https://github.com/svetzal/context-mixer2/releases/tag/v3.4.1). Its
archives stay available if you still need them.

How the two commands leave your machine depends on how you installed them:

- **Homebrew**: `brew upgrade cmx` removes them.
- **`install.sh` or `cargo install`**: run `cargo uninstall cmf cmv`.
- **A release archive**: delete the two files from your `PATH`.

Agents and skills that you installed with `cmf` keep working, and `cmx` still
manages them. `cmx doctor` counts them as tracked. `cmx list` shows their source
as `bundled:<name>` with the status `source missing`, because there is nothing
to update them from. Remove one with `cmx agent uninstall <name>` or
`cmx skill uninstall <name>`, and add `--local` if you installed it in a
project.

`cmx` does not read `.context-mixer/cmf-manifest.json` or `cmv.toml`. You can
delete them from your projects when you no longer use `cmv`.
