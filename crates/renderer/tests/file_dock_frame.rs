//! The file-tree dock's layer (file-tree-browser D14), drawn through `Renderer::capture`.
//! At scale 2, where a metric multiplied by the scale and one divided by it differ, and
//! with the grid's font made large, so text drawn from the grid's atlas instead of the
//! dock's own 14 px one shows as oversized glyphs.
//!
//! Skip policy is `renderer::testing::headless_scaled`'s: only `SKIP_GPU_TESTS` skips.

use common::config::Config;
use renderer::file_dock::{
    layout, plan, DockGeom, DockHandle, DockLayout, DockModel, DockRow, DockRowKind, FileDockLayer,
    DOCK_THEME,
};
use renderer::{CapturedFrame, Renderer};
use term_core::{Color, GridSnapshot, Terminal};

const FRAME_W: u32 = 2800;
const FRAME_H: u32 = 1000;
const SCALE: f64 = 2.0;

fn config() -> Config {
    let mut cfg = Config::default();
    cfg.font.size_pt = 24.0;
    cfg
}

fn headless() -> Option<Renderer> {
    renderer::testing::headless_scaled(FRAME_W, FRAME_H, SCALE, &config(), "the file dock frames")
}

/// An empty grid: nothing of the terminal's own in the band.
fn blank(r: &Renderer) -> GridSnapshot {
    let theme = Config::default().theme;
    let (cols, rows) = r.grid_size();
    Terminal::new(cols, rows, Color(theme.foreground), Color(theme.background)).snapshot()
}

