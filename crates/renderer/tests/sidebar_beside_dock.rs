//! The tab sidebar beside an open file-tree dock (file-tree-browser D14). `left_inset` is
//! `sidebar_band + left_dock` while the dock is open, so every sidebar layer has to take
//! the dock back out to find its own band. These tests open the dock **without** drawing
//! the dock layer, so the dock's band shows the grid's background, and a sidebar that
//! measured itself wrongly shows up in that band, or goes missing from its own.
//!
//! At scale 2, where a metric multiplied by the scale and one divided by it differ.
//! Their own test binary: the sidebar's model is `TabModelHandle::shared()`, one per
//! process, which `golden_frame.rs` fills with its own cards. Within this file the tests
//! take [`serial`] for the same reason.
//!
//! Skip policy is `renderer::testing::headless_scaled`'s: only `SKIP_GPU_TESTS` skips.

use common::config::Config;
use renderer::sidebar_header::SidebarChromeLayer;
use renderer::sidebar_layout::{header_h, restore_button_rect};
use renderer::sidebar_row::{SidebarRow, TabBar, TabBarModel, TabModelHandle};
use renderer::{Renderer, FILE_DOCK_MIN_WIDTH, MIN_TERMINAL_COLS};
use term_core::{Color, GridSnapshot, Terminal};

const SCALE: f64 = 2.0;
const FRAME_H: u32 = 1000;
/// A row low enough to miss the header and the one card: only the bands are there.
const LOW_Y: u32 = 900;

fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

fn headless(width: u32) -> Option<Renderer> {
    renderer::testing::headless_scaled(
        width,
        FRAME_H,
        SCALE,
        &Config::default(),
        "the sidebar beside the dock",
    )
}

/// An empty grid in the default theme.
fn blank(r: &Renderer) -> GridSnapshot {
    let theme = Config::default().theme;
    let (cols, rows) = r.grid_size();
    Terminal::new(cols, rows, Color(theme.foreground), Color(theme.background)).snapshot()
}

/// A renderer with the card list and the header installed, over one tab.
fn with_sidebar(width: u32) -> Option<Renderer> {
    let mut r = headless(width)?;
    let (bar, h) = TabBar::new();
    h.set(TabBarModel {
        titles: vec![SidebarRow {
            tab_id: 1,
            title: "one".into(),
            ..SidebarRow::default()
        }],
        active: 0,
        ..TabBarModel::default()
    });
    r.add_layer(Box::new(bar));
    let (chrome, _) = SidebarChromeLayer::new();
    r.add_layer(Box::new(chrome));
    Some(r)
}

fn rgb(p: [u8; 4]) -> [u8; 3] {
    [p[0], p[1], p[2]]
}

#[test]
fn the_sidebar_band_is_the_inset_less_the_dock() {
    let _g = serial();
    let Some(mut r) = headless(2400) else { return };
    let band = r.sidebar_band();
    // The default sidebar, 340 logical px, at 2×.
    assert_eq!(band, 680.0);
    assert_eq!((r.left_dock(), r.left_inset()), (0.0, band));
    assert!(!r.file_dock_open());

    r.set_file_dock_open(true);
    assert!(r.file_dock_open());
    assert_eq!(
        r.sidebar_band(),
        band,
        "opening the dock moves no sidebar edge"
    );
    assert!(r.left_dock() > 0.0);
    assert_eq!(r.left_inset(), band + r.left_dock());

    r.set_file_dock_open(false);
    assert!(!r.file_dock_open());
    assert_eq!(
        (r.sidebar_band(), r.left_dock(), r.left_inset()),
        (band, 0.0, band)
    );
}

#[test]
fn the_dock_opens_only_at_its_minimum_width_in_physical_px() {
    let _g = serial();
    let Some(mut r) = headless(2400) else { return };
    r.set_file_dock_open(true);
    let min = FILE_DOCK_MIN_WIDTH * SCALE as f32;
    let floor = MIN_TERMINAL_COLS as f32 * r.cell_size().0;
    // The narrowest window that leaves the grid its floor and the dock its minimum.
    let edge = (r.sidebar_band() + floor + min).ceil() as u32;

    r.resize(edge - 1, FRAME_H);
    assert_eq!(r.left_dock(), 0.0, "one px short of the minimum: no dock");
    assert_eq!(r.left_inset(), r.sidebar_band());
    r.resize(edge, FRAME_H);
    assert_eq!(r.left_dock(), min, "at the edge the dock is its minimum");
    r.resize(2400, FRAME_H);
    assert_eq!(r.left_dock(), renderer::FILE_DOCK_WIDTH * SCALE as f32);
}

