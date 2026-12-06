# loop.md — Loop Contract

> The supervisor document for `specs/file-viewer` (read-only file viewer). The
> implementation (T1–T7) is complete; this contract verifies it.

## Goal
The file viewer in `specs/file-viewer/spec.md` meets every automated requirement in
R1–R12, without violating decisions D1–D11, the spec's Constraints, or the project rules
in `.claude/rules/*`.

## Scope & non-goals
- **In:** every file T1–T7 touched or created:
  - `crates/term-core/src/{links,lib}.rs`;
  - `crates/app/src/{hyperlink,input,terminal_app,seam,rename,lib,clipboard,file_doc,highlight,viewer}.rs`;
  - `crates/renderer/src/{link_layer,lib,file_view_model,file_view_layer}.rs`;
  - `crates/app/Cargo.toml`;
  - the new test files, and the three updated tests `wiring.rs`, `tt1_graph_keys.rs` and
    `tt3_graph_monitor.rs`.

  The loop may also add tests for code that is in scope.
- **Out:**
  - committing or pushing;
  - driving the GUI.

  The manual GWTs R0.1, R0.2 and R4.2 are listed for the human; no gate covers them.

---

## Gate 1 — Pass/Fail  (100% required, binary)

| Check | Command |
|-------|---------|
| build | `cargo build --workspace` |
| lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| format | `cargo fmt --check` |
| tests | `cargo test --workspace`. A failure in a test that spawns a real zsh is re-run once and attributed against HEAD before it counts. |
| dependency direction | `cargo tree -p term-core -e normal \| grep -cE '(wgpu\|winit) '` prints 0 |
| typecheck | N/A. Rust's type checking is covered by build and clippy. |

## Gate 2 — Quantitative  (measured vs threshold)

| Metric | Threshold | How measured |
|--------|-----------|--------------|
| Non-manual sub-requirements R1–R12 with no test that names them | 0 | grep each `rN_M` id across test function names in `crates/*/{src,tests}` |
| GPU pixel tests actually executed | 4/4 in `file_view_frame.rs` ran, not skipped | the test output, with `SKIP_GPU_TESTS` unset |
| Release binary growth vs baseline d9c9808 (9,539,728 bytes, measured in T5) | ≤ 12,582,912 bytes (R10.5) | `cargo build --release -p app`, then the size of `target/release/crewterm` |
| `unwrap()` outside `#[cfg(test)]` in the new source files | 0 | scan `file_doc.rs`, `highlight.rs`, `viewer.rs` and `file_view_layer.rs` above their test modules, plus the non-test hunks of the diff |

> Mutation survivors (`cargo mutants`) are the spec's post-work item and are not gated
> here.

## Gate 3 — Qualitative  (score + grounds + action)
Score each item /10. A score alone is invalid: grounds and an action are mandatory. The
bar is ≥ 7.

- **Spec alignment.** D1–D11 match the code:
  - keys, search model, IME and paste;
  - resolve walk and cache;
  - worker bounds and closes;
  - layout and anchor;
  - messages;
  - URL ⌘-click unchanged;
  - priority 400 / z 120.
- **Architecture fit.** The change uses the Overlay seam and the worker+wake pattern,
  keeps the renderer window-agnostic and term-core pure, and keeps the UI thread free of
  file reads.
- **Error handling & robustness.** No panics on bad input; every stated bound is
  enforced; the worker exits on close at every phase; no `unwrap` outside tests.
- **Naming / readability.** Comments state why, and none says anything false.

---

## Autonomy Boundary

**✅ Auto-fix (stay in the loop):**
- lint, type and format fixes;
- missing tests for code in scope;
- docs and comments;
- local renames;
- refactors that preserve behaviour;
- bug fixes that make the code match the approved spec.

**🛑 STOP — call a human (escalate):**
- DB schema changes
- Migrations that can lose data
- Auth, permission or access-control policy changes
- Payment or security-sensitive changes (secrets, crypto, billing)
- Anything that conflicts with this contract's Goal or with an approved decision or
  requirement in the spec

## Exit criteria
The loop exits only when **every** gate above passes and the Evidence Report is emitted.
Hitting a 🛑 boundary ends the loop in escalation, not completion.

---

## Lessons  (self-learning — carried across runs of THIS contract)

### L1 — Stated resource bounds are enforced, not assumed
- cause: gate-fail
- source: human-approved
- form: gate3-item
- status: active
- check: Every resource bound the spec states (file size, sniff size, probe count, chunk/stride sizes, match cap, threads alive after close) is enforced by code a test can break, not argued "by construction".
- note: carried over from the discarded image-viewer run on this branch (2026-11-30). There, D6's "at most two decodes" was false under chord auto-repeat, and a resize allocated far past its stated cap.

### L2 — Every automated sub-requirement has a test named by its id
- cause: gate-fail
- source: human-approved
- form: gate1-command
- status: active
- check: python3 specs/file-viewer/check_test_ids.py
- note: In iteration 1, R10.1–R10.4's tests existed but did not carry their ids. Two hand-rolled shell greps then reported false results (ugrep regex syntax; zsh word splitting). The script is the reliable form.
