# Loop Contract: file-tree-browser

**Goal:** the implementation meets `specs/file-tree-browser/spec.md` › Requirements.

The criteria are the spec's own ("Done when" and the Tasks preamble), which the user approved on
2026-12-15. No separate approval was asked for.

## Gate 1: Pass/Fail
- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `cargo build --release`
- the acceptance tests are unchanged since their writers delivered them

## Gate 2: Quantitative
- surviving mutants in `file_tree.rs`, `tree_view.rs` and the functions T5 changed: 0
- changes to `Cargo.lock`, any `Cargo.toml` and `crates/term-core`: 0

## Gate 3: Qualitative (separate checker, each at least 8/10)
- spec alignment: every non-manual sub-requirement is met by the code and proved by a test
- the documentation is true of the code
- fit with the codebase's patterns, and readability

## Out of scope
- R0.1, R0.2, R0.3 and R7.5: manual checks in the running app, for the user

## Lessons
(none)
