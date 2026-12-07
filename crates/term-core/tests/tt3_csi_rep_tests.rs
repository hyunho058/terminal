//! Acceptance tests for R3: Repeat preceding graphic character via REP (`CSI Pn b`) — D4.

use term_core::{CellAttrs, Color, Cursor, GridSnapshot, Terminal};

const FG: Color = Color(0xE0E0E0);
const BG: Color = Color(0x101010);

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, FG, BG)
}

fn row_text(snap: &GridSnapshot, row: u16) -> String {
    let mut out = String::with_capacity(snap.cols as usize);
    for col in 0..snap.cols {
        if let Some(cell) = snap.cell(col, row) {
            if !cell.is_continuation() {
                out.push(cell.ch);
            }
        }
    }
    out.trim_end().to_string()
}

fn assert_rep_noop_at_cursor(t: &mut Terminal, context: &str) {
    let before = t.snapshot();
    t.advance(b"\x1b[5b");
    let after = t.snapshot();

    assert_eq!(
        after.cursor, before.cursor,
        "{context}: cursor must not move when REP is a no-op"
    );

    let row = after.cursor.row;
    let start_col = after.cursor.col;
    let end_col = start_col.saturating_add(5).min(after.cols);
    for col in start_col..end_col {
        let cell = after.cell(col, row).expect("cursor cell in bounds");
        assert!(
            cell.is_blank(),
            "{context}: cell ({col}, {row}) at cursor must remain blank, found {:?}",
            cell.ch
        );
    }
}

/// R3.1: REP (`CSI Pn b`) repeats the last printed graphic character `Pn` times with the active SGR pen.
#[test]
fn r3_1_rep_repeats_last_char_with_active_sgr_pen() {
    // Omitted parameter defaults to 1.
    let mut omitted = term(20, 3);
    omitted.advance(b"a\x1b[b");
    let snap = omitted.snapshot();
    assert_eq!(row_text(&snap, 0), "aa");
    assert_eq!(snap.cursor, Cursor { col: 2, row: 0 });

    // Zero parameter defaults to 1.
    let mut zero = term(20, 3);
    zero.advance(b"a\x1b[0b");
    let snap = zero.snapshot();
    assert_eq!(row_text(&snap, 0), "aa");
    assert_eq!(snap.cursor, Cursor { col: 2, row: 0 });

    // Explicit parameter repeats 4 times and inherits the active SGR bold pen.
    let mut bold_four = term(20, 3);
    bold_four.advance(b"a\x1b[1m\x1b[4b");
    let snap = bold_four.snapshot();
    assert_eq!(row_text(&snap, 0), "aaaaa");
    assert_eq!(snap.cursor, Cursor { col: 5, row: 0 });
    assert!(
        !snap
            .cell(0, 0)
            .expect("cell (0,0)")
            .attrs
            .contains(CellAttrs::BOLD),
        "original character printed before SGR must not be bold"
    );
    for col in 1..5 {
        let cell = snap.cell(col, 0).expect("repeated cell");
        assert_eq!(cell.ch, 'a');
        assert!(
            cell.attrs.contains(CellAttrs::BOLD),
            "repeated cell at col {col} must carry active SGR BOLD attribute"
        );
    }
    assert!(snap.cell(5, 0).expect("trailing cell").is_blank());

    // Omitted parameter also inherits active SGR pen.
    let mut bold_omitted = term(20, 3);
    bold_omitted.advance(b"a\x1b[1m\x1b[b");
    let snap = bold_omitted.snapshot();
    assert_eq!(row_text(&snap, 0), "aa");
    assert_eq!(snap.cursor, Cursor { col: 2, row: 0 });
    assert!(!snap
        .cell(0, 0)
        .expect("cell (0,0)")
        .attrs
        .contains(CellAttrs::BOLD));
    assert!(snap
        .cell(1, 0)
        .expect("cell (1,0)")
        .attrs
        .contains(CellAttrs::BOLD));
}

