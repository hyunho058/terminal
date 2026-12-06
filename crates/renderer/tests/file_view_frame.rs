//! The file viewer's layer, asserted in the captured frame (`file-viewer` R11, D10).
//!
//! `golden_frame.rs` is the exemplar and the argument: every other observable of a layer
//! reports a *decision* (a plan was built, a rebuild was counted) and stays green while the
//! frame it describes is blank. These render through [`Renderer::capture`] — the real
//! `draw_to`, the registered layer included — and read the pixels back.
//!
//! The viewer lays itself out on its own grid: the renderer's cell size from the window's
//! top-left, ignoring insets (D5). So a cell `(col, row)` here is
//! `[col * cell_w, (col + 1) * cell_w) × [row * cell_h, (row + 1) * cell_h)`.
//!
//! Skip policy is `renderer::testing::headless`'s: no adapter and `SKIP_GPU_TESTS=1` skips,
//! anything else that stops a renderer fails, and a present renderer drawing the wrong
//! frame fails.

use common::config::Config;
use renderer::file_view_layer::FileViewLayer;
use renderer::file_view_model::{FileViewHandle, FileViewModel, Tint, ViewRow, ViewTheme};
use renderer::testing::is_ink;
use renderer::{CapturedFrame, Renderer};
use term_core::{Color, GridSnapshot, Terminal};

const FRAME_W: u32 = 1200;
const FRAME_H: u32 = 800;

/// base16-ocean.dark, as D7 fills it.
const THEME: ViewTheme = ViewTheme {
    background: [0x2b, 0x30, 0x3b],
    foreground: [0xc0, 0xc5, 0xce],
    gutter: [0x76, 0x7b, 0x84],
    selection: [0x4f, 0x5b, 0x66],
    find_match: [0x8f, 0x6f, 0x3f],
    current_match: [0xa8, 0x9a, 0x87],
    target_line: [0x65, 0x73, 0x7e],
};

/// The `fn` keyword's colour: base16-ocean's purple.
const FN_COLOR: [u8; 3] = [0xb4, 0x8e, 0xad];

/// The gutter of a file of at most 9 lines: one digit + 2.
const GUTTER: u16 = 3;

fn headless(cfg: &Config) -> Option<Renderer> {
    renderer::testing::headless(FRAME_W, FRAME_H, cfg, "the file viewer frames")
}

/// A grid snapshot sized to the renderer, filled by `feed` — what lies under the viewer.
fn snapshot(r: &Renderer, feed: &[u8]) -> GridSnapshot {
    let cfg = Config::default();
    let (cols, rows) = r.grid_size();
    let mut t = Terminal::new(
        cols,
        rows,
        Color(cfg.theme.foreground),
        Color(cfg.theme.background),
    );
    t.advance(feed);
    t.snapshot()
}

fn rgba(c: [u8; 3]) -> [u8; 4] {
    [c[0], c[1], c[2], 255]
}

/// Squared distance between a captured pixel and an sRGB colour.
fn dist2(px: [u8; 4], c: [u8; 3]) -> i32 {
    (0..3).map(|i| (px[i] as i32 - c[i] as i32).pow(2)).sum()
}

/// Does the pixel equal `c` within the sRGB round trip's rounding?
fn near(px: [u8; 4], c: [u8; 3]) -> bool {
    (0..3).all(|i| (px[i] as i32 - c[i] as i32).abs() <= 2)
}

/// The viewer's cell geometry on this renderer: the whole frame from (0,0).
struct Cells {
    cw: f32,
    ch: f32,
    cols: u16,
    rows: u16,
}

impl Cells {
    fn of(r: &Renderer) -> Cells {
        let (cw, ch) = r.cell_size();
        Cells {
            cw,
            ch,
            cols: (FRAME_W as f32 / cw).floor() as u16,
            rows: (FRAME_H as f32 / ch).floor() as u16,
        }
    }

    /// Half-open pixel bounds, `floor` on both edges so neighbours tile exactly.
    fn rect(&self, col: u16, row: u16) -> (u32, u32, u32, u32) {
        let x0 = col as f32 * self.cw;
        let y0 = row as f32 * self.ch;
        (
            x0.floor() as u32,
            y0.floor() as u32,
            ((x0 + self.cw).min(FRAME_W as f32)).floor() as u32,
            ((y0 + self.ch).min(FRAME_H as f32)).floor() as u32,
        )
    }

