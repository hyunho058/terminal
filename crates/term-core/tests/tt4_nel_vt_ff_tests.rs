//! TT4: acceptance tests for R4 of `specs/csi-cbt-cht/spec.md` (L2: D5).
//!
//! R4: Next line (`ESC E` NEL) and C0 vertical tab / form feed (`0x0B` VT,
//! `0x0C` FF) through the public `Terminal` facade (`Terminal::new`, `advance`,
//! `snapshot()`, `pending_wrap()`, `scroll_region()`, `history_len()`).
//!
//! Coordinates are 0-based `(row, col)` read from `snapshot().cursor`.

use term_core::{Color, Terminal};

const FG: Color = Color(0xE0E0E0);
const BG: Color = Color(0x101010);

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, FG, BG)
}

/// One visible row, trimmed of trailing spaces.
fn row(t: &Terminal, r: u16) -> String {
    let snap = t.snapshot();
    let mut s = String::new();
    for col in 0..snap.cols {
        s.push(snap.cell(col, r).map(|c| c.ch).unwrap_or(' '));
    }
    s.trim_end().to_string()
}

/// Every visible row, trimmed.
fn rows(t: &Terminal) -> Vec<String> {
    let snap = t.snapshot();
    (0..snap.rows).map(|r| row(t, r)).collect()
}

/// `(row, col)` of the cursor.
fn cursor(t: &Terminal) -> (u16, u16) {
    let c = t.snapshot().cursor;
    (c.row, c.col)
}

/// Populate a 10x5 terminal with `r0..r4` on rows `0..=4`.
fn rows_r0_r4() -> Terminal {
    let mut t = term(10, 5);
    t.advance(b"r0\r\nr1\r\nr2\r\nr3\r\nr4");
    assert_eq!(rows(&t), ["r0", "r1", "r2", "r3", "r4"]);
    assert_eq!(t.history_len(), 0);
    t
}

/// Resolve the `Color` produced by SGR 42 (green background) via `Terminal`.
fn green_bg() -> Color {
    let mut probe = term(1, 1);
    probe.advance(b"\x1b[42m ");
    let bg = probe
        .snapshot()
        .cell(0, 0)
        .expect("probe cell (0, 0) exists")
        .bg;
    assert_ne!(
        bg, BG,
        "SGR 42 must set a green bg distinct from default BG"
    );
    bg
}

/// Assert every cell on `target_row` is blank `' '` with `expected_bg`.
fn assert_row_bce_filled(t: &Terminal, target_row: u16, expected_bg: Color, label: &str) {
    let snap = t.snapshot();
    for col in 0..snap.cols {
        let cell = snap
            .cell(col, target_row)
            .expect("cell within terminal bounds");
        assert_eq!(
            cell.ch, ' ',
            "{label}: newly revealed cell ({col}, {target_row}) must be blank"
        );
        assert_eq!(
            cell.bg, expected_bg,
            "{label}: newly revealed cell ({col}, {target_row}) must carry BCE green bg"
        );
    }
}

/// Assert every cell on `target_row` kept the default `BG`.
fn assert_row_default_bg(t: &Terminal, target_row: u16, label: &str) {
    let snap = t.snapshot();
    for col in 0..snap.cols {
        let cell = snap
            .cell(col, target_row)
            .expect("cell within terminal bounds");
        assert_eq!(
            cell.bg, BG,
            "{label}: untouched cell ({col}, {target_row}) must retain default bg"
        );
    }
}

