//! The file-tree dock (`file-tree-browser` R2): a panel docked right of the sidebar, in the
//! band [`crate::Renderer::left_dock`] reserves, drawing one folder's tree.
//!
//! Three parts, the overview's split:
//! - [`DockModel`] is plain data the app publishes through a [`DockHandle`]: the rows on
//!   screen, already scrolled, and what the panel says around them.
//! - [`layout`] is the geometry, a pure function of the band. The app hit-tests presses
//!   with it and sizes its scroll by [`DockLayout::rows`], and the layer draws with it, so
//!   the two cannot disagree about where a row is.
//! - [`FileDockLayer`] draws the model with shapes and one text atlas of its own.
//!
//! Look, after the mock: an icon strip at the top (the files tab, the close button), the
//! root folder as a title row, then one row per entry with a fold chevron, a folder or file
//! icon and the name, a rounded highlight on the selected row, and a scrollbar when the
//! rows do not fit.

use std::cell::RefCell;
use std::rc::Rc;

use crate::atlas::Atlas;
use crate::sidebar_icons::{push_icon, Icon};
use crate::sidebar_row::{SidebarTextPipeline, TextAtlas, TextInstance};
use crate::sidebar_shapes::{Fill, SidebarShape, SidebarShapePipeline};
use crate::sidebar_text::{column_px, line_px};
use crate::sidebar_theme::linear;
use crate::tab_bar::char_cols;
use crate::{DrawLayer, FrameCtx};

/// Above the sidebar chrome (30), below the ai-monitor (100), the overview (110) and the
/// file viewer (120): the dock is a band, and everything that covers the window covers it.
pub const FILE_DOCK_Z: i32 = 40;
const _: () = assert!(FILE_DOCK_Z > crate::sidebar_header::SIDEBAR_CHROME_Z);
const _: () = assert!(FILE_DOCK_Z < crate::monitor_panel::MONITOR_PANEL_Z);

// ---------------------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------------------

/// What a row shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DockRowKind {
    /// A folder, open or closed.
    Folder { open: bool },
    /// A regular file.
    #[default]
    File,
    /// A device, socket or broken link: drawn as a file, dimmed.
    Other,
    /// A folder's status line (`Loading…`, `(empty)`, a read error): no icon, muted.
    Status,
}

/// One row on screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DockRow {
    /// 0 for the root's own entries.
    pub depth: u16,
    pub kind: DockRowKind,
    pub name: String,
    /// Drawn muted after the name: a link's ` → target`, ` (broken)`.
    pub suffix: String,
    /// A hidden entry: drawn muted.
    pub dim: bool,
    pub selected: bool,
}

/// The whole panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DockModel {
    pub visible: bool,
    /// Whether the dock owns the keyboard: the selection is drawn brighter.
    pub focused: bool,
    /// The root folder's name, on the title row. Empty before the tree arrives.
    pub root: String,
    /// Drawn muted after the root: `listing stopped` once the worker has died.
    pub note: String,
    /// The rows on screen, top first.
    pub rows: Vec<DockRow>,
    /// Centred in the list area instead of rows: `Loading…`, or why there is no tree.
    pub message: Option<String>,
    /// `(first row shown, rows in all)`, for the scrollbar.
    pub scroll: (usize, usize),
    /// Bumped by the app on every change; the layer rebuilds on it.
    pub revision: u64,
}

#[derive(Default)]
struct Shared {
    model: DockModel,
    uploads: u64,
}

/// What the app and the layer share. Cheap to clone.
#[derive(Clone, Default)]
pub struct DockHandle {
    inner: Rc<RefCell<Shared>>,
}

impl DockHandle {
    pub fn new() -> DockHandle {
        DockHandle::default()
    }

    /// Replace the model. The app bumps [`DockModel::revision`] on every change.
    pub fn set(&self, model: DockModel) {
        self.inner.borrow_mut().model = model;
    }

    pub fn model(&self) -> DockModel {
        self.inner.borrow().model.clone()
    }

    /// How many times the layer wrote its buffers. An unchanged frame does not advance it.
    pub fn upload_count(&self) -> u64 {
        self.inner.borrow().uploads
    }

    fn record_upload(&self) {
        if let Ok(mut s) = self.inner.try_borrow_mut() {
            s.uploads += 1;
        }
    }

    fn with_model<R>(&self, f: impl FnOnce(&DockModel) -> R) -> Option<R> {
        self.inner.try_borrow().ok().map(|s| f(&s.model))
    }
}

// ---------------------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------------------

/// The dock's band, physical px.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DockGeom {
    /// Left edge: the sidebar's right edge.
    pub x: f32,
    pub w: f32,
    pub h: f32,
    pub scale: f32,
}

