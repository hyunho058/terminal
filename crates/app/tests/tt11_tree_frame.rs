//! Acceptance tests for file-tree-browser R11: the docked tree reaches the captured frame
//! beside the sidebar and pushes the grid right, its selection shows whether it has the
//! keyboard, a viewer above it hides it, and a still tree writes no buffer.
//!
//! Geometry comes from `renderer::file_dock::layout` over the band the renderer reserves,
//! the same function the layer draws with and the overlay hit-tests with.
//!
//! Skip policy is `renderer::testing::headless`'s: only `SKIP_GPU_TESTS` skips.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{view_theme, AppCtx, FileTreeOverlay, KeyInput, Overlay, OverlayCommand};
use common::config::Config;
use renderer::file_dock::{
    layout, DockGeom, DockHandle, DockLayout, DockModel, DockRow, DockRowKind, DOCK_THEME,
};
use renderer::file_view_layer::FileViewLayer;
use renderer::file_view_model::{FileViewHandle, FileViewModel, ViewRow, ViewTheme};
use renderer::testing::is_ink;
use renderer::{CapturedFrame, Renderer};
use term_core::{Color, GridSnapshot, Terminal};
use winit::keyboard::{Key, KeyCode, ModifiersState as M, NamedKey, PhysicalKey};

/// The bounded wait for the worker.
const WAIT: Duration = Duration::from_secs(5);
const FRAME_W: u32 = 1200;
const FRAME_H: u32 = 800;

/// RAII temporary directory under `std::env::temp_dir()`.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "crewterm-tt11-tree-{}-{tag}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn headless() -> Option<Renderer> {
    renderer::testing::headless(FRAME_W, FRAME_H, &Config::default(), "the file tree frames")
}

/// A grid with a letter in every cell: what the dock pushes aside.
fn full_grid(r: &Renderer) -> GridSnapshot {
    let theme = Config::default().theme;
    let (cols, rows) = r.grid_size();
    let mut t = Terminal::new(cols, rows, Color(theme.foreground), Color(theme.background));
    t.advance("W".repeat(cols as usize * rows as usize).as_bytes());
    t.snapshot()
}

/// The band the renderer reserves for the dock, as the app sends it to the overlay.
fn band(r: &Renderer) -> DockGeom {
    DockGeom {
        x: r.left_inset() - r.left_dock(),
        w: r.left_dock(),
        h: FRAME_H as f32,
        scale: r.scale_factor() as f32,
    }
}

fn rgb(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

/// Does the pixel equal `c` within the sRGB round trip's rounding?
fn near(px: [u8; 4], c: [u8; 3]) -> bool {
    (0..3).all(|i| (px[i] as i32 - c[i] as i32).abs() <= 2)
}

/// The pixels of `[x0, x1) × [y0, y1)`.
fn pixels(f: &CapturedFrame, x: [f32; 2], y: [f32; 2]) -> Vec<[u8; 4]> {
    let (x0, x1) = (x[0].ceil() as u32, x[1].floor() as u32);
    let (y0, y1) = (y[0].ceil() as u32, y[1].floor() as u32);
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| f.pixel(x, y))
        .collect()
}

/// Is any pixel of the box ink against `bg`?
fn has_ink(f: &CapturedFrame, x: [f32; 2], y: [f32; 2], bg: [u8; 3]) -> bool {
    pixels(f, x, y)
        .into_iter()
        .any(|p| is_ink(p, [bg[0], bg[1], bg[2], 255]))
}

/// Is every pixel of the box the colour `c`?
fn is_plain(f: &CapturedFrame, x: [f32; 2], y: [f32; 2], c: [u8; 3]) -> bool {
    let px = pixels(f, x, y);
    !px.is_empty() && px.into_iter().all(|p| near(p, c))
}

/// Where row `i`'s name is drawn: right of the chevron and the icon, across the row's
/// middle half.
fn name_box(l: &DockLayout, i: usize) -> ([f32; 2], [f32; 2]) {
    let r = l.row(i);
    let s = l.scale;
    (
        [r[0] + 40.0 * s, r[0] + 120.0 * s],
        [r[1] + r[3] * 0.25, r[1] + r[3] * 0.75],
    )
}

/// The right end of row `i`'s highlight: no glyph reaches it, and the rounded corners are
/// left out.
fn row_tail(l: &DockLayout, i: usize) -> ([f32; 2], [f32; 2]) {
    let r = l.row(i);
    let s = l.scale;
    (
        [r[0] + r[2] - 40.0 * s, r[0] + r[2] - 10.0 * s],
        [r[1] + 8.0 * s, r[1] + r[3] - 8.0 * s],
    )
}

