//! Syntax highlighting for the file viewer (`file-viewer` D7): `syntect` with the pure-Rust
//! regex backend, `two-face`'s extended syntax set, and the `base16-ocean.dark` theme.
//!
//! The syntax set and the theme are each loaded once, through their own [`OnceLock`], so
//! [`view_theme`] (called on the UI thread) never pays for deserialising the syntax set,
//! which only the viewer's worker needs.
//!
//! Spans leave this module in **char** ranges (D11): syntect reports byte ranges, and
//! [`SyntectHighlighter`] converts them per line before they reach the worker's results.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::OnceLock;

use renderer::file_view_model::ViewTheme;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Color, Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};

use crate::file_doc::{Highlighter, Spans};

/// The theme every viewer uses (D7).
pub const THEME_NAME: &str = "base16-ocean.dark";

/// A line longer than this many chars is not highlighted (D7): it is drawn in the theme
/// foreground, and the parse state carries over it unparsed, because syntect's regexes are
/// superlinear on minified lines.
pub const LONG_LINE_CHARS: usize = 10_000;

/// Used only when the theme lacks a foreground or background, which `base16-ocean.dark`
/// never does: light-grey text on black.
const FALLBACK_FOREGROUND: [u8; 3] = [0xc0, 0xc5, 0xce];
const FALLBACK_BACKGROUND: [u8; 3] = [0x00, 0x00, 0x00];

/// bat's extended syntax set, for lines **with** their trailing newline (D7).
fn syntaxes() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(two_face::syntax::extra_newlines)
}

/// `base16-ocean.dark` from syntect's bundled themes (D7). Should the bundle ever lack it,
/// the default (empty) theme is used and every colour takes its fallback.
fn theme() -> &'static Theme {
    static THEME: OnceLock<Theme> = OnceLock::new();
    THEME.get_or_init(|| {
        let mut set = ThemeSet::load_defaults();
        set.themes.remove(THEME_NAME).unwrap_or_else(|| {
            tracing::warn!(theme = THEME_NAME, "file viewer: bundled theme missing");
            Theme::default()
        })
    })
}

/// The syntax for `path` (D7): by extension, then by the whole file name (how syntect and
/// bat find `Makefile` or `Dockerfile`), then by `first_line` (a shebang), else plain text.
fn syntax_for(path: &Path, first_line: Option<&str>) -> &'static SyntaxReference {
    let set = syntaxes();
    let by_name = |part: Option<&OsStr>| {
        part.and_then(OsStr::to_str)
            .and_then(|s| set.find_syntax_by_extension(s))
    };
    by_name(path.extension())
        .or_else(|| by_name(path.file_name()))
        .or_else(|| first_line.and_then(|line| set.find_syntax_by_first_line(line)))
        .unwrap_or_else(|| set.find_syntax_plain_text())
}

/// The syntax name for `path` (D7): by extension, then by the whole file name (`Makefile`,
/// `Dockerfile`), then by `first_line` (a shebang), else `Plain Text`.
pub fn language_of(path: &Path, first_line: Option<&str>) -> String {
    syntax_for(path, first_line).name.clone()
}

/// Each line's coloured spans as `(char range, RGB)` (D7, D11), highlighted as `language`
/// (a syntax name, as [`language_of`] returns; an unknown one is plain text). One entry per
/// line, highlighted in order with the parse state carried from line to line.
pub fn highlight_lines(lines: &[String], language: &str) -> Vec<Spans> {
    let set = syntaxes();
    let syntax = set
        .find_syntax_by_name(language)
        .unwrap_or_else(|| set.find_syntax_plain_text());
    let mut highlighter = SyntectHighlighter::default();
    highlighter.begin(syntax);
    highlighter.chunk(lines)
}

/// The worker's [`Highlighter`] (D7): one `HighlightLines` per document, so the parse state
/// runs on from one 1,000-line chunk to the next.
#[derive(Default)]
pub(crate) struct SyntectHighlighter {
    lines: Option<HighlightLines<'static>>,
}

impl SyntectHighlighter {
    fn begin(&mut self, syntax: &SyntaxReference) {
        self.lines = Some(HighlightLines::new(syntax, theme()));
    }

