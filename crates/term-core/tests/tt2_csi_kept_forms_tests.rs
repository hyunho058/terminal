//! TT2: acceptance tests for R2 of `specs/csi-private-marker-u/spec.md`
//! (L2: D2, D3, D4).
//!
//! R2: the kept forms still act. `CSI ? J` / `CSI ? K` erase exactly as plain ED / EL,
//! the bare arms run, a `?` `h`/`l` mode still switches, and `>`/`<`/`=` CSIs stay
//! ignored. R2.3 (`CSI ? 1 $ J`, a second intermediate) is the one negative here.
//!
//! Every case drives only the public `Terminal` facade: `Terminal::new`, `advance`,
//! `snapshot()`. Coordinates are 0-based `(row, col)`.

use term_core::{CellAttrs, Color, Terminal};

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

/// "Rows `r0..r5`": a 10×6 terminal fed `r0\r\nr1\r\nr2\r\nr3\r\nr4\r\nr5`.
fn rows_r0_r5() -> Terminal {
    let mut t = term(10, 6);
    t.advance(b"r0\r\nr1\r\nr2\r\nr3\r\nr4\r\nr5");
    t
}

fn untouched() -> Vec<String> {
    (0..6).map(|i| format!("r{i}")).collect()
}

fn cursor(t: &Terminal) -> (u16, u16) {
    let snap = t.snapshot();
    (snap.cursor.row, snap.cursor.col)
}

/// R2.1: `CSI ? J` erases cursor→end exactly as `CSI J`.
#[test]
fn r2_1_question_j_erases_like_plain_j() {
    let expected: Vec<String> = vec![
        "r0".into(),
        "r1".into(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
    ];

    let mut q = rows_r0_r5();
    q.advance(b"\x1b[3;1H");
    q.advance(b"\x1b[?J");

    let mut plain = rows_r0_r5();
    plain.advance(b"\x1b[3;1H");
    plain.advance(b"\x1b[J");

    assert_eq!(
        rows(&q),
        expected,
        "R2.1: `CSI ? J` must erase from the cursor to the end of screen"
    );
    assert_eq!(
        rows(&plain),
        expected,
        "R2.1: `CSI J` must erase from the cursor to the end of screen"
    );
}

/// R2.2: `CSI ? K` erases cursor→EOL exactly as `CSI K`.
#[test]
fn r2_2_question_k_erases_like_plain_k() {
    let mut q = term(10, 2);
    q.advance(b"abcdef\x1b[1;3H");
    q.advance(b"\x1b[?K");

    let mut plain = term(10, 2);
    plain.advance(b"abcdef\x1b[1;3H");
    plain.advance(b"\x1b[K");

    assert_eq!(
        row(&q, 0),
        "ab",
        "R2.2: `CSI ? K` must erase from the cursor to end of line"
    );
    assert_eq!(
        row(&plain, 0),
        "ab",
        "R2.2: `CSI K` must erase from the cursor to end of line"
    );
}

/// R2.3: `CSI ? 1 $ J` (a second intermediate) erases nothing.
#[test]
fn r2_3_question_with_second_intermediate_j_erases_nothing() {
    let mut t = rows_r0_r5();
    t.advance(b"\x1b[3;2H");
    t.advance(b"\x1b[?1$J");

    assert_eq!(
        rows(&t),
        untouched(),
        "R2.3: `CSI ? 1 $ J` must not erase (only `?` alone keeps the ED arm)"
    );
}

/// R2.4: `CSI > J` and `CSI = K` stay ignored.
#[test]
fn r2_4_gt_j_and_eq_k_stay_ignored() {
    let mut t = rows_r0_r5();
    t.advance(b"\x1b[3;1H");
    t.advance(b"\x1b[>J\x1b[=K");

    assert_eq!(
        rows(&t),
        untouched(),
        "R2.4: `CSI > J` and `CSI = K` must not erase"
    );
}

/// R2.5 (a): bare `CSI s` / `CSI u` still save and restore the cursor.
#[test]
fn r2_5a_bare_s_and_u_round_trip_cursor() {
    let mut t = term(20, 5);
    t.advance(b"\x1b[5;5H\x1b[s\x1b[1;1H\x1b[u");

    assert_eq!(
        cursor(&t),
        (4, 4),
        "R2.5(a): bare `CSI s` then `CSI u` must restore the cursor to (4, 4)"
    );
}

/// R2.5 (b): bare `CSI 2 ; 4 r` still sets the region and homes the cursor.
#[test]
fn r2_5b_bare_r_homes_cursor() {
    let mut t = term(20, 5);
    t.advance(b"\x1b[4;5H\x1b[2;4r");

    assert_eq!(
        cursor(&t),
        (0, 0),
        "R2.5(b): bare `CSI 2 ; 4 r` must home the cursor"
    );
}

/// R2.5 (c): bare `CSI S` still scrolls up.
#[test]
fn r2_5c_bare_s_upper_scrolls() {
    let mut t = rows_r0_r5();
    t.advance(b"\x1b[S");

    assert_eq!(
        row(&t, 0),
        "r1",
        "R2.5(c): bare `CSI S` must scroll row 0 to `r1`"
    );
    assert_eq!(
        row(&t, 5),
        "",
        "R2.5(c): bare `CSI S` must leave row 5 empty"
    );
}

/// R2.5 (d): bare `CSI 4 m` still underlines.
#[test]
fn r2_5d_bare_4m_underlines() {
    let mut t = term(20, 5);
    t.advance(b"\x1b[4mX");

    let snap = t.snapshot();
    let cell = snap.cell(0, 0).expect("cell (0, 0) exists");
    assert_eq!(cell.ch, 'X', "R2.5(d): `CSI 4 m X` must print X at (0, 0)");
    assert!(
        cell.attrs.contains(CellAttrs::UNDERLINE),
        "R2.5(d): bare `CSI 4 m` must set UNDERLINE on cell (0, 0)"
    );
}

/// R2.6: a `?` `h`/`l` mode still switches (`CSI ? 7 l` disables autowrap).
#[test]
fn r2_6_question_7l_still_disables_autowrap() {
    let mut t = term(5, 2);
    t.advance(b"\x1b[?7labcdefg");

    assert_eq!(
        row(&t, 0),
        "abcdg",
        "R2.6: with `CSI ? 7 l` the last column must be overwritten"
    );
    assert_eq!(
        t.snapshot().cursor.row,
        0,
        "R2.6: with `CSI ? 7 l` the cursor must not wrap to row 1"
    );
}
