//! Acceptance tests for `specs/csi-cbt-cht` R1 (TT1):
//! horizontal tab-stop movement via CBT (`CSI Pn Z`), CHT (`CSI Pn I`), and HT (`\t`) (D1, D7).
//!
//! Every case drives the public `term_core::Terminal` facade only:
//! `Terminal::new`, `advance`, `snapshot()`, `pending_wrap()`, and `history_len()`.
//! Coordinates are 0-based `(row, col)` read from `snapshot().cursor`.

use term_core::{Color, Terminal};

const FG: Color = Color(0xE0E0E0);
const BG: Color = Color(0x101010);

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, FG, BG)
}

fn cursor(t: &Terminal) -> (u16, u16) {
    let c = t.snapshot().cursor;
    (c.row, c.col)
}

fn row_text(t: &Terminal, r: u16) -> String {
    let snap = t.snapshot();
    let mut s = String::new();
    for col in 0..snap.cols {
        s.push(snap.cell(col, r).map(|c| c.ch).unwrap_or(' '));
    }
    s.trim_end().to_string()
}

fn row_slice(t: &Terminal, r: u16, start_col: u16, end_col: u16) -> String {
    let snap = t.snapshot();
    let mut s = String::new();
    for col in start_col..end_col {
        s.push(snap.cell(col, r).map(|c| c.ch).unwrap_or(' '));
    }
    s
}

#[test]
fn r1_1_cbt_moves_backward_from_off_stop_and_on_stop_columns() {
    struct Case {
        setup: &'static [u8],
        seq: &'static [u8],
        expected: (u16, u16),
        label: &'static str,
    }

    let cases = [
        Case {
            setup: b"\x1b[1;130H",
            seq: b"\x1b[3Z",
            expected: (0, 112),
            label: "col 129 + CSI 3 Z -> col 112",
        },
        Case {
            setup: b"\x1b[1;130H",
            seq: b"\x1b[9Z",
            expected: (0, 64),
            label: "col 129 + CSI 9 Z -> col 64",
        },
        Case {
            setup: b"\x1b[1;17H",
            seq: b"\x1b[1Z",
            expected: (0, 8),
            label: "col 16 + CSI 1 Z -> col 8",
        },
        Case {
            setup: b"\x1b[1;17H",
            seq: b"\x1b[2Z",
            expected: (0, 0),
            label: "col 16 + CSI 2 Z -> col 0",
        },
    ];

    for case in cases {
        let mut t = term(138, 5);
        t.advance(case.setup);
        t.advance(case.seq);
        assert_eq!(cursor(&t), case.expected, "R1.1: {}", case.label);
    }
}

#[test]
fn r1_2_cbt_defaults_omitted_or_zero_and_clamps_at_col_zero() {
    // From row 2 col 13: omitted and 0 both default to 1 -> col 8; oversized clamps to col 0.
    let col13_cases: &[(&[u8], (u16, u16), &str)] = &[
        (b"\x1b[Z", (2, 8), "row 2 col 13 + CSI Z -> (2, 8)"),
        (b"\x1b[0Z", (2, 8), "row 2 col 13 + CSI 0 Z -> (2, 8)"),
        (b"\x1b[99Z", (2, 0), "row 2 col 13 + CSI 99 Z -> (2, 0)"),
        (
            b"\x1b[65535Z",
            (2, 0),
            "row 2 col 13 + CSI 65535 Z -> (2, 0)",
        ),
    ];
    for &(seq, expected, label) in col13_cases {
        let mut t = term(40, 5);
        t.advance(b"\x1b[3;14H");
        assert_eq!(cursor(&t), (2, 13), "R1.2 precondition: cursor at (2, 13)");
        t.advance(seq);
        assert_eq!(cursor(&t), expected, "R1.2: {label}");
    }

    // From row 2 col 5 and col 0: all CBT counts clamp at (2, 0) without moving to row 1.
    for &(setup, start_col) in &[
        (b"\x1b[3;6H".as_slice(), 5u16),
        (b"\x1b[3;1H".as_slice(), 0u16),
    ] {
        for &(seq, name) in &[
            (b"\x1b[Z".as_slice(), "CSI Z"),
            (b"\x1b[0Z".as_slice(), "CSI 0 Z"),
            (b"\x1b[99Z".as_slice(), "CSI 99 Z"),
            (b"\x1b[65535Z".as_slice(), "CSI 65535 Z"),
        ] {
            let mut t = term(40, 5);
            t.advance(setup);
            assert_eq!(cursor(&t), (2, start_col));
            t.advance(seq);
            assert_eq!(
                cursor(&t),
                (2, 0),
                "R1.2: row 2 col {start_col} + {name} must clamp at (2, 0)"
            );
        }
    }
}

