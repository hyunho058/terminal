# Evidence — csi-private-marker-u (T1)

All runs 2026-11-29, branch `fix/csi-private-marker-u`, HEAD `1e7f38f` (uncommitted tree).

## R0.3 — red before green
`cargo test -p term-core --no-fail-fast --test tt1_csi_intermediate_guard_tests --test tt2_csi_kept_forms_tests --test tt3_claude_trust_dialog_replay_tests`

**Before the edit** (parser.rs = origin/main):
- TT1: 0 passed, 8 failed. All of R1.1–R1.8 failed.
- TT2: 8 passed, 1 failed. Only `r2_3_question_with_second_intermediate_j_erases_nothing` failed.
- TT3: 1 passed, 1 failed. `r3_1_fixture_is_the_sanitized_capture` passed;
  `r3_2_to_r3_4_capture_replay_moves_selection_on_menu_rows` failed at its first
  cursor check (got (1,0), expected (16,1)).

This is exactly the expected red set (all of R1, R2.3, R3.2–R3.4). There are no
differences.

**After the edit**: TT1 8/8, TT2 9/9, TT3 2/2 passed.

## R0.5 — workspace gates
- `cargo test --workspace --no-fail-fast`: 2595 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean (local toolchain;
  CI's clippy is newer).
- `cargo fmt --check`: clean.

## R0.4 — mutation
`cargo mutants -p term-core --in-diff <(git diff origin/main -- crates/term-core/src/parser.rs) -j 4`
→ **6 mutants, 6 caught, 0 missed** (survivor count: 0):
- `csi_dispatch` → `()`
- `delete !` (both negations on the guard line)
- `intermediates == [b'?']` → `!=`
- `&&` → `||` (both)

## R0.1 — diff scope
`git diff origin/main -- crates/term-core/src/parser.rs` changes only the guard after
the `?` `h`/`l` block (+21 / −7, of which 2 code lines replace 1). The `h`/`l` block is
untouched.

## R3.3 / R3.4 red observations (added at the loop's Gate 3)
The TT3 replay merges R3.2–R3.4 into one test, so on the unfixed parser it stopped at
R3.2's cursor check, and R3.3/R3.4 were not observed failing *through that test*. The
pre-fix values for all three cut points were measured separately, by replaying the same
capture through `term_core::Terminal` on the unedited parser (spec Research, "The
capture, replayed"):
- **after ↓**: row 1 `   No, exit`, row 2 `─❯─Yes, I trust this folder──…`, rows 16/17
  unchanged, cursor (2,1). R3.3 expects rows 1/2 empty / rule, rows 16/17 swapped,
  cursor (17,1).
- **after ↑**: row 1 ` ❯ No, exit`, row 2 `─ ─Yes…`, cursor (1,1). R3.4 expects (16,1).

Every R3.3 and R3.4 assertion on rows 1, 2, 16, 17 and the cursor would fail on the
unfixed parser. A TT revision that splits the test, so each chunk fails on its own, is a
follow-up.

## Fixture name
D5/R3.1 name `crates/term-core/tests/fixtures/claude_trust_dialog_81x28.bin`. The
committed file is `…/fixtures/tt3_claude_trust_dialog_81x28.bin`, because the
orchestrator requires every TT-created file to start with `tt{n}_`. The content is
byte-identical (`cmp`, SHA-256 `e629f376…`).
