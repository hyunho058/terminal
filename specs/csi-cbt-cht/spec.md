# Spec: csi-cbt-cht

## Meta
- **Created**: 2026-12-06
- **Type**: dev
- **Status**: approved
- **Mode**: unattended
- **Approved by**: unattended (request marker)
- **Approved at**: 2026-12-06

## Goal
Fix unimplemented CSI cursor-movement sequences in `term-core`, specifically CBT (`CSI Pn Z`, Cursor Backward Tabulation) and CHT (`CSI Pn I`, Cursor Horizontal Tabulation), which are currently dropped in `crates/term-core/src/parser.rs` and cause horizontal cursor misalignment and unintended line wraps in `agy` (and any client relying on `TERM=xterm-256color` terminfo `cbt=\E[Z` and hardware tab stops). Also implement the other standard ECMA-48 / xterm cursor, edit, ESC, and C0 sequences currently dropped in `parser.rs`: `CSI Pn E` (CNL), `CSI Pn F` (CPL), ``CSI Pn ` `` (HPA), `CSI Pn a` (HPR), `CSI Pn e` (VPR), `CSI Pn b` (REP), `ESC E` (NEL), and C0 `0x0B`/`0x0C` (VT/FF).

## Non-goals
- Installing or overwriting `/Applications/Crewterm.app` on the host machine (side note in request; app bundle rebuild/install is left to the user after merging) (inferred)
- Implementing unrelated terminal features, new terminfo entries, or renderer/UI changes outside `term-core` parser and screen cursor/tab-stop handling (inferred)
- Changing `TERM=xterm-256color` advertisement in `pty.rs` (inferred)

## Confirmed Goal
Implement missing standard ECMA-48 / xterm cursor-movement, repeat, newline, and tab-stop sequences in `term-core` (`CBT` `CSI Pn Z`, `CHT` `CSI Pn I`, `CNL` `CSI Pn E`, `CPL` `CSI Pn F`, `HPA` ``CSI Pn ` ``, `HPR` `CSI Pn a`, `VPR` `CSI Pn e`, `REP` `CSI Pn b`, `NEL` `ESC E`, and C0 `0x0B`/`0x0C` `VT`/`FF`, plus verifying tab-stop reset/management such as `CSI ? 5 W` / `HTS` / `TBC` as needed for accurate tab movement (inferred)).
Scope: Included — `crates/term-core` parser dispatch, screen/terminal state operations (tab stops, cursor movement, wrap-pending reset, last graphic character tracking for REP), and comprehensive unit/regression tests covering each sequence and the `agy` 138-column CBT wrap regression scenario (inferred). Excluded — modifying `/Applications/Crewterm.app`, changing `TERM` advertisement, or altering GPU/UI rendering outside `term-core` (inferred).
Done when: All listed CSI, ESC, and C0 sequences are handled in `term-core` with ECMA-48/xterm-compliant clamping, default parameter (`Pn=0` -> `1`), intermediate-byte guarding, and pending-wrap behavior; regression tests reproducing the `agy` `CSI 3 Z` / `CSI 9 Z` scenarios and testing every newly implemented sequence pass; and the workspace test suite (`cargo test`) and lint/clippy checks pass cleanly (inferred).

## Research
- `crates/term-core/src/pty.rs:261`: PTY spawns `/bin/zsh` with `TERM=xterm-256color`, whose terminfo advertises `cbt=\E[Z` (Cursor Backward Tabulation) and standard ECMA-48 cursor sequences.
- `crates/term-core/src/parser.rs:485-488`: `Performer::csi_dispatch` guards all plain CSI arms with `if !intermediates.is_empty() && !selective_erase { return; }` (commit `d9c9808`), so any newly added plain CSI arms automatically ignore sequences with private markers (`?`, `>`, `<`, `=`) or intermediates (`SP`, `$`, etc.), including `CSI ? 5 W`.
- `crates/term-core/src/parser.rs:489-596`: Plain CSI `match action` currently handles `H`/`f`, `A`/`B`/`C`/`D`, `G`/`d`, `J`, `r`, `s`/`u`, `S`/`T`, `L`/`M`, `@`/`P`/`X`, `K`, `m`; it drops `Z` (CBT), `I` (CHT), `E` (CNL), `F` (CPL), `` ` `` (HPA), `a` (HPR), `e` (VPR), and `b` (REP) into `_ => {}`.
- `crates/term-core/src/parser.rs:269-277`: `Performer::execute` handles C0 `\n` (0x0A), `\r` (0x0D), `0x08` (BS), `\t` (0x09) and drops `0x0B` (VT) and `0x0C` (FF).
- `crates/term-core/src/parser.rs:299-350`: `Performer::esc_dispatch` guards `!intermediates.is_empty()` and handles `D` (IND), `M` (RI), `7` (DECSC), `8` (DECRC), `c` (RIS); it drops `E` (NEL).
- `crates/term-core/src/grid.rs:644-649`: `Grid::tab()` implements fixed every-8-column tab stops (`(col / 8 + 1) * 8`, clamped to `cols - 1`, clearing `pending_wrap`). No custom tab-stop table (`HTS`/`TBC`) exists; fixed 8-column stops match `CSI ? 5 W` (DECST8C).
- `crates/term-core/src/grid.rs:651-664`: `Grid::move_to(col, row)` clamps to `(cols - 1, rows - 1)` and clears `pending_wrap`. Doc comment establishes the invariant that every cursor repositioning routes through `move_to` (or explicitly clears `pending_wrap` when scrolling may occur, as in `line_feed` and `reverse_index`).
- `crates/term-core/src/grid.rs:526-596`: `Grid::print(ch)` handles Unicode display width (`unicode_width`), deferred wrap (`pending_wrap`), DECAWM (`autowrap`), wide-pair breaking (`break_wide_pair_at`), and active pen (`pen_fg`/`pen_bg`/`pen_attrs`). It does not currently record the preceding graphic character for `CSI Pn b` (REP).
- `crates/term-core/src/grid.rs:630-637`: `Grid::line_feed()` clears `pending_wrap`, scrolls the active DECSTBM region via `feed_scroll()` when `cursor.row == scroll_bottom`, and otherwise increments `cursor.row` if `cursor.row + 1 < rows` (leaving cursor put if below the scroll region on the last row).
- `crates/term-core/src/lib.rs:46-210`: Public facade `Terminal` exposes `Terminal::new`, `advance(&[u8])`, `snapshot()`, `pending_wrap()`, `scroll_region()`, `autowrap()`, `history_len()`, etc.; integration tests in `crates/term-core/tests/tt*.rs` test behavior through `Terminal`.
- `CLAUDE.md:48-67`, `.cargo/mutants.toml:1-60`: Project verification commands are `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and scoped mutation testing via `cargo mutants` (installed at `/Users/hyunhokim/.cargo/bin/cargo-mutants`). `term-core` must remain GPU-free (`no-gui-crates`, `dependency-direction`), and no `unwrap()` is allowed outside tests.

