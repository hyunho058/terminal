# Spec: csi-private-marker-u

## Meta
- **Created**: 2026-11-29
- **Type**: dev
- **Status**: approved
- **Mode**: unattended
- **Approved by**: unattended (request marker)
- **Approved at**: 2026-11-29

## Goal
Claude Code's workspace-trust dialog (2.1.332, 81×28, untrusted folder) renders
wrong after pressing ↓. The two rows under the `claude` prompt read `   No, exit` and
`─❯─Yes, I trust this folder────`, painted over the dialog's yellow top rule. The
real menu further down never changes and still reads `❯ No, exit`, and the cursor
block sits on the stray `❯`. This is a bug in our VT parser, not in Claude Code.

Cause: right after its first frame Claude Code sends the queries
`ESC[>0q ESC[?u ESC]7501;?BEL ESC[c`. `ESC[?u` asks which Kitty keyboard modes
are on. `csi_dispatch` (`crates/term-core/src/parser.rs:412`) handles `?`-prefixed
CSIs only when the final byte is `h`/`l`. Any other `?` CSI falls through to the
plain `match action`, where `u` is SCORC (restore saved cursor, `parser.rs:557`).
Claude Code saved the cursor (`ESC 7`) at launch, on the row just below the prompt,
so the cursor jumps back there. Its next redraw uses relative moves
(`\r ESC[1C ESC[4A …`) and lands on the dialog's top rows. It skips spaces with
`ESC[nG`, which is why pieces of the yellow `─` show between the redrawn characters.
`CSI ? Pm s` / `CSI ? Pm r` (xterm XTSAVE / XTRESTORE) are misread the same way, as
"save cursor" and "set scroll region".

Proposed fix (from the request): make the existing `>`/`<`/`=` early return also
cover `?`. The exceptions are `h`/`l`, already handled above it, and `J`/`K`
(DECSED/DECSEL, xterm's selective erase, the same as plain ED/EL because this
terminal has no protected cells). Add a regression test that feeds the captured
sequence and checks that the menu update lands on the menu's own rows, and confirm
that the test fails without the fix.

## Non-goals
- Replying to any query (`CSI ? u` Kitty keyboard flags, `CSI c` DA1, `CSI > q`
  XTVERSION, OSC 7501). `term-core` has no reply channel to the PTY. Claude Code
  already renders correctly without answers (verified by the `?u`-stripped replay in
  Research). The fix ignores these sequences. It does not answer them.
- Implementing XTSAVE / XTRESTORE (`CSI ? Pm s` / `CSI ? Pm r`), XTSMGRAPHICS
  (`CSI ? … S`), XTQMODKEYS (`CSI ? Pp m`), DECRQM (`CSI ? Ps $ p`) or Kitty keyboard
  protocol state. Each one becomes a no-op.
- Protected cells / DECSCA. `CSI ? J` / `CSI ? K` keep behaving as plain ED/EL.
- Implementing any sequence that carries a **non-private** intermediate (`SP`, `!`,
  `"`, `$`, `'`, …), e.g. SL `CSI Pn SP @`, DECRQTSR `CSI Ps $ u`, DECCARA
  `CSI … $ r`. D1's guard turns the ones that reach an arm today into no-ops. It
  implements none of them.
- Any change outside `crates/term-core` (renderer, app, ai-monitor).

## Confirmed Goal
In `crates/term-core/src/parser.rs::csi_dispatch`, the plain `match action` runs
only for a CSI with **no intermediate bytes**. The one exception is `?` as the sole
intermediate with final `J` or `K`. The existing `?` `h`/`l` block keeps running
first and is unchanged. Every other CSI becomes a no-op: one with a `?`/`>`/`<`/`=`
marker, or with any other intermediate. So `ESC[?u` no longer restores the saved
cursor, `ESC[?…s` no longer saves it, `ESC[?…r` no longer sets a scroll region or
homes the cursor, `ESC[?…S` no longer scrolls, and `ESC[?…m` no longer sets SGR
attributes (inferred: the last two are the same fall-through, found by walking every
arm of the `match`). Likewise `CSI Ps $ u` no longer restores and `CSI Pn SP @` no
longer inserts (inferred: the same fall-through through a non-private intermediate,
adopted at L2 review, D1). `CSI ? Ps J` / `CSI ? Ps K` still erase exactly as
`CSI Ps J` / `CSI Ps K` do. The bare forms `CSI s`, `CSI u`, `CSI r`, `CSI S`,
`CSI m` are unchanged.

All grid coordinates in this spec are **0-based**, written `(row, col)`, matching
`snapshot().cursor.row` / `.col` and `snapshot().cell(col, row)`.

Done when:
- replaying the real Claude Code capture (sanitized, committed as a test fixture)
  through `term_core::Terminal` at 81×28 leaves the ↓ update on the menu's own rows
  (rows 16/17), the dialog's top rule (row 2) unbroken, and the cursor at (17, 1);
- the replay test and every negative per-sequence test (R1, plus `?1$J` in R2) fail
  on the unfixed parser, and the positive controls pass on both (inferred: confirmed
  by running them before the fix lands);
- `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`
  pass.

## Research
- **The fall-through.** `csi_dispatch` returns early for `?` only when
  `matches!(action, 'h' | 'l')` (`crates/term-core/src/parser.rs:416`), and for
  `>`/`<`/`=` with any final (`parser.rs:471`). Everything else reaches
  `match action` (`parser.rs:474`).