    /// One line's spans. A long line is one foreground span and is never parsed, so the
    /// state it would have changed carries over as it was.
    ///
    /// The cap counts chars, never bytes, so a Hangul line of 10,000 chars is highlighted.
    /// The count is an extra pass, linear in the line and bounded by the 16 MiB file cap.
    /// There is deliberately no byte-length shortcut in front of it: on ASCII a byte test
    /// hid off-by-one changes to the char cap from the tests.
    fn line(lines: &mut HighlightLines<'static>, line: &str, foreground: [u8; 3]) -> Spans {
        let chars = line.chars().count();
        if chars > LONG_LINE_CHARS {
            return plain(chars, foreground);
        }
        // The newline syntax set expects each line with its `\n`.
        let mut text = String::with_capacity(line.len() + 1);
        text.push_str(line);
        text.push('\n');
        match lines.highlight_line(&text, syntaxes()) {
            Ok(pieces) => char_spans(line.len(), &pieces),
            Err(error) => {
                tracing::warn!(%error, "file viewer: highlighting failed on a line");
                plain(chars, foreground)
            }
        }
    }
}

impl Highlighter for SyntectHighlighter {
    fn start(&mut self, path: &Path, first_line: Option<&str>) -> String {
        let syntax = syntax_for(path, first_line);
        self.begin(syntax);
        syntax.name.clone()
    }

    fn chunk(&mut self, lines: &[String]) -> Vec<Spans> {
        let foreground = view_theme().foreground;
        let state = self.lines.get_or_insert_with(|| {
            HighlightLines::new(syntaxes().find_syntax_plain_text(), theme())
        });
        lines
            .iter()
            .map(|line| Self::line(state, line, foreground))
            .collect()
    }
}

/// A line of `chars` chars drawn unhighlighted: one foreground span, or none for an empty
/// line, which is what `char_spans` gives an empty line too. Used past the long-line cap
/// and when syntect fails on a line (which no test can make it do, so this is its own fn).
fn plain(chars: usize, foreground: [u8; 3]) -> Spans {
    if chars == 0 {
        Vec::new()
    } else {
        vec![(0..chars, foreground)]
    }
}

/// syntect's `(style, piece)` list for `line` plus its `\n` → char-range spans over the
/// first `line_len` bytes. The newline's piece is dropped, empty pieces are skipped, and
/// neighbours of one colour merge. Bold and italic are ignored (D7).
fn char_spans(line_len: usize, pieces: &[(syntect::highlighting::Style, &str)]) -> Spans {
    let mut spans: Spans = Vec::new();
    let mut byte = 0;
    let mut char_at = 0;
    for (style, piece) in pieces {
        let end = (byte + piece.len()).min(line_len);
        if end <= byte {
            break;
        }
        let chars = piece[..end - byte].chars().count();
        let colour = rgb(style.foreground);
        let range = char_at..char_at + chars;
        match spans.last_mut() {
            Some((last, last_colour)) if *last_colour == colour && last.end == range.start => {
                last.end = range.end;
            }
            _ => spans.push((range, colour)),
        }
        byte = end;
        char_at += chars;
    }
    spans
}

fn rgb(c: Color) -> [u8; 3] {
    [c.r, c.g, c.b]
}

/// `a` at `percent`% over `b`, channel by channel, rounded.
fn blend(a: [u8; 3], b: [u8; 3], percent: u16) -> [u8; 3] {
    let mix = |x: u8, y: u8| -> u8 {
        let v = (u16::from(x) * percent + u16::from(y) * (100 - percent) + 50) / 100;
        u8::try_from(v).unwrap_or(u8::MAX)
    };
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2])]
}

/// A theme colour composited over `background` by its own alpha, so a translucent setting
/// (a selection at 30%, say) becomes the opaque colour it would show.
fn over(c: Color, background: [u8; 3]) -> [u8; 3] {
    let percent = (u16::from(c.a) * 100 + 127) / 255;
    blend(rgb(c), background, percent)
}