#[test]
fn r1_3_cht_moves_forward_and_matches_ht() {
    // From col 0: CSI I, CSI 0 I, and HT (\t) all land at col 8.
    for &(seq, name) in &[
        (b"\x1b[I".as_slice(), "CSI I"),
        (b"\x1b[0I".as_slice(), "CSI 0 I"),
        (b"\t".as_slice(), "HT"),
    ] {
        let mut t = term(138, 5);
        t.advance(seq);
        assert_eq!(cursor(&t), (0, 8), "R1.3: col 0 + {name} -> (0, 8)");
    }

    // From col 5: CSI 2 I lands at col 16.
    let mut t = term(138, 5);
    t.advance(b"\x1b[1;6H");
    assert_eq!(cursor(&t), (0, 5));
    t.advance(b"\x1b[2I");
    assert_eq!(cursor(&t), (0, 16), "R1.3: col 5 + CSI 2 I -> (0, 16)");

    // From col 8: CSI 1 I lands at col 16 (matching HT).
    for &(seq, name) in &[(b"\x1b[1I".as_slice(), "CSI 1 I"), (b"\t".as_slice(), "HT")] {
        let mut t = term(138, 5);
        t.advance(b"\x1b[1;9H");
        assert_eq!(cursor(&t), (0, 8));
        t.advance(seq);
        assert_eq!(cursor(&t), (0, 16), "R1.3: col 8 + {name} -> (0, 16)");
    }

    // From col 135: CSI 1 I -> col 136; second CSI 1 I clamps at col 137 without wrap/scroll.
    let mut t = term(138, 5);
    t.advance(b"\x1b[1;136H");
    assert_eq!(cursor(&t), (0, 135));
    t.advance(b"\x1b[1I");
    assert_eq!(cursor(&t), (0, 136), "R1.3: col 135 + CSI 1 I -> (0, 136)");
    t.advance(b"\x1b[1I");
    assert_eq!(
        cursor(&t),
        (0, 137),
        "R1.3: col 136 + CSI 1 I clamps at (0, 137)"
    );
    assert!(!t.pending_wrap(), "R1.3: CHT at right margin must not wrap");
    assert_eq!(t.history_len(), 0, "R1.3: CHT must not scroll");

    // From col 135: CSI 65535 I clamps at col 137 without wrap/scroll or overflow.
    let mut t = term(138, 5);
    t.advance(b"\x1b[1;136H");
    t.advance(b"\x1b[65535I");
    assert_eq!(
        cursor(&t),
        (0, 137),
        "R1.3: col 135 + CSI 65535 I clamps at (0, 137)"
    );
    assert!(!t.pending_wrap(), "R1.3: oversized CHT must not wrap");
    assert_eq!(t.history_len(), 0, "R1.3: oversized CHT must not scroll");
}