- **Arms that a `?` CSI currently reaches by mistake**, walking the `match`
  (`parser.rs:474-581`): `'s'` save_cursor (`:556`), `'u'` restore_cursor (`:557`),
  `'r'` DECSTBM, which also homes the cursor (`:532-550`), `'S'` scroll up (`:559`),
  `'m'` handle_sgr (`:579`). Also `'J'`/`'K'` (`:520`, `:572`), which this spec keeps
  on purpose. Real `?` sequences that hit them: Kitty `CSI ? u`, XTSAVE `CSI ? Pm s`,
  XTRESTORE `CSI ? Pm r`, XTSMGRAPHICS `CSI ? Pi;Pa;Pv S`, XTQMODKEYS `CSI ? Pp m`,
  DECSED `CSI ? Ps J`, DECSEL `CSI ? Ps K`. The other arms (`H f A B C D G d L M @ P X
  T`) have no `?` form in xterm's ctlseqs. A `?` CSI with one of those finals would
  also be misread today, and the guard covers it too.
- **Non-private intermediates fall through too.** No arm of `match action` reads
  `intermediates` (`parser.rs:474-581`), so a CSI with, say, `$` or `SP` before its
  final runs the plain arm. Real xterm/VT sequences that hit an arm this way:
  DECRQTSR `CSI Ps $ u` → `'u'` restore cursor, DECCARA `CSI Pt;Pl;Pb;Pr;Ps $ r` →
  `'r'` DECSTBM + home, SL `CSI Pn SP @` → `'@'` insert chars, SR `CSI Pn SP A` →
  `'A'` cursor up. Others with an intermediate (DECSCUSR `SP q`, DECSTR `! p`,
  DECSCA `" q`, DECRQM `$ p`, DECERA `$ z`) have no arm and are already no-ops. vte
  0.15 collects a `0x20..=0x2F` byte after the params into `intermediates`, after any
  private marker, so `CSI ? 1 $ J` arrives as `intermediates == [b'?', b'$']`.
- **vte delivers the marker in `intermediates`.** vte 0.15.0 (`crates/term-core/Cargo.toml:17`)
  collects `0x3C..=0x3F` (`< = > ?`) into `intermediates` (confirmed in
  `specs/sgr-private-intermediate-guard/spec.md` Known Gaps). DECRQM
  `CSI ? Ps $ p` arrives as `intermediates == [b'?', b'$']`.
- **Precedent.** `specs/sgr-private-intermediate-guard` added the `>`/`<`/`=`
  early return after `CSI > 4 ; 2 m` latched underline on the whole screen. Its test
  `sgr_private_intermediates_are_ignored` (`parser.rs:873`) and the `sgr_cell` helper
  (`parser.rs:804`) are the pattern for per-sequence unit tests.
- **DECSC/DECRC.** `ESC 7` / `ESC 8` call the same `save_cursor` / `restore_cursor`
  as `CSI s` / `CSI u` (`parser.rs:322-329`). The comment there notes that Claude Code
  brackets `CSI r` with this pair.
- **No reply channel.** `term-core` writes nothing back to the PTY. No DA/DSR/query
  reply exists in `crates/term-core/src` (grep for `reply`/`respon`: none in the
  parser). `Terminal` exposes only `advance`, `snapshot`, `resize`,
  `set_default_colors`, `dimensions` (`crates/term-core/src/lib.rs:46-100`).
- **Existing tests already expect the guard's direction.** The only term-core inputs
  that send a marker or intermediate CSI with a final other than `h`/`l` are
  `vt_tui.rs:428-445` (`>4;2m`, `<1S`, `=2K`, `>3r`, `>2;4r`) and
  `parser.rs:878-892` (`>4;2m`, `=4m`, `<4m`). All of them assert the sequence is
  ignored, so the inverted guard keeps them green. A workspace-wide scan of every
  file under `crates/` (raw ESC bytes and `\x1b`/`\u{1b}` literals, fixtures
  included, 2026-11-29 UTC) found no other input of this kind. The remaining hits are
  SGR mouse reports `\x1b[<…M/m` in `crates/app` (bytes the app *writes* to the PTY,
  never fed to `Terminal`) and one false match in `ai-monitor/src/telemetry.rs`.
- **Integration-test surface.** `crates/term-core/tests/vt_tui.rs` drives
  `Terminal::new(cols, rows, FG, BG)` + `advance` + `snapshot()`, reading
  `snap.cell(col,row).ch`, `snap.cursor.row/col` and attrs (`Cell.attrs: CellAttrs`,
  `crates/term-core/src/grid.rs:145-149`). Prior unattended TTs live beside it as
  `tt{n}_*_tests.rs`. `crates/term-core/tests/fixtures/` does not exist yet.
  `crates/ai-monitor/tests/fixtures/` is the precedent for committed fixtures.