/// R4.1: C0 `0x0B` (VT) and `0x0C` (FF) match `0x0A` (LF) including DECSTBM
/// scroll, BCE fill, and `pending_wrap` clear.
#[test]
fn r4_1_vt_and_ff_match_lf_including_decstbm_bce_and_pending_wrap() {
    let green = green_bg();
    let cases: [(&str, &[u8]); 2] = [("VT (0x0B)", b"\x0b"), ("FF (0x0C)", b"\x0c")];

    for (label, seq) in cases {
        // 1. Plain screen (no DECSTBM): cursor at (row=1, col=4) moves down to (2, 4).
        let mut t = rows_r0_r4();
        let mut lf = rows_r0_r4();
        t.advance(b"\x1b[2;5H");
        lf.advance(b"\x1b[2;5H");
        assert_eq!(cursor(&t), (1, 4));
        t.advance(seq);
        lf.advance(b"\n");
        assert_eq!(
            cursor(&t),
            (2, 4),
            "R4.1 {label}: must keep col 4 and advance to row 2 on plain screen"
        );
        assert_eq!(rows(&t), ["r0", "r1", "r2", "r3", "r4"]);
        assert_eq!(t.history_len(), 0);
        assert_eq!(
            t.snapshot(),
            lf.snapshot(),
            "R4.1 {label}: plain-screen result must match LF (0x0A)"
        );

        // 2. Inside DECSTBM `2;4` (0-based 1..=3): cursor at (row=1, col=4) moves to (2, 4).
        let mut t = rows_r0_r4();
        let mut lf = rows_r0_r4();
        t.advance(b"\x1b[2;4r\x1b[2;5H");
        lf.advance(b"\x1b[2;4r\x1b[2;5H");
        assert_eq!(t.scroll_region(), (1, 3));
        assert_eq!(cursor(&t), (1, 4));
        t.advance(seq);
        lf.advance(b"\n");
        assert_eq!(
            cursor(&t),
            (2, 4),
            "R4.1 {label}: inside DECSTBM must keep col 4 and advance to row 2"
        );
        assert_eq!(rows(&t), ["r0", "r1", "r2", "r3", "r4"]);
        assert_eq!(t.history_len(), 0);
        assert_eq!(
            t.snapshot(),
            lf.snapshot(),
            "R4.1 {label}: inside-region result must match LF (0x0A)"
        );

        // 3. At `scroll_bottom` (row=3, col=4) inside DECSTBM `2;4` with green bg `\x1b[42m`:
        // scrolls rows 1..=3 up by 1, fills row 3 with green BCE bg, keeps rows 0 and 4 untouched,
        // keeps cursor at (3, 4), and leaves history_len() == 0.
        let mut t = rows_r0_r4();
        let mut lf = rows_r0_r4();
        t.advance(b"\x1b[2;4r\x1b[42m\x1b[4;5H");
        lf.advance(b"\x1b[2;4r\x1b[42m\x1b[4;5H");
        assert_eq!(cursor(&t), (3, 4));
        t.advance(seq);
        lf.advance(b"\n");
        assert_eq!(
            cursor(&t),
            (3, 4),
            "R4.1 {label}: at scroll_bottom must keep cursor at (row=3, col=4)"
        );
        assert_eq!(
            rows(&t),
            ["r0", "r2", "r3", "", "r4"],
            "R4.1 {label}: must scroll rows 1..=3 up by 1 and leave rows 0 and 4 untouched"
        );
        assert_row_bce_filled(&t, 3, green, label);
        assert_row_default_bg(&t, 0, label);
        assert_row_default_bg(&t, 4, label);
        assert_eq!(
            t.history_len(),
            0,
            "R4.1 {label}: partial DECSTBM scroll must not push to scrollback"
        );
        assert_eq!(
            t.snapshot(),
            lf.snapshot(),
            "R4.1 {label}: DECSTBM scroll_bottom result must match LF (0x0A)"
        );

        // 4. Below region at (row=4, col=4) with DECSTBM `2;4`: stays at (4, 4), no scroll.
        let mut t = rows_r0_r4();
        let mut lf = rows_r0_r4();
        t.advance(b"\x1b[2;4r\x1b[5;5H");
        lf.advance(b"\x1b[2;4r\x1b[5;5H");
        assert_eq!(cursor(&t), (4, 4));
        t.advance(seq);
        lf.advance(b"\n");
        assert_eq!(
            cursor(&t),
            (4, 4),
            "R4.1 {label}: below DECSTBM on last row must stay at (row=4, col=4)"
        );
        assert_eq!(
            rows(&t),
            ["r0", "r1", "r2", "r3", "r4"],
            "R4.1 {label}: below DECSTBM on last row must not scroll"
        );
        assert_eq!(t.history_len(), 0);
        assert_eq!(
            t.snapshot(),
            lf.snapshot(),
            "R4.1 {label}: below-region result must match LF (0x0A)"
        );

        // 5. Clears `pending_wrap` (both when advancing down and when staying on last row).
        let mut t = term(10, 5);
        t.advance(b"0123456789");
        assert!(
            t.pending_wrap(),
            "precondition: pending_wrap armed on row 0"
        );
        assert_eq!(cursor(&t), (0, 9));
        t.advance(seq);
        assert!(
            !t.pending_wrap(),
            "R4.1 {label}: must clear pending_wrap immediately"
        );
        assert_eq!(cursor(&t), (1, 9));
        t.advance(b"X");
        let snap = t.snapshot();
        assert_eq!(
            snap.cell(9, 1).expect("cell (9, 1)").ch,
            'X',
            "R4.1 {label}: next char must write at (row=1, col=9) without deferred wrap"
        );
        assert!(
            row(&t, 2).is_empty(),
            "R4.1 {label}: cleared pending_wrap must prevent wrapping onto row 2"
        );

        let mut below = term(10, 5);
        below.advance(b"\x1b[2;4r\x1b[5;1H0123456789");
        assert!(
            below.pending_wrap(),
            "precondition: pending_wrap armed on row 4 below DECSTBM"
        );
        assert_eq!(cursor(&below), (4, 9));
        below.advance(seq);
        assert!(
            !below.pending_wrap(),
            "R4.1 {label}: must clear pending_wrap even below DECSTBM on last row"
        );
        assert_eq!(cursor(&below), (4, 9));
    }
}

