//! TT2: acceptance tests for R2 of `specs/csi-cbt-cht/spec.md` (L2: D2, D3).
//!
//! R2: Line-relative moves (CNL `CSI Pn E`, CPL `CSI Pn F`) and ECMA-48 aliases
//! (HPA ``CSI Pn ` ``, HPR `CSI Pn a`, VPR `CSI Pn e`).
//!
//! Every case drives only the public `Terminal` facade: `Terminal::new`, `advance`,
//! `snapshot()`, `pending_wrap()`, and `history_len()`. Coordinates are 0-based `(row, col)`.

use term_core::{Color, Terminal};

const FG: Color = Color(0xE0E0E0);
const BG: Color = Color(0x101010);

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, FG, BG)
}

fn row(t: &Terminal, r: u16) -> String {
    let snap = t.snapshot();
    let mut s = String::new();
    for col in 0..snap.cols {
        s.push(snap.cell(col, r).map(|c| c.ch).unwrap_or(' '));
    }
    s.trim_end().to_string()
}

fn rows(t: &Terminal) -> Vec<String> {
    let snap = t.snapshot();
    (0..snap.rows).map(|r| row(t, r)).collect()
}

fn cursor(t: &Terminal) -> (u16, u16) {
    let snap = t.snapshot();
    (snap.cursor.row, snap.cursor.col)
}

/// A 20x5 terminal populated with rows `r0..r4`.
fn rows_r0_r4() -> Terminal {
    let mut t = term(20, 5);
    t.advance(b"r0\r\nr1\r\nr2\r\nr3\r\nr4");
    t
}

fn untouched_r0_r4() -> Vec<String> {
    (0..5).map(|i| format!("r{i}")).collect()
}

/// R2.1: CNL (`CSI Pn E`) moves down `Pn` rows to column 0 and clamps at `rows - 1`
/// without scrolling, both full-screen and with DECSTBM `CSI 2;4r` set.
#[test]
fn r2_1_cnl_moves_down_to_col_0_and_clamps_without_scrolling() {
    let cases: &[(&[u8], (u16, u16), &str)] = &[
        (b"\x1b[E", (2, 0), "CSI E (omitted Pn -> 1)"),
        (b"\x1b[0E", (2, 0), "CSI 0 E (Pn=0 -> 1)"),
        (b"\x1b[2E", (3, 0), "CSI 2 E"),
        (b"\x1b[99E", (4, 0), "CSI 99 E (clamps to rows - 1)"),
        (
            b"\x1b[65535E",
            (4, 0),
            "CSI 65535 E (saturating_add clamps to rows - 1)",
        ),
    ];

    for with_decstbm in [false, true] {
        let mode = if with_decstbm {
            "DECSTBM 2;4"
        } else {
            "full-screen"
        };

        for &(seq, expected_cursor, label) in cases {
            let mut t = rows_r0_r4();
            if with_decstbm {
                t.advance(b"\x1b[2;4r");
            }
            // CUP 1-based row 2, col 8 -> 0-based (row=1, col=7).
            t.advance(b"\x1b[2;8H");
            assert_eq!(
                cursor(&t),
                (1, 7),
                "R2.1 ({mode}, {label}): precondition cursor must be at (1, 7)"
            );

            t.advance(seq);

            assert_eq!(
                cursor(&t),
                expected_cursor,
                "R2.1 ({mode}, {label}): cursor position after CNL"
            );
            assert_eq!(
                rows(&t),
                untouched_r0_r4(),
                "R2.1 ({mode}, {label}): rows r0..r4 must remain unshifted"
            );
            assert_eq!(
                t.history_len(),
                0,
                "R2.1 ({mode}, {label}): CNL must never scroll into history"
            );
        }
    }
}

/// R2.2: CPL (`CSI Pn F`) moves up `Pn` rows to column 0 and clamps at row 0
/// without scrolling.
#[test]
fn r2_2_cpl_moves_up_to_col_0_and_clamps_without_scrolling() {
    let cases: &[(&[u8], (u16, u16), &str)] = &[
        (b"\x1b[F", (2, 0), "CSI F (omitted Pn -> 1)"),
        (b"\x1b[0F", (2, 0), "CSI 0 F (Pn=0 -> 1)"),
        (b"\x1b[2F", (1, 0), "CSI 2 F"),
        (b"\x1b[99F", (0, 0), "CSI 99 F (clamps to row 0)"),
        (
            b"\x1b[65535F",
            (0, 0),
            "CSI 65535 F (saturating_sub clamps to row 0)",
        ),
    ];

    for with_decstbm in [false, true] {
        let mode = if with_decstbm {
            "DECSTBM 2;4"
        } else {
            "full-screen"
        };

        for &(seq, expected_cursor, label) in cases {
            let mut t = rows_r0_r4();
            if with_decstbm {
                t.advance(b"\x1b[2;4r");
            }
            // CUP 1-based row 4, col 10 -> 0-based (row=3, col=9).
            t.advance(b"\x1b[4;10H");
            assert_eq!(
                cursor(&t),
                (3, 9),
                "R2.2 ({mode}, {label}): precondition cursor must be at (3, 9)"
            );

            t.advance(seq);

            assert_eq!(
                cursor(&t),
                expected_cursor,
                "R2.2 ({mode}, {label}): cursor position after CPL"
            );
            assert_eq!(
                rows(&t),
                untouched_r0_r4(),
                "R2.2 ({mode}, {label}): screen content must remain unchanged"
            );
            assert_eq!(
                t.history_len(),
                0,
                "R2.2 ({mode}, {label}): CPL must never scroll into history"
            );
        }
    }
}