- **The capture, replayed (2026-11-29, measured in this session).** The bytes are
  Claude Code 2.1.332, captured at 81×28 in an untrusted folder:
  `/private/tmp/claude-501/-Users-hyunhokim-IdeaProjects-terminal/cf28b527-7de5-4186-85fa-39359090cb3e/scratchpad/cap1.bin`,
  1559 bytes. Its `cap1.bin.marks` records `1341 send '\x1b[B'` (↓) and
  `1450 send '\x1b[A'` (↑). `ESC[?u` is at offset 1325. The capture opens with
  `ESC 7 ESC[r ESC 8`. The replay prefixes `$ claude\r\n`, then feeds `[..1341]`,
  `[1341..1450]` and `[1450..]` into `Terminal::new(81, 28, …)`:
  (Rows and `(row, col)` below are 0-based. Row text is trimmed of trailing spaces.)
  - **as-is, before ↓**: dialog drawn correctly. Row 2 is a full 81-cell `─` rule,
    row 16 ` ❯ No, exit`, row 17 `   Yes, I trust this folder`. Cursor is already at
    (1, 0), because `?u` restored it inside the first chunk.
  - **as-is, after ↓**: row 1 `   No, exit`, row 2
    `─❯─Yes, I trust this folder──…` (the rule, overwritten), rows 16/17 unchanged
    (`❯ No, exit`), cursor (2, 1). This is the screenshot.
  - **as-is, after ↑**: row 1 ` ❯ No, exit`, row 2 `─ ─Yes, I trust this folder──…`,
    rows 16/17 unchanged, cursor (1, 1).
  - **`?u` stripped, before ↓ / after ↓ / after ↑**: rows 1/2 stay blank / unbroken
    rule. Rows 16/17 go `❯ No` / `  Yes` → `  No` / `❯ Yes` → `❯ No` / `  Yes`.
    Cursor (16,1) → (17,1) → (16,1). Stripping `?u` is equivalent to the fix for
    this stream: its only other private-marker CSIs are `?25h`, `?25l`, `?2004h`,
    `?2031h`, `?1004h` (all `h`/`l`, unchanged) and `>0q` (already ignored), and it
    has no CSI with a non-private intermediate.
  The scratch test was deleted afterwards. The working tree was clean before this
  spec.
- **Sanitized fixture, already made.** `specs/csi-private-marker-u/claude-trust-dialog-81x28.bin`
  is the capture with three equal-length byte substitutions: `hyunhokim` →
  `exampleus`, `cf28b527-7de5-41` → `00000000-0000-00`, `86-85fa-39359090cb3e` →
  `00-0000-000000000000`. Each occurs once, all before offset 1341. It is still 1559
  bytes, bytes `[1341..]` are identical to the original, and the first path row
  still fills to column 81. SHA-256
  `e629f376c40dadf3dc969705ff8c1db5a17ef58f011cdbc338998a6c586e91fe`. The marks
  (1341, 1450) are unchanged.
- **Mutation coverage.** `.cargo/mutants.toml` documents scoped runs:
  `cargo mutants --in-diff <(git diff origin/main)`. CLAUDE.md says to record the
  survivor count.
- **Build/test/lint**: `cargo build`, `cargo test --workspace`,
  `cargo clippy --workspace --all-targets -- -D warnings` (CLAUDE.md). The rustfmt
  hook fires only on Edit/Write (memory).
- **Sibling worktrees**: no `specs/*csi*` / `*private*` spec in any `terminal*`
  worktree besides this repo's own `csi-cursor-moves` and
  `sgr-private-intermediate-guard`.

## L2 Checkpoints (unattended)

Complexity: **Simple** (0 signals). One subsystem (the CSI dispatcher). No external
resources, async, state machine, actors or schema. Brownfield weights apply (Core 30,
Scope 20, Error 25, Data 15, Implementation 10). Every checkpoint is settled by the
request (rule 1) or by L1 (rule 2). None is fenced: this is parser dispatch, with no
schema, auth, payment or secrets.

| Dimension | Checkpoints | Resolved by |
|-----------|-------------|-------------|
| Core | which `?` finals are ignored (D1); which keep dispatching (D2) | request; L1 arm walk |
| Scope | queries are not answered (Non-goals); non-private intermediates that reach an arm become no-ops, none implemented (D1, Non-goals) | request; L1 no-reply-channel; L2 review |
| Error/Edge | `?` plus a second intermediate, e.g. `?1$J` (D2); `>`/`<`/`=` with `J`/`K` stays ignored (D3); bare `s`/`u`/`r` unchanged (Constraints) | L1 vte channel; precedent spec |
| Data | `GridSnapshot` contract unchanged (Constraints); fixture provenance and sanitizing (D5) | L1 |
| Implementation | guard placement and shape (D3); test layout (D4, D5, D6) | L1 precedent + TT convention |

Scoreboard: 11/11 resolved, composite 1.00, every dimension ≥ 0.60, unknowns 0.
Inversion probe: *what if every requirement passes and the dialog is still wrong
in the app?* The replay drives `term_core::Terminal`, the same parser the app feeds
(`crates/app/src/session.rs:166` hands PTY bytes to `Terminal::advance`). A second cause in the app
layer, such as the renderer's cursor, would show as the cursor drawn somewhere other
than `snapshot().cursor`, and no screenshot shows that. Recorded as the manual
check R0.2. No new checkpoint.

## Decisions

