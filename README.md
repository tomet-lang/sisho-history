<!-- Generated from tmtroot/readme.tmt. Edit that, then `tomet export .`. -->

# Sisho History

A friendly history viewer for a Tomet vault, over git and jj.

## Overview

`sisho-history` shows a vault's past by note rather than by repository, in the words of a note taker: "save point" instead of commit, "view this moment" instead of checkout, "restore" instead of revert. It runs standalone as `sisho-history`, or through the `sisho` orchestrator as `sisho history`.

It does not replace lazygit or lazyjj. Branching, rebasing, conflict resolution and remote operations are left to them.

The full CLI and architecture specification is at [tmtroot/spec/cli/history.tmt](tmtroot/spec/cli/history.tmt).

## Usage

```bash
sisho-history                       # launch TUI for "." (not built yet)
sisho-history save -m "draft notes" # record a new save point
sisho-history log                   # list vault-wide save points
sisho-history log notes/idea.tmt    # trace one note across renames
sisho-history show notes/idea.tmt@ID # view a note at a past save point
sisho-history trash                 # list deleted notes
sisho-history restore notes/idea.tmt@ID # restore and record a new save point
```

Pass `-C, --vault <PATH>` before or after a subcommand to inspect a vault outside the current directory.

Exit codes:

- **`0`**: ok
- **`1`**: could not do what was asked (missing note/save point, non-vault directory, or backend failure)
- **`2`**: usage error (invalid flags, malformed `NOTE@ID`, or empty save message)

## Status

- **VCS layer (`sisho-history-vcs`)**: Git and jj backends behind one `Backend` trait.
- **Core model (`sisho-history-core`)**: Note timelines, moment viewing with UTF-8/binary detection, non-destructive restore-then-save, and AST-based structural `.tmt` diffs with LCS line-diff fallback.
- **CLI (`app`)**: Non-interactive `log`, `show`, `trash`, `restore`, and `save` subcommands.
- **TUI (`sisho-history-tui`)**: Planned (Phase 3).

## Workspace Layout

- `app` (`sisho-history`) -- Main CLI binary. Layer 3.
- `crates/sisho-history-tui` (`sisho-history-tui`) -- Ratatui terminal UI (planned). Layer 2.
- `crates/sisho-history-core` (`sisho-history-core`) -- Note-centred `History` service and structural `NoteDiff` model. Layer 1.
- `crates/sisho-history-vcs` (`sisho-history-vcs`) -- Git and jj backends behind `Backend`. Layer 0.

## Planned

- Interactive TUI (`sisho-history-tui`) for browsing timelines, structural diffs, and past vault moments.
- How `tomet check` and `check-links` results changed over time.

