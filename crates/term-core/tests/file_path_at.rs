//! R1 of `specs/file-viewer`: `term_core::path_at` finds a path token under a cell.
//!
//! Each test feeds real bytes through `vte` into a `Terminal`, snapshots it, and asks
//! `path_at` about cells of that snapshot — the same path the app's hover scan takes,
//! with no GPU, PTY or filesystem.

use term_core::{path_at, Color, GridSnapshot, PathSpan, Terminal};

const FG: Color = Color(0xE0E0E0);
const BG: Color = Color(0x101010);

/// A snapshot of `bytes` written into a `cols × rows` terminal.
fn snap(cols: u16, rows: u16, bytes: &str) -> GridSnapshot {
    let mut t = Terminal::new(cols, rows, FG, BG);
    t.advance(bytes.as_bytes());
    t.snapshot()
}

/// The column where `needle` starts in an ASCII `line`.
fn col_of(line: &str, needle: &str) -> u16 {
    line.find(needle).expect("needle present") as u16
}

#[test]
fn r1_1_absolute_home_and_relative_tokens_resolve_at_every_cell() {
    let line = "see /tmp/a.rs and ~/b/c.toml and src/x.rs";
    let s = snap(60, 3, line);

    for token in ["/tmp/a.rs", "~/b/c.toml", "src/x.rs"] {
        let first = col_of(line, token);
        let last = first + token.len() as u16 - 1;
        let want = PathSpan {
            start: (first, 0),
            end: (last, 0),
            path: token.to_string(),
            line: None,
            col: None,
        };
        for c in first..=last {
            assert_eq!(path_at(&s, c, 0).as_ref(), Some(&want), "{token} at {c}");
        }
    }

    // Every cell not inside one of the three tokens — the spaces, `see`, both `and`s
    // and the blank tail of the row — returns `None`.
    let covered: Vec<u16> = ["/tmp/a.rs", "~/b/c.toml", "src/x.rs"]
        .iter()
        .flat_map(|t| {
            let f = col_of(line, t);
            f..f + t.len() as u16
        })
        .collect();
    for c in (0..s.cols).filter(|c| !covered.contains(c)) {
        assert!(path_at(&s, c, 0).is_none(), "col {c} is not in a path");
    }
}

#[test]
fn r1_2_line_col_suffix() {
    // `src/x.rs:12:5`: the span covers the suffix and ends on the `5`.
    let s = snap(40, 3, "src/x.rs:12:5");
    let span = path_at(&s, 4, 0).expect("resolves");
    assert_eq!(span.path, "src/x.rs");
    assert_eq!(span.line, Some(12));
    assert_eq!(span.col, Some(5));
    assert_eq!(span.start, (0, 0));
    assert_eq!(span.end, (12, 0), "the span ends on the 5");
    assert_eq!(path_at(&s, 12, 0), Some(span), "the 5 itself is covered");

    // `src/x.rs:12`: a line, no column.
    let s = snap(40, 3, "src/x.rs:12");
    let span = path_at(&s, 4, 0).expect("resolves");
    assert_eq!(span.path, "src/x.rs");
    assert_eq!(span.line, Some(12));
    assert_eq!(span.col, None);
    assert_eq!(span.end, (10, 0));

    // `src/x.rs:0`: LINE must be ≥ 1, so nothing is split off.
    let s = snap(40, 3, "src/x.rs:0");
    let span = path_at(&s, 4, 0).expect("resolves");
    assert_eq!(span.path, "src/x.rs:0");
    assert_eq!(span.line, None);
    assert_eq!(span.col, None);
}

#[test]
fn r1_3_delimiters_and_trailing_punctuation_are_excluded() {
    for line in [
        "\"src/x.rs\"",
        "(src/x.rs)",
        "`src/x.rs`",
        "src/x.rs,",
        "src/x.rs.",
        "<src/x.rs>",
    ] {
        let s = snap(40, 3, line);
        let x = col_of(line, "x");
        let span = path_at(&s, x, 0).unwrap_or_else(|| panic!("no path in {line:?}"));
        assert_eq!(span.path, "src/x.rs", "in {line:?}");
        // The span covers exactly the eight path cells, no delimiter or punctuation.
        let first = col_of(line, "s");
        assert_eq!(span.start, (first, 0), "in {line:?}");
        assert_eq!(span.end, (first + 7, 0), "in {line:?}");
    }
}

#[test]
fn r1_4_non_candidates_return_none() {
    for line in ["Makefile", ".bashrc", "error", "12:5"] {
        let s = snap(40, 3, line);
        assert!(path_at(&s, 0, 0).is_none(), "{line:?} is not a candidate");
    }
}

#[test]
fn r1_5_soft_wrapped_and_hangul_paths_resolve_off_grid_returns_none() {
    // A path soft-wrapped across rows 0 and 1 of a 12-column grid:
    // `crates/term-` / `core/a.rs`.
    let s = snap(12, 4, "crates/term-core/a.rs");
    assert_eq!(
        s.cell(11, 0).map(|c| c.ch),
        Some('-'),
        "row 0 fills its last column, so it soft-wraps"
    );
    let from_row0 = path_at(&s, 2, 0).expect("resolves from row 0");
    let from_row1 = path_at(&s, 3, 1).expect("resolves from row 1");
    assert_eq!(from_row0, from_row1);
    assert_eq!(from_row0.path, "crates/term-core/a.rs");
    assert_eq!((from_row0.start, from_row0.end), ((0, 0), (8, 1)));

    // `문서/메모.txt` resolves with its wide characters; each is two cells.
    let s = snap(40, 3, "문서/메모.txt");
    let span = path_at(&s, 0, 0).expect("resolves on a wide leader");
    assert_eq!(span.path, "문서/메모.txt");
    assert_eq!((span.start, span.end), ((0, 0), (12, 0)));
    assert_eq!(path_at(&s, 7, 0), Some(span), "the leader of 모");

    // Off-grid coordinates, at `(cols, 0)` and `(0, rows)`.
    assert!(path_at(&s, s.cols, 0).is_none());
    assert!(path_at(&s, 0, s.rows).is_none());
}