### D1: The plain `match action` runs only for a CSI with no intermediates, or with `?` alone and final `J`/`K`; every other CSI is a no-op
- **Status**: assumed (revised at L2 review from "`?` joins the `>`/`<`/`=` early return")
- **Rationale**: The request's fix makes `?` join the `>`/`<`/`=` early return. This
  decision keeps that outcome for every `?` sequence and states the rule the other
  way round: an arm runs only when the CSI carries nothing the arm does not
  understand. No arm reads `intermediates` (Research), so a non-empty set always
  means "a different command that shares this final byte". The arm walk found five
  `?` sequences misread today: `?u` → SCORC, `?s` → SCOSC, `?r` → DECSTBM + home,
  `?S` → SU, `?m` → SGR. It also found four non-private ones: DECRQTSR `$u` →
  SCORC, DECCARA `$r` → DECSTBM + home, SL `SP @` → ICH, SR `SP A` → CUU. Two of
  those hit the very arms this bug hit (`u`, `r`). Rejected alternatives:
  - **The request's literal shape**: add `?` to the `>`/`<`/`=` marker list. It fixes
    every `?` case identically, but leaves the four non-private misreads. And the
    reason for rejecting a blocklist (below) applies to it as well: a list of
    *markers* lets through every intermediate that is not on the list. The inverted
    rule costs the same one guard.
  - **A blocklist of finals** (`u`/`s`/`r` only). It leaves `?S` (XTSMGRAPHICS
    scrolls the screen) and `?m` (XTQMODKEYS sets attributes, the symptom of
    `sgr-private-intermediate-guard`) misread, and any arm added later would inherit
    the fall-through silently.
  - **Answering `?u`** (Kitty flags). `term-core` has no reply channel (Research), and
    the `?u`-stripped replay renders correctly, so a reply is not needed for this bug.

  *Steelman against:* a blanket no-op could swallow a sequence that some app relies
  on us "accidentally" honouring, and widening past `?` reaches sequences no capture
  exercises. Answered by the arm walk: the only intermediate forms that mean the same
  as their plain arm are `?J`/`?K`, kept by D2. Every other one either has no arm
  (already a no-op today) or means something unrelated to its plain arm, so honouring
  it is always a misread, never a feature. The non-private cases have no real-output
  capture, so their tests (D4) are synthetic by necessity. Each one asserts only "this
  arm did not fire", which needs no capture.

  *Second steelman:* the inverted rule brings in the opposite failure. A command that
  legitimately carries an intermediate, added later as an arm inside `match action`
  (DECSCUSR `CSI Ps SP q` for cursor shape is the likeliest next one), would never
  fire, because the guard returns first. Accepted, with a rule: an intermediate-bearing
  command is dispatched **above** the guard, as the `?` `h`/`l` block already is. The
  failure is loud, not silent. A new arm placed under the guard fails its own first
  positive test, whereas today's misread passes every test that does not look for it.
  D3 puts this rule in the guard's comment, where the next implementer meets it.

### D2: `CSI ? Ps J` and `CSI ? Ps K` keep dispatching as ED / EL, only when `?` is the sole intermediate
- **Status**: resolved
- **Rationale**: From the request. DECSED/DECSEL erase only unprotected cells, and
  this terminal has no protected cells (no DECSCA), so they are exactly ED/EL. That is
  today's behaviour, so keeping it changes nothing. The exception requires
  `intermediates == [b'?']` exactly. `CSI ? 1 $ J`, delivered as `[b'?', b'$']`
  (Research), is ignored. That case is hypothetical, but it is the only input that
  tells exact matching apart from `first() == Some(&b'?')`, so D4 tests it. Rejected
  alternatives:
  - Ignoring `?J`/`?K` as well. Simpler, but a regression for an app that uses
    selective erase to clear, which would leave stale text on screen.
  - Matching on `intermediates.first()` for the exception. That would let
    `CSI ? 1 $ J` erase.

### D3: One guard after the existing `?` `h`/`l` block replaces the `>`/`<`/`=` early return
- **Status**: assumed
- **Rationale**: The `?` `h`/`l` block (`parser.rs:416-462`) stays byte-identical
  and keeps running first. The `>`/`<`/`=` block (`parser.rs:464-473`) is replaced by
  one guard. It returns unless `intermediates` is empty, or is exactly `[b'?']` with
  `action` `J` or `K`. In particular, `CSI > J` stays ignored. The comment above it
  is rewritten to name the `?u` trust-dialog bug and the `>4;2m` underline bug as the
  two cases that motivated it, to state the D2 exception, and to state D1's placement
  rule: a command that carries an intermediate (e.g. a future DECSCUSR `SP q`) must
  be dispatched above this guard, like the `h`/`l` block, never as an arm below it. Rejected alternatives:
  - Folding the `h`/`l` block into the same `match`. That churns the private-mode
    code for no behavioural gain, and its tests guard that code.
  - Per-arm checks (`'u' if intermediates.is_empty()`). That repeats the guard in
    every arm and misses any arm added later.

### D4: Acceptance tests drive the public `Terminal` facade, one negative and one control per case
- **Status**: assumed
- **Rationale**: Built on the shapes in `vt_tui.rs` (`Terminal::new`, `advance`,
  `snapshot()`). Every misread case gets a test that fails on today's parser, and
  every kept behaviour gets a positive control. A guard that swallowed `CSI u` or
  `CSI m` entirely would pass a negative-only test (the lesson of
  `sgr-private-intermediate-guard` D3). The full list (exact bytes in R1/R2):
  - **ignored `?`** (R1): `?u` (cursor not restored), `?25s` (cursor not saved),
    `?2;4r` (no region, no home), `?1;1;0S` (no scroll), `?4m` (no underline), `?2A`
    (cursor not moved);
  - **ignored non-private** (R1): `1$u` (cursor not restored), `1 @` (`SP`
    intermediate, nothing inserted);
  - **D2 exception** (R2): `?J` erases cursor→end like `J`; `?K` erases cursor→EOL
    like `K`;
  - **D2 exactness** (R2): `?1$J` does not erase;
  - **`>`/`<`/`=` with `J`/`K`** (R2): `>J` and `=K` do not erase;
  - **bare controls** (R2): `CSI s`/`CSI u` round-trip, `CSI 2;4r` homes, `CSI S`
    scrolls, `CSI 4m` underlines, and `?7l` (one of the untouched `h`/`l` modes) still
    disables autowrap.

  The unattended TT rule puts them in new `crates/term-core/tests/tt*_…_tests.rs`
  files. Rejected alternative: adding cases to `parser.rs`'s `mod tests`. A TT may not
  edit existing test files, and the public facade is enough to observe every case.