## Decisions

### D1: Fixed 8-column tab stops for HT, CHT (`CSI Pn I`), and CBT (`CSI Pn Z`)
- **Status**: assumed
- **Rationale**: Keep fixed every-8-column tab stops (`0, 8, 16, ...`) rather than adding a dynamic per-column tab-stop table (`HTS` `ESC H` / `TBC` `CSI Ps g` / `DECST8C` `CSI ? 5 W`). `Grid::tab_forward(&mut self, n: u16)` computes `(col / 8).saturating_add(n.max(1)).saturating_mul(8).min(self.cols - 1)` and routes through `move_to(target_col, row)` (clamping to `cols - 1`, never wrapping/scrolling, clearing `pending_wrap`); existing `Grid::tab()` delegates to `tab_forward(1)` (also removing the latent `u16` overflow in `(col / 8 + 1) * 8`). `Grid::tab_backward(&mut self, n: u16)` computes `if col == 0 { 0 } else { ((col - 1) / 8).saturating_sub(n.max(1) - 1) * 8 }` and routes through `move_to(target_col, row)` (clamping to `0`, staying on the current row, clearing `pending_wrap`). `CSI ? 5 W` (DECST8C) remains ignored by the existing `?` guard in `parser.rs:485-488`, which is exact because stops are permanently every 8 columns. **Rejected alternative (and steelman)**: A dynamic tab-stop `Vec<bool>` with `HTS`/`TBC`/`DECST8C` plus resize/RIS lifecycle — a strong counterargument is that programs setting custom stops (e.g., `tabs 4` or `ESC H`) will land on 8-column stops instead of custom ones. Rejected here because (1) `agy` explicitly resets stops to every 8 columns (`CSI ? 5 W`) and `xterm-256color` terminfo advertises `it#8`, (2) `HTS`/`TBC` are not in the request's sequence list, and (3) encapsulating the calculation inside `tab_forward`/`tab_backward` allows dropping in a dynamic table later without changing parser dispatch or any public signature.

