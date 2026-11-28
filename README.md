<!-- Generated from tmtroot/readme.tmt. Edit that, then `tomet export .`. -->

# Sisho History

A friendly history viewer for a Tomet vault, over git and jj.

## Overview

`sisho-history` shows a vault's past by note rather than by repository, in the words of a note taker: "save point" instead of commit, "view this moment" instead of checkout, "restore" instead of revert. It is a terminal UI that runs standalone as `sisho-history [path]`, or through the `sisho` orchestrator as `sisho history [path]`.

It does not replace lazygit or lazyjj. Branching, rebasing, conflict resolution and remote operations are left to them.

## Status

Scaffold only. The backend trait and vault detection exist; the interface does not.

## Planned

- The history of one note, with structural differences (headings, links, metadata) instead of line differences.
- Viewing the vault as it was at a past moment.
- Restoring a note or a past version, always recorded as a new save point.
- Recovering deleted or renamed notes.
- How `tomet check` and `check-links` results changed over time.