/// The viewer's colours from `base16-ocean.dark` (D7, D11):
/// - `background` and `foreground` from the theme's settings;
/// - `gutter`: the foreground at 50% over the background;
/// - `selection`, `find_match`, `target_line`: the theme's `selection`, `find_highlight`
///   and `line_highlight`, each composited over the background by its alpha;
/// - `current_match`: `find_match` blended 50% toward the foreground;
/// - any of those three the theme lacks: the foreground at 25% over the background.
pub fn view_theme() -> ViewTheme {
    theme_from(&theme().settings)
}

fn theme_from(settings: &syntect::highlighting::ThemeSettings) -> ViewTheme {
    let background = settings
        .background
        .map_or(FALLBACK_BACKGROUND, |c| over(c, FALLBACK_BACKGROUND));
    let foreground = settings
        .foreground
        .map_or(FALLBACK_FOREGROUND, |c| over(c, background));
    let missing = blend(foreground, background, 25);
    let setting = |c: Option<Color>| c.map_or(missing, |c| over(c, background));
    let find_match = setting(settings.find_highlight);
    ViewTheme {
        background,
        foreground,
        gutter: blend(foreground, background, 50),
        selection: setting(settings.selection),
        find_match,
        current_match: blend(foreground, find_match, 50),
        target_line: setting(settings.line_highlight),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntect::highlighting::ThemeSettings;

    fn color(r: u8, g: u8, b: u8, a: u8) -> Color {
        Color { r, g, b, a }
    }

    #[test]
    fn blend_weights_the_first_colour_by_percent() {
        assert_eq!(blend([200, 0, 100], [0, 200, 100], 50), [100, 100, 100]);
        assert_eq!(blend([200, 0, 0], [0, 0, 0], 25), [50, 0, 0]);
        assert_eq!(blend([255, 255, 255], [0, 0, 0], 100), [255, 255, 255]);
        assert_eq!(blend([255, 255, 255], [0, 0, 0], 0), [0, 0, 0]);
    }

    #[test]
    fn view_theme_applies_d11_rules() {
        let settings = ThemeSettings {
            background: Some(color(0, 0, 0, 255)),
            foreground: Some(color(200, 200, 200, 255)),
            selection: Some(color(100, 0, 0, 255)),
            find_highlight: Some(color(0, 100, 0, 255)),
            line_highlight: Some(color(0, 0, 100, 255)),
            ..ThemeSettings::default()
        };
        let t = theme_from(&settings);
        assert_eq!(t.background, [0, 0, 0]);
        assert_eq!(t.foreground, [200, 200, 200]);
        assert_eq!(t.gutter, [100, 100, 100]);
        assert_eq!(t.selection, [100, 0, 0]);
        assert_eq!(t.find_match, [0, 100, 0]);
        assert_eq!(t.current_match, [100, 150, 100]);
        assert_eq!(t.target_line, [0, 0, 100]);
    }

    #[test]
    fn a_missing_setting_is_the_foreground_at_25_percent() {
        let settings = ThemeSettings {
            background: Some(color(0, 0, 0, 255)),
            foreground: Some(color(200, 200, 200, 255)),
            ..ThemeSettings::default()
        };
        let t = theme_from(&settings);
        assert_eq!(t.selection, [50, 50, 50]);
        assert_eq!(t.find_match, [50, 50, 50]);
        assert_eq!(t.target_line, [50, 50, 50]);
        assert_eq!(t.current_match, [125, 125, 125]);
    }

    #[test]
    fn a_translucent_setting_is_composited_over_the_background() {
        let settings = ThemeSettings {
            background: Some(color(0, 0, 0, 255)),
            foreground: Some(color(200, 200, 200, 255)),
            selection: Some(color(200, 0, 0, 128)),
            ..ThemeSettings::default()
        };
        assert_eq!(theme_from(&settings).selection, [100, 0, 0]);
    }

    #[test]
    fn the_bundled_theme_is_base16_ocean_dark() {
        let t = view_theme();
        assert_eq!(t.background, [0x2b, 0x30, 0x3b]);
        assert_eq!(t.foreground, [0xc0, 0xc5, 0xce]);
        assert_ne!(t.current_match, t.find_match);
    }

    #[test]
    fn plain_is_one_foreground_span_and_nothing_for_an_empty_line() {
        let fg = [7, 8, 9];
        assert_eq!(plain(0, fg), Vec::new());
        assert_eq!(plain(1, fg), vec![(0..1, fg)]);
        assert_eq!(plain(12, fg), vec![(0..12, fg)]);
        // Agrees with the parsed path on an empty line.
        assert_eq!(char_spans(0, &[]), plain(0, fg));
    }

    #[test]
    fn char_spans_converts_bytes_to_chars_and_drops_the_newline() {
        let style = |r| syntect::highlighting::Style {
            foreground: color(r, 0, 0, 255),
            ..syntect::highlighting::Style::default()
        };
        // "한a" + "b\n": 한 is 3 bytes, 1 char.
        let line = "한ab";
        let pieces = [(style(1), "한a"), (style(2), "b\n")];
        assert_eq!(
            char_spans(line.len(), &pieces),
            vec![(0..2, [1, 0, 0]), (2..3, [2, 0, 0])]
        );
        // Same-colour neighbours merge; the lone newline piece is dropped.
        let pieces = [(style(1), "한"), (style(1), "ab"), (style(3), "\n")];
        assert_eq!(char_spans(line.len(), &pieces), vec![(0..3, [1, 0, 0])]);
    }

    #[test]
    fn a_long_line_is_one_foreground_span_and_leaves_the_state_alone() {
        let fg = view_theme().foreground;
        let long = "x".repeat(LONG_LINE_CHARS + 1);
        // A Rust block comment is open across the long line: its parse state carries over,
        // so the line after it is still inside the comment, one colour.
        let lines = vec!["/*".to_owned(), long.clone(), "fn x() {}".to_owned()];
        let spans = highlight_lines(&lines, "Rust");
        assert_eq!(spans[1], vec![(0..LONG_LINE_CHARS + 1, fg)]);
        let colours: std::collections::HashSet<_> = spans[2].iter().map(|s| s.1).collect();
        assert_eq!(colours.len(), 1, "still in the comment: {:?}", spans[2]);
    }

    /// D7's cap is pinned on both sides with literal 10,000s, not `LONG_LINE_CHARS`, so a
    /// changed constant reads red too. The line is Rust that highlighting colours with
    /// several colours, so "capped" (one foreground span) and "highlighted" differ.
    #[test]
    fn the_cap_highlights_exactly_10000_chars_and_caps_10001() {
        let fg = view_theme().foreground;
        // ASCII Rust, and Rust with a Hangul literal (3 bytes a char, so a byte-counted cap
        // would refuse it), each cut to exactly `n` chars.
        let code = |unit: &str, n: usize| -> String {
            let line: String = unit.chars().cycle().take(n).collect();
            assert_eq!(line.chars().count(), n);
            line
        };
        for unit in [
            "let s = \"str\"; fn f() {} ",
            "let s = \"한글\"; fn f() {} ",
        ] {
            let at_cap = highlight_lines(&[code(unit, 10_000)], "Rust");
            let colours: std::collections::HashSet<_> = at_cap[0].iter().map(|s| s.1).collect();
            assert!(
                colours.len() >= 2,
                "{unit:?}: 10,000 chars are highlighted: {colours:?}"
            );
            let over = highlight_lines(&[code(unit, 10_001)], "Rust");
            assert_eq!(
                over[0],
                vec![(0..10_001, fg)],
                "{unit:?}: 10,001 chars are capped"
            );
        }
    }

    #[test]
    fn the_worker_highlighter_keeps_state_across_chunks() {
        let mut h = SyntectHighlighter::default();
        assert_eq!(h.start(Path::new("a.rs"), Some("/*")), "Rust");
        let first = h.chunk(&["/*".to_owned()]);
        let second = h.chunk(&["fn x() {}".to_owned(), "*/ fn y() {}".to_owned()]);
        assert_eq!(first.len(), 1);
        let whole = highlight_lines(
            &[
                "/*".to_owned(),
                "fn x() {}".to_owned(),
                "*/ fn y() {}".to_owned(),
            ],
            "Rust",
        );
        assert_eq!(second, whole[1..].to_vec());
        assert_eq!(second[0].len(), 1, "inside the comment: one colour");
    }
}