    fn pixels(&self, f: &CapturedFrame, col: u16, row: u16) -> Vec<[u8; 4]> {
        let (x0, y0, x1, y1) = self.rect(col, row);
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| f.pixel(x, y))
            .collect()
    }

    fn has_ink(&self, f: &CapturedFrame, col: u16, row: u16, bg: [u8; 3]) -> bool {
        self.pixels(f, col, row)
            .into_iter()
            .any(|p| is_ink(p, rgba(bg)))
    }

    /// The colour most pixels of the cell carry — its background, under any glyph.
    fn modal(&self, f: &CapturedFrame, col: u16, row: u16) -> [u8; 4] {
        let mut counts: std::collections::HashMap<[u8; 4], usize> = Default::default();
        for p in self.pixels(f, col, row) {
            *counts.entry(p).or_default() += 1;
        }
        counts
            .into_iter()
            .max_by_key(|(_, n)| *n)
            .map(|(p, _)| p)
            .expect("a cell has pixels")
    }

    fn centre(&self, f: &CapturedFrame, col: u16, row: u16) -> [u8; 4] {
        let (x0, y0, x1, y1) = self.rect(col, row);
        f.pixel((x0 + x1) / 2, (y0 + y1) / 2)
    }
}

fn row(n: Option<u32>, runs: &[(&str, [u8; 3])]) -> ViewRow {
    ViewRow {
        gutter: n,
        runs: runs.iter().map(|(s, c)| (s.to_string(), *c)).collect(),
        tints: Vec::new(),
    }
}

/// R11.1's document: `fn a()` in two colours, then two more lines, under a header.
fn three_rows() -> FileViewModel {
    FileViewModel {
        visible: true,
        header: "~/src/a.rs  Rust  3 lines".into(),
        rows: vec![
            row(Some(1), &[("fn", FN_COLOR), (" a()", THEME.foreground)]),
            row(Some(2), &[("let x = 1;", THEME.foreground)]),
            row(Some(3), &[("}", THEME.foreground)]),
        ],
        theme: THEME,
        revision: 1,
        gutter_cols: GUTTER,
        ..FileViewModel::default()
    }
}

/// Register a viewer layer on `r` showing `model`, and return the app's end of the handle.
fn with_viewer(r: &mut Renderer, model: FileViewModel) -> FileViewHandle {
    let handle = FileViewHandle::new();
    handle.set(model);
    r.add_layer(Box::new(FileViewLayer::new(handle.clone())));
    handle
}

#[test]
fn r11_1_backdrop_gutter_digits_and_text_ink_reach_the_frame() {
    let cfg = Config::default();
    let Some(mut r) = headless(&cfg) else { return };
    // Grid text on row 6, where the viewer draws no row: the backdrop must hide it.
    let snap = snapshot(&r, b"\r\n\r\n\r\n\r\n\r\n\r\nGRID TEXT UNDER THE VIEWER");
    with_viewer(&mut r, three_rows());
    let frame = r.capture(&snap).expect("read the rendered frame back");
    let g = Cells::of(&r);
    let bg = THEME.background;

    // An empty area is the theme background — far from any text, and over grid text.
    let empty = g.centre(&frame, g.cols - 5, g.rows - 5);
    assert!(near(empty, bg), "empty area is {empty:?}, not {bg:?}");
    for col in 0..20 {
        assert!(
            !g.has_ink(&frame, col, 6, bg),
            "({col},6) carries ink: the grid shows through the backdrop"
        );
    }

    // The gutter digits: 1, 2, 3 right-aligned in column GUTTER - 2 of rows 1..=3.
    for screen_row in 1..=3 {
        assert!(
            g.has_ink(&frame, GUTTER - 2, screen_row, bg),
            "the gutter of row {screen_row} drew no digit"
        );
    }
    // The text columns: `f`, `n`, `a` of `fn a()`, and the header.
    for col in [GUTTER, GUTTER + 1, GUTTER + 3] {
        assert!(g.has_ink(&frame, col, 1, bg), "({col},1) drew no glyph");
    }
    assert!(
        (1..6).any(|c| g.has_ink(&frame, c, 0, bg)),
        "the header drew nothing"
    );

    // The `fn` span's colour reached the screen: the inkiest pixel of its two cells is
    // closer to that colour than to the background.
    let inkiest = [GUTTER, GUTTER + 1]
        .into_iter()
        .flat_map(|c| g.pixels(&frame, c, 1))
        .max_by_key(|p| dist2(*p, bg))
        .expect("pixels");
    assert!(
        dist2(inkiest, FN_COLOR) < dist2(inkiest, bg),
        "the inkiest `fn` pixel {inkiest:?} is closer to the background {bg:?} \
         than to the span colour {FN_COLOR:?}"
    );
    // ...and not the foreground's: the run's own colour, not a default.
    assert!(
        dist2(inkiest, FN_COLOR) < dist2(inkiest, THEME.foreground),
        "the inkiest `fn` pixel {inkiest:?} reads as the foreground, not {FN_COLOR:?}"
    );
}