/// `[x, y, w, h]`, physical px.
pub type Rect = [f32; 4];

fn contains(r: Rect, p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

// Logical px, after the mock.
const STRIP_H: f32 = 48.0;
const BUTTON: f32 = 32.0;
const PAD_X: f32 = 12.0;
const ROW_H: f32 = 30.0;
const INDENT: f32 = 20.0;
const CONTENT_X: f32 = 18.0;
const CHEVRON: f32 = 16.0;
const ICON: f32 = 18.0;
const ICON_X: f32 = 22.0;
const TEXT_X: f32 = 48.0;
const SCROLLBAR_W: f32 = 5.0;
const HIGHLIGHT_R: f32 = 6.0;
const TEXT_PX: f32 = 14.0;

/// Where everything is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DockLayout {
    pub band: Rect,
    /// The files tab: the strip's one tab, always active.
    pub files_tab: Rect,
    pub close: Rect,
    /// The root folder's row.
    pub title: Rect,
    /// The first entry row's top.
    pub list_top: f32,
    pub row_h: f32,
    /// How many entry rows fit.
    pub rows: usize,
    pub scale: f32,
}

/// What a point in the band is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockHit {
    Close,
    /// Entry row `i` on screen, counted from the first row shown.
    Row(usize),
    /// Anywhere else in the band.
    Panel,
}

/// The dock's geometry for a band.
pub fn layout(g: DockGeom) -> DockLayout {
    let s = g.scale.max(0.1);
    let band = [g.x, 0.0, g.w.max(0.0), g.h.max(0.0)];
    let button = BUTTON * s;
    let top = (STRIP_H * s - button) / 2.0;
    let files_tab = [g.x + PAD_X * s, top, button, button];
    let close = [g.x + g.w - PAD_X * s - button, top, button, button];
    let row_h = ROW_H * s;
    let title = [
        g.x + PAD_X * s,
        STRIP_H * s,
        (g.w - 2.0 * PAD_X * s).max(0.0),
        row_h,
    ];
    let list_top = title[1] + row_h;
    let rows = ((g.h - list_top - PAD_X * s) / row_h).floor().max(0.0) as usize;
    DockLayout {
        band,
        files_tab,
        close,
        title,
        list_top,
        row_h,
        rows,
        scale: s,
    }
}

impl DockLayout {
    /// What `p` is over, or `None` outside the band.
    pub fn hit(&self, p: [f32; 2]) -> Option<DockHit> {
        if !contains(self.band, p) {
            return None;
        }
        if contains(self.close, p) {
            return Some(DockHit::Close);
        }
        // `row_h` is positive: `layout` floors the scale at 0.1.
        if p[1] >= self.list_top {
            let i = ((p[1] - self.list_top) / self.row_h) as usize;
            if i < self.rows {
                return Some(DockHit::Row(i));
            }
        }
        Some(DockHit::Panel)
    }

    /// Row `i`'s box, the highlight's: inset from the band, short of the scrollbar.
    pub fn row(&self, i: usize) -> Rect {
        let s = self.scale;
        [
            self.title[0],
            self.list_top + i as f32 * self.row_h,
            self.title[2] - SCROLLBAR_W * s,
            self.row_h,
        ]
    }
}

// ---------------------------------------------------------------------------------------
// Plan: the model laid out as shapes and text, without a GPU
// ---------------------------------------------------------------------------------------

/// The dock's colours, packed `0xRRGGBB`, after the mock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockTheme {
    pub background: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub icon: u32,
    pub title_bg: u32,
    pub selected_bg: u32,
    pub selected_bg_blurred: u32,
    pub tab_bg: u32,
    pub scrollbar: u32,
}

pub const DOCK_THEME: DockTheme = DockTheme {
    background: 0x262421,
    border: 0x36322c,
    text: 0xe8e2d2,
    muted: 0x8f887a,
    icon: 0xb3aa98,
    title_bg: 0x302d29,
    selected_bg: 0x4a463f,
    selected_bg_blurred: 0x38352f,
    tab_bg: 0x3a3732,
    scrollbar: 0x55514a,
};

/// One run of text: its left edge, its baseline row's top, colour and string.
#[derive(Clone, Debug, PartialEq)]
pub struct DockText {
    pub x: f32,
    /// The top of the line box the text is centred in.
    pub y: f32,
    pub h: f32,
    pub color: u32,
    pub text: String,
}

/// What one frame draws.
#[derive(Default)]
pub struct DockPlan {
    pub shapes: Vec<SidebarShape>,
    pub texts: Vec<DockText>,
    /// The selected row's highlight colour, when one is drawn — a test's handle on focus.
    pub highlight: Option<(Rect, u32)>,
    /// The scrollbar thumb, when the rows do not fit.
    pub thumb: Option<Rect>,
}