### D2: CNL (`CSI Pn E`), CPL (`CSI Pn F`), and VPR (`CSI Pn e`) clamp to DECSTBM scroll-region margins when starting inside/at-or-before the margin without scrolling
- **Status**: resolved (updated per PR #74 review)
- **Rationale**: `CSI Pn E` (CNL) and `CSI Pn e` (VPR) call `Grid::cursor_down_clamped(n, reset_col)`: when `cursor.row <= scroll_bottom`, clamp to `scroll_bottom`; when already below `scroll_bottom`, clamp to `rows - 1` (never scrolling, clearing `pending_wrap`, setting col 0 for CNL or keeping col for VPR). `CSI Pn F` (CPL) calls `Grid::cursor_prev_line(n)`: when `cursor.row >= scroll_top`, clamp to `scroll_top`; when already above `scroll_top`, clamp to `0` (never scrolling, clearing `pending_wrap`, setting col 0). This matches xterm so an app with `CSI t;b r` and a status line below or header above the region cannot have `CNL`/`CPL`/`VPR` escape the region and overwrite it. Existing `CUU` (`A`) and `CUD` (`B`) predate this PR and are left unchanged.

### D3: HPA (``CSI Pn ` ``) and HPR (`CSI Pn a`) share plain CSI arms with CHA (`G`) and CUF (`C`); VPR (`CSI Pn e`) dispatches via `cursor_down_clamped`
- **Status**: resolved (updated per PR #74 review)
- **Rationale**: Merge `` '`' `` with `'G'` (absolute 1-based column, clamped to `cols - 1`) and `'a'` with `'C'` (relative right, clamped to `cols - 1`) in `Performer::csi_dispatch`. Dispatch `'e'` (VPR) through `Grid::cursor_down_clamped(first.unwrap_or(1), false)` so it matches `CUD` on a full screen while stopping at `scroll_bottom` inside a DECSTBM region (D2). Default `Pn` is `1` and `0` maps to `1`; all route through `move_to`, clearing `pending_wrap`.

### D4: REP (`CSI Pn b`) tracks `last_printed: Option<char>` on `Grid` and replays through `Grid::print`
- **Status**: assumed
- **Rationale**: Add `last_printed: Option<char>` (initially `None`, excluded from `GridSnapshot`) to `Grid`. `Grid::print(ch)` records `self.last_printed = Some(ch)` only after the character passes display-width and margin-fit checks and is written to the grid (so dropped zero-width chars, over-wide chars when `w > cols`, or un-wrappable wide chars under `?7l` do not overwrite it). `Grid::repeat_char(&mut self, n: u16)` is a no-op when `last_printed` is `None`; otherwise it calls `self.print(ch)` `n.max(1)` times, automatically inheriting active SGR pen, DECAWM autowrap, deferred wrap (`pending_wrap`), DECSTBM scroll-on-wrap, double-width leader+spacer handling, and `break_wide_pair_at`. `last_printed` is cleared to `None` only on RIS (`ESC c`). It is NOT cleared by erase display (`CSI 2 J` / `CSI 3 J`, which go through `Grid::clear()`), matching xterm, nor by intermediate SGR or cursor/mode sequences. Parameter `Pn` uses `vte`'s `u16` range with `0` -> `1`. `Grid::rep_count` cuts any count above two screenfuls (`2 * rows * cols`) to two screenfuls plus the remainder modulo one row's glyphs. The repeat has settled into a cycle by then, so the visible cells, cursor and `pending_wrap` are unchanged. Only the all-`ch` scrollback rows are dropped, so a 9-byte `CSI 65535 b` cannot hold the UI thread for 65535 prints (PR #74 review). **Rejected alternatives**: (1) Storing `last_printed` on `Processor` — rejected because `Grid` owns all emulation state (`saved_cursor`, `pending_wrap`, `autowrap`); (2) clearing `last_printed` on every non-print `Performer` callback — rejected because ECMA-48 leaves control-before-REP undefined and clearing on SGR/sync-update would break sequences that style between prints; (3) capping `Pn` to `cols` — rejected because multi-line repeats are valid in xterm/Alacritty; the two-screen cap above keeps them exact.

### D5: NEL (`ESC E`) and C0 `0x0B` (VT) / `0x0C` (FF) reuse `carriage_return` and `line_feed`
- **Status**: resolved
- **Rationale**: In `Performer::execute`, route `0x0B` (VT) and `0x0C` (FF) into the `b'\n'` arm (`b'\n' | 0x0B | 0x0C => self.grid.line_feed()`), matching VT100/xterm semantics (down 1 row, column unchanged, DECSTBM region scroll with BCE at `scroll_bottom`, no-op at screen bottom below region, clears `pending_wrap`). In `Performer::esc_dispatch` (below the `!intermediates.is_empty()` guard), handle `b'E'` (NEL) by calling `Grid::next_line(&mut self)` (which runs `carriage_return()` then `line_feed()`), moving to column 0 of the next line with identical DECSTBM/BCE/pending-wrap behavior. **Rejected alternative**: Implementing separate row-advance/scroll logic for VT/FF/NEL — rejected to prevent behavioral drift from `LF` and `IND` (`ESC D`).

### D6: Intermediate-byte guarding and `GridSnapshot` immutability
- **Status**: assumed
- **Rationale**: All 8 newly supported CSI actions (`Z`, `I`, `E`, `F`, `` ` ``, `a`, `e`, `b`) live in the plain-CSI `match action` below `parser.rs:485-488`, so any sequence carrying a private marker (`?`, `>`, `<`, `=`) or intermediate byte (`SP`, `$`, `!`, etc.) is ignored with zero side effects. `ESC E` lives below `if !intermediates.is_empty()` in `esc_dispatch`. `GridSnapshot` is unchanged because `last_printed` is emulation state, not renderer state (consistent with `pending_wrap`, `autowrap`, `saved_cursor`). **Rejected alternative**: Adding an explicit no-op arm for `CSI ? 5 W` above the guard — rejected because it creates dead code / unkillable mutants with no behavioral difference under D1.

### D7: Public `Terminal` acceptance tests, 138-column `agy` regression tests, and 0-survivor mutation gate
- **Status**: assumed
- **Rationale**: Acceptance tests live in `crates/term-core/tests/` driving the public `Terminal` facade (`Terminal::new`, `advance`, `snapshot()`, `pending_wrap()`, `scroll_region()`, `history_len()`), matching existing `tt*.rs` tests. Include exact 138-column regression tests reproducing both `agy` broken bullets (`CSI ? 5 W` + `CSI 3 Z` from col 129 to col 112 and `CSI 9 Z` from col 129 to col 64) alongside unit/acceptance coverage for every sequence, edge case, pending-wrap reset, and intermediate guard. Verification runs `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo mutants --in-diff` scoped to `term-core` targeting 0 surviving mutants in changed code. **Rejected alternative**: Testing only internal `Grid` methods without `Processor` — rejected because the root cause is in `parser.rs` dispatch.

## Constraints
- `term-core` MUST NOT add any GPU/GUI dependencies (`wgpu`, `winit`) or violate `common ← term-core ← renderer ← app` (`.claude/rules/dependency-direction.md`, `no-gui-crates`).
- No `unwrap()` outside `#[cfg(test)]` or integration tests (`CLAUDE.md:67`).
- `GridSnapshot` fields and renderer contract MUST remain unchanged (D6).
- Existing plain-CSI intermediate guard (`parser.rs:485-488`) and `ESC` intermediate guard (`parser.rs:300-302`) MUST NOT be weakened; private-marker/intermediate variants of the new sequences must stay ignored.
- All code must pass `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`.
- Never modify `/Applications/Crewterm.app`, `Cargo.lock`, or `TERM` advertisement in `pty.rs`.

## Known Gaps
- Custom tab stops (`HTS` `ESC H`, `TBC` `CSI Ps g`, and dynamic `DECST8C` `CSI ? 5 W` reset) are not implemented; `Grid` uses fixed 8-column stops (D1). Programs using custom non-8 tab stops will still snap to 8-column boundaries until a dynamic tab-stop table is added.
- DECOM (Origin Mode, `?6h`) and left/right margins (DECSLRM) remain unimplemented (`parser.rs:17`), so horizontal moves (`HPA`/`HPR`/`CBT`/`CHT`) clamp to full screen columns; vertical moves `CNL`/`CPL`/`VPR` clamp to DECSTBM `scroll_top`/`scroll_bottom` (D2), while pre-existing `CUU` (`A`) and `CUD` (`B`) remain clamped to screen rows.

## Requirements

### R0: Standard ECMA-48 / xterm cursor, tab, repeat, and newline sequences operate through `Terminal` — D1, D2, D3, D4, D5, D6, D7

#### R0.1: 138-column `agy` frame using `CSI ? 5 W`, `CSI 3 Z`, and `CSI 9 Z` renders without wrap corruption
- **Given**: A 138×5 `Terminal` with `"Generating..."` drawn on row 1 and row 0 containing a 112-column bullet prefix followed by a status update leaving the cursor at column 129
- **When**: `Terminal::advance` processes `CSI ? 5 W`, `CSI 3 Z`, `"eady up to d"`, `CSI 125 G`, `"ate\")."` (and similarly on a fresh terminal from column 129 with `CSI 9 Z`, `"le tests/tt"`, `CSI 76 G`, `"9_docs.test.ts"`)
- **Then**: `Terminal::snapshot()` shows the complete bullet text on row 0 with zero gaps, `"Generating..."` remains intact at column 0 of row 1, and no unintended line wrap or scroll occurs

#### R0.2: Red-before-green test results and mutation survivor count are recorded
- **Given**: `TT1`–`TT5` test files exist in `crates/term-core/tests/` before `T1` edits `grid.rs` / `parser.rs`, and then after `T1` implements the changes
- **When**: `cargo test -p term-core --no-fail-fast --test tt1_csi_cbt_cht_tests --test tt2_csi_line_moves_aliases_tests --test tt3_csi_rep_tests --test tt4_nel_vt_ff_tests --test tt5_guards_and_contracts_tests` runs before and after `T1`, followed by `cargo mutants --in-diff <(git diff origin/main -- crates/term-core/src/grid.rs crates/term-core/src/parser.rs) -j 4 --cargo-test-arg -p --cargo-test-arg term-core`
- **Then**: Before `T1`, the new sequence tests (`TT1`–`TT4`) fail while guard/contract tests (`TT5`) pass; after `T1`, all `TT1`–`TT5` tests pass; mutation testing yields 0 missed mutants (or every survivor is argued equivalent); and both runs plus the survivor count are recorded in `specs/csi-cbt-cht/evidence.md`

#### R0.3: Workspace build, test, lint, and formatting gates pass
- **Given**: All tasks completed in the working tree
- **When**: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo fmt --check` are executed
- **Then**: All three commands exit 0 with zero warnings or test failures

### R1: Horizontal tab-stop movement via CBT (`CSI Pn Z`), CHT (`CSI Pn I`), and HT (`\t`) — D1, D7

#### R1.1: CBT (`CSI Pn Z`) moves cursor backward `Pn` 8-column tab stops from off-stop and on-stop columns
- **Given**: A 138×5 `Terminal` with the cursor positioned via `CSI 1;130H` (col 129) or `CSI 1;17H` (col 16)
- **When**: `Terminal::advance` processes `\x1b[3Z` from col 129, `\x1b[9Z` from col 129, `\x1b[1Z` from col 16, or `\x1b[2Z` from col 16
- **Then**: `Terminal::snapshot().cursor` lands at `(row=0, col=112)`, `(row=0, col=64)`, `(row=0, col=8)`, and `(row=0, col=0)` respectively

#### R1.2: CBT defaults omitted/zero `Pn` to 1 and clamps at column 0 on the current row
- **Given**: A 40×5 `Terminal` with the cursor on row 2 at col 13, col 5, or col 0
- **When**: `Terminal::advance` processes `\x1b[Z` (omitted), `\x1b[0Z`, `\x1b[99Z`, or `\x1b[65535Z`
- **Then**: `Terminal::snapshot().cursor` moves from col 13 to `(row=2, col=8)` for both `\x1b[Z` and `\x1b[0Z`, and clamps at `(row=2, col=0)` for col 5, col 0, and oversized counts without moving to row 1

#### R1.3: CHT (`CSI Pn I`) moves cursor forward `Pn` 8-column tab stops and matches HT (`\t`)
- **Given**: A 138×5 `Terminal` with the cursor at col 0, col 5, col 8, or col 135
- **When**: `Terminal::advance` processes `\x1b[I`, `\x1b[0I`, `\x1b[1I`, `\x1b[2I`, `\x1b[65535I`, or `\t`
- **Then**: From col 0 both `\x1b[I`, `\x1b[0I`, and `\t` land at col 8; from col 5 `\x1b[2I` lands at col 16; from col 8 `\x1b[1I` lands at col 16; from col 135 `\x1b[1I` lands at col 136 and a second `\x1b[1I` (or `\x1b[65535I`) clamps at col 137 without wrapping or scrolling

#### R1.4: CBT and CHT clear `pending_wrap`
- **Given**: An 8×3 `Terminal` where 8 printable ASCII bytes (`b"abcdefgh"`) have armed `Terminal::pending_wrap() == true` at `(row=0, col=7)`
- **When**: `Terminal::advance` processes `\x1b[1Z` or `\x1b[1I`, followed by `b"X"`
- **Then**: `Terminal::pending_wrap()` becomes `false` immediately after CBT/CHT, and `b"X"` writes on row 0 (col 0 after CBT, col 7 after CHT) rather than wrapping to row 1

#### R1.5: `agy` 138-column two-bullet CBT regression preserves both bullets and the `Generating...` row
- **Given**: A 138×4 `Terminal` with row 1 pre-populated with `"Generating..."` and row 0 pre-populated up to col 112 (case 1) or col 64 (case 2) with cursor at `(row=0, col=129)`
- **When**: `Terminal::advance` processes `b"\x1b[?5W\x1b[3Zeady up to d\x1b[125Gate\")."` (case 1) or `b"\x1b[?5W\x1b[9Zle tests/tt\x1b[76G9_docs.test.ts"` (case 2)
- **Then**: `Terminal::snapshot()` shows `"eady up to date\")."` starting at col 112 on row 0 (case 1) and `"le tests/tt9_docs.test.ts"` starting at col 64 on row 0 (case 2), with row 1 still reading `"Generating..."` at col 0

### R2: Line-relative moves (CNL `CSI Pn E`, CPL `CSI Pn F`) and ECMA-48 aliases (HPA ``CSI Pn ` ``, HPR `CSI Pn a`, VPR `CSI Pn e`) — D2, D3

#### R2.1: CNL (`CSI Pn E`) moves down `Pn` rows to column 0 and clamps at `scroll_bottom` (inside region) or `rows - 1` without scrolling
- **Given**: A 20×5 `Terminal` with rows `r0..r4` written (full-screen or with DECSTBM `CSI 2;4r` set) and cursor at `(row=1, col=7)` (plus below-region starting at row 4 on a 6-row grid)
- **When**: `Terminal::advance` processes `\x1b[E`, `\x1b[0E`, `\x1b[2E`, or `\x1b[99E`
- **Then**: `Terminal::snapshot().cursor` moves to `(row=2, col=0)` for `\x1b[E` and `\x1b[0E`, `(row=3, col=0)` for `\x1b[2E`, and `(row=4, col=0)` full-screen or `(row=3, col=0)` (`scroll_bottom`) under `CSI 2;4r` for `\x1b[99E`, while all five rows `r0..r4` remain unshifted and `Terminal::history_len()` stays `0`

#### R2.2: CPL (`CSI Pn F`) moves up `Pn` rows to column 0 and clamps at `scroll_top` (inside region) or row 0 without scrolling
- **Given**: A 20×5 `Terminal` with rows `r0..r4` written (full-screen or with DECSTBM `CSI 2;4r` set) and cursor at `(row=3, col=9)` (plus above-region starting at row 1 on a 6-row grid with `CSI 3;5r`)
- **When**: `Terminal::advance` processes `\x1b[F`, `\x1b[0F`, `\x1b[2F`, or `\x1b[99F`
- **Then**: `Terminal::snapshot().cursor` moves to `(row=2, col=0)` for `\x1b[F` and `\x1b[0F`, `(row=1, col=0)` for `\x1b[2F`, and `(row=0, col=0)` full-screen or `(row=1, col=0)` (`scroll_top`) under `CSI 2;4r` for `\x1b[99F`, with screen content unchanged

#### R2.3: HPA (``CSI Pn ` ``), HPR (`CSI Pn a`), and VPR (`CSI Pn e`) match CHA (`G`), CUF (`C`), and CUD (`B`) full-screen, with VPR stopping at `scroll_bottom` inside DECSTBM
- **Given**: A 20×5 `Terminal` with cursor at `(row=1, col=4)` (and a DECSTBM `CSI 2;4r` case for VPR)
- **When**: `Terminal::advance` processes ``\x1b[` ``, ``\x1b[0` ``, ``\x1b[12` ``, ``\x1b[99` `` (HPA); `\x1b[a`, `\x1b[0a`, `\x1b[5a`, `\x1b[99a` (HPR); or `\x1b[e`, `\x1b[0e`, `\x1b[2e`, `\x1b[99e` (VPR)
- **Then**: HPA lands on `(1, 0)`, `(1, 0)`, `(1, 11)`, `(1, 19)`; HPR lands on `(1, 5)`, `(1, 5)`, `(1, 9)`, `(1, 19)`; VPR lands on `(2, 4)`, `(2, 4)`, `(3, 4)`, `(4, 4)` full-screen and clamps to `(3, 4)` (`scroll_bottom`) inside `CSI 2;4r`

#### R2.4: CNL, CPL, HPA, HPR, and VPR clear `pending_wrap`
- **Given**: An 8×3 `Terminal` with `b"abcdefgh"` written so `Terminal::pending_wrap() == true` at `(row=0, col=7)`
- **When**: `Terminal::advance` processes any of `\x1b[1E`, `\x1b[1F`, ``\x1b[4` ``, `\x1b[1a`, or `\x1b[1e` followed by `b"Z"`
- **Then**: `Terminal::pending_wrap()` is `false` immediately after each sequence, and `b"Z"` writes on the cursor's post-move row without triggering a deferred wrap

### R3: Repeat preceding graphic character via REP (`CSI Pn b`) — D4

#### R3.1: REP (`CSI Pn b`) repeats the last printed graphic character `Pn` times with the active SGR pen
- **Given**: A 20×3 `Terminal` where `b"a"` has been printed (optionally followed by SGR `\x1b[1m` bold)
- **When**: `Terminal::advance` processes `\x1b[b` (omitted), `\x1b[0b`, or `\x1b[4b`
- **Then**: `Terminal::snapshot()` contains `"aa"` (for omitted or `0`) or `"aaaaa"` (for `4`), with repeated cells carrying the active SGR attributes and cursor advanced past the last repeated glyph

#### R3.2: REP is a no-op before any graphic print and after `ESC c` (RIS), and survives `CSI 2 J` / `CSI 3 J`
- **Given**: A fresh 20×3 `Terminal`, or one that printed `b"x"` and then received `ESC c` (`\x1bc`), `\x1b[2J` or `\x1b[3J`
- **When**: `Terminal::advance` processes `\x1b[5b`
- **Then**: for the fresh and RIS cases, `Terminal::snapshot()` contains only blank cells at the cursor and `Terminal::snapshot().cursor` does not move; after `\x1b[2J` or `\x1b[3J`, row 0 reads `xxxxx` and the cursor is at column 5 (xterm keeps REP's character across ED)

#### R3.3: REP honors autowrap, deferred wrap, double-width characters, and ignores dropped non-printable / non-fitting chars
- **Given**: A 6×3 `Terminal` (or 4×3 for wide-char wrapping, or 6×3 with `\x1b[?7l` DECAWM off)
- **When**: `Terminal::advance` processes (a) `b"abcde\x1b[3b"` across the right margin, (b) `b"\x1b[?7l"` + `b"abcde\x1b[3b"` with autowrap off, (c) `"한\x1b[2b".as_bytes()` (width-2 char crossing a 4-col line), or (d) `"a\u{0301}\x1b[2b".as_bytes()` (combining mark dropped after `'a'`)
- **Then**: (a) wraps `'e'` cleanly onto row 1 (`"abcdee"` on row 0, `"ee"` on row 1); (b) overwrites col 5 in place without wrapping onto row 1; (c) writes `"한한"` on row 0 and `"한"` on row 1 with valid leader+continuation pairs; and (d) repeats `'a'` (`"aaa"`) rather than the dropped combining mark

### R4: Next line (`ESC E` NEL) and C0 vertical tab / form feed (`0x0B` VT, `0x0C` FF) — D5

#### R4.1: C0 `0x0B` (VT) and `0x0C` (FF) match `0x0A` (LF) including DECSTBM scroll, BCE fill, and `pending_wrap` clear
- **Given**: A 10×5 `Terminal` with cursor at `(row=1, col=4)` (and a DECSTBM case with `\x1b[2;4r`, green bg `\x1b[42m`, cursor on `scroll_bottom` row 3 col 4, and a below-region case on row 4 col 4, plus a `pending_wrap` case)
- **When**: `Terminal::advance` processes `\x0b` (VT) or `\x0c` (FF)
- **Then**: Cursor keeps col 4; moves to row 2 inside the region; scrolls rows 1..=3 up by 1 filling row 3 with green BCE bg when at `scroll_bottom` (leaving rows 0 and 4 untouched and `history_len() == 0`); stays at `(row=4, col=4)` when below the region; and clears `pending_wrap`

#### R4.2: `ESC E` (NEL) moves to column 0 of the next line with DECSTBM scroll, BCE fill, and `pending_wrap` clear
- **Given**: A 10×5 `Terminal` with cursor at `(row=1, col=4)` (and DECSTBM `\x1b[2;4r` with green bg `\x1b[42m` at `scroll_bottom` row 3 col 4, below-region row 4 col 4, and a `pending_wrap` case)
- **When**: `Terminal::advance` processes `\x1bE`
- **Then**: Cursor moves to col 0; advances to `(row=2, col=0)` inside the region; scrolls rows 1..=3 up by 1 filling row 3 with green BCE bg and lands at `(row=3, col=0)` when at `scroll_bottom` (leaving rows 0 and 4 untouched); lands at `(row=4, col=0)` without scrolling when below the region; and clears `pending_wrap`

### R5: Private-marker / intermediate guards and `Grid` / `GridSnapshot` contracts — D6, D7

#### R5.1: Private-marker and intermediate CSI variants of new actions are ignored
- **Given**: A 20×5 `Terminal` with `"a"` printed, cursor at `(row=2, col=10)` (or at `(row=0, col=7)` with `pending_wrap == true` on an 8×3 grid)
- **When**: `Terminal::advance` processes `\x1b[?3Z`, `\x1b[?2I`, `\x1b[?2E`, `\x1b[?2F`, ``\x1b[?5` ``, `\x1b[?2a`, `\x1b[?2e`, `\x1b[>3b`, `\x1b[1 Z`, `\x1b[1$E`, or `\x1b[?5W`
- **Then**: `Terminal::snapshot().cursor`, visible cell characters, and `Terminal::pending_wrap()` remain unchanged after every sequence

#### R5.2: `ESC` with intermediates ending in `E` does not execute NEL
- **Given**: A 20×5 `Terminal` with cursor at `(row=1, col=5)`
- **When**: `Terminal::advance` processes `\x1b(E`
- **Then**: `Terminal::snapshot().cursor` remains `(row=1, col=5)`

#### R5.3: `GridSnapshot` contract remains unchanged while processing all new sequences
- **Given**: A 20×5 `Terminal` with `"a"` printed
- **When**: `Terminal::advance` processes a combined stream containing `\x1b[1I`, `\x1b[1Z`, `\x1b[1E`, `\x1b[1F`, ``\x1b[3` ``, `\x1b[1a`, `\x1b[1e`, `\x1b[2b`, `\x1bE`, `\x0b`, `\x0c`, and `Terminal::snapshot()` is captured
- **Then**: `GridSnapshot` exposes its unchanged public fields (`cols`, `rows`, `cursor`) and methods (`cell`, `to_text`) with no added fields, and two identical screens that differ only in `last_printed` produce equal `GridSnapshot` values

## Tasks

No task is fenced: all work is confined to `crates/term-core` VT parsing, grid state, and tests (no database schema, migration, auth, payment, or secrets). There are no `[infra]` tasks, so `TT1`–`TT5` depend on nothing and run in parallel before `T1`.

### TT1: acceptance tests for R1's GWTs
- **Fulfills**: R1 (tests)
- **Depends on**: (none) ← parallel with TT2, TT3, TT4, TT5
- **Creates**: `crates/term-core/tests/tt1_csi_cbt_cht_tests.rs` only
- **Work**: Create `#[test]` functions covering R1.1–R1.5 through the public `term_core::Terminal` facade (`Terminal::new`, `advance`, `snapshot()`, `pending_wrap()`), using local helper functions (do not edit existing test files). Cover CBT from off-stop/on-stop columns (`129 -> 112` via `CSI 3 Z`, `129 -> 64` via `CSI 9 Z`, `16 -> 8` via `CSI 1 Z`, `16 -> 0` via `CSI 2 Z`), omitted/`0`/oversized (`99`, `65535`) params and col `0` clamping, CHT forward stops (`I`, `0I`, `2I`, `65535I`) and parity with `\t`, `pending_wrap` clearing for both CBT and CHT, and both 138-column `agy` bullet regressions (`CSI ? 5 W` + `CSI 3 Z` and `CSI 9 Z` preserving row 1 `"Generating..."`). Must compile against current `origin/main` (red before green).

### TT2: acceptance tests for R2's GWTs
- **Fulfills**: R2 (tests)
- **Depends on**: (none) ← parallel with TT1, TT3, TT4, TT5
- **Creates**: `crates/term-core/tests/tt2_csi_line_moves_aliases_tests.rs` only
- **Work**: Create `#[test]` functions covering R2.1–R2.4 through `term_core::Terminal` (`Terminal::new`, `advance`, `snapshot()`, `pending_wrap()`, `history_len()`). Cover CNL (`E`, `0E`, `2E`, `99E`) clamping to `rows - 1` at col `0` without scrolling (both full-screen and with DECSTBM `CSI 2;4r`), CPL (`F`, `0F`, `2F`, `99F`) clamping to row `0` at col `0` without scrolling, HPA (`` ` ``) / HPR (`a`) / VPR (`e`) parity with `G` / `C` / `B` including omitted/`0`/oversized params, and `pending_wrap` clearing for all five sequences. Must compile against current `origin/main` (red before green).

### TT3: acceptance tests for R3's GWTs
- **Fulfills**: R3 (tests)
- **Depends on**: (none) ← parallel with TT1, TT2, TT4, TT5
- **Creates**: `crates/term-core/tests/tt3_csi_rep_tests.rs` only
- **Work**: Create `#[test]` functions covering R3.1–R3.3 through `term_core::Terminal`. Cover REP omitted/`0`/`4` count with SGR pen inheritance (e.g. `\x1b[1m` bold), no-op on fresh terminal and after `ESC c` (RIS), repeat after `CSI 2 J` / `CSI 3 J`, autowrap across right margin (`b"abcde\x1b[3b"` on 6×3), DECAWM off (`\x1b[?7l`), double-width character repeat across line boundary (`"한\x1b[2b"` on 4×3 verifying valid leader+continuation cells), and dropped combining mark (`"a\u{0301}\x1b[2b"`) repeating `'a'`. Must compile against current `origin/main` (red before green).

### TT4: acceptance tests for R4's GWTs
- **Fulfills**: R4 (tests)
- **Depends on**: (none) ← parallel with TT1, TT2, TT3, TT5
- **Creates**: `crates/term-core/tests/tt4_nel_vt_ff_tests.rs` only
- **Work**: Create `#[test]` functions covering R4.1–R4.2 through `term_core::Terminal`. Cover C0 `0x0B` (VT) and `0x0C` (FF) keeping column unchanged, advancing down inside screen/region, scrolling DECSTBM region `2;4` at `scroll_bottom` with BCE green bg (`\x1b[42m`) leaving rows 0 and 4 intact and `history_len() == 0`, staying put on row 4 when below region, and clearing `pending_wrap`. Cover `ESC E` (NEL) resetting column to `0` with identical row-advance, DECSTBM BCE scroll, below-region no-scroll, and `pending_wrap` clearing. Must compile against current `origin/main` (red before green).

### TT5: acceptance tests for R5's GWTs
- **Fulfills**: R5 (tests)
- **Depends on**: (none) ← parallel with TT1, TT2, TT3, TT4
- **Creates**: `crates/term-core/tests/tt5_guards_and_contracts_tests.rs` only
- **Work**: Create `#[test]` functions covering R5.1–R5.3 through `term_core::Terminal`. Cover private-marker and intermediate CSI variants (`\x1b[?3Z`, `\x1b[?2I`, `\x1b[?2E`, `\x1b[?2F`, ``\x1b[?5` ``, `\x1b[?2a`, `\x1b[?2e`, `\x1b[>3b`, `\x1b[1 Z`, `\x1b[1$E`, `\x1b[?5W`) asserting cursor, cells, and `pending_wrap` are unchanged; `\x1b(E` leaving cursor unchanged; and `GridSnapshot` contract stability (equal snapshots for identical visible grids that differ only in `last_printed`). Must compile against current `origin/main`.

### T1: Implement missing CSI, ESC, and C0 sequences in `term-core` and record verification evidence [vertical]
- **Fulfills**: R0, R1, R2, R3, R4, R5
- **Depends on**: TT1, TT2, TT3, TT4, TT5
- **Modifies**: `crates/term-core/src/grid.rs`, `crates/term-core/src/parser.rs`. **Creates**: `specs/csi-cbt-cht/evidence.md`.
- **Work**:
  1. **Red run before editing**: Run `cargo test -p term-core --no-fail-fast --test tt1_csi_cbt_cht_tests --test tt2_csi_line_moves_aliases_tests --test tt3_csi_rep_tests --test tt4_nel_vt_ff_tests --test tt5_guards_and_contracts_tests` on unedited `grid.rs`/`parser.rs` and record the failing/passing test breakdown in `specs/csi-cbt-cht/evidence.md`.
  2. **Grid changes (`crates/term-core/src/grid.rs`)**:
     - Add `last_printed: Option<char>` (initialized `None`, excluded from `GridSnapshot`).
     - Update `Grid::print(ch)` to set `self.last_printed = Some(ch)` after passing width/fit checks and writing the cell.
     - Leave `last_printed` untouched in `Grid::clear()` (erase display keeps it), and add `pub fn clear_last_printed(&mut self)` for RIS (`ESC c`).
     - Add `pub fn tab_forward(&mut self, n: u16)` using `(self.cursor.col / 8).saturating_add(n.max(1)).saturating_mul(8)` routed via `self.move_to(target, self.cursor.row)`, and delegate `Grid::tab(&mut self)` to `self.tab_forward(1)`.
     - Add `pub fn tab_backward(&mut self, n: u16)` using `if self.cursor.col == 0 { 0 } else { ((self.cursor.col - 1) / 8).saturating_sub(n.max(1) - 1) * 8 }` routed via `self.move_to(target, self.cursor.row)`.
     - Add `pub fn repeat_char(&mut self, n: u16)` that returns if `self.last_printed` is `None`, otherwise calls `self.print(ch)` `n.max(1)` times.
     - Add `pub fn next_line(&mut self)` calling `self.carriage_return(); self.line_feed();`.
     - Add direct unit tests in `grid.rs` covering `tab_forward(0)`, `tab_backward(0)`, `repeat_char(0)`, `cols = 1` edge cases, and `clear_last_printed()`.
  3. **Parser changes (`crates/term-core/src/parser.rs`)**:
     - In `Performer::execute`, route `b'\n' | 0x0B | 0x0C => self.grid.line_feed()`.
     - In `Performer::esc_dispatch` (below `!intermediates.is_empty()` guard), add `b'E'` calling `self.grid.next_line()`, and in `b'c'` (RIS) call `self.grid.clear_last_printed()`.
     - In `Performer::csi_dispatch` (below the existing `!intermediates.is_empty() && !selective_erase` guard):
       - Add `'Z'` (CBT) → `self.grid.tab_backward(first.unwrap_or(1))` (avoiding redundant uncovered `.max(1)` if `grid` handles `0 -> 1`, or ensuring tests kill any mutant).
       - Add `'I'` (CHT) → `self.grid.tab_forward(first.unwrap_or(1))`.
       - Add `'E'` (CNL) → `let n = first.unwrap_or(1).max(1); let cur = self.grid.cursor(); self.grid.move_to(0, cur.row.saturating_add(n));`.
       - Add `'F'` (CPL) → `let n = first.unwrap_or(1).max(1); let cur = self.grid.cursor(); self.grid.move_to(0, cur.row.saturating_sub(n));`.
       - Extend `'G' | '`'` (CHA/HPA), `'C' | 'a'` (CUF/HPR), `'B' | 'e'` (CUD/VPR).
       - Add `'b'` (REP) → `self.grid.repeat_char(first.unwrap_or(1))`.
     - Update the module doc comment at top of `parser.rs` to accurately list the newly implemented sequences.
  4. **Green run & workspace gates**: Re-run all five `TT1`–`TT5` targets, then `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo fmt --check`.
  5. **Mutation check**: Run `cargo mutants --in-diff <(git diff origin/main -- crates/term-core/src/grid.rs crates/term-core/src/parser.rs) -j 4 --cargo-test-arg -p --cargo-test-arg term-core`. Eliminate any non-equivalent survivor by strengthening tests or clarifying conditions (never via `exclude_re` unless genuinely unavoidable and path-anchored). Record final survivor count and green-run summary in `specs/csi-cbt-cht/evidence.md`.

## External Dependencies

### Pre-work
(none)

### Post-work
- Rebuild and install `/Applications/Crewterm.app` after reviewing and merging this branch (per the user's side note; also picks up commit `d9c9808`).
- Commit and push / open PR when ready (unattended runs never push).

## Spec Review
- **Verdict**: PASS
- **Reviews**: 2
- **Fixed**:
  - [Grounding] Goal (line 10) — changed `cbt=\EZ` to `cbt=\E[Z` to match `infocmp xterm-256color` and Research
  - [Readiness] R3.2 (line 153) — replaced `\x1b c` (`\x1bc`) with `ESC c` (`\x1bc`) so the space intermediate byte is not implied
  - [Consistency] R1.3 (line 110) — added `\x1b[1I` to When to match Then
- **Open**: (none)