fn press(o: &mut FileTreeOverlay, key: Key, code: KeyCode, mods: M, cwd: &Path) {
    let mut pty: Vec<u8> = Vec::new();
    let mut ctx = AppCtx::new(&mut pty, 1, 0, Some(cwd.to_path_buf()));
    let input = KeyInput {
        key,
        text: None,
        mods,
        physical: PhysicalKey::Code(code),
    };
    o.on_key(&input, &mut ctx);
}

fn row_text(row: &DockRow) -> String {
    let indent = "  ".repeat(usize::from(row.depth));
    let (marker, slash) = match row.kind {
        DockRowKind::Folder { open: true } => ("▾ ", "/"),
        DockRowKind::Folder { open: false } => ("▸ ", "/"),
        _ => ("  ", ""),
    };
    format!("{indent}{marker}{}{slash}{}", row.name, row.suffix)
}

fn texts(m: &DockModel) -> Vec<String> {
    m.rows.iter().map(row_text).collect()
}

/// Poll until no row or message reads `Loading…`, for at most [`WAIT`].
fn settle(o: &mut FileTreeOverlay, h: &DockHandle) {
    let deadline = Instant::now() + WAIT;
    loop {
        o.poll();
        let m = h.model();
        let loading = m.message.as_deref() == Some("Loading…")
            || texts(&m).iter().any(|t| t.trim() == "Loading…");
        if !loading {
            return;
        }
        assert!(Instant::now() < deadline, "still loading: {m:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A settled, focused tree of two folders, the first selected, sized to the band `r`
/// reserves once the dock is open. Returns the overlay, its handle, the root and the layout.
fn settled_tree(
    r: &mut Renderer,
    dir: &TempDir,
) -> (FileTreeOverlay, DockHandle, PathBuf, DockLayout) {
    let root = dir.0.join("proj");
    for name in ["alpha", "beta"] {
        std::fs::create_dir_all(root.join(name)).expect("create a folder");
    }
    r.set_file_dock_open(true);
    let geom = band(r);
    assert!(geom.w > 0.0, "the renderer reserved no band");
    let h = DockHandle::new();
    let mut o = FileTreeOverlay::new(Arc::new(|| {}), h.clone()).with_home(Some(dir.0.clone()));
    o.on_command(&OverlayCommand::DockGeometry(geom));
    press(
        &mut o,
        Key::Character("E".into()),
        KeyCode::KeyE,
        M::SUPER | M::SHIFT,
        &root,
    );
    settle(&mut o, &h);
    let m = h.model();
    assert!(o.visible() && m.visible, "the chord did not show the tree");
    assert_eq!(texts(&m), ["▸ alpha/", "▸ beta/"]);
    assert!(m.focused, "the chord gives the tree the keyboard");
    (o, h, root, layout(geom))
}

/// R11.1
#[test]
fn r11_1_the_band_rows_and_selection_reach_the_frame_and_push_the_grid_right() {
    let Some(mut r) = headless() else { return };
    let [_, red, green, blue] = Config::default().theme.background.to_be_bytes();
    let term_bg = [red, green, blue];

    // The Given: with the dock closed the grid's text starts at the sidebar's edge.
    let closed_inset = r.left_inset();
    assert_eq!(r.left_dock(), 0.0);
    let snap = full_grid(&r);
    let bare = r.capture(&snap).expect("read the grid's frame back");
    let (cw, ch) = r.cell_size();
    let first_cell = ([closed_inset, closed_inset + cw], [ch * 2.0, ch * 3.0]);
    assert!(has_ink(&bare, first_cell.0, first_cell.1, term_bg));

    let dir = TempDir::new("r11-1");
    let (o, _h, _root, l) = settled_tree(&mut r, &dir);
    assert_eq!(
        r.left_inset(),
        closed_inset + r.left_dock(),
        "the grid moved right"
    );
    r.add_layer(o.layer());
    let snap = full_grid(&r);
    let frame = r.capture(&snap).expect("read the rendered frame back");

    let bg = rgb(DOCK_THEME.background);
    let [bx, _, bw, _] = l.band;
    // The band is the dock's: where the grid's first column was is now its background.
    assert!(
        is_plain(
            &frame,
            first_cell.0,
            [l.list_top + l.row_h * 5.0, FRAME_H as f32 - 20.0],
            bg
        ),
        "the grid's old first column is not the dock's background"
    );
    // Both names are drawn, over the selected row's highlight and the plain band.
    for (i, under) in [(0, rgb(DOCK_THEME.selected_bg)), (1, bg)] {
        let (x, y) = name_box(&l, i);
        assert!(has_ink(&frame, x, y, under), "row {i}'s name drew no glyph");
    }
    // The selected row's highlight is the focused colour, the next row is not highlighted.
    let (x, y) = row_tail(&l, 0);
    assert!(
        is_plain(&frame, x, y, rgb(DOCK_THEME.selected_bg)),
        "row 0's highlight is not the focused colour"
    );
    let (x, y) = row_tail(&l, 1);
    assert!(is_plain(&frame, x, y, bg), "row 1 is highlighted");
    // The grid now starts right of the band.
    let moved = ([bx + bw, bx + bw + cw], [ch * 2.0, ch * 3.0]);
    assert!(
        has_ink(&frame, moved.0, moved.1, term_bg),
        "no grid text right of the band"
    );
}

/// R11.1, focus: a press elsewhere keeps the selection but dims its highlight.
#[test]
fn r11_1_a_press_elsewhere_dims_the_highlight() {
    let Some(mut r) = headless() else { return };
    let dir = TempDir::new("r11-1-blur");
    let (mut o, h, _root, l) = settled_tree(&mut r, &dir);
    r.add_layer(o.layer());
    let snap = full_grid(&r);

    o.on_press_elsewhere();
    assert!(
        !h.model().focused,
        "the press did not take the keyboard back"
    );
    let frame = r.capture(&snap).expect("read the blurred frame back");
    let (x, y) = row_tail(&l, 0);
    assert!(
        is_plain(&frame, x, y, rgb(DOCK_THEME.selected_bg_blurred)),
        "row 0's highlight is not the blurred colour"
    );
}

/// R11.2
#[test]
fn r11_2_a_viewer_above_the_tree_hides_it() {
    let Some(mut r) = headless() else { return };
    let dir = TempDir::new("r11-2");
    let (o, _h, _root, l) = settled_tree(&mut r, &dir);
    let snap = full_grid(&r);

    // A background of its own, so the viewer's cells cannot be mistaken for the tree's.
    let viewer_bg = [0x10, 0x50, 0x20];
    let viewer = FileViewModel {
        visible: true,
        header: "one".into(),
        rows: vec![ViewRow {
            gutter: Some(1),
            runs: vec![("one".into(), [0xff, 0xff, 0xff])],
            tints: Vec::new(),
        }],
        theme: ViewTheme {
            background: viewer_bg,
            ..view_theme()
        },
        revision: 2,
        gutter_cols: 3,
        ..FileViewModel::default()
    };
    let viewer_handle = FileViewHandle::new();
    viewer_handle.set(FileViewModel {
        visible: false,
        revision: 1,
        ..viewer.clone()
    });
    // The viewer's layer goes in first: depth, not order of arrival, decides.
    r.add_layer(Box::new(FileViewLayer::new(viewer_handle.clone())));
    r.add_layer(o.layer());

    // While the viewer is hidden the tree draws the name, so there is something to hide.
    let without = r.capture(&snap).expect("read the tree's frame back");
    let (x, y) = name_box(&l, 1);
    assert!(
        has_ink(&without, x, y, rgb(DOCK_THEME.background)),
        "row 1 drew no glyph"
    );

    viewer_handle.set(viewer);
    let frame = r.capture(&snap).expect("read the viewer's frame back");
    assert!(
        is_plain(&frame, x, y, viewer_bg),
        "row 1 shows the tree through the viewer"
    );
}

/// R11.3
#[test]
fn r11_3_an_unchanged_frame_writes_no_buffer() {
    let Some(mut r) = headless() else { return };
    let dir = TempDir::new("r11-3");
    let (mut o, h, root, l) = settled_tree(&mut r, &dir);
    r.add_layer(o.layer());
    let snap = full_grid(&r);

    r.capture(&snap).expect("the first frame");
    let built = h.upload_count();
    assert!(built > 0, "the first visible frame built nothing");

    o.poll();
    let (x, y) = name_box(&l, 1);
    o.on_hover(Some([x[0], y[0]]));
    for _ in 0..3 {
        r.capture(&snap).expect("an unchanged frame");
    }
    assert_eq!(h.upload_count(), built, "an unchanged frame wrote a buffer");

    press(
        &mut o,
        Key::Named(NamedKey::ArrowDown),
        KeyCode::ArrowDown,
        M::empty(),
        &root,
    );
    r.capture(&snap).expect("the frame after the down arrow");
    assert_eq!(h.upload_count(), built + 1);
}