/// The longest prefix of `s` that fits `max` columns, with `…` when cut.
fn fit(s: &str, max: usize) -> String {
    let total: usize = s.chars().map(char_cols).sum();
    if total <= max {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let w = char_cols(c);
        if used + w + 1 > max {
            break;
        }
        used += w;
        out.push(c);
    }
    out.push('…');
    out
}

fn solid(rect: Rect, radius: f32, color: u32) -> Option<SidebarShape> {
    SidebarShape::rounded_box(rect, radius, 0.0, Fill::solid(linear(color, 1.0)), [0.0; 4])
}

/// Lay the model out. `col` is one text column's width, physical px.
pub fn plan(m: &DockModel, l: &DockLayout, col: f32, theme: &DockTheme) -> DockPlan {
    let mut p = DockPlan::default();
    let s = l.scale;
    let [bx, _, bw, bh] = l.band;
    p.shapes.extend(solid(l.band, 0.0, theme.background));
    p.shapes.extend(solid(
        [bx + bw - s.max(1.0), 0.0, s.max(1.0), bh],
        0.0,
        theme.border,
    ));
    // The strip.
    p.shapes
        .extend(solid(l.files_tab, HIGHLIGHT_R * s, theme.tab_bg));
    let icon = ICON * s;
    let inset = (BUTTON * s - icon) / 2.0;
    push_icon(
        &mut p.shapes,
        Icon::Files,
        l.files_tab[0] + inset,
        l.files_tab[1] + inset,
        icon,
        theme.text,
    );
    push_icon(
        &mut p.shapes,
        Icon::Cross,
        l.close[0] + inset,
        l.close[1] + inset,
        icon,
        theme.icon,
    );

    let text_cols = |x: f32, right: f32| ((right - x) / col.max(1.0)).floor().max(0.0) as usize;
    let right = l.title[0] + l.title[2] - SCROLLBAR_W * s;
    let line = |rect: Rect, depth: f32, kind: Option<DockRowKind>, out: &mut DockPlan| -> f32 {
        let x = rect[0] + (CONTENT_X - PAD_X + depth * INDENT) * s;
        let mid = rect[1] + (rect[3] - icon) / 2.0;
        let chevron = CHEVRON * s;
        match kind {
            Some(DockRowKind::Folder { open }) => {
                let c = if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                push_icon(
                    &mut out.shapes,
                    c,
                    x,
                    rect[1] + (rect[3] - chevron) / 2.0,
                    chevron,
                    theme.icon,
                );
                push_icon(
                    &mut out.shapes,
                    Icon::Folder,
                    x + ICON_X * s,
                    mid,
                    icon,
                    theme.icon,
                );
            }
            Some(DockRowKind::File) | Some(DockRowKind::Other) => {
                push_icon(
                    &mut out.shapes,
                    Icon::Document,
                    x + ICON_X * s,
                    mid,
                    icon,
                    theme.icon,
                );
            }
            Some(DockRowKind::Status) | None => {}
        }
        match kind {
            Some(DockRowKind::Status) => x + ICON_X * s,
            _ => x + TEXT_X * s,
        }
    };

    // The title row: the root, open.
    if !m.root.is_empty() {
        p.shapes
            .extend(solid(l.title, HIGHLIGHT_R * s, theme.title_bg));
        let x = line(
            l.title,
            0.0,
            Some(DockRowKind::Folder { open: true }),
            &mut p,
        );
        let name = fit(&m.root, text_cols(x, right));
        let used: usize = name.chars().map(char_cols).sum();
        p.texts.push(DockText {
            x,
            y: l.title[1],
            h: l.row_h,
            color: theme.text,
            text: name,
        });
        if !m.note.is_empty() {
            let nx = x + (used + 1) as f32 * col;
            let note = fit(&m.note, text_cols(nx, right));
            if !note.is_empty() {
                p.texts.push(DockText {
                    x: nx,
                    y: l.title[1],
                    h: l.row_h,
                    color: theme.muted,
                    text: note,
                });
            }
        }
    }

    if let Some(message) = &m.message {
        let cols = text_cols(bx, bx + bw).saturating_sub(2);
        let text = fit(message, cols);
        let w: usize = text.chars().map(char_cols).sum();
        let x = bx + (bw - w as f32 * col) / 2.0;
        let y = l.list_top + (bh - l.list_top - l.row_h) / 3.0;
        p.texts.push(DockText {
            x,
            y,
            h: l.row_h,
            color: theme.muted,
            text,
        });
        return p;
    }

    for (i, row) in m.rows.iter().take(l.rows).enumerate() {
        let rect = l.row(i);
        if row.selected {
            let color = match m.focused {
                true => theme.selected_bg,
                false => theme.selected_bg_blurred,
            };
            p.shapes.extend(solid(rect, HIGHLIGHT_R * s, color));
            p.highlight = Some((rect, color));
        }
        let x = line(rect, 1.0 + f32::from(row.depth), Some(row.kind), &mut p);
        let color = match row.kind {
            DockRowKind::Status | DockRowKind::Other => theme.muted,
            _ if row.dim => theme.muted,
            _ => theme.text,
        };
        let name = fit(&row.name, text_cols(x, right));
        let used: usize = name.chars().map(char_cols).sum();
        p.texts.push(DockText {
            x,
            y: rect[1],
            h: rect[3],
            color,
            text: name,
        });
        if !row.suffix.is_empty() {
            let sx = x + used as f32 * col;
            let suffix = fit(&row.suffix, text_cols(sx, right));
            if !suffix.is_empty() {
                p.texts.push(DockText {
                    x: sx,
                    y: rect[1],
                    h: rect[3],
                    color: theme.muted,
                    text: suffix,
                });
            }
        }
    }

    // The scrollbar, when the rows do not fit.
    let (first, total) = m.scroll;
    if total > l.rows && l.rows > 0 {
        let track_top = l.list_top;
        let track_h = l.rows as f32 * l.row_h;
        let h = (track_h * l.rows as f32 / total as f32).max(2.0 * l.row_h.min(track_h / 2.0));
        let max_first = total - l.rows;
        let y = track_top + (track_h - h) * first.min(max_first) as f32 / max_first as f32;
        let w = SCROLLBAR_W * s;
        let thumb = [right + (w - w * 0.8) / 2.0, y, w * 0.8, h];
        // Fully round: `rounded_box` clamps any radius to half the narrow side.
        p.shapes.extend(solid(thumb, thumb[2], theme.scrollbar));
        p.thumb = Some(thumb);
    }
    p
}

