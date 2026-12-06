//! The file viewer's published model — plain data the app hands the renderer
//! (`file-viewer` D11), shaped like [`crate::overview_model`].
//!
//! Everything here is already decided by the app: which rows are visible, already wrapped;
//! the runs with their colours and tabs already expanded to spaces; the tint ranges in those
//! expanded columns; the header, counter and message text. The renderer only lays it out
//! one column per narrow char and draws it. Nothing here names an app type.
//!
//! The app and [`crate::file_view_layer::FileViewLayer`] share the model through a
//! [`FileViewHandle`] (`Rc<RefCell<_>>`, single-threaded UI), as the overview shares its
//! model through `OverviewHandle`.

use std::cell::RefCell;
use std::rc::Rc;

/// What a column range of a row is tinted for (D8, D9, D11).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tint {
    /// Inside the document selection.
    Selection,
    /// A search match on screen.
    Match,
    /// The current search match, drawn more strongly than [`Tint::Match`].
    CurrentMatch,
    /// A row of the line an `OpenFile { line: Some(n) }` targeted, until the viewer closes.
    TargetLine,
}

/// One visible display row, already wrapped (D5, D11).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewRow {
    /// The 1-based line number in the gutter, on a line's first row; `None` on a
    /// soft-wrap continuation row, whose gutter is blank.
    pub gutter: Option<u32>,
    /// The row's text as coloured runs, tabs **already expanded** to spaces, so the
    /// renderer lays out one column per narrow char and two per wide one.
    pub runs: Vec<(String, [u8; 3])>,
    /// Half-open `start..end` column ranges, in the expanded columns of `runs`.
    pub tints: Vec<(u16, u16, Tint)>,
}

/// The open search bar on the bottom row (D4, D5, D11).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchBar {
    /// The committed query, drawn after `Find: `.
    pub query: String,
    /// The IME composition, drawn after `query` in the foreground at 50%. Never searched.
    pub preedit: String,
    /// The finished `{i}/{n}`, `{i}/10000+` or `no matches` text.
    pub counter: String,
    /// The next printable text or commit replaces `query` rather than appending to it.
    pub replace_on_type: bool,
}

/// The viewer's colours, filled by the app from the highlighting theme (D7, D11), since
/// the renderer cannot import the app's `highlight.rs`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ViewTheme {
    pub background: [u8; 3],
    pub foreground: [u8; 3],
    pub gutter: [u8; 3],
    pub selection: [u8; 3],
    pub find_match: [u8; 3],
    pub current_match: [u8; 3],
    pub target_line: [u8; 3],
}

/// Everything the layer draws (D11).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileViewModel {
    /// Hidden draws nothing.
    pub visible: bool,
    /// Row 0: the `~`-shortened path, the language name and `N lines`.
    pub header: String,
    /// Only the visible text rows, top to bottom.
    pub rows: Vec<ViewRow>,
    /// The bottom row, when the search bar is open.
    pub search_bar: Option<SearchBar>,
    /// A centred message (`Loading…` or a failure, D9) drawn instead of rows.
    pub message: Option<String>,
    pub theme: ViewTheme,
    /// Bumped by the app on every change; part of the layer's cache key.
    pub revision: u64,
    /// The gutter's width in columns, `digits(last line) + 2` (D5) — the column the text
    /// starts at. The app sets it because only the app knows the last line: the widest
    /// **visible** number is narrower whenever the file's end is off screen, and deriving
    /// from it would slide the text sideways as the view scrolls past line 99. `0` means
    /// "not given", and the layer falls back to the widest visible number + 2.
    pub gutter_cols: u16,
}

impl FileViewModel {
    /// The gutter width the layer draws with: [`FileViewModel::gutter_cols`], or, when that
    /// is `0`, the widest visible line number's digits + 2 (at least one digit).
    pub fn gutter_width(&self) -> u16 {
        if self.gutter_cols > 0 {
            return self.gutter_cols;
        }
        let widest = self.rows.iter().filter_map(|r| r.gutter).max().unwrap_or(0);
        digits(widest) + 2
    }
}

