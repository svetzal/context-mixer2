# Context Mixer

A package manager for curated agentic context — agents and skills — across AI
coding assistants.

`cmx` installs, versions, updates and reconciles agents and skills across Claude
Code, Copilot, Cursor, Codex, and a dozen other platforms.

## Documentation

The book at **<https://vetzal.ca/context-mixer2/>** covers installation,
the user guide, writing agents and skills, the command reference, and the design
documents. Start with the
[Quick Start](https://vetzal.ca/context-mixer2/getting-started/quick-start.html).

## Install

```bash
brew install svetzal/tap/cmx
```

From a checkout, `./install.sh` builds and installs `cmx` with `cargo install`.

## Where cmf and cmv went

Earlier releases also installed `cmf` and `cmv`, which worked with engineering
intents. That work now belongs to [Alloy](https://github.com/svetzal/alloy):

- [`smelt`](https://github.com/svetzal/alloy/tree/main/apps/smelt) writes
  guidance for coding agents from intents. It takes the place of `cmf`.
- [`assay`](https://github.com/svetzal/alloy/tree/main/apps/assay) checks code
  against intents. It takes the place of `cmv`.

Alloy is proprietary and has no public release yet.

The last release with `cmf` and `cmv` is
[3.4.1](https://github.com/svetzal/context-mixer2/releases/tag/v3.4.1). The
book's [installation page](https://vetzal.ca/context-mixer2/getting-started/installation.html#upgrading-from-a-release-with-cmf-and-cmv)
says what to do when you upgrade.

## Repository

- `cmx/`: the command-line tool
- `cmx-core/` — the embeddable core library, published to crates.io and twinned
  with the TypeScript port in `cmx-core-ts/`
- `book/` — the mdBook source for the documentation site

`CHARTER.md` states the project's purpose and non-goals; `AGENTS.md` holds the
quality gates, release process, and architecture map for contributors and
coding agents.

## License

MIT.
