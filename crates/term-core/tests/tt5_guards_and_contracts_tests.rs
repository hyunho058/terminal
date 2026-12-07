//! Acceptance tests for `specs/csi-cbt-cht` R5 (TT5).
//!
//! Covers private-marker / intermediate guards for the new CSI and ESC
//! sequences and `GridSnapshot` contract immutability (D6, D7). Every test
//! drives only the public `term_core::Terminal` facade.

use term_core::{Color, Cursor, GridSnapshot, Terminal};

const FG: Color = Color(0xE0E0E0);
const BG: Color = Color(0x101010);

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, FG, BG)
}

/// `(row, col)` of the cursor.
fn cursor(t: &Terminal) -> (u16, u16) {
    let c = t.snapshot().cursor;
    (c.row, c.col)
}

/// All visible cell characters row by row.
fn cell_chars(t: &Terminal) -> Vec<Vec<char>> {
    let snap = t.snapshot();
    (0..snap.rows)
        .map(|r| {
            (0..snap.cols)
                .map(|c| snap.cell(c, r).map(|cell| cell.ch).unwrap_or(' '))
                .collect()
        })
        .collect()
}

#[test]
fn r5_1_private_marker_and_intermediate_csi_variants_are_ignored() {
    let guarded_sequences: &[(&str, &[u8])] = &[
        ("CSI ? 3 Z", b"\x1b[?3Z"),
        ("CSI ? 2 I", b"\x1b[?2I"),
        ("CSI ? 2 E", b"\x1b[?2E"),
        ("CSI ? 2 F", b"\x1b[?2F"),
        ("CSI ? 5 `", b"\x1b[?5`"),
        ("CSI ? 2 a", b"\x1b[?2a"),
        ("CSI ? 2 e", b"\x1b[?2e"),
        ("CSI > 3 b", b"\x1b[>3b"),
        ("CSI 1 SP Z", b"\x1b[1 Z"),
        ("CSI 1 $ E", b"\x1b[1$E"),
        ("CSI ? 5 W", b"\x1b[?5W"),
    ];

    // Setup 1: 20x5 Terminal with "a" printed and cursor at (row=2, col=10).
    for &(label, seq) in guarded_sequences {
        let mut t = term(20, 5);
        t.advance(b"a\x1b[3;11H");
        let before_cursor = cursor(&t);
        let before_cells = cell_chars(&t);
        let before_pending = t.pending_wrap();
        assert_eq!(before_cursor, (2, 10), "R5.1 precondition ({label})");
        assert!(!before_pending, "R5.1 precondition ({label})");

        t.advance(seq);

        assert_eq!(
            cursor(&t),
            before_cursor,
            "R5.1: {label} must not move cursor"
        );
        assert_eq!(
            cell_chars(&t),
            before_cells,
            "R5.1: {label} must not alter visible cell characters"
        );
        assert_eq!(
            t.pending_wrap(),
            before_pending,
            "R5.1: {label} must not alter pending_wrap"
        );
    }

    // Setup 2: 8x3 Terminal at (row=0, col=7) with pending_wrap == true.
    for &(label, seq) in guarded_sequences {
        let mut t = term(8, 3);
        t.advance(b"abcdefgh");
        let before_cursor = cursor(&t);
        let before_cells = cell_chars(&t);
        let before_pending = t.pending_wrap();
        assert_eq!(
            before_cursor,
            (0, 7),
            "R5.1 pending_wrap precondition ({label})"
        );
        assert!(before_pending, "R5.1 pending_wrap precondition ({label})");

        t.advance(seq);

        assert_eq!(
            cursor(&t),
            before_cursor,
            "R5.1: {label} must not move cursor when pending_wrap is armed"
        );
        assert_eq!(
            cell_chars(&t),
            before_cells,
            "R5.1: {label} must not alter visible cell characters when pending_wrap is armed"
        );
        assert_eq!(
            t.pending_wrap(),
            before_pending,
            "R5.1: {label} must not clear pending_wrap"
        );
    }
}

#[test]
fn r5_2_esc_with_intermediates_ending_in_e_does_not_execute_nel() {
    let mut t = term(20, 5);
    t.advance(b"\x1b[2;6H");
    assert_eq!(cursor(&t), (1, 5), "R5.2 precondition: cursor at (1, 5)");

    t.advance(b"\x1b(E");

    assert_eq!(
        cursor(&t),
        (1, 5),
        "R5.2: ESC ( E must not execute NEL or move the cursor"
    );
}

#[test]
fn r5_3_grid_snapshot_contract_unchanged_across_new_sequences() {
    // Combined stream containing all new CSI, ESC, and C0 sequences.
    let mut t = term(20, 5);
    t.advance(b"a");
    t.advance(b"\x1b[1I\x1b[1Z\x1b[1E\x1b[1F\x1b[3`\x1b[1a\x1b[1e\x1b[2b\x1bE\x0b\x0c");

    let snap: GridSnapshot = t.snapshot();
    let cols: u16 = snap.cols;
    let rows: u16 = snap.rows;
    let cur: Cursor = snap.cursor;
    assert_eq!(cols, 20, "R5.3: GridSnapshot.cols remains 20");
    assert_eq!(rows, 5, "R5.3: GridSnapshot.rows remains 5");
    assert!(
        cur.col < cols && cur.row < rows,
        "R5.3: GridSnapshot.cursor stays within bounds: ({}, {})",
        cur.row,
        cur.col
    );
    let cell0 = snap
        .cell(0, 0)
        .expect("R5.3: GridSnapshot::cell(0, 0) returns Some");
    assert_eq!(
        cell0.ch, 'a',
        "R5.3: printed 'a' remains readable via cell()"
    );
    assert!(
        snap.cell(cols, 0).is_none(),
        "R5.3: GridSnapshot::cell out-of-bounds returns None"
    );
    let text: String = snap.to_text();
    assert!(
        text.starts_with('a'),
        "R5.3: GridSnapshot::to_text() begins with printed 'a': {text:?}"
    );
    assert_eq!(
        text.lines().count(),
        rows as usize,
        "R5.3: GridSnapshot::to_text() emits one line per row"
    );

    // Two identical visible grids differing only in last_printed ('b' vs 'a').
    let mut last_b = term(20, 5);
    last_b.advance(b"ab");

    let mut last_a = term(20, 5);
    last_a.advance(b"\x1b[1;2Hb\x1b[1;1Ha\x1b[1;3H");

    assert_eq!(
        last_b.snapshot(),
        last_a.snapshot(),
        "R5.3: identical screens differing only in last_printed ('b' vs 'a') must have equal GridSnapshots"
    );

    // Two identical blank grids differing only in last_printed (None vs Some('a')).
    let last_none = term(20, 5);

    let mut last_a_erased = term(20, 5);
    last_a_erased.advance(b"a\x1b[1;1H\x1b[K");

    assert_eq!(
        last_none.snapshot(),
        last_a_erased.snapshot(),
        "R5.3: identical blank screens differing only in last_printed (None vs Some('a')) must have equal GridSnapshots"
    );
}