#[test]
fn r11_2_target_line_and_current_match_tints_reach_the_frame() {
    let cfg = Config::default();
    let Some(mut r) = headless(&cfg) else { return };
    let snap = snapshot(&r, b"");
    let mut m = three_rows();
    // Model row 1 (screen row 2) is the target line; columns 2..4 of model row 2 (screen
    // row 3) are the current match.
    m.rows[1].tints = vec![(0, 30, Tint::TargetLine)];
    m.rows[2].tints = vec![(2, 4, Tint::CurrentMatch)];
    with_viewer(&mut r, m);
    let frame = r.capture(&snap).expect("read the rendered frame back");
    let g = Cells::of(&r);

    let plain = g.modal(&frame, GUTTER + 20, 3);
    let target = g.modal(&frame, GUTTER + 20, 2);
    let current = [GUTTER + 2, GUTTER + 3].map(|c| g.modal(&frame, c, 3));
    assert!(near(plain, THEME.background), "backdrop is {plain:?}");
    assert!(
        near(target, THEME.target_line),
        "target line is {target:?}, not {:?}",
        THEME.target_line
    );
    for c in current {
        assert!(
            near(c, THEME.current_match),
            "current match is {c:?}, not {:?}",
            THEME.current_match
        );
    }
    assert!(
        is_ink(target, plain),
        "the target line is indistinguishable from the backdrop"
    );
    assert!(
        is_ink(current[0], plain),
        "the current match is indistinguishable from the backdrop"
    );
    assert!(
        is_ink(current[0], target),
        "the current match is indistinguishable from the target line"
    );
    // The tint stops where its range does: column 4 of that row is backdrop again.
    assert!(near(g.modal(&frame, GUTTER + 4, 3), THEME.background));
}

#[test]
fn r11_3_a_hidden_viewer_draws_nothing_and_a_message_is_centred() {
    let cfg = Config::default();
    let Some(mut r) = headless(&cfg) else { return };
    let snap = snapshot(&r, b"hello world\r\nsecond line\r\n\r\nthird");
    let without = r.capture(&snap).expect("read the frame without the layer");

    let handle = with_viewer(
        &mut r,
        FileViewModel {
            visible: false,
            ..three_rows()
        },
    );
    let hidden = r
        .capture(&snap)
        .expect("read the frame with a hidden layer");
    assert!(
        without.pixels() == hidden.pixels(),
        "a hidden viewer changed the frame"
    );
    assert_eq!(handle.upload_count(), 0, "a hidden viewer built instances");

    handle.set(FileViewModel {
        visible: true,
        message: Some("File not found: x".into()),
        revision: 2,
        ..three_rows()
    });
    let frame = r.capture(&snap).expect("read the message frame");
    let g = Cells::of(&r);
    let bg = THEME.background;
    let mid = g.rows / 2;
    let start = (g.cols - 17) / 2;
    let inked: Vec<u16> = (0..g.cols)
        .filter(|c| g.has_ink(&frame, *c, mid, bg))
        .collect();
    assert!(!inked.is_empty(), "the centre row {mid} carries no ink");
    // Centred: the ink lies within the message's 17 columns (one of slack each side for
    // antialiasing), and reaches both of its halves.
    assert!(
        inked.iter().all(|c| *c + 1 >= start && *c <= start + 17),
        "message ink at columns {inked:?}, outside {start}..{}",
        start + 17
    );
    assert!(inked.iter().any(|c| *c < g.cols / 2) && inked.iter().any(|c| *c > g.cols / 2));
    // No gutter: no ink in the first columns of any row below the header, though the
    // model still holds rows with line numbers and the grid holds text there.
    for screen_row in 1..g.rows {
        for col in 0..GUTTER + 2 {
            assert!(
                !g.has_ink(&frame, col, screen_row, bg),
                "({col},{screen_row}) carries ink under a message"
            );
        }
    }
}

#[test]
fn r11_4_an_unchanged_visible_frame_writes_no_buffer() {
    let cfg = Config::default();
    let Some(mut r) = headless(&cfg) else { return };
    let snap = snapshot(&r, b"");
    let handle = with_viewer(&mut r, three_rows());

    let first = r.capture(&snap).expect("first frame");
    assert_eq!(
        handle.upload_count(),
        1,
        "the first visible frame builds once"
    );
    let second = r.capture(&snap).expect("second frame");
    let third = r.capture(&snap).expect("third frame");
    assert_eq!(
        handle.upload_count(),
        1,
        "an unchanged frame rebuilt the instances"
    );
    // The frames that wrote nothing still drew everything: re-submitting the resident
    // buffers is not the same as skipping the draw.
    assert!(
        first.pixels() == second.pixels() && second.pixels() == third.pixels(),
        "a cached frame differs from the frame that built it"
    );

    let mut m = handle.model();
    m.revision += 1;
    handle.set(m);
    r.capture(&snap).expect("frame after a revision bump");
    assert_eq!(
        handle.upload_count(),
        2,
        "a revision bump must rebuild exactly once"
    );
    r.capture(&snap).expect("and the frame after it");
    assert_eq!(handle.upload_count(), 2);
}