/// R2.3: HPA (``CSI Pn ` ``), HPR (`CSI Pn a`), and VPR (`CSI Pn e`) match
/// CHA (`G`), CUF (`C`), and CUD (`B`).
#[test]
fn r2_3_hpa_hpr_vpr_match_cha_cuf_cud() {
    struct AliasCase {
        alias_seq: &'static [u8],
        ref_seq: &'static [u8],
        expected: (u16, u16),
        label: &'static str,
    }

    let cases = [
        // HPA (`) vs CHA (G)
        AliasCase {
            alias_seq: b"\x1b[`",
            ref_seq: b"\x1b[G",
            expected: (1, 0),
            label: "HPA omitted vs CHA",
        },
        AliasCase {
            alias_seq: b"\x1b[0`",
            ref_seq: b"\x1b[0G",
            expected: (1, 0),
            label: "HPA 0 vs CHA 0",
        },
        AliasCase {
            alias_seq: b"\x1b[12`",
            ref_seq: b"\x1b[12G",
            expected: (1, 11),
            label: "HPA 12 vs CHA 12",
        },
        AliasCase {
            alias_seq: b"\x1b[99`",
            ref_seq: b"\x1b[99G",
            expected: (1, 19),
            label: "HPA 99 vs CHA 99",
        },
        // HPR (a) vs CUF (C)
        AliasCase {
            alias_seq: b"\x1b[a",
            ref_seq: b"\x1b[C",
            expected: (1, 5),
            label: "HPR omitted vs CUF",
        },
        AliasCase {
            alias_seq: b"\x1b[0a",
            ref_seq: b"\x1b[0C",
            expected: (1, 5),
            label: "HPR 0 vs CUF 0",
        },
        AliasCase {
            alias_seq: b"\x1b[5a",
            ref_seq: b"\x1b[5C",
            expected: (1, 9),
            label: "HPR 5 vs CUF 5",
        },
        AliasCase {
            alias_seq: b"\x1b[99a",
            ref_seq: b"\x1b[99C",
            expected: (1, 19),
            label: "HPR 99 vs CUF 99",
        },
        // VPR (e) vs CUD (B)
        AliasCase {
            alias_seq: b"\x1b[e",
            ref_seq: b"\x1b[B",
            expected: (2, 4),
            label: "VPR omitted vs CUD",
        },
        AliasCase {
            alias_seq: b"\x1b[0e",
            ref_seq: b"\x1b[0B",
            expected: (2, 4),
            label: "VPR 0 vs CUD 0",
        },
        AliasCase {
            alias_seq: b"\x1b[2e",
            ref_seq: b"\x1b[2B",
            expected: (3, 4),
            label: "VPR 2 vs CUD 2",
        },
        AliasCase {
            alias_seq: b"\x1b[99e",
            ref_seq: b"\x1b[99B",
            expected: (4, 4),
            label: "VPR 99 vs CUD 99",
        },
    ];

    for case in &cases {
        let mut t_alias = term(20, 5);
        let mut t_ref = term(20, 5);

        // CUP 1-based row 2, col 5 -> 0-based (row=1, col=4).
        t_alias.advance(b"\x1b[2;5H");
        t_ref.advance(b"\x1b[2;5H");
        assert_eq!(
            cursor(&t_alias),
            (1, 4),
            "R2.3 ({}): precondition cursor must be at (1, 4)",
            case.label
        );

        t_alias.advance(case.alias_seq);
        t_ref.advance(case.ref_seq);

        assert_eq!(
            cursor(&t_alias),
            case.expected,
            "R2.3 ({}): alias must land at expected (row, col)",
            case.label
        );
        assert_eq!(
            cursor(&t_alias),
            cursor(&t_ref),
            "R2.3 ({}): alias cursor must match reference CSI sequence",
            case.label
        );
    }
}

/// R2.4: CNL, CPL, HPA, HPR, and VPR clear `pending_wrap`, so a subsequent
/// printable byte writes on the post-move row without triggering a deferred wrap.
#[test]
fn r2_4_cnl_cpl_hpa_hpr_vpr_clear_pending_wrap() {
    let cases: &[(&[u8], u16, u16, u16, &str)] = &[
        // (sequence, expected_row, expected_col, untouched_row_below, label)
        (b"\x1b[1E", 1, 0, 2, "CNL CSI 1 E"),
        (b"\x1b[1F", 0, 0, 1, "CPL CSI 1 F"),
        (b"\x1b[4`", 0, 3, 1, "HPA CSI 4 `"),
        (b"\x1b[1a", 0, 7, 1, "HPR CSI 1 a"),
        (b"\x1b[1e", 1, 7, 2, "VPR CSI 1 e"),
    ];

    for &(seq, expected_row, expected_col, untouched_row_below, label) in cases {
        let mut t = term(8, 3);
        t.advance(b"abcdefgh");
        assert_eq!(
            cursor(&t),
            (0, 7),
            "R2.4 ({label}): precondition cursor must be at (0, 7)"
        );
        assert!(
            t.pending_wrap(),
            "R2.4 ({label}): precondition pending_wrap must be armed"
        );

        t.advance(seq);

        assert!(
            !t.pending_wrap(),
            "R2.4 ({label}): pending_wrap must be false immediately after sequence"
        );
        assert_eq!(
            cursor(&t),
            (expected_row, expected_col),
            "R2.4 ({label}): cursor must move to expected post-move position"
        );

        t.advance(b"Z");

        let snap = t.snapshot();
        let written = snap
            .cell(expected_col, expected_row)
            .expect("post-move cell exists");
        assert_eq!(
            written.ch, 'Z',
            "R2.4 ({label}): 'Z' must write at ({expected_row}, {expected_col}) without deferred wrap"
        );
        assert_eq!(
            row(&t, untouched_row_below),
            "",
            "R2.4 ({label}): row {untouched_row_below} must remain empty (no deferred wrap)"
        );
    }
}