// ---------------------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
struct CacheKey {
    revision: u64,
    geom: DockGeom,
    atlas: Option<(u64, u64)>,
    grid: (u64, u64),
}

/// The draw layer.
pub struct FileDockLayer {
    handle: DockHandle,
    atlas: Option<Atlas>,
    /// What the atlas was built for: the scale and whether the build was tried.
    built: Option<f64>,
    key: Option<CacheKey>,
    shapes: Vec<SidebarShape>,
    text: Vec<TextInstance>,
    shape_pipe: Option<SidebarShapePipeline>,
    text_pipe: Option<SidebarTextPipeline>,
    uploaded: Option<wgpu::TextureFormat>,
}

impl FileDockLayer {
    pub fn new(handle: DockHandle) -> FileDockLayer {
        FileDockLayer {
            handle,
            atlas: None,
            built: None,
            key: None,
            shapes: Vec::new(),
            text: Vec::new(),
            shape_pipe: None,
            text_pipe: None,
            uploaded: None,
        }
    }

    fn ppem(scale: f64) -> f32 {
        (f64::from(TEXT_PX) * scale) as f32
    }

    /// Resolve the texts' glyphs, twice at most: an eviction mid-pass repacks the texture
    /// under UVs already resolved this pass.
    fn resolve(&mut self, ctx: &mut FrameCtx<'_>, texts: &[DockText], col: f32, line: f32) {
        for _ in 0..2 {
            self.text.clear();
            let before = self.atlas.as_ref().map(|a| (a.epoch(), a.generation()));
            let grid_before = ctx.atlas.generation();
            for t in texts {
                let baseline = t.y + (t.h - line) / 2.0 + line * 0.8;
                let color = linear(t.color, 1.0);
                let out = &mut self.text;
                let atlas = match self.atlas.as_mut() {
                    Some(a) => a,
                    None => &mut *ctx.atlas,
                };
                crate::tab_bar::layout_line_in(
                    atlas,
                    ctx.queue,
                    &t.text,
                    t.x,
                    col,
                    false,
                    // A space's quad has no area and draws nothing; it is not worth a test.
                    |pen, e| {
                        out.push(TextInstance {
                            rect: [pen + e.left, baseline - e.top, e.px_w, e.px_h],
                            uv0: e.uv0,
                            uv1: e.uv1,
                            color,
                        });
                    },
                );
            }
            let after = self.atlas.as_ref().map(|a| (a.epoch(), a.generation()));
            if settled((before, grid_before), (after, ctx.atlas.generation())) {
                return;
            }
        }
    }
}

/// Did no atlas repack between a resolve pass's start and end? A repack mid-pass leaves
/// UVs resolved before it pointing at moved glyphs, so the pass runs again.
fn settled(before: (Option<(u64, u64)>, u64), after: (Option<(u64, u64)>, u64)) -> bool {
    before == after
}

impl DrawLayer for FileDockLayer {
    fn z_order(&self) -> i32 {
        FILE_DOCK_Z
    }

