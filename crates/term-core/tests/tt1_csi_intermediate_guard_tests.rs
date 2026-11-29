//! Acceptance tests for `specs/csi-private-marker-u` R1 (TT1).
//!
//! A CSI carrying a private marker or an intermediate must not fire the plain arm
//! that shares its final byte (D1, D3, D4). Every case drives the public
//! `Terminal` facade only: `Terminal::new`, `advance`, `snapshot()`.
//!
//! Coordinates are 0-based `(row, col)` read from `snapshot().cursor`.

use term_core::{CellAttrs, Color, Terminal};

const FG: Color = Color(0xE0E0E0);
const BG: Color = Color(0x101010);

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, FG, BG)
}

/// One visible row, trimmed.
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

/// "Rows `r0..r5`": a 10x6 terminal fed `r0\r\nr1\r\n...\r\nr5`.
fn rows_r0_r5() -> Terminal {
    let mut t = term(10, 6);
    t.advance(b"r0\r\nr1\r\nr2\r\nr3\r\nr4\r\nr5");
    t
}

fn expected_r0_r5() -> Vec<String> {
    (0..6).map(|i| format!("r{i}")).collect()
}

#[test]
fn r1_1_question_u_does_not_restore_cursor() {
    let mut t = term(20, 5);
    t.advance(b"\x1b[5;5H\x1b7\x1b[2;3H");
    t.advance(b"\x1b[?u");
    assert_eq!(
        cursor(&t),
        (1, 2),
        "R1.1: CSI ? u must not restore the saved cursor"
    );
}

#[test]
fn r1_2_question_25_s_does_not_save_cursor() {
    let mut t = term(20, 5);
    t.advance(b"\x1b[5;5H\x1b[s\x1b[2;3H");
    t.advance(b"\x1b[?25s\x1b[1;1H\x1b[u");
    assert_eq!(
        cursor(&t),
        (4, 4),
        "R1.2: CSI ? 25 s must not overwrite the cursor saved by CSI s"
    );
}

#[test]
fn r1_3_question_2_4_r_sets_no_region_and_does_not_home() {
    let mut t = rows_r0_r5();
    t.advance(b"\x1b[4;5H");
    t.advance(b"\x1b[?2;4r");
    assert_eq!(
        cursor(&t),
        (3, 4),
        "R1.3: CSI ? 2 ; 4 r must not home the cursor"
    );
    t.advance(b"\x1b[4;1H\n");
    assert_eq!(
        rows(&t),
        expected_r0_r5(),
        "R1.3: after CSI ? 2 ; 4 r, an LF on row 3 must not scroll (no region set)"
    );
    assert_eq!(
        t.snapshot().cursor.row,
        4,
        "R1.3: after CSI ? 2 ; 4 r, an LF on row 3 moves the cursor to row 4"
    );
}

#[test]
fn r1_4_question_1_1_0_s_does_not_scroll() {
    let mut t = rows_r0_r5();
    t.advance(b"\x1b[?1;1;0S");
    assert_eq!(
        rows(&t),
        expected_r0_r5(),
        "R1.4: CSI ? 1 ; 1 ; 0 S must not scroll the screen"
    );
}

#[test]
fn r1_5_question_4_m_sets_no_attribute() {
    let mut t = term(20, 5);
    t.advance(b"\x1b[?4mX");
    let snap = t.snapshot();
    let cell = snap.cell(0, 0).expect("R1.5: cell (0, 0) exists");
    assert_eq!(cell.ch, 'X', "R1.5: CSI ? 4 m then X prints X at (0, 0)");
    assert!(
        !cell.attrs.contains(CellAttrs::UNDERLINE),
        "R1.5: CSI ? 4 m must not set UNDERLINE, attrs = {:?}",
        cell.attrs
    );
}

#[test]
fn r1_6_question_2_a_does_not_move_cursor() {
    let mut t = term(20, 5);
    t.advance(b"\x1b[3;5H");
    t.advance(b"\x1b[?2A");
    assert_eq!(
        cursor(&t),
        (2, 4),
        "R1.6: CSI ? 2 A must not move the cursor"
    );
}

#[test]
fn r1_7_dollar_u_does_not_restore_cursor() {
    let mut t = term(20, 5);
    t.advance(b"\x1b[5;5H\x1b7\x1b[2;3H");
    t.advance(b"\x1b[1$u");
    assert_eq!(
        cursor(&t),
        (1, 2),
        "R1.7: CSI 1 $ u must not restore the saved cursor"
    );
}

#[test]
fn r1_8_space_at_inserts_nothing() {
    let mut t = term(10, 2);
    t.advance(b"abcdef\x1b[1;1H");
    t.advance(b"\x1b[1 @");
    assert_eq!(
        row(&t, 0),
        "abcdef",
        "R1.8: CSI 1 SP @ must not insert a blank (not ICH)"
    );
}
