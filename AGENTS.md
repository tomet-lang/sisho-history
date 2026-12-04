<!-- Generated from tmtroot/agents.tmt. Edit that, then `tomet-convert .`. -->

# Sisho History

## Core Philosophy & Principles

### Precedence of Instructions

The rules in this document serve as the project baseline and defaults. Explicit instructions given by the user in a conversation always take precedence over these defaults.

### User-First Design over Developer Convenience

Always prioritize the end-user experience, syntax ergonomics, and API design.
If there is tension between developer or implementation convenience and user simplicity, user simplicity must always win. Never compromise user experience just because an implementation is easier.

### Resist Path-of-Least-Resistance & Legacy Bias

The existing implementation is never a justification or reason for new design choices.

- Do not justify decisions with "it is already implemented this way, so let's stick with it."
- Prioritize architectural beauty, elegance, and long-term correctness over the path of least resistance.
- Understand the existing context thoroughly, but never take shortcuts or settle for lazy patches.

### Transparent Execution

Always state what you intend to do before doing it. Never execute non-trivial actions or commands silently.

## Single Source of Truth & Documentation

### Never edit `.md` directly

All Markdown files (`README.md`, `AGENTS.md`, `CONTRIBUTING.md`) are generated build artifacts, not source files. `CLAUDE.md` is the one exception: it holds only the line `@AGENTS.md`.

- Never edit a generated `.md` file directly.
- Always edit the corresponding `.tmt` file under `tmtroot/`.
- Run `just docs` to regenerate the Markdown artifacts, and verify with `just docs-check`.
- Direct edits to generated `.md` files will be overwritten and will fail lint checks.

## What this is

`sisho-history` is a friendly history viewer for a Tomet vault, over git and jj. It looks at a vault by note rather than by repository, and speaks of "save points" rather than commits. It runs standalone as `sisho-history` or via `sisho` as `sisho history`.

The rules that follow:

- `sisho-history` depends on no internal `sisho` crate (only `sisho-sdk` for `--sisho-extension-info`). It reaches `git`, `jj` and `tomet` across process boundaries.
- Version control sits behind one backend trait in `sisho-history-vcs`; nothing above it knows whether the vault is under git or jj.
- Restoring never destroys: a restore is recorded as a new save point. Branching, rebasing, conflict resolution and remote operations are out of scope; hand those to lazygit or lazyjj.
- The workspace enforces a 4-layer dependency hierarchy (see [.writ.tmt](.writ.tmt)): Layer 0 (`sisho-history-vcs`), Layer 1 (`sisho-history-core`), Layer 2 (`sisho-history-tui`), Layer 3 (`app`). Only `sisho-history-vcs` may use `std::process`, and only `sisho-history-tui` may use `ratatui` or `crossterm`.

Read `CONTRIBUTING.md` for the contribution workflow, commit conventions, and verification steps.

## Language

Write code comments and documentation in English. Do not use Japanese in code.

## Environment & Tooling

All commands, builds, and tests must run within the Nix development environment (via `direnv` or `nix develop`). Assume this environment is active and rely on the tools provided by the flake, rather than assuming or relying on global host toolchains.

## Commits & Version Control (jj)

The repository uses Jujutsu (`jj`) in colocated mode with Git.

- Favor a branchless workflow. Do not create named Git branches for regular agent tasks.
- All commit messages must follow the convention in `CONTRIBUTING.md`: `type(scope): description`.
- Use `jj describe -m "..."` to set commit messages, and `jj new` to advance to subsequent revisions.
- Always pass `--no-pager` to `jj` subcommands.
- Do not put `Claude-Session:` or `Co-Authored-By:` trailers in commit messages.