    fn record(&mut self, ctx: &mut FrameCtx<'_>) {
        let Some((visible, revision)) = self.handle.with_model(|m| (m.visible, m.revision)) else {
            return;
        };
        if !visible || ctx.left_dock <= 0.0 || ctx.viewport[1] <= 0.0 {
            return;
        }
        if self.built != Some(ctx.scale_factor) {
            self.atlas = Atlas::new(ctx.device, ctx.fonts, Self::ppem(ctx.scale_factor));
            if self.atlas.is_none() {
                tracing::warn!("file dock atlas could not be built; drawing from the grid atlas");
            }
            self.built = Some(ctx.scale_factor);
        }
        let geom = DockGeom {
            x: ctx.left_inset - ctx.left_dock,
            w: ctx.left_dock,
            h: ctx.viewport[1],
            scale: ctx.scale_factor as f32,
        };
        let key = CacheKey {
            revision,
            geom,
            atlas: self.atlas.as_ref().map(|a| (a.epoch(), a.generation())),
            grid: (ctx.atlas.epoch(), ctx.atlas.generation()),
        };
        let stale = self.key != Some(key);
        if stale {
            let (col, line) = match self.atlas {
                Some(_) => {
                    let ppem = Self::ppem(ctx.scale_factor);
                    (column_px(ppem), line_px(ppem))
                }
                None => (ctx.cell[0], ctx.cell[1]),
            };
            let l = layout(geom);
            let Some(p) = self.handle.with_model(|m| plan(m, &l, col, &DOCK_THEME)) else {
                return;
            };
            self.shapes = p.shapes;
            // A repack inside `resolve` moves the atlas past `key`, so the next frame builds
            // once more against the settled atlas. Rare, and cheaper than a second key.
            self.resolve(ctx, &p.texts, col, line);
            self.key = Some(key);
        }
        let full = stale || self.uploaded != Some(ctx.format);
        if full {
            self.handle.record_upload();
        }
        {
            let sp = SidebarShapePipeline::ensure(&mut self.shape_pipe, ctx);
            if full {
                sp.draw(ctx, &self.shapes);
            } else {
                sp.redraw(ctx, self.shapes.len() as u32);
            }
        }
        if !self.text.is_empty() || self.text_pipe.is_some() {
            let source = match self.atlas.as_ref() {
                Some(a) => TextAtlas::Card(a),
                None => TextAtlas::Grid,
            };
            let tp = SidebarTextPipeline::ensure(&mut self.text_pipe, ctx);
            if full {
                tp.draw(ctx, source, &self.text);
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

    const GEOM: DockGeom = DockGeom {
        x: 100.0,
        w: 300.0,
        h: 600.0,
        scale: 1.0,
    };

    fn row(name: &str, depth: u16, kind: DockRowKind) -> DockRow {
        DockRow {
            depth,
            kind,
            name: name.into(),
            ..DockRow::default()
        }
    }

    fn model(rows: Vec<DockRow>) -> DockModel {
        let total = rows.len();
        DockModel {
            visible: true,
            focused: true,
            root: "proj".into(),
            rows,
            scroll: (0, total),
            ..DockModel::default()
        }
    }

    #[test]
    fn the_layout_stacks_strip_title_and_rows() {
        let l = layout(GEOM);
        assert_eq!(l.band, [100.0, 0.0, 300.0, 600.0]);
        assert_eq!(l.files_tab, [112.0, 8.0, 32.0, 32.0]);
        assert_eq!(l.close, [356.0, 8.0, 32.0, 32.0]);
        assert_eq!(l.title, [112.0, 48.0, 276.0, 30.0]);
        assert_eq!(l.list_top, 78.0);
        // (600 - 78 - 12) / 30 = 17.
        assert_eq!(l.rows, 17);
        let doubled = layout(DockGeom {
            scale: 2.0,
            w: 600.0,
            h: 1200.0,
            ..GEOM
        });
        assert_eq!(doubled.row_h, 60.0);
        assert_eq!(doubled.rows, 17);
    }

    #[test]
    fn a_hit_names_the_close_button_a_row_or_the_panel() {
        let l = layout(GEOM);
        assert_eq!(l.hit([99.0, 100.0]), None, "left of the band");
        assert_eq!(l.hit([400.0, 100.0]), None, "right of the band");
        assert_eq!(l.hit([360.0, 20.0]), Some(DockHit::Close));
        assert_eq!(
            l.hit([120.0, 20.0]),
            Some(DockHit::Panel),
            "the files tab does nothing"
        );
        assert_eq!(l.hit([200.0, 60.0]), Some(DockHit::Panel), "the title row");
        assert_eq!(l.hit([200.0, 78.0]), Some(DockHit::Row(0)));
        assert_eq!(l.hit([200.0, 107.9]), Some(DockHit::Row(0)));
        assert_eq!(l.hit([200.0, 108.0]), Some(DockHit::Row(1)));
        assert_eq!(l.hit([200.0, 78.0 + 16.0 * 30.0]), Some(DockHit::Row(16)));
        assert_eq!(
            l.hit([200.0, 78.0 + 17.0 * 30.0]),
            Some(DockHit::Panel),
            "below the last"
        );
    }

    #[test]
    fn rows_indent_by_depth_and_folders_carry_a_chevron() {
        let l = layout(GEOM);
        let m = model(vec![
            row("src", 0, DockRowKind::Folder { open: true }),
            row("main.rs", 1, DockRowKind::File),
            row("Loading…", 1, DockRowKind::Status),
        ]);
        let p = plan(&m, &l, 8.0, &DOCK_THEME);
        let at = |t: &str| {
            p.texts
                .iter()
                .find(|x| x.text == t)
                .map(|x| (x.x, x.y))
                .unwrap()
        };
        assert_eq!(at("proj"), (100.0 + 18.0 + 48.0, 48.0));
        assert_eq!(at("src"), (100.0 + 18.0 + 20.0 + 48.0, 78.0));
        assert_eq!(at("main.rs"), (100.0 + 18.0 + 40.0 + 48.0, 108.0));
        // A status row has no icon, so its text starts where the icon would.
        assert_eq!(at("Loading…"), (100.0 + 18.0 + 40.0 + 22.0, 138.0));
    }

    #[test]
    fn the_selection_is_brighter_while_focused() {
        let l = layout(GEOM);
        let mut m = model(vec![
            row("a", 0, DockRowKind::File),
            row("b", 0, DockRowKind::File),
        ]);
        m.rows[1].selected = true;
        let focused = plan(&m, &l, 8.0, &DOCK_THEME).highlight;
        assert_eq!(focused, Some((l.row(1), DOCK_THEME.selected_bg)));
        m.focused = false;
        let blurred = plan(&m, &l, 8.0, &DOCK_THEME).highlight;
        assert_eq!(blurred, Some((l.row(1), DOCK_THEME.selected_bg_blurred)));
    }

    #[test]
    fn muted_rows_and_long_names() {
        let l = layout(GEOM);
        let mut m = model(vec![
            row(".git", 0, DockRowKind::Folder { open: false }),
            row(&"x".repeat(200), 0, DockRowKind::File),
            row("dev", 0, DockRowKind::Other),
        ]);
        m.rows[0].dim = true;
        m.rows[1].suffix = " → y".into();
        let p = plan(&m, &l, 8.0, &DOCK_THEME);
        let color = |t: &str| p.texts.iter().find(|x| x.text == t).map(|x| x.color);
        assert_eq!(color(".git"), Some(DOCK_THEME.muted));
        assert_eq!(color("dev"), Some(DOCK_THEME.muted));
        let long = p.texts.iter().find(|x| x.text.starts_with("xx")).unwrap();
        assert!(long.text.ends_with('…'));
        let right = l.title[0] + l.title[2] - SCROLLBAR_W;
        let cols: usize = long.text.chars().map(char_cols).sum();
        assert!(
            long.x + cols as f32 * 8.0 <= right,
            "the name stays in the band"
        );
        assert!(
            !p.texts.iter().any(|t| t.text.contains('→')),
            "no room left for the suffix"
        );
    }

    #[test]
    fn a_message_replaces_the_rows() {
        let l = layout(GEOM);
        let mut m = model(vec![row("a", 0, DockRowKind::File)]);
        m.message = Some("Loading…".into());
        m.root.clear();
        let p = plan(&m, &l, 8.0, &DOCK_THEME);
        let texts: Vec<_> = p.texts.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, ["Loading…"]);
        let t = &p.texts[0];
        assert!(t.x > 100.0 && t.x + 64.0 < 400.0, "centred in the band");
    }

    #[test]
    fn the_scrollbar_shows_only_when_rows_do_not_fit() {
        let l = layout(GEOM);
        let rows: Vec<_> = (0..17)
            .map(|i| row(&format!("f{i}"), 0, DockRowKind::File))
            .collect();
        let mut m = model(rows);
        assert_eq!(plan(&m, &l, 8.0, &DOCK_THEME).thumb, None);
        m.scroll = (0, 34);
        let top = plan(&m, &l, 8.0, &DOCK_THEME).thumb.unwrap();
        assert_eq!(top[1], l.list_top);
        assert_eq!(
            top[3],
            17.0 * 30.0 / 2.0,
            "half the track for half the rows"
        );
        m.scroll = (17, 34);
        let bottom = plan(&m, &l, 8.0, &DOCK_THEME).thumb.unwrap();
        assert_eq!(bottom[1] + bottom[3], l.list_top + 17.0 * 30.0);
    }

    #[test]
    fn rows_past_the_last_that_fits_are_not_drawn() {
        let l = layout(DockGeom {
            h: 78.0 + 12.0 + 60.0,
            ..GEOM
        });
        assert_eq!(l.rows, 2);
        let m = model(
            (0..5)
                .map(|i| row(&format!("f{i}"), 0, DockRowKind::File))
                .collect(),
        );
        let p = plan(&m, &l, 8.0, &DOCK_THEME);
        let names: Vec<_> = p.texts.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(names, ["proj", "f0", "f1"]);
    }

    #[test]
    fn the_note_follows_the_root() {
        let l = layout(GEOM);
        let mut m = model(Vec::new());
        m.note = "listing stopped".into();
        let p = plan(&m, &l, 8.0, &DOCK_THEME);
        let note = p
            .texts
            .iter()
            .find(|t| t.text == "listing stopped")
            .unwrap();
        assert_eq!(note.color, DOCK_THEME.muted);
        assert_eq!(note.x, 100.0 + 18.0 + 48.0 + 5.0 * 8.0);
    }

    #[test]
    fn the_dock_draws_above_the_sidebar_and_under_every_covering_layer() {
        let layer = FileDockLayer::new(DockHandle::new());
        assert_eq!(layer.z_order(), FILE_DOCK_Z);
        const { assert!(FILE_DOCK_Z < crate::overview_panel::OVERVIEW_PANEL_Z) };
        const { assert!(FILE_DOCK_Z < crate::file_view_layer::FILE_VIEW_Z) };
    }

    /// Scale 2, offset, and a height whose row count a wrong scale would change: every
    /// `* s` that became `/ s` is equal at scale 1 and is not here.
    const DOUBLED: DockGeom = DockGeom {
        x: 40.0,
        w: 600.0,
        h: 1190.0,
        scale: 2.0,
    };

    #[test]
    fn the_layout_scales_every_metric() {
        let l = layout(DOUBLED);
        assert_eq!(l.band, [40.0, 0.0, 600.0, 1190.0]);
        // A 96 px strip around 64 px buttons, 24 px in from each side.
        assert_eq!(l.files_tab, [64.0, 16.0, 64.0, 64.0]);
        assert_eq!(l.close, [552.0, 16.0, 64.0, 64.0]);
        assert_eq!(l.title, [64.0, 96.0, 552.0, 60.0]);
        assert_eq!(l.list_top, 156.0);
        assert_eq!(l.row_h, 60.0);
        // (1190 - 156 - 24) / 60 = 16.8.
        assert_eq!(l.rows, 16);
        assert_eq!(l.scale, 2.0);
        // Short of the 10 px scrollbar.
        assert_eq!(l.row(0), [64.0, 156.0, 542.0, 60.0]);
        assert_eq!(l.row(3), [64.0, 336.0, 542.0, 60.0]);
    }

    #[test]
    fn the_band_ends_before_its_bottom_and_right_edges() {
        let l = layout(DOUBLED);
        assert_eq!(l.hit([100.0, 1189.9]), Some(DockHit::Panel));
        assert_eq!(l.hit([100.0, 1190.0]), None);
        assert_eq!(l.hit([639.9, 1150.0]), Some(DockHit::Panel));
        assert_eq!(l.hit([640.0, 1150.0]), None);
        assert_eq!(
            l.hit([40.0, 0.0]),
            Some(DockHit::Panel),
            "its top-left corner"
        );
    }

    #[test]
    fn fit_keeps_what_fits_and_cuts_with_one_ellipsis() {
        assert_eq!(fit("abcd", 4), "abcd");
        assert_eq!(fit("abcde", 4), "abc…");
        assert_eq!(fit("abcde", 1), "…");
        // A wide character takes two columns.
        assert_eq!(fit("한글이다", 5), "한글…");
    }

    #[test]
    fn the_handle_carries_the_model_and_counts_writes() {
        let h = DockHandle::new();
        let m = model(vec![row("a", 0, DockRowKind::File)]);
        h.set(m.clone());
        assert_eq!(h.model(), m);
        assert_eq!(h.with_model(|m| m.rows.len()), Some(1));
        assert_eq!(h.upload_count(), 0);
        h.record_upload();
        h.record_upload();
        assert_eq!(h.upload_count(), 2);
        // A borrowed handle neither panics nor counts.
        let held = h.inner.borrow_mut();
        h.record_upload();
        assert_eq!(h.with_model(|m| m.rows.len()), None);
        drop(held);
        assert_eq!(h.upload_count(), 2);
    }

    #[test]
    fn a_pass_is_settled_only_when_no_atlas_moved() {
        let base = (Some((1, 4)), 7);
        assert!(settled(base, base));
        assert!(!settled(base, (Some((1, 5)), 7)), "the dock atlas repacked");
        assert!(!settled(base, (Some((2, 4)), 7)), "a new dock atlas");
        assert!(!settled(base, (Some((1, 4)), 8)), "the grid atlas repacked");
        assert!(settled((None, 3), (None, 3)), "on the grid atlas alone");
    }

    /// Every shape and text of a plan, one per line, rounded to hundredths.
    fn describe(p: &DockPlan) -> String {
        let r = |v: f32| (v * 100.0).round() / 100.0;
        let mut out = String::new();
        for sh in &p.shapes {
            let [x, y, w, h] = sh.bbox;
            let c = sh.fill0.map(|v| (v * 1000.0).round() / 1000.0);
            out += &format!(
                "shape k{} [{}, {}, {}, {}] seg [{}, {}, {}, {}] r{} fill {:?}\n",
                sh.kind,
                r(x),
                r(y),
                r(w),
                r(h),
                r(sh.seg[0]),
                r(sh.seg[1]),
                r(sh.seg[2]),
                r(sh.seg[3]),
                r(sh.geom[0]),
                c
            );
        }
        for t in &p.texts {
            out += &format!(
                "text {:?} at ({}, {}) h{} #{:06x}\n",
                t.text,
                r(t.x),
                r(t.y),
                r(t.h),
                t.color
            );
        }
        out += &format!("highlight {:?}\nthumb {:?}\n", p.highlight, p.thumb);
        out
    }

    #[test]
    fn the_plan_at_scale_two() {
        let l = layout(DOUBLED);
        let mut file = row("main.rs", 1, DockRowKind::File);
        file.selected = true;
        let mut hidden = row(".env", 1, DockRowKind::File);
        hidden.dim = true;
        let mut link = row("lib", 1, DockRowKind::File);
        link.suffix = " → main.rs".into();
        let mut m = model(vec![
            row("src", 0, DockRowKind::Folder { open: true }),
            file,
            row("fifo", 1, DockRowKind::Other),
            hidden,
            link,
            row("docs", 0, DockRowKind::Folder { open: false }),
            row("(empty)", 1, DockRowKind::Status),
        ]);
        m.note = "listing stopped".into();
        m.focused = false;
        m.scroll = (5, 40);
        insta::assert_snapshot!(describe(&plan(&m, &l, 16.8, &DOCK_THEME)));
    }

    #[test]
    fn the_message_plan_at_scale_two() {
        let l = layout(DOUBLED);
        let m = DockModel {
            visible: true,
            message: Some("Folder not found: proj".into()),
            ..DockModel::default()
        };
        insta::assert_snapshot!(describe(&plan(&m, &l, 16.8, &DOCK_THEME)));
    }

    #[test]
    fn a_long_message_is_cut_to_the_band_and_centred() {
        let l = layout(DOUBLED);
        let m = DockModel {
            visible: true,
            message: Some("x".repeat(60)),
            ..DockModel::default()
        };
        let p = plan(&m, &l, 16.8, &DOCK_THEME);
        let t = &p.texts[0];
        // 600 / 16.8 = 35 columns, less one on each side: 32 and the ellipsis.
        assert_eq!(t.text, format!("{}…", "x".repeat(32)));
        assert_eq!(t.x, 40.0 + (600.0 - 33.0 * 16.8) / 2.0);
    }

    #[test]
    fn the_thumb_is_at_least_two_rows_and_at_most_the_track() {
        let rows = |n: f32| DockGeom {
            h: 156.0 + 24.0 + n * 60.0,
            ..DOUBLED
        };
        let mut m = model(
            (0..10)
                .map(|i| row(&i.to_string(), 0, DockRowKind::File))
                .collect(),
        );
        m.scroll = (0, 1000);
        // 16 rows of 1000: 960 * 16 / 1000 is under two rows, so two rows.
        let l = layout(rows(16.0));
        let thumb = plan(&m, &l, 16.8, &DOCK_THEME).thumb.expect("a thumb");
        assert_eq!(thumb[3], 120.0);
        // One row: two rows would overflow the track, so it fills it.
        let l = layout(rows(1.0));
        assert_eq!(l.rows, 1);
        let thumb = plan(&m, &l, 16.8, &DOCK_THEME).thumb.expect("a thumb");
        assert_eq!((thumb[1], thumb[3]), (156.0, 60.0));
        // No room for a row: no thumb at all.
        let l = layout(rows(0.5));
        assert_eq!(l.rows, 0);
        assert_eq!(plan(&m, &l, 16.8, &DOCK_THEME).thumb, None);
    }
}
