//! The file viewer as a registered [`DrawLayer`] (`file-viewer` D1, D5, D11): a
//! full-window layer at [`FILE_VIEW_Z`], over the overview, that paints an opaque backdrop
//! and reserves no inset, so the grid never reflows.
//!
//! It reads the [`FileViewModel`] the app publishes through a [`FileViewHandle`] and lays
//! it out on **its own grid**, the terminal's cell size from the window's top-left corner
//! (`cols = floor(viewport_w / cell_w)`, D5), ignoring every inset: row 0 is the header,
//! the bottom row is the search bar when it is open, and the model's rows fill the rows
//! between, the gutter's digits right-aligned in its first [`FileViewModel::gutter_width`]
//! columns and the text after them.
//!
//! **Draw order** (T6): the opaque backdrop, then the header and search-bar bands, then the
//! tints as cell-rect quads — one shape pass — then every glyph in one text pass from the
//! grid atlas. The two pipelines are the sidebar's ([`SidebarShapePipeline`],
//! [`SidebarTextPipeline`]), which the overview reuses the same way; both keep their
//! instances in a resident buffer (`upload_resident`).
//!
//! **Cache** (D11). The instance data is rebuilt only when `(revision, viewport,
//! scale_factor, cell, atlas epoch, atlas generation)` changes, and each rebuild calls
//! [`FileViewHandle::record_upload`] once. Any other visible frame re-submits the resident
//! buffers and writes none — the window redraws at 60 fps while visible (architecture C6),
//! so that is the frame that matters. A hidden model returns before any GPU call.

use crate::file_view_model::{FileViewHandle, FileViewModel, Tint, ViewTheme};
use crate::overview_theme::to_linear;
use crate::sidebar_row::{SidebarTextPipeline, TextAtlas, TextInstance};
use crate::sidebar_shapes::{Fill, SidebarShape, SidebarShapePipeline};
use crate::tab_bar::{char_cols, truncate_cols};
use crate::{DrawLayer, FrameCtx};

/// Above the overview (110), which is above the ai-monitor panel (100) (D1).
pub const FILE_VIEW_Z: i32 = 120;
const _: () = assert!(FILE_VIEW_Z > crate::overview_panel::OVERVIEW_PANEL_Z);

/// Baseline as a share of the cell height — the grid's own rule (`build_glyph_instances`),
/// so the viewer's text sits where the terminal's would.
const ASCENT_RATIO: f32 = 0.8;

/// How far the header and search-bar bands are blended from the background toward the
/// foreground: enough to set row 0 and the bar apart, too little to read as a tint.
const BAND_MIX: f32 = 0.08;

/// Columns left blank before the header and the search bar's text, and after its counter.
const PAD: u16 = 1;

/// The search bar's label, drawn before the query in the gutter colour (D5).
const FIND_LABEL: &str = "Find: ";

/// The least gap, in columns, between the search bar's query and its counter.
const COUNTER_GAP: u16 = 2;

/// `a` blended toward `b` by `t` (`0.0` = `a`), per sRGB channel.
fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let ch = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    [ch(a[0], b[0]), ch(a[1], b[1]), ch(a[2], b[2])]
}

/// An opaque sRGB colour as the linear RGBA the pipelines take.
fn lin(c: [u8; 3]) -> [f32; 4] {
    to_linear([
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
        1.0,
    ])
}

/// Display width of `s` in columns, by the grid's rule (`char_cols`).
fn width_cols(s: &str) -> usize {
    s.chars().map(char_cols).sum()
}

/// The **suffix** of `s` that fits in `max_cols` — the search bar shows the end of a long
/// query, where typing happens. A wide char is taken only whole.
fn tail_cols(s: &str, max_cols: usize) -> String {
    let mut used = 0usize;
    let mut start = s.len();
    for (i, c) in s.char_indices().rev() {
        let w = char_cols(c);
        if used + w > max_cols {
            break;
        }
        used += w;
        start = i;
    }
    s[start..].to_string()
}

/// The tint's colour (D11): each kind its own, so a test can tell them apart in a frame.
fn tint_color(theme: &ViewTheme, tint: Tint) -> [u8; 3] {
    match tint {
        Tint::Selection => theme.selection,
        Tint::Match => theme.find_match,
        Tint::CurrentMatch => theme.current_match,
        Tint::TargetLine => theme.target_line,
    }
}