fn rgb(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

fn near(px: [u8; 4], c: [u8; 3]) -> bool {
    (0..3).all(|i| (px[i] as i32 - c[i] as i32).abs() <= 2)
}

fn row(name: &str, depth: u16, kind: DockRowKind, selected: bool) -> DockRow {
    DockRow {
        depth,
        kind,
        name: name.into(),
        selected,
        ..DockRow::default()
    }
}

/// `proj` with `src/` open and `main.rs` in it, `main.rs` selected.
fn model(revision: u64, selected: usize) -> DockModel {
    DockModel {
        visible: true,
        focused: true,
        root: "proj".into(),
        rows: vec![
            row("src", 0, DockRowKind::Folder { open: true }, selected == 0),
            row("main.rs", 1, DockRowKind::File, selected == 1),
        ],
        scroll: (0, 2),
        revision,
        ..DockModel::default()
    }
}

/// The band `r` reserves, as the app computes it.
fn band(r: &Renderer) -> DockLayout {
    layout(DockGeom {
        x: r.left_inset() - r.left_dock(),
        w: r.left_dock(),
        h: FRAME_H as f32,
        scale: SCALE as f32,
    })
}

/// The ink of `[x0, x1) × [y0, y1)` against `bg`: its bounding box, if any.
fn ink_box(f: &CapturedFrame, x: [f32; 2], y: [f32; 2], bg: [u8; 3]) -> Option<[u32; 4]> {
    let mut b: Option<[u32; 4]> = None;
    for py in y[0] as u32..y[1] as u32 {
        for px in x[0] as u32..x[1] as u32 {
            let p = f.pixel(px, py);
            let d: i32 = (0..3).map(|i| (p[i] as i32 - bg[i] as i32).abs()).sum();
            if d > 60 {
                b = Some(match b {
                    None => [px, py, px, py],
                    Some([a, c, e, g]) => [a.min(px), c.min(py), e.max(px), g.max(py)],
                });
            }
        }
    }
    b
}

/// Register a layer showing `m`.
fn with_dock(r: &mut Renderer, m: DockModel) -> DockHandle {
    let h = DockHandle::new();
    h.set(m);
    r.add_layer(Box::new(FileDockLayer::new(h.clone())));
    h
}

/// Within one pixel on every side.
fn close_to(got: Option<[u32; 4]>, want: [u32; 4], what: &str) {
    let got = got.unwrap_or_else(|| panic!("{what} drew no ink"));
    assert!(
        (0..4).all(|i| (got[i] as i64 - want[i] as i64).abs() <= 1),
        "{what}: ink at {got:?}, expected {want:?}"
    );
}

/// The ink of the text `name` in `m`'s plan, over `under`.
fn text_ink(
    f: &CapturedFrame,
    l: &DockLayout,
    m: &DockModel,
    name: &str,
    under: u32,
) -> Option<[u32; 4]> {
    let p = plan(m, l, 16.8, &DOCK_THEME);
    let t = p
        .texts
        .iter()
        .find(|t| t.text == name)
        .expect("the text is planned");
    ink_box(f, [t.x - 4.0, t.x + 200.0], [t.y, t.y + t.h], rgb(under))
}

/// The right end of entry row `i`: past every name, inside the highlight's straight edge.
fn row_tail(f: &CapturedFrame, l: &DockLayout, i: usize) -> [u8; 4] {
    let r = l.row(i);
    f.pixel((r[0] + r[2] - 30.0) as u32, (r[1] + r[3] / 2.0) as u32)
}

/// The band's own background, below the rows.
fn band_blank(f: &CapturedFrame, l: &DockLayout) -> [u8; 4] {
    f.pixel((l.band[0] + l.band[2] / 2.0) as u32, FRAME_H - 40)
}

#[test]
fn the_band_rows_and_text_reach_the_frame_from_the_docks_own_atlas() {
    let Some(mut r) = headless() else { return };
    r.set_file_dock_open(true);
    let l = band(&r);
    assert!(l.band[2] > 0.0, "the renderer reserved no band");
    let m = model(1, 1);
    let h = with_dock(&mut r, m.clone());
    let f = r.capture(&blank(&r)).expect("the dock's frame");

    assert!(near(band_blank(&f, &l), rgb(DOCK_THEME.background)));
    assert!(
        near(row_tail(&f, &l, 1), rgb(DOCK_THEME.selected_bg)),
        "the highlight"
    );
    assert!(
        near(row_tail(&f, &l, 0), rgb(DOCK_THEME.background)),
        "row 0 is not selected"
    );
    // Right of the band is the grid's, not the dock's.
    let grid = f.pixel((l.band[0] + l.band[2]) as u32 + 20, FRAME_H - 40);
    assert!(
        !near(grid, rgb(DOCK_THEME.background)),
        "the band spilled onto the grid"
    );

    // Each name where the layout puts it, centred in its row, at the dock's 14 px: the
    // grid's 24 pt font would draw `main.rs` about twice as wide. Measured, at scale 2.
    close_to(
        text_ink(&f, &l, &m, "proj", DOCK_THEME.title_bg),
        [814, 115, 873, 141],
        "proj",
    );
    close_to(
        text_ink(&f, &l, &m, "src", DOCK_THEME.background),
        [854, 181, 900, 195],
        "src",
    );
    close_to(
        text_ink(&f, &l, &m, "main.rs", DOCK_THEME.selected_bg),
        [893, 235, 1007, 255],
        "main.rs",
    );
    assert_eq!(h.upload_count(), 1);
}

#[test]
fn a_hidden_model_or_a_closed_band_draws_nothing() {
    let Some(mut r) = headless() else { return };
    r.set_file_dock_open(true);
    let l = band(&r);
    let h = with_dock(
        &mut r,
        DockModel {
            visible: false,
            ..model(1, 1)
        },
    );
    let f = r.capture(&blank(&r)).expect("the hidden frame");
    assert_eq!(h.upload_count(), 0, "a hidden dock wrote buffers");
    assert!(!near(band_blank(&f, &l), rgb(DOCK_THEME.background)));

    let Some(mut r) = headless() else { return };
    let open_band = {
        r.set_file_dock_open(true);
        let l = band(&r);
        r.set_file_dock_open(false);
        l
    };
    let h = with_dock(&mut r, model(1, 1));
    let f = r.capture(&blank(&r)).expect("the closed frame");
    assert_eq!(h.upload_count(), 0, "a closed band wrote buffers");
    assert!(!near(
        band_blank(&f, &open_band),
        rgb(DOCK_THEME.background)
    ));
}

#[test]
fn an_unchanged_frame_writes_nothing_and_a_new_revision_redraws() {
    let Some(mut r) = headless() else { return };
    r.set_file_dock_open(true);
    let l = band(&r);
    let h = with_dock(&mut r, model(1, 1));
    let snap = blank(&r);
    let first = r.capture(&snap).expect("the first frame");
    for _ in 0..3 {
        let again = r.capture(&snap).expect("an unchanged frame");
        assert!(again.pixels() == first.pixels(), "a cached frame differs");
    }
    assert_eq!(h.upload_count(), 1, "an unchanged frame wrote buffers");

    // The selection moves up a row.
    h.set(model(2, 0));
    let f = r.capture(&snap).expect("the frame after the change");
    assert_eq!(h.upload_count(), 2);
    assert!(
        near(row_tail(&f, &l, 0), rgb(DOCK_THEME.selected_bg)),
        "the new highlight"
    );
    assert!(
        near(row_tail(&f, &l, 1), rgb(DOCK_THEME.background)),
        "the old highlight"
    );
    r.capture(&snap).expect("and the frame after it");
    assert_eq!(h.upload_count(), 2);
}