/// R3.2: REP is a no-op before any graphic print and after `ESC c` (RIS), but an
/// erase display (`CSI 2 J` / `CSI 3 J`) keeps the character to repeat, as xterm does.
#[test]
fn r3_2_rep_is_noop_before_print_and_after_ris_but_survives_erase_display() {
    // Fresh terminal before any graphic print.
    let mut fresh = term(20, 3);
    assert_rep_noop_at_cursor(&mut fresh, "fresh terminal");

    // After printing 'x' and clearing display with CSI 2 J / CSI 3 J, REP still
    // repeats 'x' from the homed cursor.
    for ed in [&b"\x1b[2J"[..], &b"\x1b[3J"[..]] {
        let mut after_ed = term(20, 3);
        after_ed.advance(b"x");
        after_ed.advance(ed);
        after_ed.advance(b"\x1b[5b");
        let snap = after_ed.snapshot();
        assert_eq!(row_text(&snap, 0), "xxxxx", "after {ed:?}");
        assert_eq!(snap.cursor, Cursor { col: 5, row: 0 }, "after {ed:?}");
    }

    // After printing 'x' and resetting with ESC c (RIS).
    let mut after_ris = term(20, 3);
    after_ris.advance(b"x\x1bc");
    assert_rep_noop_at_cursor(&mut after_ris, "after ESC c (RIS)");
}

/// R3.3: REP honors autowrap, deferred wrap, double-width characters, and ignores dropped chars.
#[test]
fn r3_3_rep_honors_wrap_wide_and_dropped_chars() {
    // (a) Autowrap across right margin on a 6x3 terminal.
    let mut wrap = term(6, 3);
    wrap.advance(b"abcde\x1b[3b");
    let snap = wrap.snapshot();
    assert_eq!(row_text(&snap, 0), "abcdee");
    assert_eq!(row_text(&snap, 1), "ee");
    assert_eq!(snap.cursor, Cursor { col: 2, row: 1 });
    assert!(!wrap.pending_wrap());

    // Deferred wrap: repeating into the final column arms pending_wrap without wrapping yet.
    let mut deferred = term(6, 3);
    deferred.advance(b"abcde\x1b[1b");
    let snap = deferred.snapshot();
    assert_eq!(row_text(&snap, 0), "abcdee");
    assert_eq!(row_text(&snap, 1), "");
    assert_eq!(snap.cursor, Cursor { col: 5, row: 0 });
    assert!(deferred.pending_wrap());

    // (b) DECAWM off (?7l): overwrites col 5 in place without wrapping onto row 1.
    let mut nowrap = term(6, 3);
    nowrap.advance(b"\x1b[?7l");
    assert!(!nowrap.autowrap());
    nowrap.advance(b"abcde\x1b[3b");
    let snap = nowrap.snapshot();
    assert_eq!(row_text(&snap, 0), "abcdee");
    assert_eq!(row_text(&snap, 1), "");
    assert_eq!(snap.cursor, Cursor { col: 5, row: 0 });

    // (c) Double-width character crossing a 4-col line preserves valid leader+continuation pairs.
    let mut wide = term(4, 3);
    wide.advance("한\x1b[2b".as_bytes());
    let snap = wide.snapshot();
    assert_eq!(row_text(&snap, 0), "한한");
    assert_eq!(row_text(&snap, 1), "한");
    assert_eq!(snap.cell(0, 0).expect("row0 col0").ch, '한');
    assert!(snap.cell(1, 0).expect("row0 col1").is_continuation());
    assert_eq!(snap.cell(2, 0).expect("row0 col2").ch, '한');
    assert!(snap.cell(3, 0).expect("row0 col3").is_continuation());
    assert_eq!(snap.cell(0, 1).expect("row1 col0").ch, '한');
    assert!(snap.cell(1, 1).expect("row1 col1").is_continuation());
    assert!(snap.cell(2, 1).expect("row1 col2").is_blank());
    assert!(snap.cell(3, 1).expect("row1 col3").is_blank());
    assert_eq!(snap.cursor, Cursor { col: 2, row: 1 });

    // (d) Dropped zero-width combining mark does not overwrite last printed character.
    let mut combining = term(6, 3);
    combining.advance("a\u{0301}\x1b[2b".as_bytes());
    let snap = combining.snapshot();
    assert_eq!(row_text(&snap, 0), "aaa");
    assert_eq!(snap.cursor, Cursor { col: 3, row: 0 });
}