/// Paint order among overlapping tints, lowest first: the target line is the weakest
/// mark, the current match outranks a match, and the selection — what the user is doing
/// now — is on top.
fn tint_rank(tint: Tint) -> u8 {
    match tint {
        Tint::TargetLine => 0,
        Tint::Match => 1,
        Tint::CurrentMatch => 2,
        Tint::Selection => 3,
    }
}

/// An opaque rectangle, physical px `[x, y, w, h]`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Quad {
    rect: [f32; 4],
    color: [u8; 3],
}

/// One run of text starting at a cell.
#[derive(Clone, Debug, PartialEq)]
struct Text {
    col: u16,
    row: u16,
    text: String,
    color: [u8; 3],
}

/// What a frame draws, before any glyph is resolved: pure, so the layout is unit testable
/// without a GPU.
#[derive(Debug, Default, PartialEq)]
struct Plan {
    quads: Vec<Quad>,
    texts: Vec<Text>,
}

/// `(cols, rows)` of the viewer's grid: the whole viewport in cells (D5), at least 1×1.
fn grid_dims(viewport: [f32; 2], cell: [f32; 2]) -> (u16, u16) {
    let fit = |len: f32, step: f32| ((len / step).floor() as u32).clamp(1, u16::MAX as u32) as u16;
    (fit(viewport[0], cell[0]), fit(viewport[1], cell[1]))
}

impl Plan {
    fn quad(&mut self, col: u16, row: u16, n: u16, cell: [f32; 2], color: [u8; 3]) {
        let [cw, ch] = cell;
        self.quads.push(Quad {
            rect: [col as f32 * cw, row as f32 * ch, n as f32 * cw, ch],
            color,
        });
    }

    /// `text` at `(col, row)`, cut to the columns left before `cols`. Blank text is
    /// dropped: it would only cost glyph lookups that draw nothing.
    fn text(&mut self, col: u16, row: u16, text: &str, color: [u8; 3], cols: u16) {
        let room = cols.saturating_sub(col) as usize;
        let text = truncate_cols(text, room);
        if text.trim().is_empty() {
            return;
        }
        self.texts.push(Text {
            col,
            row,
            text,
            color,
        });
    }
}

/// Lay the model out on the viewer's grid (D5, D9, D11).
fn plan(model: &FileViewModel, viewport: [f32; 2], cell: [f32; 2]) -> Plan {
    let (cols, rows) = grid_dims(viewport, cell);
    let theme = &model.theme;
    let band = mix(theme.background, theme.foreground, BAND_MIX);
    let mut p = Plan::default();

    // 1. The opaque backdrop, then the header band and the search bar's band.
    p.quads.push(Quad {
        rect: [0.0, 0.0, viewport[0], viewport[1]],
        color: theme.background,
    });
    p.quad(0, 0, cols, cell, band);
    let bar_row = match model.search_bar {
        Some(_) if rows >= 2 => Some(rows - 1),
        _ => None,
    };
    if let Some(row) = bar_row {
        p.quad(0, row, cols, cell, band);
    }
    // The text rows are those between the header and the bar.
    let text_end = bar_row.unwrap_or(rows);

    // 5. The header (row 0): the app has already shortened and truncated it.
    p.text(PAD, 0, &model.header, theme.foreground, cols);

    if let Some(message) = &model.message {
        // 7. A centred message instead of rows, with no gutter (D9).
        let w = (width_cols(message).min(cols as usize)) as u16;
        let row = (rows / 2).clamp(1.min(rows - 1), text_end.saturating_sub(1).max(1));
        p.text((cols - w) / 2, row, message, theme.foreground, cols);
    } else {
        let gutter = model.gutter_width();
        for (i, r) in model.rows.iter().enumerate() {
            let Some(row) = u16::try_from(i + 1).ok().filter(|row| *row < text_end) else {
                break;
            };
            // 2. Tints, weakest first, in the text's columns.
            let mut tints = r.tints.clone();
            tints.sort_by_key(|t| tint_rank(t.2));
            for (start, end, tint) in tints {
                let x0 = gutter.saturating_add(start).min(cols);
                let x1 = gutter.saturating_add(end).min(cols);
                if x1 > x0 {
                    p.quad(x0, row, x1 - x0, cell, tint_color(theme, tint));
                }
            }
            // 3. The line number, right-aligned with one blank column before the text.
            if let Some(n) = r.gutter {
                let digits = n.to_string();
                let col = gutter.saturating_sub(1).saturating_sub(digits.len() as u16);
                p.text(col, row, &digits, theme.gutter, gutter.min(cols));
            }
            // 4. The runs, one column per narrow char (tabs are already spaces).
            let mut col = gutter as usize;
            for (run, color) in &r.runs {
                if col >= cols as usize {
                    break;
                }
                p.text(col as u16, row, run, *color, cols);
                col += width_cols(run);
            }
        }
    }

    // 6. The search bar: `Find: ` query preedit … counter, the counter right-aligned.
    if let (Some(bar), Some(row)) = (&model.search_bar, bar_row) {
        let counter_w = width_cols(&bar.counter) as u16;
        let counter_col = cols.saturating_sub(PAD + counter_w);
        let left_end = if bar.counter.is_empty() {
            cols
        } else {
            counter_col.saturating_sub(COUNTER_GAP)
        };
        p.text(PAD, row, FIND_LABEL, theme.gutter, left_end);
        let query_col = PAD + FIND_LABEL.len() as u16;
        let room = left_end.saturating_sub(query_col) as usize;
        // Keep the end of what is typed in view: the preedit first, then the query's tail.
        let preedit = tail_cols(&bar.preedit, room);
        let preedit_w = width_cols(&preedit);
        let query = tail_cols(&bar.query, room - preedit_w);
        p.text(query_col, row, &query, theme.foreground, left_end);
        let preedit_col = query_col + width_cols(&query) as u16;
        p.text(
            preedit_col,
            row,
            &preedit,
            mix(theme.foreground, band, 0.5),
            left_end,
        );
        if counter_col >= query_col {
            p.text(counter_col, row, &bar.counter, theme.foreground, cols);
        }
    }
    p
}

