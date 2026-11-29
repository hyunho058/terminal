//! Acceptance tests for R3 of `specs/csi-private-marker-u/spec.md` (D5, D6): the
//! real Claude Code trust-dialog capture replays with the menu update landing on
//! the menu's own rows, not on the rows a misread `CSI ? u` restored the cursor to.
//!
//! Driven only through the public facade: `Terminal::new`, `advance`, `snapshot()`.
//! Coordinates are 0-based `(row, col)`; a row is every column's `ch`, trimmed of
//! trailing spaces.

use term_core::{Color, Terminal};

/// The capture: Claude Code 2.1.332, an 81x28 terminal opened in an untrusted
/// folder, showing the workspace-trust dialog; the user then pressed ↓ (at
/// `DOWN_AT`) and ↑ (at `UP_AT`). Sanitized at equal length (user name and session
/// UUID substituted byte-for-byte), so every offset is exactly as captured.
const FIXTURE: &[u8] = include_bytes!("fixtures/tt3_claude_trust_dialog_81x28.bin");

/// Offset at which the ↓ keypress was sent; the redraw after it starts here.
const DOWN_AT: usize = 1341;
/// Offset at which the ↑ keypress was sent.
const UP_AT: usize = 1450;
/// Offset of the `ESC [ ? u` (Kitty keyboard-flags query) in the capture.
const QUERY_U_AT: usize = 1325;

const FG: Color = Color(0xE0E0E0);
const BG: Color = Color(0x101010);

/// One visible row, trimmed of trailing spaces.
fn row(t: &Terminal, r: u16) -> String {
    let snap = t.snapshot();
    let mut s = String::new();
    for col in 0..snap.cols {
        s.push(snap.cell(col, r).map(|c| c.ch).unwrap_or(' '));
    }
    s.trim_end().to_string()
}

fn cursor(t: &Terminal) -> (u16, u16) {
    let snap = t.snapshot();
    (snap.cursor.row, snap.cursor.col)
}

/// The assertions D6 makes after every chunk.
fn assert_menu(t: &Terminal, stage: &str, row16: &str, row17: &str, cur: (u16, u16)) {
    assert_eq!(
        row(t, 1),
        "",
        "{stage}: row 1 must stay empty (the menu update must not land above the rule)"
    );
    assert_eq!(
        row(t, 2),
        "─".repeat(81),
        "{stage}: row 2 must be the untouched 81-cell `─` rule"
    );
    assert_eq!(row(t, 16), row16, "{stage}: row 16 (menu's first option)");
    assert_eq!(row(t, 17), row17, "{stage}: row 17 (menu's second option)");
    assert_eq!(cursor(t), cur, "{stage}: cursor (row, col)");
}

#[test]
fn r3_1_fixture_is_the_sanitized_capture() {
    assert_eq!(FIXTURE.len(), 1559, "R3.1: fixture length");
    assert_eq!(
        &FIXTURE[QUERY_U_AT..QUERY_U_AT + 4],
        b"\x1b[?u",
        "R3.1: `ESC [ ? u` must sit at offset QUERY_U_AT (1325)"
    );
}

#[test]
fn r3_2_to_r3_4_capture_replay_moves_selection_on_menu_rows() {
    // Guard against a re-capture with shifted offsets splitting mid-sequence.
    assert_eq!(FIXTURE.len(), 1559, "fixture length (see R3.1)");

    let mut t = Terminal::new(81, 28, FG, BG);
    t.advance(b"$ claude\r\n");

    // R3.2: before ↓ the cursor is on the menu.
    t.advance(&FIXTURE[..DOWN_AT]);
    assert_eq!(row(&t, 0), "$ claude", "R3.2 (before ↓): row 0");
    assert_menu(
        &t,
        "R3.2 (before ↓)",
        " ❯ No, exit",
        "   Yes, I trust this folder",
        (16, 1),
    );

    // R3.3: after ↓ the selection moves on the menu's own rows.
    t.advance(&FIXTURE[DOWN_AT..UP_AT]);
    assert_menu(
        &t,
        "R3.3 (after ↓)",
        "   No, exit",
        " ❯ Yes, I trust this folder",
        (17, 1),
    );

    // R3.4: after ↑ the selection moves back.
    t.advance(&FIXTURE[UP_AT..]);
    assert_menu(
        &t,
        "R3.4 (after ↑)",
        " ❯ No, exit",
        "   Yes, I trust this folder",
        (16, 1),
    );
}