/// Decimal digits of `n`, `digits(0) == 1`.
pub(crate) fn digits(n: u32) -> u16 {
    let mut d = 1;
    let mut n = n / 10;
    while n > 0 {
        d += 1;
        n /= 10;
    }
    d
}

#[derive(Default)]
struct Shared {
    model: FileViewModel,
    /// Layer rebuilds of its instance buffers — one per cache-key change.
    uploads: u64,
}

/// What the app and the layer share. Cheap to clone.
#[derive(Clone, Default)]
pub struct FileViewHandle {
    inner: Rc<RefCell<Shared>>,
}

impl FileViewHandle {
    pub fn new() -> FileViewHandle {
        FileViewHandle::default()
    }

    /// Replace the model. The app bumps [`FileViewModel::revision`] on every change, and
    /// the layer keys its rebuild on that, not on a comparison of the model.
    pub fn set(&self, model: FileViewModel) {
        self.inner.borrow_mut().model = model;
    }

    pub fn model(&self) -> FileViewModel {
        self.inner.borrow().model.clone()
    }

    /// The current model's revision.
    pub fn revision(&self) -> u64 {
        self.inner.borrow().model.revision
    }

    /// How many times the layer rebuilt its instance buffers. An unchanged visible frame
    /// does not advance it (D11, R11.4).
    pub fn upload_count(&self) -> u64 {
        self.inner.borrow().uploads
    }

    /// The layer's call: one rebuild happened.
    pub(crate) fn record_upload(&self) {
        if let Ok(mut s) = self.inner.try_borrow_mut() {
            s.uploads += 1;
        }
    }

    /// Run `f` on the model **without cloning it** — the layer reads `visible` and
    /// `revision` on every frame at 60 fps, and a clone would copy every row each time.
    /// `None` if the model is borrowed mutably right now (the frame skips).
    pub(crate) fn with_model<R>(&self, f: impl FnOnce(&FileViewModel) -> R) -> Option<R> {
        self.inner.try_borrow().ok().map(|s| f(&s.model))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clone_shares_the_model_and_its_revision() {
        let app = FileViewHandle::new();
        let layer = app.clone();
        app.set(FileViewModel {
            visible: true,
            header: "~/a.rs".into(),
            revision: 7,
            ..FileViewModel::default()
        });
        assert_eq!(layer.revision(), 7);
        assert_eq!(layer.model().header, "~/a.rs");
        assert!(layer.model().visible);
    }

    #[test]
    fn digits_counts_decimal_places() {
        assert_eq!(digits(0), 1);
        assert_eq!(digits(9), 1);
        assert_eq!(digits(10), 2);
        assert_eq!(digits(99), 2);
        assert_eq!(digits(100), 3);
        assert_eq!(digits(u32::MAX), 10);
    }

    #[test]
    fn gutter_width_prefers_the_apps_value_and_else_derives_from_visible_rows() {
        let row = |n| ViewRow {
            gutter: n,
            ..ViewRow::default()
        };
        let mut m = FileViewModel {
            rows: vec![row(Some(9)), row(None), row(Some(10))],
            ..FileViewModel::default()
        };
        // Derived: the widest visible number (10, two digits) + 2.
        assert_eq!(m.gutter_width(), 4);
        // Given: the app's value wins even when the visible numbers are narrower.
        m.gutter_cols = 7;
        assert_eq!(m.gutter_width(), 7);
        // No numbers at all (one long wrapped line on screen): one digit + 2.
        let blank = FileViewModel {
            rows: vec![row(None)],
            ..FileViewModel::default()
        };
        assert_eq!(blank.gutter_width(), 3);
    }

    #[test]
    fn with_model_reads_without_cloning() {
        let h = FileViewHandle::new();
        h.set(FileViewModel {
            visible: true,
            revision: 3,
            ..FileViewModel::default()
        });
        assert_eq!(h.with_model(|m| (m.visible, m.revision)), Some((true, 3)));
    }

    #[test]
    fn upload_count_counts_recorded_rebuilds() {
        let app = FileViewHandle::new();
        let layer = app.clone();
        assert_eq!(app.upload_count(), 0);
        layer.record_upload();
        layer.record_upload();
        assert_eq!(app.upload_count(), 2);
    }
}