#[test]
fn r1_4_cbt_and_cht_clear_pending_wrap() {
    // CBT clears pending_wrap and writes 'X' at (row=0, col=0).
    let mut t = term(8, 3);
    t.advance(b"abcdefgh");
    assert_eq!(cursor(&t), (0, 7), "R1.4 precondition: cursor at (0, 7)");
    assert!(t.pending_wrap(), "R1.4 precondition: pending_wrap armed");

    t.advance(b"\x1b[1Z");
    assert!(
        !t.pending_wrap(),
        "R1.4: CBT must clear pending_wrap immediately"
    );
    assert_eq!(cursor(&t), (0, 0), "R1.4: CBT from col 7 lands at col 0");

    t.advance(b"X");
    let snap = t.snapshot();
    assert_eq!(
        snap.cell(0, 0).map(|c| c.ch),
        Some('X'),
        "R1.4: 'X' after CBT writes at row 0 col 0"
    );
    assert_eq!(
        row_text(&t, 1),
        "",
        "R1.4: 'X' after CBT must not wrap to row 1"
    );

    // CHT clears pending_wrap and writes 'X' at (row=0, col=7).
    let mut t = term(8, 3);
    t.advance(b"abcdefgh");
    assert_eq!(cursor(&t), (0, 7), "R1.4 precondition: cursor at (0, 7)");
    assert!(t.pending_wrap(), "R1.4 precondition: pending_wrap armed");

    t.advance(b"\x1b[1I");
    assert!(
        !t.pending_wrap(),
        "R1.4: CHT must clear pending_wrap immediately"
    );
    assert_eq!(cursor(&t), (0, 7), "R1.4: CHT at col 7 clamps at col 7");

    t.advance(b"X");
    let snap = t.snapshot();
    assert_eq!(
        snap.cell(7, 0).map(|c| c.ch),
        Some('X'),
        "R1.4: 'X' after CHT writes at row 0 col 7"
    );
    assert_eq!(
        row_text(&t, 1),
        "",
        "R1.4: 'X' after CHT must not wrap to row 1"
    );
}

#[test]
fn r1_5_agy_138_col_two_bullet_cbt_regression() {
    // Case 1: CSI ? 5 W + CSI 3 Z from col 129 -> col 112.
    let mut t1 = term(138, 4);
    let prefix1 = ".".repeat(112);
    t1.advance(b"\x1b[2;1HGenerating...");
    t1.advance(b"\x1b[1;1H");
    t1.advance(prefix1.as_bytes());
    t1.advance(b"\x1b[1;130H");
    assert_eq!(cursor(&t1), (0, 129), "R1.5 case 1 precondition: col 129");

    t1.advance(b"\x1b[?5W\x1b[3Zeady up to d\x1b[125Gate\").");
    assert_eq!(
        row_slice(&t1, 0, 112, 130),
        "eady up to date\").",
        "R1.5 case 1: row 0 cols 112..130 must contain completed bullet suffix"
    );
    assert_eq!(
        row_slice(&t1, 0, 0, 112),
        prefix1,
        "R1.5 case 1: row 0 prefix up to col 112 must remain intact"
    );
    assert_eq!(
        row_text(&t1, 1),
        "Generating...",
        "R1.5 case 1: row 1 must still read 'Generating...' at col 0"
    );
    assert_eq!(t1.history_len(), 0, "R1.5 case 1: must not scroll");

    // Case 2: CSI ? 5 W + CSI 9 Z from col 129 -> col 64.
    let mut t2 = term(138, 4);
    let prefix2 = ".".repeat(64);
    t2.advance(b"\x1b[2;1HGenerating...");
    t2.advance(b"\x1b[1;1H");
    t2.advance(prefix2.as_bytes());
    t2.advance(b"\x1b[1;130H");
    assert_eq!(cursor(&t2), (0, 129), "R1.5 case 2 precondition: col 129");

    t2.advance(b"\x1b[?5W\x1b[9Zle tests/tt\x1b[76G9_docs.test.ts");
    assert_eq!(
        row_slice(&t2, 0, 64, 89),
        "le tests/tt9_docs.test.ts",
        "R1.5 case 2: row 0 cols 64..89 must contain completed bullet suffix"
    );
    assert_eq!(
        row_slice(&t2, 0, 0, 64),
        prefix2,
        "R1.5 case 2: row 0 prefix up to col 64 must remain intact"
    );
    assert_eq!(
        row_text(&t2, 1),
        "Generating...",
        "R1.5 case 2: row 1 must still read 'Generating...' at col 0"
    );
    assert_eq!(t2.history_len(), 0, "R1.5 case 2: must not scroll");
}
