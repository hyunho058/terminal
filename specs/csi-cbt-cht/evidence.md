# Evidence — csi-cbt-cht

## 1. Red run (before T1 edits)
Command:
```
cargo test -p term-core --no-fail-fast \
  --test tt1_csi_cbt_cht_tests \
  --test tt2_csi_line_moves_aliases_tests \
  --test tt3_csi_rep_tests \
  --test tt4_nel_vt_ff_tests \
  --test tt5_guards_and_contracts_tests
```

Results on unedited `crates/term-core/src/{grid.rs,parser.rs}`:
- `tt1_csi_cbt_cht_tests`: **0 passed, 5 failed** (`r1_1`, `r1_2`, `r1_3`, `r1_4`, `r1_5`)
- `tt2_csi_line_moves_aliases_tests`: **0 passed, 4 failed** (`r2_1`, `r2_2`, `r2_3`, `r2_4`)
- `tt3_csi_rep_tests`: **0 passed, 3 failed** (`r3_1`, `r3_2`, `r3_3`)
- `tt4_nel_vt_ff_tests`: **0 passed, 2 failed** (`r4_1`, `r4_2`)
- `tt5_guards_and_contracts_tests`: **3 passed, 0 failed** (`r5_1`, `r5_2`, `r5_3`)

## 2. Green run (after T1 edits)
Command:
```
cargo test -p term-core --no-fail-fast \
  --test tt1_csi_cbt_cht_tests \
  --test tt2_csi_line_moves_aliases_tests \
  --test tt3_csi_rep_tests \
  --test tt4_nel_vt_ff_tests \
  --test tt5_guards_and_contracts_tests
```

Results (exit code 0; 17 passed, 0 failed):
- `tt1_csi_cbt_cht_tests`: **5 passed, 0 failed** (`r1_1`, `r1_2`, `r1_3`, `r1_4`, `r1_5`)
- `tt2_csi_line_moves_aliases_tests`: **4 passed, 0 failed** (`r2_1`, `r2_2`, `r2_3`, `r2_4`)
- `tt3_csi_rep_tests`: **3 passed, 0 failed** (`r3_1`, `r3_2`, `r3_3`)
- `tt4_nel_vt_ff_tests`: **2 passed, 0 failed** (`r4_1`, `r4_2`)
- `tt5_guards_and_contracts_tests`: **3 passed, 0 failed** (`r5_1`, `r5_2`, `r5_3`)

## 3. Workspace build, test, lint, and formatting gates
- `cargo test --workspace`: **exit 0** (2,615 passed, 0 failed, 20 ignored across all workspace crates, integration suites, and doc-tests)
- `cargo clippy --workspace --all-targets -- -D warnings`: **exit 0** (0 warnings)
- `cargo fmt --check`: **exit 0** (no formatting diffs)

## 4. Mutation check
Command:
```
git diff origin/main -- crates/term-core/src/grid.rs crates/term-core/src/parser.rs > /tmp/csi_cbt_cht.diff
cargo mutants --in-diff /tmp/csi_cbt_cht.diff -j 4 --cargo-test-arg -p --cargo-test-arg term-core
rm -f /tmp/csi_cbt_cht.diff
```

Results (exit code 0):
- **Mutants tested**: 31 (in `crates/term-core/src/grid.rs` and `crates/term-core/src/parser.rs`)
- **Caught**: 31
- **Missed (survivors)**: **0**
- **Unviable**: 0
- **Timeout**: 0

## 5. PR #74 review follow-up (CNL / CPL / VPR scroll-region clamping)
- Updated `CNL` (`CSI Pn E`), `CPL` (`CSI Pn F`), and `VPR` (`CSI Pn e`) to clamp to `scroll_bottom` / `scroll_top` when starting inside/at-or-before the margin (`Grid::cursor_down_clamped`, `Grid::cursor_prev_line`), leaving pre-existing `CUU`/`CUD` (`A`/`B`) untouched.
- Updated `crates/term-core/tests/tt2_csi_line_moves_aliases_tests.rs` and added `Grid` unit coverage for region boundaries.
- Re-verified `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings), `cargo fmt --check`, and `cargo mutants --in-diff` on `crates/term-core/src/{grid.rs,parser.rs}`: **35/35 caught, 0 missed (survivors)**.