/// What the instance data was last built for (D11). `format` is not part of it: a format
/// change rebuilds the pipelines, which must then be handed the same data again (`uploaded`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct CacheKey {
    revision: u64,
    viewport: [f32; 2],
    scale_factor: f64,
    cell: [f32; 2],
    atlas_epoch: u64,
    atlas_generation: u64,
}

/// The draw layer.
pub struct FileViewLayer {
    handle: FileViewHandle,
    key: Option<CacheKey>,
    shapes: Vec<SidebarShape>,
    text: Vec<TextInstance>,
    shape_pipe: Option<SidebarShapePipeline>,
    text_pipe: Option<SidebarTextPipeline>,
    /// The target format the resident buffers were last written for.
    uploaded: Option<wgpu::TextureFormat>,
}

impl FileViewLayer {
    pub fn new(handle: FileViewHandle) -> FileViewLayer {
        FileViewLayer {
            handle,
            key: None,
            shapes: Vec::new(),
            text: Vec::new(),
            shape_pipe: None,
            text_pipe: None,
            uploaded: None,
        }
    }

    /// Resolve every text's glyphs against the grid atlas, twice at most: an eviction
    /// mid-pass repacks the texture under UVs already resolved this pass (D17). Returns
    /// whether the atlas held still through the last pass.
    fn resolve_text(&mut self, ctx: &mut FrameCtx<'_>, texts: &[Text]) -> bool {
        let [cw, ch] = ctx.cell;
        for _ in 0..2 {
            self.text.clear();
            let before = ctx.atlas.generation();
            for t in texts {
                let x = t.col as f32 * cw;
                let baseline = t.row as f32 * ch + ch * ASCENT_RATIO;
                let color = lin(t.color);
                let out = &mut self.text;
                crate::tab_bar::layout_line_in(
                    ctx.atlas,
                    ctx.queue,
                    &t.text,
                    x,
                    cw,
                    false,
                    |pen, e| {
                        if e.px_w > 0.0 && e.px_h > 0.0 {
                            out.push(TextInstance {
                                rect: [pen + e.left, baseline - e.top, e.px_w, e.px_h],
                                uv0: e.uv0,
                                uv1: e.uv1,
                                color,
                            });
                        }
                    },
                );
            }
            if ctx.atlas.generation() == before {
                return true;
            }
        }
        false
    }
}

