# Sisho-history development tasks.

default:
    @just --list

build:
    cargo build --workspace

test:
    cargo test --workspace

# Generate and update all derived documentation across the workspace.
docs:
    twrit check --fix .
    tomet-convert .
    tomet format -i .

# Check that all documents parse, format cleanly, and match export targets.
docs-check:
    tomet check .
    tomet format --check .
    tomet-convert --check .
    twrit check .
    catasto check .
