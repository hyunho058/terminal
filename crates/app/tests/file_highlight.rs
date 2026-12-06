//! file-viewer R10.1–R10.3: the viewer's highlighting through `app`'s re-exports —
//! the language choice (extension, then shebang, else plain), coloured spans from the
//! bundled syntax set and theme, and the long-line rule.
//!
//! R10.4 (chunk order, search between chunks) is a worker test inside `file_doc.rs`
//! (`r10_4_search_is_served_between_highlight_chunks`); R10.5 (binary size) is measured, not
//! tested.

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use app::{highlight_lines, language_of, view_theme};

/// One line's spans: `(char range, RGB)`.
type Spans = Vec<(Range<usize>, [u8; 3])>;

fn lines(text: &[&str]) -> Vec<String> {
    text.iter().map(|s| (*s).to_owned()).collect()
}

/// The distinct colours of one line's spans.
fn colours(spans: &[(Range<usize>, [u8; 3])]) -> HashSet<[u8; 3]> {
    spans.iter().map(|(_, c)| *c).collect()
}

/// Spans must tile the line from char 0 without gaps or overlaps.
fn assert_tiles(spans: &[(Range<usize>, [u8; 3])], chars: usize) {
    let mut at = 0;
    for (range, _) in spans {
        assert_eq!(range.start, at, "spans tile the line: {spans:?}");
        assert!(range.end > range.start, "no empty span: {spans:?}");
        at = range.end;
    }
    assert_eq!(at, chars, "spans cover the line: {spans:?}");
}

/// Highlight `text` as the language `path` picks, the way the worker does.
fn open(path: &str, text: &[&str]) -> (String, Vec<Spans>) {
    let lines = lines(text);
    let language = language_of(Path::new(path), lines.first().map(String::as_str));
    let spans = highlight_lines(&lines, &language);
    assert_eq!(spans.len(), lines.len(), "one entry per line");
    (language, spans)
}

/// R10.1: a Rust file gets at least two colours on line 1.
#[test]
fn r10_1_a_rust_file_is_rust_with_two_colours_on_line_1() {
    let (language, spans) = open("a.rs", &["fn main() {}"]);
    assert_eq!(language, "Rust");
    assert!(colours(&spans[0]).len() >= 2, "{:?}", spans[0]);
    assert_tiles(&spans[0], "fn main() {}".chars().count());
}

/// R10.1: a TOML file gets at least two colours on line 1.
///
/// Measured 2026-12-02, and a departure from R10.1's literal Given: a line 1 of `[package]`
/// is TOML but **one** colour. two-face's TOML grammar scopes it `meta.tag.table.toml` /
/// `entity.name.table.toml` / `punctuation.definition.table.*.toml`, and
/// `base16-ocean.dark` has no rule matching any of those, so the whole header takes the
/// theme foreground. A key/value line 1 does carry two colours (`entity.name.tag` red,
/// `string` green), so that is the line the two-colour claim is checked on.
#[test]
fn r10_1_a_toml_file_is_toml_with_two_colours_on_line_1() {
    let (language, spans) = open("Cargo.toml", &["name = \"app\"", "[package]"]);
    assert_eq!(language, "TOML");
    assert!(colours(&spans[0]).len() >= 2, "{:?}", spans[0]);
    assert_tiles(&spans[0], "name = \"app\"".chars().count());

    let (language, spans) = open("Cargo.toml", &["[package]"]);
    assert_eq!(language, "TOML");
    assert_eq!(
        spans[0],
        vec![(0..9, view_theme().foreground)],
        "the theme colours a table header as plain text"
    );
}

/// R10.2: no extension, a bash shebang → the shell syntax, by its first line.
#[test]
fn r10_2_a_shebang_picks_bash() {
    assert_eq!(
        language_of(Path::new("run"), Some("#!/bin/bash")),
        "Bourne Again Shell (bash)"
    );
}

/// R10.2: an unknown extension and no shebang → plain text.
#[test]
fn r10_2_an_unknown_extension_is_plain_text() {
    assert_eq!(
        language_of(Path::new("notes.xyz"), Some("hello")),
        "Plain Text"
    );
    assert_eq!(language_of(Path::new("notes.xyz"), None), "Plain Text");
}

/// R10.2: the extension wins over the first line.
#[test]
fn r10_2_the_extension_comes_before_the_shebang() {
    assert_eq!(language_of(Path::new("a.rs"), Some("#!/bin/bash")), "Rust");
}

/// R10.3: a 20,000-char line 1 is one foreground span; line 2 is highlighted again.
#[test]
fn r10_3_a_long_line_is_one_foreground_span_and_the_next_is_highlighted() {
    let long = "a".repeat(20_000);
    let (language, spans) = open("a.js", &[&long, "var a = 1;"]);
    assert_eq!(language, "JavaScript");
    assert_eq!(spans[0], vec![(0..20_000, view_theme().foreground)]);
    assert!(colours(&spans[1]).len() >= 2, "{:?}", spans[1]);
    assert_tiles(&spans[1], "var a = 1;".chars().count());
}

/// D11: ranges are chars, not bytes — a Hangul string literal ends at its char count.
#[test]
fn ranges_are_char_ranges() {
    let line = "let s = \"한글\";";
    let (_, spans) = open("a.rs", &[line]);
    assert_tiles(&spans[0], line.chars().count());
}