#[test]
fn the_sidebar_keeps_its_band_while_the_dock_is_open() {
    let _g = serial();
    let Some(mut r) = with_sidebar(2400) else {
        return;
    };
    let closed = r.capture(&blank(&r)).expect("the closed frame");
    let sidebar = rgb(closed.pixel(340, LOW_Y));
    let grid = rgb(closed.pixel(1500, LOW_Y));
    assert_ne!(sidebar, grid, "the sidebar's band and the grid differ");

    r.set_file_dock_open(true);
    let band = r.sidebar_band();
    let dock = r.left_dock();
    let open = r.capture(&blank(&r)).expect("the open frame");
    // The sidebar's own band, edge to edge, inside its 2 px right border.
    for x in [2, (band / 2.0) as u32, band as u32 - 10] {
        assert_eq!(rgb(open.pixel(x, LOW_Y)), sidebar, "the sidebar at x {x}");
    }
    // The dock's band is not the sidebar's: no dock layer here, so the grid shows.
    for x in [
        band as u32 + 2,
        (band + dock / 2.0) as u32,
        (band + dock) as u32 - 2,
    ] {
        assert_eq!(rgb(open.pixel(x, LOW_Y)), grid, "the dock's band at x {x}");
    }

    // The header reserves its height (the layer is not drawing collapsed).
    assert!(TabModelHandle::shared().with(|m| m.list_top) > 0.0);
    // And the card stays inside the band.
    let card = TabModelHandle::shared()
        .layout()
        .and_then(|l| l.card_rect(0))
        .expect("the card is laid out");
    assert!(
        card[0] > 0.0 && card[0] + card[2] < band,
        "card {card:?} in [0, {band})"
    );
    assert!(card[2] > band / 2.0, "card {card:?} spans the band");
}

#[test]
fn the_sidebar_band_is_empty_while_collapsed_with_the_dock_open_beside_it() {
    let _g = serial();
    let Some(mut r) = headless(2400) else { return };
    assert!(!r.sidebar_band_empty());
    r.set_file_dock_open(true);
    assert!(!r.sidebar_band_empty(), "an open dock collapses nothing");

    // The inset keeps the dock's band, so it is no longer a test for collapsed.
    r.set_sidebar_collapsed(true);
    assert!(r.sidebar_band_empty());
    assert!(r.sidebar_collapsed());
    assert_eq!(r.sidebar_band(), 0.0);
    assert!(r.left_dock() > 0.0);
    assert_eq!(r.left_inset(), r.left_dock());

    r.set_sidebar_collapsed(false);
    assert!(!r.sidebar_band_empty());
}

#[test]
fn the_header_stays_put_when_the_dock_opens() {
    // The header layer paints only the top strip, over the cards, so `LOW_Y` never sees it.
    let _g = serial();
    let Some(mut r) = with_sidebar(2400) else {
        return;
    };
    let closed = r.capture(&blank(&r)).expect("the closed frame");
    r.set_file_dock_open(true);
    let open = r.capture(&blank(&r)).expect("the open frame");
    let band = r.sidebar_band() as u32;
    let dock_end = r.left_inset() as u32;
    let strip = header_h(SCALE) as u32;
    let grid = rgb(closed.pixel(1500, LOW_Y));

    let ground = rgb(closed.pixel(2, 2));
    let icons = (0..strip)
        .flat_map(|y| (0..band).map(move |x| (x, y)))
        .filter(|&(x, y)| rgb(closed.pixel(x, y)) != ground)
        .count();
    assert!(icons > 100, "the strip has icons to compare: {icons} px");
    for y in 0..strip {
        for x in 0..band {
            assert_eq!(
                rgb(open.pixel(x, y)),
                rgb(closed.pixel(x, y)),
                "the header moved at ({x}, {y})"
            );
        }
        // Past the sidebar the dock's band begins, and no header reaches into it.
        for x in band + 2..dock_end {
            assert_eq!(
                rgb(open.pixel(x, y)),
                grid,
                "the header spilled to ({x}, {y})"
            );
        }
    }
}

#[test]
fn a_collapsed_sidebar_offers_its_restore_button_with_the_dock_open() {
    // The inset is the dock's here, so a header that read it would draw as expanded, over
    // an empty band: no restore button, and a header's height reserved above no cards.
    let _g = serial();
    let Some(mut r) = with_sidebar(2400) else {
        return;
    };
    r.set_file_dock_open(true);
    r.capture(&blank(&r)).expect("the expanded frame");
    assert!(TabModelHandle::shared().with(|m| m.list_top) > 0.0);

    r.set_sidebar_collapsed(true);
    assert!(r.left_inset() > 0.0, "the dock still holds its band");
    let f = r.capture(&blank(&r)).expect("the collapsed frame");
    assert_eq!(TabModelHandle::shared().with(|m| m.list_top), 0.0);
    let grid = rgb(f.pixel(1500, LOW_Y));
    let b = restore_button_rect(SCALE);
    let inked = (b.y as u32..(b.y + b.h) as u32)
        .flat_map(|y| (b.x as u32..(b.x + b.w) as u32).map(move |x| (x, y)))
        .filter(|&(x, y)| rgb(f.pixel(x, y)) != grid)
        .count() as f32;
    assert!(
        inked > b.w * b.h * 0.8,
        "the restore button fills its box: {inked} px of {}",
        b.w * b.h
    );
}