### D5: The real capture becomes a committed fixture, sanitized byte-for-byte at equal length
- **Status**: resolved
- **Rationale**: The request asks for a test that feeds "this capture's sequence".
  The original sits in `/private/tmp`, which a reboot clears, so the spec already
  holds a sanitized copy (`specs/csi-private-marker-u/claude-trust-dialog-81x28.bin`,
  SHA-256 in Research). The TT copies it to
  `crates/term-core/tests/fixtures/claude_trust_dialog_81x28.bin` and loads it with
  `include_bytes!`. Equal-length substitutions keep the ↓/↑ marks (1341, 1450) and
  the first path row's fill to column 81 (and so its pending wrap) exactly as
  captured. The test asserts the fixture is 1559 bytes and that `ESC[?u` sits at
  offset 1325, so a re-capture with different offsets fails loudly instead of
  splitting mid-sequence. Rejected alternatives:
  - A hand-minimised byte string. It would prove the mechanism but not "the real
    output". The real stream also exercises `ESC7 ESC[r ESC8`, the OSC 8 hyperlink and
    the `ESC[nG` space skipping together.
  - Committing the raw capture. It contains a home-directory user name and a session
    UUID.

### D6: The replay asserts the measured rows from Research, at all three cut points
- **Status**: resolved
- **Rationale**: The replay feeds the prefix `$ claude\r\n` and then fixture
  `[..1341]`, `[1341..1450]` and `[1450..]` into `Terminal::new(81, 28, …)`. All rows
  and `(row, col)` pairs are 0-based. Rows are read as `snapshot().cell(col, row).ch`
  over all 81 columns, trimmed of trailing spaces. After each chunk the test asserts:
  - row 1 is empty and row 2 is exactly 81 `─` (U+2500) cells (the top rule is
    untouched);
  - rows 16/17 hold the expected menu state: ` ❯ No, exit` / `   Yes, I trust this
    folder`, then `   No, exit` / ` ❯ Yes, I trust this folder`, then the first pair
    again;
  - `snapshot().cursor` is `row == 16, col == 1`, then `row == 17, col == 1`, then
    `row == 16, col == 1`.

  All of these are the `?u`-stripped measurements, which Research shows are what a
  correct parser produces for this stream. On the unfixed parser the first chunk
  already fails on the cursor, and the ↓ chunk fails on rows 1/2 and rows 16/17 as
  well, so the test fails without the fix (the request's "confirm it fails without the
  fix"). Rejected alternative: an insta snapshot. These are positional invariants
  (cursor, specific rows), the same reason `vt_tui.rs` and `scrollback.rs` assert
  directly.

### D7: Red-before-green is shown by task order, and the guard is checked by mutation
- **Status**: assumed
- **Rationale**: The TTs land before T1 edits `parser.rs`, so running them first
  shows the negative tests failing on the current parser. T1 records that red run
  before editing, then the green run after. T1 then runs
  `cargo mutants -p term-core --in-diff <(git diff origin/main -- crates/term-core/src/parser.rs)`
  and records the survivor count, which must be 0 or each survivor argued equivalent.
  The likeliest survivors are on the D2 exception (dropping `J`, `K`, or exactness).
  D4's `?J`/`?K` controls and the `?1$J` exactness test exist to kill them. Rejected
  alternative: temporarily reverting the fix to show red. Task order already gives
  that proof without the revert-and-restore hazard (memory: `cp -p` leaves a stale
  cargo build).

## Constraints
- `CSI ? Pm h` / `CSI ? Pm l` dispatch is unchanged. The block at `parser.rs:416-462`
  is not edited.
- `>`/`<`/`=` CSIs stay ignored for every final, `J` and `K` included.
- The bare forms keep their current meaning: `CSI s` (fewer than 2 params) saves,
  `CSI u` restores, `CSI r` / `CSI t;b r` set the region and home, `CSI S` scrolls,
  `CSI m` is SGR, `CSI J` / `CSI K` erase, and every other arm is unchanged.
- `ESC 7` / `ESC 8` (`esc_dispatch`) are untouched.
- The change is confined to `crates/term-core`, with no new dependency.
  `GridSnapshot` is unchanged. `term-core` stays GPU-free (dependency-direction rule).
- `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`
  pass. `cargo fmt --check` is clean.
- The committed fixture contains no user name, home path or session id from the
  original capture.

## Known Gaps
- **Queries go unanswered.** Claude Code 2.1.332 renders correctly without replies.
  A future version that blocks waiting for DA1 (`CSI c`) or the Kitty `?u` reply
  would need a reply channel `term-core` does not have.
- **The fixture is one version and one layout** (2.1.332, 81×28, trust dialog). It
  locks the mechanism, not every Claude Code screen.
- **The non-private-intermediate cases have no real capture.** No captured app sends
  `$u`, `$r`, `SP @` or `SP A`. Their tests are synthetic and assert only that the
  plain arm did not fire.
- L2-reviewer: round 3 PASS. Round 1 (NEEDS_FIX) was addressed by revising D1, D2, D4, D6 and D7.
  Round 2 (NEEDS_FIX) was addressed by D1's second steelman, D3's comment rule and
  the Done-when wording.

## Requirements

Conventions for every GWT below: coordinates are 0-based `(row, col)` read from
`Terminal::snapshot().cursor`. A "row" is `snapshot().cell(col, row).ch` over all
columns, trimmed of trailing spaces. "Rows `r0..r5`" means a `Terminal::new(10, 6, …)`
that was fed `r0\r\nr1\r\nr2\r\nr3\r\nr4\r\nr5`. Every When feeds bytes through the
public function `term_core::Terminal::advance`.

### R0: Claude Code's trust-dialog redraw lands on the menu's own rows, because `csi_dispatch` runs a plain arm only for an intermediate-free CSI — D1, D3, D7

#### R0.1: The guard has D3's shape and comment (manual)
- **Given**: `crates/term-core/src/parser.rs::csi_dispatch` after T1
- **When**: a reader inspects the code between the `?` `h`/`l` block and `match action`
- **Then**: the `h`/`l` block is byte-identical to `origin/main`. One guard replaces
  the `>`/`<`/`=` early return and returns unless `intermediates` is empty or is
  exactly `[b'?']` with `action` `J`/`K`. Its comment names the `?u` and `>4;2m`
  bugs, the `J`/`K` exception, and the rule that intermediate-bearing commands are
  dispatched above the guard.

#### R0.2: The dialog is right in the running app (manual)
- **Given**: a release build of the app (`/run-term`), a fresh untrusted folder, and
  a window about 81×28
- **When**: `claude` is started there and ↓ then ↑ is pressed on the trust dialog
- **Then**: the `❯` moves between the dialog's own two rows. Nothing is painted over
  the yellow top rule, and the cursor block is not drawn under the prompt.

#### R0.3: Red before green is recorded (manual)
- **Given**: TT1–TT3's files present in the working tree and `parser.rs` unchanged from `origin/main`
- **When**: `cargo test -p term-core --no-fail-fast --test <each tt file>` runs before
  T1 edits, and again after
- **Then**: the first run fails exactly the negative tests (every R1 test, R2.3, and
  R3.2–R3.4). R2's controls and R3.1 pass on both runs. The second run passes everything. Both outputs
  are summarised in `specs/csi-private-marker-u/evidence.md`.

#### R0.4: The guard survives mutation
- **Given**: T1's change in the working tree
- **When**: `cargo mutants -p term-core --in-diff <(git diff origin/main -- crates/term-core/src/parser.rs)` runs
- **Then**: 0 mutants are missed, or each one is argued equivalent in `evidence.md`.
  The survivor count is recorded there.

#### R0.5: Workspace gates are green
- **Given**: all tasks done
- **When**: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`
  and `cargo fmt --check` run
- **Then**: each exits 0

### R1: A CSI carrying a marker or intermediate does not fire the plain arm that shares its final byte — D1, D3, D4

#### R1.1: `CSI ? u` does not restore the cursor
- **Given**: `Terminal::new(20, 5, …)` fed `\x1b[5;5H\x1b7\x1b[2;3H` (saved (4,4), now at (1,2))
- **When**: `Terminal::advance(b"\x1b[?u")`
- **Then**: cursor is (1, 2). Today it is (4, 4).

#### R1.2: `CSI ? 25 s` does not save the cursor
- **Given**: `Terminal::new(20, 5, …)` fed `\x1b[5;5H\x1b[s\x1b[2;3H` (saved (4,4), now at (1,2))
- **When**: `Terminal::advance(b"\x1b[?25s\x1b[1;1H\x1b[u")`
- **Then**: cursor is (4, 4). Today it is (1, 2).

#### R1.3: `CSI ? 2 ; 4 r` sets no scroll region and does not home
- **Given**: rows `r0..r5`, then `\x1b[4;5H` (cursor (3, 4))
- **When**: `Terminal::advance(b"\x1b[?2;4r")`, then `Terminal::advance(b"\x1b[4;1H\n")`
- **Then**: after the first call the cursor is (3, 4). After the second, rows 0–5 are
  still `r0`..`r5` and `cursor.row == 4`. Today the first call homes to (0, 0), and the
  LF at the region bottom scrolls rows 1–3.

#### R1.4: `CSI ? 1 ; 1 ; 0 S` does not scroll
- **Given**: rows `r0..r5`
- **When**: `Terminal::advance(b"\x1b[?1;1;0S")`
- **Then**: rows 0–5 are still `r0`..`r5`. Today row 0 is `r1`.

#### R1.5: `CSI ? 4 m` sets no attribute
- **Given**: `Terminal::new(20, 5, …)`
- **When**: `Terminal::advance(b"\x1b[?4mX")`
- **Then**: cell (0, 0) is `X` and its `attrs` do not contain `CellAttrs::UNDERLINE`

#### R1.6: `CSI ? 2 A` does not move the cursor
- **Given**: `Terminal::new(20, 5, …)` fed `\x1b[3;5H` (cursor (2, 4))
- **When**: `Terminal::advance(b"\x1b[?2A")`
- **Then**: cursor is (2, 4). Today it is (0, 4).

#### R1.7: `CSI 1 $ u` (non-private intermediate) does not restore the cursor
- **Given**: `Terminal::new(20, 5, …)` fed `\x1b[5;5H\x1b7\x1b[2;3H`
- **When**: `Terminal::advance(b"\x1b[1$u")`
- **Then**: cursor is (1, 2). Today it is (4, 4).

#### R1.8: `CSI 1 SP @` (non-private intermediate) inserts nothing
- **Given**: `Terminal::new(10, 2, …)` fed `abcdef\x1b[1;1H`
- **When**: `Terminal::advance(b"\x1b[1 @")`
- **Then**: row 0 is `abcdef`. Today it is ` abcdef`.

### R2: The kept forms still act: `?J`/`?K` erase, bare arms run, `h`/`l` modes switch, and `>`/`<`/`=` stay ignored — D2, D3, D4

#### R2.1: `CSI ? J` erases cursor→end exactly as `CSI J`
- **Given**: two terminals, each with rows `r0..r5` and then `\x1b[3;1H`
- **When**: `Terminal::advance(b"\x1b[?J")` on one and `Terminal::advance(b"\x1b[J")` on the other
- **Then**: both show rows `r0`, `r1`, then four empty rows

#### R2.2: `CSI ? K` erases cursor→EOL exactly as `CSI K`
- **Given**: two `Terminal::new(10, 2, …)`, each fed `abcdef\x1b[1;3H`
- **When**: `Terminal::advance(b"\x1b[?K")` on one and `Terminal::advance(b"\x1b[K")` on the other
- **Then**: row 0 is `ab` on both

#### R2.3: `CSI ? 1 $ J` (a second intermediate) erases nothing
- **Given**: rows `r0..r5`, then `\x1b[3;2H`
- **When**: `Terminal::advance(b"\x1b[?1$J")`
- **Then**: rows 0–5 are still `r0`..`r5`. Today rows 0–2 are erased up to the cursor.

#### R2.4: `CSI > J` and `CSI = K` stay ignored
- **Given**: rows `r0..r5`, then `\x1b[3;1H`
- **When**: `Terminal::advance(b"\x1b[>J\x1b[=K")`
- **Then**: rows 0–5 are still `r0`..`r5`

#### R2.5: The bare arms still run
- **Given**: fresh terminals, one per case
- **When**: `Terminal::advance` with:
  - (a) `\x1b[5;5H\x1b[s\x1b[1;1H\x1b[u` on 20×5;
  - (b) `\x1b[4;5H\x1b[2;4r` on 20×5;
  - (c) `\x1b[S` on rows `r0..r5`;
  - (d) `\x1b[4mX` on 20×5
- **Then**:
  - (a) cursor is (4, 4);
  - (b) cursor is (0, 0);
  - (c) row 0 is `r1` and row 5 is empty;
  - (d) cell (0, 0) contains `CellAttrs::UNDERLINE`

#### R2.6: A `?` `h`/`l` mode still switches
- **Given**: `Terminal::new(5, 2, …)`
- **When**: `Terminal::advance(b"\x1b[?7labcdefg")`
- **Then**: row 0 is `abcdg` and `cursor.row == 0` (autowrap off: the last column is
  overwritten)

### R3: The real Claude Code capture replays with the menu update on the menu's rows — D5, D6

#### R3.1: The fixture is the sanitized capture
- **Given**: `crates/term-core/tests/fixtures/claude_trust_dialog_81x28.bin`, loaded
  with `include_bytes!`
- **When**: the replay test starts
- **Then**: it is 1559 bytes, and bytes `[1325..1329]` (`[QUERY_U_AT..QUERY_U_AT + 4]`) are `\x1b[?u`. The file is
  byte-identical to `specs/csi-private-marker-u/claude-trust-dialog-81x28.bin`
  (checked once by `cmp` when TT3 creates it).

#### R3.2: Before ↓ the cursor is on the menu
- **Given**: `Terminal::new(81, 28, …)` fed `$ claude\r\n`
- **When**: `Terminal::advance(&fixture[..1341])`
- **Then**: row 0 is `$ claude`, row 1 is empty, row 2 is 81 `─`, row 16 is
  ` ❯ No, exit`, row 17 is `   Yes, I trust this folder`, and the cursor is (16, 1)

#### R3.3: After ↓ the selection moves on the menu's own rows
- **Given**: the R3.2 state
- **When**: `Terminal::advance(&fixture[1341..1450])`
- **Then**: row 1 is empty, row 2 is 81 `─`, row 16 is `   No, exit`, row 17 is
  ` ❯ Yes, I trust this folder`, and the cursor is (17, 1). Today: row 1 is
  `   No, exit`, row 2 starts `─❯─Yes`, and the cursor is (2, 1).

#### R3.4: After ↑ the selection moves back
- **Given**: the R3.3 state
- **When**: `Terminal::advance(&fixture[1450..])`
- **Then**: row 1 is empty, row 2 is 81 `─`, row 16 is ` ❯ No, exit`, row 17 is
  `   Yes, I trust this folder`, and the cursor is (16, 1)

## Tasks

No task is fenced: the work is parser dispatch and tests. There is no schema,
migration, auth, payment or secret anywhere in it. There are no `[infra]` tasks, so
the TTs depend on nothing and run in parallel.

### TT1: acceptance tests for R1's GWTs
- **Fulfills**: R1 (tests)
- **Depends on**: (none) ← parallel with TT2, TT3
- **Creates**: `crates/term-core/tests/tt1_csi_intermediate_guard_tests.rs` only
- **Work**: one `#[test]` per sub-requirement R1.1–R1.8, named after it (e.g.
  `r1_1_question_u_does_not_restore_cursor`). Use the exact bytes and expected
  `(row, col)` / rows / attrs from each GWT, through `Terminal::new`, `advance` and
  `snapshot()` only. Copy the `row()` helper shape from `crates/term-core/tests/vt_tui.rs`
  into the file rather than importing it. Each assertion message names the sequence and
  the sub-requirement. On the current parser every R1 test is expected to fail. That is
  the point, so do not weaken an assertion to make it pass.

### TT2: acceptance tests for R2's GWTs
- **Fulfills**: R2 (tests)
- **Depends on**: (none) ← parallel with TT1, TT3
- **Creates**: `crates/term-core/tests/tt2_csi_kept_forms_tests.rs` only. A different
  file from the existing `tt2_clear_repair_tests.rs`, which must not be touched.
- **Work**: one `#[test]` per sub-requirement R2.1–R2.6, with R2.5's four cases as four
  tests. Same API and helper rules as TT1. On the current parser R2.3 is expected to
  fail and every other R2 test to pass.

### TT3: acceptance tests for R3's GWTs (capture replay)
- **Fulfills**: R3 (tests)
- **Depends on**: (none) ← parallel with TT1, TT2
- **Creates**: `crates/term-core/tests/fixtures/claude_trust_dialog_81x28.bin` (a new
  directory with no `.rs` file, so cargo does not treat it as a test target) and
  `crates/term-core/tests/tt3_claude_trust_dialog_replay_tests.rs`
- **Work**:
  - `cp specs/csi-private-marker-u/claude-trust-dialog-81x28.bin crates/term-core/tests/fixtures/claude_trust_dialog_81x28.bin`
    (plain `cp`), then `cmp` the two and `shasum -a 256` the copy against Research's
    hash.
  - In the test file, `const FIXTURE: &[u8] = include_bytes!("fixtures/claude_trust_dialog_81x28.bin");`
    and named constants `DOWN_AT = 1341`, `UP_AT = 1450`, `QUERY_U_AT = 1325`, with a
    doc comment giving the capture's provenance: Claude Code 2.1.332, 81×28,
    untrusted folder, ↓ then ↑, sanitized at equal length.
  - R3.1 is its own test. R3.2–R3.4 are one test that replays the three chunks in
    order and asserts after each, because each Given is the previous state.
  - "81 `─`" is asserted as `row(t, 2) == "─".repeat(81)`.
  - On the current parser R3.2–R3.4 are expected to fail and R3.1 to pass.

### T1: Replace the `>`/`<`/`=` early return with the intermediate guard, and record the evidence [vertical]
- **Fulfills**: R0, R1, R2, R3
- **Depends on**: TT1, TT2, TT3
- **Modifies**: `crates/term-core/src/parser.rs` (the block at `:464-473` and its
  comment, nothing else). **Creates** `specs/csi-private-marker-u/evidence.md`.
- **Work**:
  1. Run `cargo test -p term-core --no-fail-fast --test tt1_csi_intermediate_guard_tests --test tt2_csi_kept_forms_tests --test tt3_claude_trust_dialog_replay_tests`
     on the unedited parser. `--no-fail-fast` is required: without it cargo stops at
     the first failing binary (TT1), and TT2/TT3 never run. Record in `evidence.md`
     which tests fail. The expected
     red set is all of R1, R2.3 and R3.2–R3.4. Any difference is stated, not glossed.
  2. Replace the `if matches!(intermediates.first(), Some(&(b'>' | b'<' | b'='))) { return; }`
     block with the D3 guard. Keep running when `intermediates.is_empty()`, or when
     `intermediates == [b'?']` and `matches!(action, 'J' | 'K')`. Otherwise `return`.
     Rewrite its comment per D3: the `?u` trust-dialog bug, the `>4;2m` bug, the
     `J`/`K` exception, and the placement rule for intermediate-bearing commands. Use
     Edit, so the rustfmt hook runs. Leave the `h`/`l` block (`:416-462`) untouched.
  3. Re-run the three TT targets (all green), then `cargo test --workspace`,
     `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check`
     (R0.5). If an existing test fails, it is either a live-machine flake (attribute it
     against `origin/main` in a worktree first) or a real conflict with D1, which is
     reported, not patched around.
  4. Run R0.4's `cargo mutants` command. Record the missed count and each survivor
     with its equivalence argument in `evidence.md`. If a survivor is not equivalent,
     the guard's condition says less than it means: prefer rewriting it over adding an
     `exclude_re` (CLAUDE.md).
  5. `git diff origin/main -- crates/term-core/src/parser.rs`, to confirm the `h`/`l`
     block is unchanged (R0.1).

## External Dependencies

### Pre-work
(none). The sanitized fixture is already in `specs/csi-private-marker-u/`, so the
`/private/tmp` original is not needed.

### Post-work
- R0.2's manual check in the running app: `/run-term`, then run `claude` in a fresh
  untrusted folder and press ↓ / ↑ on the trust dialog. It needs a person at the
  screen, so unattended execution leaves it here.
- Commit and PR are the person's to do. An unattended run never pushes.

## Spec Review
- **Verdict**: PASS
- **Reviews**: 3
- **Fixed**:
  - [Testability] R3.1 — byte range `[1325..1330]` (5 bytes) → `[1325..1329]` (`ESC[?u` is 4)
  - [Consistency] R0.3 — red set aligned with TT3 / T1 step 1: R3.2–R3.4 fail, R3.1 passes on both runs
  - [Readiness] R0.3 Given — "TT1–TT3 committed" → files present in the working tree (unattended runs never commit)
  - [Readiness] R0.3 When / T1 step 1 — added `--no-fail-fast` so TT2/TT3 run after TT1 fails
- **Not changed**:
  - [Grounding] "`specs/sgr-private-intermediate-guard/spec.md` is not in the working tree" — false: the file is present and tracked (`git ls-files`, last touched in 42f8bf1)
- **Open**: (none)