/// R4.2: `ESC E` (NEL) moves to column 0 of the next line with DECSTBM scroll,
/// BCE fill, and `pending_wrap` clear.
#[test]
fn r4_2_nel_moves_to_col_zero_next_line_with_decstbm_bce_and_pending_wrap() {
    let green = green_bg();
    let label = "NEL (ESC E)";

    // 1. Plain screen (no DECSTBM): cursor at (row=1, col=4) moves to (2, 0).
    let mut t = rows_r0_r4();
    let mut crlf = rows_r0_r4();
    t.advance(b"\x1b[2;5H");
    crlf.advance(b"\x1b[2;5H");
    assert_eq!(cursor(&t), (1, 4));
    t.advance(b"\x1bE");
    crlf.advance(b"\r\n");
    assert_eq!(
        cursor(&t),
        (2, 0),
        "R4.2 {label}: must move to (row=2, col=0) on plain screen"
    );
    assert_eq!(rows(&t), ["r0", "r1", "r2", "r3", "r4"]);
    assert_eq!(t.history_len(), 0);
    assert_eq!(
        t.snapshot(),
        crlf.snapshot(),
        "R4.2 {label}: plain-screen result must match CR+LF"
    );

    // 2. Inside DECSTBM `2;4` (0-based 1..=3): cursor at (row=1, col=4) moves to (2, 0).
    let mut t = rows_r0_r4();
    let mut crlf = rows_r0_r4();
    t.advance(b"\x1b[2;4r\x1b[2;5H");
    crlf.advance(b"\x1b[2;4r\x1b[2;5H");
    assert_eq!(t.scroll_region(), (1, 3));
    assert_eq!(cursor(&t), (1, 4));
    t.advance(b"\x1bE");
    crlf.advance(b"\r\n");
    assert_eq!(
        cursor(&t),
        (2, 0),
        "R4.2 {label}: inside DECSTBM must advance to (row=2, col=0)"
    );
    assert_eq!(rows(&t), ["r0", "r1", "r2", "r3", "r4"]);
    assert_eq!(t.history_len(), 0);
    assert_eq!(
        t.snapshot(),
        crlf.snapshot(),
        "R4.2 {label}: inside-region result must match CR+LF"
    );

    // 3. At `scroll_bottom` (row=3, col=4) inside DECSTBM `2;4` with green bg `\x1b[42m`:
    // scrolls rows 1..=3 up by 1, fills row 3 with green BCE bg, leaves rows 0 and 4 untouched,
    // and lands cursor at (3, 0) with history_len() == 0.
    let mut t = rows_r0_r4();
    let mut crlf = rows_r0_r4();
    t.advance(b"\x1b[2;4r\x1b[42m\x1b[4;5H");
    crlf.advance(b"\x1b[2;4r\x1b[42m\x1b[4;5H");
    assert_eq!(cursor(&t), (3, 4));
    t.advance(b"\x1bE");
    crlf.advance(b"\r\n");
    assert_eq!(
        cursor(&t),
        (3, 0),
        "R4.2 {label}: at scroll_bottom must land at (row=3, col=0)"
    );
    assert_eq!(
        rows(&t),
        ["r0", "r2", "r3", "", "r4"],
        "R4.2 {label}: must scroll rows 1..=3 up by 1 and leave rows 0 and 4 untouched"
    );
    assert_row_bce_filled(&t, 3, green, label);
    assert_row_default_bg(&t, 0, label);
    assert_row_default_bg(&t, 4, label);
    assert_eq!(
        t.history_len(),
        0,
        "R4.2 {label}: partial DECSTBM scroll must not push to scrollback"
    );
    assert_eq!(
        t.snapshot(),
        crlf.snapshot(),
        "R4.2 {label}: DECSTBM scroll_bottom result must match CR+LF"
    );

    // 4. Below region at (row=4, col=4) with DECSTBM `2;4`: moves to (4, 0) without scrolling.
    let mut t = rows_r0_r4();
    let mut crlf = rows_r0_r4();
    t.advance(b"\x1b[2;4r\x1b[5;5H");
    crlf.advance(b"\x1b[2;4r\x1b[5;5H");
    assert_eq!(cursor(&t), (4, 4));
    t.advance(b"\x1bE");
    crlf.advance(b"\r\n");
    assert_eq!(
        cursor(&t),
        (4, 0),
        "R4.2 {label}: below DECSTBM on last row must land at (row=4, col=0)"
    );
    assert_eq!(
        rows(&t),
        ["r0", "r1", "r2", "r3", "r4"],
        "R4.2 {label}: below DECSTBM on last row must not scroll"
    );
    assert_eq!(t.history_len(), 0);
    assert_eq!(
        t.snapshot(),
        crlf.snapshot(),
        "R4.2 {label}: below-region result must match CR+LF"
    );

    // 5. Clears `pending_wrap` (both when advancing down and when staying on last row).
    let mut t = term(10, 5);
    t.advance(b"0123456789");
    assert!(
        t.pending_wrap(),
        "precondition: pending_wrap armed on row 0"
    );
    assert_eq!(cursor(&t), (0, 9));
    t.advance(b"\x1bE");
    assert!(
        !t.pending_wrap(),
        "R4.2 {label}: must clear pending_wrap immediately"
    );
    assert_eq!(cursor(&t), (1, 0));
    t.advance(b"X");
    let snap = t.snapshot();
    assert_eq!(
        snap.cell(0, 1).expect("cell (0, 1)").ch,
        'X',
        "R4.2 {label}: next char must write at (row=1, col=0)"
    );
    assert_eq!(cursor(&t), (1, 1));
    assert!(
        row(&t, 2).is_empty(),
        "R4.2 {label}: cleared pending_wrap must prevent wrapping onto row 2"
    );

    let mut below = term(10, 5);
    below.advance(b"\x1b[2;4r\x1b[5;1H0123456789");
    assert!(
        below.pending_wrap(),
        "precondition: pending_wrap armed on row 4 below DECSTBM"
    );
    assert_eq!(cursor(&below), (4, 9));
    below.advance(b"\x1bE");
    assert!(
        !below.pending_wrap(),
        "R4.2 {label}: must clear pending_wrap even below DECSTBM on last row"
    );
    assert_eq!(cursor(&below), (4, 0));
}
