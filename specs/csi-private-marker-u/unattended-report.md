# Unattended report — csi-private-marker-u

## Orchestration Complete

**Pattern**: Sequential Pipeline. Rule 1.2 picked Ralph Loop: excluding TTs, `step_count` = 1
(T1 only), `parallelizable` = 1, and there are no `[infra]` tasks. The spec has TT tasks, so the
single implementation task ran as a Sequential Pipeline instead: TT1–TT3 first, as parallel
subagents, then T1, then loop as the Phase 3.5 verifier.
**Tasks**: 4 completed (TT1, TT2, TT3, T1), 0 parked
**Result**: `csi_dispatch` now runs a plain arm only for an intermediate-free CSI, plus
`CSI ? Ps J/K`. `ESC[?u` no longer restores the saved cursor, and the replayed Claude Code
trust dialog updates its own menu rows (16/17).
**Verification**: passed (2 iterations)
**Commit**: on `fix/csi-private-marker-u`, see `git log -1`

## What changed
- `crates/term-core/src/parser.rs`: the `>`/`<`/`=` early return is replaced by one guard,
  `intermediates.is_empty() || (intermediates == [b'?'] && action ∈ {J,K})`, with its comment
  (D1–D3). The `?` `h`/`l` block is untouched.
- New acceptance tests:
  - `crates/term-core/tests/tt1_csi_intermediate_guard_tests.rs` (R1, 8 tests)
  - `tt2_csi_kept_forms_tests.rs` (R2, 9 tests)
  - `tt3_claude_trust_dialog_replay_tests.rs` (R3, 2 tests)
  - `tests/fixtures/tt3_claude_trust_dialog_81x28.bin` (the sanitized capture)
- `specs/csi-private-marker-u/`: `spec.md`, `loop.md`, `evidence.md`, the sanitized capture
  copy, and this report.

## Requirement check (Phase 3.4 round 0, and the recheck after the gate)
All 23 in-scope GWTs were `met` in both checks, first met in round 0. No re-dispatch rounds.
- R0.1–R0.5: met, grounds read, ok
- R1.1–R1.8, R2.1–R2.6, R3.1–R3.4: met, grounds test, ok

grounds: test 18 / read 5

BLOCKED: (none). FENCED: (none).

## Evidence
- **Red before green** (`evidence.md`). On the unedited parser, every R1 test, R2.3, and the
  R3.2–R3.4 replay failed. The R2 controls and R3.1 passed. After the fix, 19/19 pass.
- **Workspace**: `cargo test --workspace` 2595 passed / 0 failed. `cargo clippy --workspace
  --all-targets -- -D warnings` and `cargo fmt --check` are clean.
- **Mutation**: `cargo mutants -p term-core --in-diff` found 6 mutants, all 6 caught (survivor
  count 0).
- **Loop gates**: Gate 1 all green; Gate 2 TT 19/19, mutants 0 missed, TT hashes 4/4, 0 lines
  changed outside the guard; Gate 3, scored by a separate checker:
  - spec alignment 10;
  - comment quality 9 (raised from 8 by an auto-fix: "~14 rows" → the measured "15 rows, menu
    rows 16/17 drawn on rows 1/2");
  - architecture fit 9;
  - test fidelity 7.

## Follow-ups (not fixed; outside this run's fence)
- **TT3 merges R3.2–R3.4 into one test.** On the unfixed parser it stops at R3.2's cursor check,
  so R3.3/R3.4 were seen failing only through the Research replay, not through the test (recorded
  in `evidence.md`). Splitting it, and adding the `QUERY_U_AT` offset check D5 names to the replay
  test, needs a TT revision.
- **The fixture is named `tt3_claude_trust_dialog_81x28.bin`, not the spec's
  `claude_trust_dialog_81x28.bin`.** TT-created files must start with `tt{n}_`. The content is
  byte-identical (`cmp`, SHA-256 `e629f376…`).
- **The two `?` matching rules differ.** The untouched `?` `h`/`l` block still matches on
  `intermediates.first() == Some(&b'?')`, so a hypothetical `CSI ? 1 $ h` still flips a mode,
  while the new guard requires `?` alone. The spec's Constraints forbade editing that block.
- The spec's Known Gaps still hold: queries go unanswered (no reply channel), and the fixture is
  one Claude Code version and layout.

## Next step for the person
1. **R0.2, manual.** Run `/run-term`, start `claude` in a fresh untrusted folder, and press ↓
   then ↑ on the trust dialog. The `❯` should move between the dialog's own two rows, nothing
   should be drawn over the yellow top rule, and no cursor block should appear under the prompt.
2. Review the commit (`git show`) and push / open a PR yourself. This run never pushes.

## Run facts
- Branch: `fix/csi-private-marker-u`. Base HEAD `1e7f38f`.
- Spec Review: PASS after 3 reviews (see `spec.md` › Spec Review).
- `Status: assumed` decisions: D1 (inverted guard, widened from the request's "add `?` to the
  marker list" at L2 review), D3, D4, D7.
- Parked tasks: (none). Files reverted by the TT snapshot check: (none). Files restored from
  blobs: (none). Acceptance tests from an earlier spec, removed: (none).
- Not committed: `specs/csi-private-marker-u/gwt-tests.md` and `requirement-check.md`, this
  run's resume ledgers.