impl DrawLayer for FileViewLayer {
    fn z_order(&self) -> i32 {
        FILE_VIEW_Z
    }

    fn record(&mut self, ctx: &mut FrameCtx<'_>) {
        // Both early-outs precede any GPU work: a hidden viewer touches nothing.
        let Some((visible, revision)) = self.handle.with_model(|m| (m.visible, m.revision)) else {
            return;
        };
        if !visible {
            return;
        }
        let [vw, vh] = ctx.viewport;
        let [cw, ch] = ctx.cell;
        if !(vw > 0.0 && vh > 0.0 && cw > 0.0 && ch > 0.0) {
            return;
        }

        let key = CacheKey {
            revision,
            viewport: ctx.viewport,
            scale_factor: ctx.scale_factor,
            cell: ctx.cell,
            atlas_epoch: ctx.atlas.epoch(),
            atlas_generation: ctx.atlas.generation(),
        };
        let stale = self.key != Some(key);
        if stale {
            let Some(p) = self.handle.with_model(|m| plan(m, ctx.viewport, ctx.cell)) else {
                return;
            };
            self.shapes = p
                .quads
                .iter()
                .filter_map(|q| {
                    SidebarShape::rounded_box(q.rect, 0.0, 0.0, Fill::solid(lin(q.color)), [0.0; 4])
                })
                .collect();
            let settled = self.resolve_text(ctx, &p.texts);
            // Key on the atlas as the resolve left it. If it was still evicting, key on
            // nothing, so the next frame resolves again against a texture that held still.
            self.key = settled.then_some(CacheKey {
                atlas_generation: ctx.atlas.generation(),
                ..key
            });
            self.handle.record_upload();
        }

        let full = stale || self.uploaded != Some(ctx.format);
        {
            let sp = SidebarShapePipeline::ensure(&mut self.shape_pipe, ctx);
            if full {
                sp.draw(ctx, &self.shapes);
            } else {
                sp.redraw(ctx, self.shapes.len() as u32);
            }
        }
        if !self.text.is_empty() || self.text_pipe.is_some() {
            let tp = SidebarTextPipeline::ensure(&mut self.text_pipe, ctx);
            if full {
                tp.draw(ctx, TextAtlas::Grid, &self.text);
            } else {
                tp.redraw(ctx, self.text.len() as u32);
            }
        }
        self.uploaded = Some(ctx.format);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_view_model::{SearchBar, ViewRow};

    const CELL: [f32; 2] = [10.0, 20.0];
    /// 40 × 10 cells.
    const VIEWPORT: [f32; 2] = [400.0, 200.0];

    fn theme() -> ViewTheme {
        ViewTheme {
            background: [0x2b, 0x30, 0x3b],
            foreground: [0xc0, 0xc5, 0xce],
            gutter: [0x76, 0x7b, 0x84],
            selection: [0x4f, 0x5b, 0x66],
            find_match: [0xa0, 0x70, 0x30],
            current_match: [0xd0, 0x9b, 0x7f],
            target_line: [0x3a, 0x40, 0x4c],
        }
    }

    fn model(rows: Vec<ViewRow>) -> FileViewModel {
        FileViewModel {
            visible: true,
            header: "~/a.rs".into(),
            rows,
            theme: theme(),
            ..FileViewModel::default()
        }
    }

    fn row(n: Option<u32>, runs: &[(&str, [u8; 3])]) -> ViewRow {
        ViewRow {
            gutter: n,
            runs: runs.iter().map(|(s, c)| (s.to_string(), *c)).collect(),
            tints: Vec::new(),
        }
    }

    fn texts_on(p: &Plan, row: u16) -> Vec<(u16, &str)> {
        p.texts
            .iter()
            .filter(|t| t.row == row)
            .map(|t| (t.col, t.text.as_str()))
            .collect()
    }

    #[test]
    fn r12_2_the_viewer_layer_is_at_z_120() {
        let layer = FileViewLayer::new(FileViewHandle::new());
        assert_eq!(layer.z_order(), 120);
    }

    #[test]
    fn the_grid_is_the_whole_viewport_in_cells() {
        assert_eq!(grid_dims(VIEWPORT, CELL), (40, 10));
        assert_eq!(grid_dims([409.0, 219.0], CELL), (40, 10));
        assert_eq!(grid_dims([1.0, 1.0], CELL), (1, 1));
    }

    #[test]
    fn the_backdrop_covers_the_viewport_and_comes_first() {
        let p = plan(&model(Vec::new()), VIEWPORT, CELL);
        assert_eq!(
            p.quads[0],
            Quad {
                rect: [0.0, 0.0, 400.0, 200.0],
                color: theme().background
            }
        );
        // The header band is row 0, full width, and differs from the backdrop.
        assert_eq!(p.quads[1].rect, [0.0, 0.0, 400.0, 20.0]);
        assert_ne!(p.quads[1].color, theme().background);
        assert_eq!(p.quads.len(), 2, "no bar, no tints");
    }

    #[test]
    fn rows_start_below_the_header_with_right_aligned_digits_then_text() {
        let m = FileViewModel {
            gutter_cols: 5, // a 3-digit file showing only lines 9 and 10
            ..model(vec![
                row(Some(9), &[("fn", [1, 2, 3]), (" a()", [4, 5, 6])]),
                row(None, &[("x", [7, 8, 9])]),
                row(Some(10), &[]),
            ])
        };
        let p = plan(&m, VIEWPORT, CELL);
        assert_eq!(texts_on(&p, 0), vec![(PAD, "~/a.rs")]);
        // Digits end in column gutter-2, leaving one blank column before the text.
        assert_eq!(texts_on(&p, 1), vec![(3, "9"), (5, "fn"), (7, " a()")]);
        // A continuation row has a blank gutter.
        assert_eq!(texts_on(&p, 2), vec![(5, "x")]);
        assert_eq!(texts_on(&p, 3), vec![(2, "10")]);
        let fn_run = p.texts.iter().find(|t| t.text == "fn").expect("fn run");
        assert_eq!(fn_run.color, [1, 2, 3]);
        let nine = p.texts.iter().find(|t| t.text == "9").expect("gutter");
        assert_eq!(nine.color, theme().gutter);
    }

    #[test]
    fn wide_chars_advance_two_columns_and_text_is_cut_at_the_window_edge() {
        let long = "y".repeat(100);
        let m = model(vec![row(Some(1), &[("한", [1, 1, 1]), (&long, [2, 2, 2])])]);
        let p = plan(&m, VIEWPORT, CELL);
        // gutter = digits(1) + 2 = 3; `한` takes columns 3-4, so the next run starts at 5.
        let row1 = texts_on(&p, 1);
        assert_eq!(row1[1], (3, "한"));
        assert_eq!(row1[2].0, 5);
        assert_eq!(width_cols(row1[2].1), 35, "cut at column 40");
    }

    #[test]
    fn rows_past_the_text_area_are_not_drawn() {
        let m = FileViewModel {
            search_bar: Some(SearchBar::default()),
            ..model(
                (1..=20)
                    .map(|n| row(Some(n), &[("z", [1, 1, 1])]))
                    .collect(),
            )
        };
        let p = plan(&m, VIEWPORT, CELL);
        // Rows 1..=8 hold text; row 9 is the bar.
        assert!(p.texts.iter().filter(|t| t.text == "z").all(|t| t.row <= 8));
        assert_eq!(p.texts.iter().filter(|t| t.text == "z").count(), 8);
    }

    #[test]
    fn tints_are_cell_rects_in_text_columns_weakest_first() {
        let mut r = row(Some(1), &[("abcdef", [1, 1, 1])]);
        r.tints = vec![
            (2, 4, Tint::Selection),
            (0, 6, Tint::TargetLine),
            (2, 4, Tint::CurrentMatch),
            (100, 200, Tint::Match), // off the right edge: dropped
            (5, 5, Tint::Match),     // empty: dropped
        ];
        let p = plan(&model(vec![r]), VIEWPORT, CELL);
        let tints: Vec<&Quad> = p.quads[2..].iter().collect();
        let t = theme();
        assert_eq!(
            tints,
            vec![
                &Quad {
                    rect: [30.0, 20.0, 60.0, 20.0],
                    color: t.target_line
                },
                &Quad {
                    rect: [50.0, 20.0, 20.0, 20.0],
                    color: t.current_match
                },
                &Quad {
                    rect: [50.0, 20.0, 20.0, 20.0],
                    color: t.selection
                },
            ]
        );
    }

    #[test]
    fn every_tint_kind_has_its_own_colour() {
        let t = theme();
        let all = [
            Tint::Selection,
            Tint::Match,
            Tint::CurrentMatch,
            Tint::TargetLine,
        ];
        assert_eq!(
            all.map(|k| tint_color(&t, k)),
            [t.selection, t.find_match, t.current_match, t.target_line]
        );
        assert_eq!(all.map(tint_rank), [3, 1, 2, 0]);
    }

    #[test]
    fn a_message_is_centred_with_no_gutter_and_no_rows() {
        let m = FileViewModel {
            message: Some("File not found: x".into()),
            ..model(vec![row(Some(1), &[("hidden", [1, 1, 1])])])
        };
        let p = plan(&m, VIEWPORT, CELL);
        // 17 columns in 40: column (40 - 17) / 2 = 11, on row 10 / 2 = 5.
        let body: Vec<_> = p.texts.iter().filter(|t| t.row != 0).collect();
        assert_eq!(body.len(), 1);
        assert_eq!((body[0].col, body[0].row), (11, 5));
        assert_eq!(body[0].text, "File not found: x");
        assert_eq!(p.quads.len(), 2, "no tints under a message");
    }

    #[test]
    fn a_message_in_a_two_row_window_stays_off_the_header() {
        let m = FileViewModel {
            message: Some("m".into()),
            ..model(Vec::new())
        };
        let p = plan(&m, [400.0, 40.0], CELL);
        assert_eq!(texts_on(&p, 1), vec![(19, "m")]);
    }

    #[test]
    fn the_search_bar_is_query_then_preedit_then_a_right_aligned_counter() {
        let m = FileViewModel {
            search_bar: Some(SearchBar {
                query: "fo".into(),
                preedit: "한".into(),
                counter: "2/7".into(),
                replace_on_type: false,
            }),
            ..model(Vec::new())
        };
        let p = plan(&m, VIEWPORT, CELL);
        let t = theme();
        // Row 9 carries a band like the header's.
        assert_eq!(p.quads[2].rect, [0.0, 180.0, 400.0, 20.0]);
        assert_eq!(
            texts_on(&p, 9),
            vec![(1, FIND_LABEL), (7, "fo"), (9, "한"), (36, "2/7")]
        );
        let color = |s: &str| p.texts.iter().find(|x| x.text == s).map(|x| x.color);
        assert_eq!(color("fo"), Some(t.foreground));
        assert_eq!(color(FIND_LABEL), Some(t.gutter));
        // The preedit is the foreground at 50% over the bar's band.
        let band = mix(t.background, t.foreground, BAND_MIX);
        assert_eq!(color("한"), Some(mix(t.foreground, band, 0.5)));
        assert_ne!(color("한"), Some(t.foreground));
    }

    #[test]
    fn a_long_query_shows_its_end() {
        let m = FileViewModel {
            search_bar: Some(SearchBar {
                query: format!("{}END", "q".repeat(60)),
                counter: "no matches".into(),
                ..SearchBar::default()
            }),
            ..model(Vec::new())
        };
        let p = plan(&m, VIEWPORT, CELL);
        let bar = texts_on(&p, 9);
        // left_end = 40 - 1 - 10 - 2 = 27; the query starts at 7, so 20 columns of it.
        assert_eq!(bar[1].0, 7);
        assert!(bar[1].1.ends_with("END"));
        assert_eq!(width_cols(bar[1].1), 20);
        assert_eq!(bar[2], (29, "no matches"));
    }

    #[test]
    fn tail_cols_keeps_the_suffix_and_never_splits_a_wide_char() {
        assert_eq!(tail_cols("abcdef", 3), "def");
        assert_eq!(tail_cols("ab", 9), "ab");
        assert_eq!(tail_cols("a한글", 3), "글");
        assert_eq!(tail_cols("a한글", 4), "한글");
        assert_eq!(tail_cols("abc", 0), "");
    }

    #[test]
    fn mix_blends_per_channel() {
        assert_eq!(mix([0, 100, 200], [100, 100, 0], 0.5), [50, 100, 100]);
        assert_eq!(mix([10, 20, 30], [200, 200, 200], 0.0), [10, 20, 30]);
        assert_eq!(mix([10, 20, 30], [200, 200, 200], 1.0), [200, 200, 200]);
    }
}
