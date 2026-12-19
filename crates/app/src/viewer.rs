//! The file viewer overlay (`file-viewer` D1, D4, D5, D8, D9, D11): a full-window,
//! read-only view of one file, opened by ⌘-clicking a path in the terminal or from the file
//! tree (`file-tree-browser` D9).
//!
//! **Shape.** Priority 400, above the overview's 300, and [`Overlay::covers_window`]: while
//! visible it owns every key, press, wheel and hover. It is visible exactly while it holds a
//! [`View`] — one per open — and Esc (with the search bar closed) is the only way to close
//! it (D4).
//!
//! **Threads.** Each `OpenFile` spawns one worker (`file_doc::spawn_worker`, D6) that reads,
//! lays out, highlights and searches; this overlay only drains its channel in
//! [`Overlay::poll`] and looks rows up in the worker's [`RowMap`]. Results carrying a stale
//! `seq` are dropped there, and a close (`Requests::close`, then dropping the receiver)
//! guarantees nothing from the old worker reaches a later open.
//!
//! **Units** (D11). Selection, search matches and the scroll anchor are `(line, char)`; the
//! published rows carry **columns**, tabs already expanded by `file_doc::char_cols`, the
//! same rule the worker laid the rows out with.
//!
//! **Publishing.** Every input ends in [`FileViewerOverlay::publish`], which rebuilds the
//! model's visible rows, compares it with the last published one, and bumps `revision`
//! only when something changed — so the layer's cache (D11) rebuilds exactly then.

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};

use renderer::file_view_layer::FileViewLayer;
use renderer::file_view_model::{
    FileViewHandle, FileViewModel, SearchBar, Tint, ViewRow, ViewTheme,
};
use renderer::DrawLayer;
use unicode_width::UnicodeWidthChar;
use winit::keyboard::{Key, NamedKey};

use crate::file_doc::{
    self, char_cols, LoadError, Match, Open, Requests, RowMap, Spans, WorkerResult,
};
use crate::input::{self, WheelDelta};
use crate::seam::{AppCtx, Handled, KeyInput, Overlay, OverlayCommand, WindowCells};

/// Above the overview (300), the rename field (200) and the ai-monitor (100) (D1).
const PRIORITY: i32 = 400;

/// Shown centred from the open until the document or a failure arrives (D9).
const LOADING: &str = "Loading…";
/// Appended to the header once the worker has died with a document on screen (D9).
const STOPPED: &str = "highlighting and search stopped";
/// The search counter after that, for a query the dead worker never answered (D9).
const SEARCH_UNAVAILABLE: &str = "search unavailable";

/// A document position: `(line, char)`, both 0-based (D11).
type Pos = (usize, usize);

/// Reads the clipboard's text for Cmd+V into the query (D4).
type ClipboardReader = Box<dyn Fn() -> Option<String>>;
/// Writes the selection's text for Cmd+C (D8).
type CopySink = Box<dyn Fn(&str)>;

/// The viewer. Registered first in `feature_overlays`, at priority 400 (D1).
pub struct FileViewerOverlay {
    /// Handed to each worker, which calls it after every result (the overview's
    /// `flow_wake` shape).
    wake: file_doc::Wake,
    handle: FileViewHandle,
    /// The window in cells, from the last `OpenFile` or `WindowCells` (D5).
    cells: WindowCells,
    /// The open file. `Some` exactly while the viewer is visible.
    view: Option<View>,
    /// D7's colours, read from the theme on the first open rather than at registration,
    /// so launching the app never pays for loading the theme set.
    theme: Option<ViewTheme>,
    /// The wheel's sub-row remainder (the grid's `wheel_lines` rule).
    wheel_accum: f32,
    /// The model last handed to the layer; `publish` bumps its revision on a change.
    published: FileViewModel,
    read_clipboard: ClipboardReader,
    write_clipboard: CopySink,
    #[cfg(test)]
    test: TestHooks,
}

impl FileViewerOverlay {
    /// `wake` is called by the worker when a result is ready, as the overview's
    /// `flow_wake` is; `handle` is the model the layer draws.
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>, handle: FileViewHandle) -> FileViewerOverlay {
        FileViewerOverlay {
            wake,
            handle,
            cells: WindowCells {
                cols: 80,
                rows: 24,
                cell: [0.0, 0.0],
            },
            view: None,
            theme: None,
            wheel_accum: 0.0,
            published: FileViewModel::default(),
            read_clipboard: Box::new(crate::clipboard::read_clipboard_string),
            write_clipboard: Box::new(crate::copy::write_clipboard_string),
            #[cfg(test)]
            test: TestHooks::default(),
        }
    }

    /// Replace the clipboard reader Cmd+V uses in the search bar (D4). The default reads
    /// the general pasteboard.
    pub fn with_clipboard_reader(
        mut self,
        read: impl Fn() -> Option<String> + 'static,
    ) -> FileViewerOverlay {
        self.read_clipboard = Box::new(read);
        self
    }

    /// Replace the sink Cmd+C writes the selection to (D8). The default writes the general
    /// pasteboard.
    pub fn with_copy_sink(mut self, write: impl Fn(&str) + 'static) -> FileViewerOverlay {
        self.write_clipboard = Box::new(write);
        self
    }

    /// Start one open (D6, D9): close any previous worker, then spawn a fresh one. A spawn
    /// failure is logged once and shown as `Cannot open {name}: no thread available`.
    fn open(&mut self, path: PathBuf, line: Option<u32>, cells: WindowCells) {
        self.close_worker();
        self.cells = cells;
        self.wheel_accum = 0.0;
        if self.theme.is_none() {
            self.theme = Some(crate::highlight::view_theme());
        }
        let requests = Arc::new(Requests::default());
        let (tx, rx) = mpsc::channel();
        let open = Open::new(path.clone(), cells.cols);
        #[cfg(test)]
        let open = match &self.test.open_hook {
            Some(hook) => hook(open),
            None => open,
        };
        #[cfg(test)]
        {
            self.test.tx = Some(tx.clone());
            self.test.requests = Some(Arc::clone(&requests));
        }
        #[cfg(test)]
        let spawned = if self.test.fail_spawn {
            Err(std::io::Error::other("spawn refused by the test"))
        } else {
            file_doc::spawn_worker(open, Arc::clone(&requests), tx, Arc::clone(&self.wake))
        };
        #[cfg(not(test))]
        let spawned =
            file_doc::spawn_worker(open, Arc::clone(&requests), tx, Arc::clone(&self.wake));
        let mut view = View::new(path, line, requests, cells.cols);
        match spawned {
            Ok(_handle) => {
                #[cfg(test)]
                {
                    self.test.worker = Some(_handle);
                }
                view.rx = Some(rx);
            }
            Err(error) => {
                tracing::warn!(
                    path = %view.path.display(),
                    %error,
                    "file viewer: cannot start the worker thread"
                );
                view.message = Some(LoadError::NoThread.message_for(&view.path));
            }
        }
        self.view = Some(view);
    }

    /// D6's close: set `closed` and wake the worker, then drop the receiver with the view.
    fn close_worker(&mut self) {
        if let Some(view) = self.view.take() {
            view.requests.close();
        }
    }

    /// Hide the viewer (Esc, D4).
    fn close(&mut self) {
        self.close_worker();
        self.wheel_accum = 0.0;
    }

    /// The window's size or cell size changed (D5). A changed column count asks the worker
    /// for a relayout; until it arrives the old map keeps drawing.
    fn resize(&mut self, cells: WindowCells) {
        self.cells = cells;
        if let Some(view) = self.view.as_mut() {
            if view.requested_cols != cells.cols {
                view.put_layout(cells.cols);
            }
        }
    }

    /// Rebuild the model and hand it to the layer if it changed, bumping `revision` (D11).
    /// Returns whether it changed.
    fn publish(&mut self) -> bool {
        let mut model = match &self.view {
            Some(view) => view.model(self.cells, self.theme.unwrap_or_default()),
            None => FileViewModel::default(),
        };
        model.revision = self.published.revision;
        if model == self.published {
            return false;
        }
        model.revision += 1;
        self.published = model.clone();
        self.handle.set(model);
        true
    }
}

impl Overlay for FileViewerOverlay {
    fn priority(&self) -> i32 {
        PRIORITY
    }

    fn visible(&self) -> bool {
        self.view.is_some()
    }

    /// D4. Hidden, every key is someone else's (the viewer has no chord of its own). Open,
    /// every key is consumed, including Cmd chords the viewer does not use, so the tab under
    /// it cannot close or switch.
    fn on_key(&mut self, input: &KeyInput, ctx: &mut AppCtx) -> Handled {
        let outcome = match self.view.as_mut() {
            Some(view) => view.key(
                input,
                self.cells,
                &*self.read_clipboard,
                &*self.write_clipboard,
            ),
            None => return Handled::Passthrough,
        };
        if outcome == KeyOutcome::Close {
            self.close();
        }
        if self.publish() {
            ctx.request_redraw();
        }
        Handled::Consumed
    }

    /// D4/D5: `OpenFile` and `WindowCells` are the viewer's, visible or not; IME text is
    /// swallowed while it is visible (and edits an open search bar). Everything else —
    /// `RestoreMonitor`, `BeginRename`, and `Cancel`, which does not close a viewer showing a
    /// file rather than a tab — passes through.
    fn on_command(&mut self, cmd: &OverlayCommand) -> Handled {
        match cmd {
            OverlayCommand::OpenFile {
                path, line, cells, ..
            } => {
                self.open(path.clone(), *line, *cells);
                self.publish();
                Handled::Consumed
            }
            OverlayCommand::WindowCells(cells) => {
                self.resize(*cells);
                self.publish();
                Handled::Consumed
            }
            OverlayCommand::ImeCommit(text) => match self.view.as_mut() {
                Some(view) => {
                    view.ime_commit(text);
                    self.publish();
                    Handled::Consumed
                }
                None => Handled::Passthrough,
            },
            OverlayCommand::ImePreedit(text) => match self.view.as_mut() {
                Some(view) => {
                    view.ime_preedit(text);
                    self.publish();
                    Handled::Consumed
                }
                None => Handled::Passthrough,
            },
            _ => Handled::Passthrough,
        }
    }

    fn covers_window(&self) -> bool {
        true
    }

    /// Three rows per line notch, trackpad pixels by the cell height — the grid's
    /// `wheel_lines` rule (D4). Positive wheel moves toward the top. Always consumed while
    /// open.
    fn on_wheel(&mut self, delta: WheelDelta, cell_h: f32) -> Handled {
        let Some(view) = self.view.as_mut() else {
            return Handled::Passthrough;
        };
        let lines = input::wheel_lines(delta, cell_h, &mut self.wheel_accum);
        if lines != 0 {
            view.scroll(-(lines as isize), self.cells);
        }
        self.publish();
        Handled::Consumed
    }

    /// D8: a press starts a selection at the text position under it (the gutter and the
    /// header clamp to the nearest one).
    fn on_press(&mut self, point: [f32; 2], ctx: &mut AppCtx) -> Handled {
        let Some(view) = self.view.as_mut() else {
            return Handled::Passthrough;
        };
        view.press(point, self.cells);
        if self.publish() {
            ctx.request_redraw();
        }
        Handled::Consumed
    }

    /// D8: a move with the button down extends the selection, scrolling a row per event
    /// while the pointer is above or below the text area.
    fn on_hover(&mut self, point: Option<[f32; 2]>) {
        let (Some(view), Some(point)) = (self.view.as_mut(), point) else {
            return;
        };
        if view.drag.is_some() {
            view.drag_to(point, self.cells);
            self.publish();
        }
    }

    /// D8: the release ends the selection; one that never left its press point clears it.
    fn on_release(&mut self, point: [f32; 2]) {
        if let Some(view) = self.view.as_mut() {
            view.release(point, self.cells);
            self.publish();
        }
    }

    fn layer(&self) -> Box<dyn DrawLayer> {
        Box::new(FileViewLayer::new(self.handle.clone()))
    }

    /// Drain the worker's channel (D6), dropping results whose `seq` is stale.
    ///
    /// A channel that disconnects while the open is live means the worker died without a
    /// word — a panic in syntect, fancy-regex or two-face — since a worker leaves on its own
    /// only after a `Failed` (which drops `rx`) or a close (which drops the view). That is
    /// shown, never left as `Loading…` forever (the Constraints: never a panic or silence).
    fn poll(&mut self) -> bool {
        let Some(view) = self.view.as_mut() else {
            return false;
        };
        let Some(rx) = &view.rx else {
            return false;
        };
        let mut results = Vec::new();
        let mut disconnected = false;
        loop {
            match rx.try_recv() {
                Ok(result) => results.push(result),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if results.is_empty() && !disconnected {
            return false;
        }
        for result in results {
            view.apply(result, self.cells);
        }
        if disconnected && view.rx.is_some() && !view.requests.is_closed() {
            view.worker_lost();
            #[cfg(test)]
            {
                self.test.lost += 1;
            }
        }
        self.publish()
    }
}

/// What a key asks of the overlay beyond the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyOutcome {
    Stay,
    Close,
}

/// The document as the overlay holds it, once the worker has sent it.
struct Doc {
    lines: Arc<[String]>,
    language: String,
    rows: RowMap,
    /// The **window** columns `rows` was laid out for.
    map_cols: u16,
    /// Spans for lines `0..spans.len()`, in arrival order; later lines are unhighlighted.
    spans: Vec<Spans>,
}

impl Doc {
    fn text_width(&self) -> usize {
        usize::from(RowMap::text_width(self.map_cols, self.lines.len()))
    }

    fn gutter(&self) -> u16 {
        RowMap::gutter_width(self.lines.len())
    }

    /// Row `r`'s line, start char and end char (`None`: to the end of the line). Unlike
    /// `RowMap::row_range` it never counts a line's chars, which on a 16 MiB one-line file
    /// would cost a full scan per row.
    fn row(&self, r: usize) -> Option<(usize, usize, Option<usize>)> {
        let &(line, start) = self.rows.rows.get(r)?;
        let end = match self.rows.rows.get(r + 1) {
            Some(&(next, next_start)) if next == line => Some(next_start),
            _ => None,
        };
        Some((line, start, end))
    }

    /// Row `r`'s chars and every later one on its line, as `(char index, char)`. The line is
    /// sliced at the row's **byte** start, which the worker recorded in the `RowMap`, so
    /// nothing before the row is walked: a row near the end of a 16 MiB one-line file costs
    /// its own chars, not the millions ahead of it. A row the map has no byte start for (or
    /// one off a char boundary) yields nothing rather than panicking.
    fn chars_from(&self, r: usize) -> impl Iterator<Item = (usize, char)> + '_ {
        let (start, text) = match (self.rows.rows.get(r), self.rows.byte_start(r)) {
            (Some(&(line, start)), Some(byte)) => (
                start,
                self.lines
                    .get(line)
                    .and_then(|t| t.get(byte..))
                    .unwrap_or(""),
            ),
            _ => (0, ""),
        };
        text.chars()
            .inspect(walked)
            .enumerate()
            .map(move |(k, c)| (start + k, c))
    }

    /// The position after the last char of the last line.
    fn end(&self) -> Pos {
        let last = self.lines.len().saturating_sub(1);
        (last, self.lines.get(last).map_or(0, |l| l.chars().count()))
    }

    /// The text between two positions: lines joined with `\n`, no newline at a soft wrap,
    /// tabs as `\t` (D8).
    fn text(&self, from: Pos, to: Pos) -> String {
        let mut out = String::new();
        for line in from.0..=to.0.min(self.lines.len().saturating_sub(1)) {
            if line > from.0 {
                out.push('\n');
            }
            let text = &self.lines[line];
            let start = if line == from.0 { from.1 } else { 0 };
            let end = if line == to.0 { to.1 } else { usize::MAX };
            out.extend(text.chars().skip(start).take(end.saturating_sub(start)));
        }
        out
    }
}

/// The search bar and its results (D4, D11). Kept across the bar's close within one open.
#[derive(Default)]
struct Search {
    open: bool,
    query: String,
    preedit: String,
    replace_on_type: bool,
    /// The latest search put; a `Matches` with another `seq` is stale.
    seq: u64,
    /// The latest accepted results, sorted by `(line, start)`.
    matches: Vec<Match>,
    capped: bool,
    current: Option<usize>,
    /// Whether results for a non-empty query have arrived, so `no matches` is not shown
    /// before the worker has answered.
    answered: bool,
    #[cfg(test)]
    puts: usize,
}

impl Search {
    /// The finished counter text (D11): `{i}/{n}`, `{i}/10000+`, `no matches`, or nothing
    /// while there is no query or no answer yet.
    fn counter(&self) -> String {
        if self.query.is_empty() || !self.answered {
            return String::new();
        }
        if self.matches.is_empty() {
            return "no matches".to_owned();
        }
        let i = self.current.map_or(1, |c| c + 1);
        if self.capped {
            format!("{i}/{}+", self.matches.len())
        } else {
            format!("{i}/{}", self.matches.len())
        }
    }
}

/// One open file and everything the viewer does with it.
struct View {
    path: PathBuf,
    requests: Arc<Requests>,
    /// The worker's results. `None` when the worker never started or has failed.
    rx: Option<mpsc::Receiver<WorkerResult>>,
    doc: Option<Doc>,
    /// A failure message (D9), shown instead of rows.
    message: Option<String>,
    /// The 1-based line `OpenFile` asked for (D9), placed once the document arrives.
    target: Option<u32>,
    /// That line, 0-based and clamped, tinted until the viewer closes.
    target_line: Option<usize>,
    /// The top row's `(line, start char)` (D5): survives a relayout.
    anchor: Pos,
    layout_seq: u64,
    /// The window columns the latest layout (the open's, or a relayout) was asked for.
    requested_cols: u16,
    search: Search,
    /// `(anchor, head)` in document positions; empty selections are `None`.
    selection: Option<(Pos, Pos)>,
    /// Where the press that is still down started.
    drag: Option<Pos>,
    /// The worker died after the document was shown (see `worker_lost`): the document
    /// stays, and the header and search counter say what stopped.
    stopped: bool,
}

impl View {
    fn new(path: PathBuf, target: Option<u32>, requests: Arc<Requests>, cols: u16) -> View {
        View {
            path,
            requests,
            rx: None,
            doc: None,
            message: None,
            target,
            target_line: None,
            anchor: (0, 0),
            layout_seq: 0,
            requested_cols: cols,
            search: Search::default(),
            selection: None,
            drag: None,
            stopped: false,
        }
    }

    // ---- the worker's results ----

    fn apply(&mut self, result: WorkerResult, cells: WindowCells) {
        match result {
            WorkerResult::Document(d) => {
                let lines = d.lines.len();
                self.doc = Some(Doc {
                    lines: d.lines,
                    language: d.language,
                    rows: d.rows,
                    map_cols: d.cols,
                    spans: Vec::new(),
                });
                self.anchor = (0, 0);
                if let (Some(n), true) = (self.target, lines > 0) {
                    let line = (n.max(1) as usize - 1).min(lines - 1);
                    self.target_line = Some(line);
                    self.place((line, 0), cells);
                }
            }
            WorkerResult::Highlighted { from, spans } => {
                if let Some(doc) = self.doc.as_mut() {
                    for (k, s) in spans.into_iter().enumerate() {
                        let at = from + k;
                        if at < doc.spans.len() {
                            doc.spans[at] = s;
                        } else if at == doc.spans.len() {
                            doc.spans.push(s);
                        }
                    }
                }
            }
            WorkerResult::Relayout { seq, rows, cols } => {
                if seq == self.layout_seq {
                    if let Some(doc) = self.doc.as_mut() {
                        doc.rows = rows;
                        doc.map_cols = cols;
                    }
                }
            }
            WorkerResult::Matches { seq, list, capped } => {
                if seq == self.search.seq && !self.search.query.is_empty() {
                    self.accept_matches(list, capped, cells);
                }
            }
            WorkerResult::Failed(error) => {
                self.message = Some(error.message_for(&self.path));
                self.rx = None;
            }
        }
    }

    /// The worker's channel disconnected while this open was live (see `poll`): log it once
    /// and stop listening. With nothing on screen yet it is D9's `Cannot read {name}`; a
    /// document already shown stays, and the header and search counter say that its
    /// highlighting and search stopped (never silence, the Constraints).
    fn worker_lost(&mut self) {
        self.rx = None;
        if self.doc.is_none() && self.message.is_none() {
            tracing::warn!(
                path = %self.path.display(),
                "file viewer: the worker stopped before the file was read"
            );
            self.message = Some(LoadError::Unreadable.message_for(&self.path));
        } else {
            tracing::warn!(
                path = %self.path.display(),
                "file viewer: the worker stopped; highlighting and search stop with it"
            );
            self.stopped = true;
        }
    }

    /// D11: the current match is the first at or after the top row's anchor, wrapping to
    /// the first; one off screen is placed a third of the way down. With the bar closed
    /// (Esc before the answer came) the matches are kept for Cmd+G, but the view does not
    /// move under a hidden bar.
    fn accept_matches(&mut self, list: Vec<Match>, capped: bool, cells: WindowCells) {
        let top_pos = self.top_pos(cells);
        self.search.matches = list;
        self.search.capped = capped;
        self.search.answered = true;
        self.search.current = if self.search.matches.is_empty() {
            None
        } else {
            let at = self
                .search
                .matches
                .partition_point(|&(line, start, _)| (line, start) < top_pos);
            Some(if at < self.search.matches.len() {
                at
            } else {
                0
            })
        };
        if !self.search.open {
            return;
        }
        if let Some(i) = self.search.current {
            let (line, start, _) = self.search.matches[i];
            if !self.on_screen((line, start), cells) {
                self.place((line, start), cells);
            }
        }
    }

    fn put_layout(&mut self, cols: u16) {
        self.layout_seq += 1;
        self.requested_cols = cols;
        self.requests.put_layout(self.layout_seq, cols);
    }

    // ---- scrolling (D5) ----

    /// The text rows between the header and the bottom (or the open search bar).
    fn text_rows(&self, cells: WindowCells) -> usize {
        usize::from(cells.rows.saturating_sub(1 + u16::from(self.search.open)))
    }

    fn max_top(&self, cells: WindowCells) -> usize {
        self.doc
            .as_ref()
            .map_or(0, |d| d.rows.len().saturating_sub(self.text_rows(cells)))
    }

    /// The top display row: the anchor's row, clamped to the scroll range.
    fn top(&self, cells: WindowCells) -> usize {
        self.doc.as_ref().map_or(0, |d| {
            d.rows
                .row_of(self.anchor.0, self.anchor.1)
                .min(self.max_top(cells))
        })
    }

    /// The `(line, start char)` of the top row as drawn.
    fn top_pos(&self, cells: WindowCells) -> Pos {
        let top = self.top(cells);
        self.doc
            .as_ref()
            .and_then(|d| d.rows.rows.get(top).copied())
            .unwrap_or((0, 0))
    }

    fn set_top(&mut self, row: usize, cells: WindowCells) {
        let row = row.min(self.max_top(cells));
        if let Some(&pos) = self.doc.as_ref().and_then(|d| d.rows.rows.get(row)) {
            self.anchor = pos;
        }
    }

    fn scroll(&mut self, by: isize, cells: WindowCells) {
        let top = self.top(cells);
        self.set_top(top.saturating_add_signed(by), cells);
    }

    /// Put `pos`'s row a third of the way down the text area, clamped (D9, D11).
    fn place(&mut self, pos: Pos, cells: WindowCells) {
        let Some(row) = self.doc.as_ref().map(|d| d.rows.row_of(pos.0, pos.1)) else {
            return;
        };
        self.set_top(row.saturating_sub(self.text_rows(cells) / 3), cells);
    }

    fn on_screen(&self, pos: Pos, cells: WindowCells) -> bool {
        let Some(doc) = &self.doc else {
            return false;
        };
        let row = doc.rows.row_of(pos.0, pos.1);
        let top = self.top(cells);
        row >= top && row < top + self.text_rows(cells)
    }

    // ---- keys (D4) ----

    fn key(
        &mut self,
        input: &KeyInput,
        cells: WindowCells,
        read: &dyn Fn() -> Option<String>,
        write: &dyn Fn(&str),
    ) -> KeyOutcome {
        let mods = input.mods;
        if input.key == Key::Named(NamedKey::Escape) {
            if self.search.open {
                self.close_bar();
                return KeyOutcome::Stay;
            }
            return KeyOutcome::Close;
        }
        if mods.super_key() {
            if !mods.control_key() && !mods.alt_key() {
                self.cmd_key(input, cells, read, write);
            }
            return KeyOutcome::Stay;
        }
        if mods.control_key() {
            return KeyOutcome::Stay;
        }
        if self.search.open {
            match &input.key {
                Key::Named(NamedKey::Enter) => {
                    self.step(!mods.shift_key(), cells);
                    return KeyOutcome::Stay;
                }
                Key::Named(NamedKey::Backspace) => {
                    self.backspace();
                    return KeyOutcome::Stay;
                }
                Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
                    return KeyOutcome::Stay;
                }
                _ => {}
            }
            if self.scroll_key(input, cells, false) {
                return KeyOutcome::Stay;
            }
            if let Some(text) = printable(input) {
                self.type_text(text);
            }
            return KeyOutcome::Stay;
        }
        self.scroll_key(input, cells, true);
        KeyOutcome::Stay
    }

    /// Cmd+F, Cmd+(Shift+)G, Cmd+A, Cmd+C, Cmd+V and Cmd+↑/↓; every other Cmd chord is
    /// swallowed by the caller. F, A, C and V take no Shift, so Cmd+Shift+F (the overview's
    /// chord) is swallowed rather than read as Find.
    fn cmd_key(
        &mut self,
        input: &KeyInput,
        cells: WindowCells,
        read: &dyn Fn() -> Option<String>,
        write: &dyn Fn(&str),
    ) {
        let shift = input.mods.shift_key();
        match &input.key {
            Key::Character(s) if s.eq_ignore_ascii_case("g") => self.find_next(!shift, cells),
            Key::Character(_) if shift => {}
            Key::Character(s) if s.eq_ignore_ascii_case("f") => self.find(),
            Key::Character(s) if s.eq_ignore_ascii_case("a") => self.select_all(),
            Key::Character(s) if s.eq_ignore_ascii_case("c") => self.copy(write),
            Key::Character(s) if s.eq_ignore_ascii_case("v") && self.search.open => {
                self.paste(read);
            }
            Key::Named(NamedKey::ArrowUp) => self.set_top(0, cells),
            Key::Named(NamedKey::ArrowDown) => self.set_top(usize::MAX, cells),
            _ => {}
        }
    }

    /// ↑/↓ by a row, PgUp/PgDn by a page less one row, Home/End to the ends, and — only
    /// when `space_pages`, i.e. the bar is closed — Space / Shift+Space by a page.
    fn scroll_key(&mut self, input: &KeyInput, cells: WindowCells, space_pages: bool) -> bool {
        let page = self.text_rows(cells).saturating_sub(1).max(1) as isize;
        match &input.key {
            Key::Named(NamedKey::ArrowUp) => self.scroll(-1, cells),
            Key::Named(NamedKey::ArrowDown) => self.scroll(1, cells),
            Key::Named(NamedKey::PageUp) => self.scroll(-page, cells),
            Key::Named(NamedKey::PageDown) => self.scroll(page, cells),
            Key::Named(NamedKey::Home) => self.set_top(0, cells),
            Key::Named(NamedKey::End) => self.set_top(usize::MAX, cells),
            Key::Named(NamedKey::Space) if space_pages => {
                let by = if input.mods.shift_key() { -page } else { page };
                self.scroll(by, cells);
            }
            _ => return false,
        }
        true
    }

    // ---- the search bar (D4, D11) ----

    /// Cmd+F: open the bar, or mark an open bar's query replace-on-type. Reopening with a
    /// kept query marks it too, and searches again.
    fn find(&mut self) {
        if self.search.open {
            self.search.replace_on_type = !self.search.query.is_empty();
            return;
        }
        self.search.open = true;
        if !self.search.query.is_empty() {
            self.search.replace_on_type = true;
            self.query_changed();
        }
    }

    /// Cmd+G / Cmd+Shift+G: the next or previous match, reopening a closed bar when there
    /// is a query. With no query they do nothing.
    fn find_next(&mut self, forward: bool, cells: WindowCells) {
        if self.search.query.is_empty() {
            return;
        }
        self.search.open = true;
        self.step(forward, cells);
    }

    /// Move the current match, wrapping at the ends; scroll only when it is off screen.
    fn step(&mut self, forward: bool, cells: WindowCells) {
        let n = self.search.matches.len();
        if n == 0 {
            return;
        }
        let i = match self.search.current {
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None => 0,
        };
        self.search.current = Some(i);
        let (line, start, _) = self.search.matches[i];
        if !self.on_screen((line, start), cells) {
            self.place((line, start), cells);
        }
    }

    /// Esc on an open bar: hide it and the match tints, keep the query and the results.
    fn close_bar(&mut self) {
        self.search.open = false;
        self.search.preedit.clear();
        self.search.replace_on_type = false;
    }

    /// Typed or pasted text: replaces a query marked replace-on-type, else appends.
    fn type_text(&mut self, text: &str) {
        if self.search.replace_on_type {
            self.search.query.clear();
            self.search.replace_on_type = false;
        }
        self.search.query.push_str(text);
        self.query_changed();
    }

    fn backspace(&mut self) {
        if self.search.replace_on_type {
            self.search.replace_on_type = false;
            if self.search.query.is_empty() {
                return;
            }
            self.search.query.clear();
        } else if self.search.query.pop().is_none() {
            return;
        }
        self.query_changed();
    }

    /// Cmd+V: the clipboard's first line, a trailing `\r` stripped (D4).
    fn paste(&mut self, read: &dyn Fn() -> Option<String>) {
        let Some(text) = read() else {
            return;
        };
        let first = text.split('\n').next().unwrap_or("");
        let first = first.strip_suffix('\r').unwrap_or(first);
        if !first.is_empty() {
            self.type_text(first);
        }
    }

    fn ime_commit(&mut self, text: &str) {
        if self.search.open {
            self.search.preedit.clear();
            if !text.is_empty() {
                self.type_text(text);
            }
        }
    }

    /// Shown after the query, never searched (D4).
    fn ime_preedit(&mut self, text: &str) {
        if self.search.open {
            text.clone_into(&mut self.search.preedit);
        }
    }

    /// Every change to the committed query sends a search; an empty one clears the matches
    /// (D4). The `seq` moves either way, so an answer still in flight is dropped.
    fn query_changed(&mut self) {
        self.search.seq += 1;
        if self.search.query.is_empty() {
            self.search.matches.clear();
            self.search.capped = false;
            self.search.current = None;
            self.search.answered = false;
            return;
        }
        self.requests
            .put_search(self.search.seq, self.search.query.clone());
        #[cfg(test)]
        {
            self.search.puts += 1;
        }
    }

    // ---- selection and copy (D8) ----

    fn select_all(&mut self) {
        if let Some(doc) = &self.doc {
            self.selection = Some(((0, 0), doc.end()));
        }
    }

    fn copy(&self, write: &dyn Fn(&str)) {
        if let (Some(doc), Some((from, to))) = (&self.doc, self.ordered_selection()) {
            write(&doc.text(from, to));
        }
    }

    fn ordered_selection(&self) -> Option<(Pos, Pos)> {
        let (a, b) = self.selection?;
        if a == b {
            return None;
        }
        Some(if a <= b { (a, b) } else { (b, a) })
    }

    fn press(&mut self, point: [f32; 2], cells: WindowCells) {
        self.drag = None;
        self.selection = None;
        if let Some(pos) = self.pos_at(point, cells) {
            self.drag = Some(pos);
            self.selection = Some((pos, pos));
        }
    }

    fn drag_to(&mut self, point: [f32; 2], cells: WindowCells) {
        let Some(start) = self.drag else {
            return;
        };
        if let Some(row) = screen_row(point, cells) {
            if row < 1 {
                self.scroll(-1, cells);
            } else if row > self.text_rows(cells) as i64 {
                self.scroll(1, cells);
            }
        }
        if let Some(pos) = self.pos_at(point, cells) {
            self.selection = Some((start, pos));
        }
    }

    fn release(&mut self, point: [f32; 2], cells: WindowCells) {
        let Some(start) = self.drag.take() else {
            return;
        };
        if let Some(pos) = self.pos_at(point, cells) {
            self.selection = Some((start, pos));
        }
        if self.ordered_selection().is_none() {
            self.selection = None;
        }
    }

    /// Window px → the nearest text position (D8): the header and rows below the text
    /// clamp to the first and last text rows on screen, the gutter to its row's start, and
    /// past a row's end to that end. A point picks the char boundary nearest to it.
    fn pos_at(&self, point: [f32; 2], cells: WindowCells) -> Option<Pos> {
        let doc = self.doc.as_ref()?;
        let [cw, _] = cells.cell;
        let row = screen_row(point, cells)?;
        if cw <= 0.0 || !cw.is_finite() || doc.rows.is_empty() {
            return None;
        }
        let text_rows = self.text_rows(cells).max(1) as i64;
        let screen = row.clamp(1, text_rows) as usize - 1;
        let r = (self.top(cells) + screen).min(doc.rows.len() - 1);
        let (line, start, end) = doc.row(r)?;
        let x = point[0] / cw - f32::from(doc.gutter());
        let width = doc.text_width();
        let mut col = 0usize;
        let mut last = start;
        for (i, c) in doc.chars_from(r) {
            if end.is_some_and(|e| i >= e) {
                return Some((line, i));
            }
            let w = char_cols(c, col, width);
            if x < col as f32 + w as f32 / 2.0 {
                return Some((line, i));
            }
            col += w;
            last = i + 1;
        }
        Some((line, last))
    }

    // ---- the published model (D5, D9, D11) ----

    fn model(&self, cells: WindowCells, theme: ViewTheme) -> FileViewModel {
        let message = match (&self.message, &self.doc) {
            (Some(m), _) => Some(m.clone()),
            (None, None) => Some(LOADING.to_owned()),
            (None, Some(_)) => None,
        };
        let rows = match (&message, &self.doc) {
            (None, Some(doc)) => self.visible_rows(doc, cells, theme.foreground),
            _ => Vec::new(),
        };
        FileViewModel {
            visible: true,
            header: header(&self.path, self.doc.as_ref(), self.stopped, cells.cols),
            rows,
            search_bar: self.search.open.then(|| SearchBar {
                query: self.search.query.clone(),
                preedit: self.search.preedit.clone(),
                counter: if self.stopped && !self.search.answered && !self.search.query.is_empty() {
                    SEARCH_UNAVAILABLE.to_owned()
                } else {
                    self.search.counter()
                },
                replace_on_type: self.search.replace_on_type,
            }),
            message,
            theme,
            revision: 0,
            gutter_cols: self.doc.as_ref().map_or(0, Doc::gutter),
        }
    }

    /// Only the rows on screen, wrapped, tabs expanded, coloured and tinted.
    fn visible_rows(&self, doc: &Doc, cells: WindowCells, fg: [u8; 3]) -> Vec<ViewRow> {
        let top = self.top(cells);
        let end = (top + self.text_rows(cells)).min(doc.rows.len());
        let width = doc.text_width();
        let selection = self.ordered_selection();
        let mut out = Vec::with_capacity(end.saturating_sub(top));
        let mut r = top;
        while r < end {
            let (line, first_start) = doc.rows.rows[r];
            let spans: &[_] = doc.spans.get(line).map_or(&[], Vec::as_slice);
            let mut span_at = spans.partition_point(|(range, _)| range.end <= first_start);
            // One char iterator per line, sliced at the first visible row's byte start, so
            // neither the text before it nor a long wrapped line's earlier rows are walked.
            let mut chars = doc.chars_from(r).peekable();
            // This line's matches, by index into `search.matches`.
            let matches = if self.search.open {
                let from = self.search.matches.partition_point(|&(l, _, _)| l < line);
                let to = from + self.search.matches[from..].partition_point(|&(l, _, _)| l == line);
                from..to
            } else {
                0..0
            };
            while r < end && doc.rows.rows[r].0 == line {
                let Some((_, start, stop)) = doc.row(r) else {
                    break;
                };
                let mut row = ViewRow {
                    gutter: (start == 0).then(|| u32::try_from(line + 1).unwrap_or(u32::MAX)),
                    ..ViewRow::default()
                };
                // The start column of each char of the row, and its end column last.
                let mut cols_at: Vec<u16> = Vec::new();
                let mut col = 0usize;
                let mut run = String::new();
                let mut run_color = fg;
                while let Some(&(i, c)) = chars.peek() {
                    if stop.is_some_and(|s| i >= s) {
                        break;
                    }
                    chars.next();
                    let w = char_cols(c, col, width);
                    while span_at < spans.len() && spans[span_at].0.end <= i {
                        span_at += 1;
                    }
                    let color = match spans.get(span_at) {
                        Some((range, color)) if range.contains(&i) => *color,
                        _ => fg,
                    };
                    if color != run_color && !run.is_empty() {
                        row.runs.push((std::mem::take(&mut run), run_color));
                    }
                    run_color = color;
                    if c == '\t' || c.is_control() {
                        run.extend(std::iter::repeat_n(' ', w));
                    } else {
                        run.push(c);
                    }
                    cols_at.push(to_u16(col));
                    col += w;
                }
                cols_at.push(to_u16(col));
                if !run.is_empty() {
                    row.runs.push((run, run_color));
                }
                let row_end = start + cols_at.len() - 1;
                let col_of = |ch: usize| cols_at[ch.clamp(start, row_end) - start];
                let last_row_of_line = stop.is_none();

                if self.target_line == Some(line) {
                    row.tints.push((0, to_u16(width), Tint::TargetLine));
                }
                // Matches are sorted and disjoint, so the row's are a run found by binary
                // search, not a scan of every match on a long line.
                let line_matches = &self.search.matches[matches.clone()];
                let first = matches.start + line_matches.partition_point(|&(_, _, b)| b <= start);
                for k in first..matches.end {
                    let (_, a, b) = self.search.matches[k];
                    if a >= row_end {
                        break;
                    }
                    // `[a, b)` overlaps the row's `[start, row_end)`; `col_of` clamps it.
                    if b > start {
                        let (c0, c1) = (col_of(a), col_of(b));
                        if c1 > c0 {
                            let tint = if self.search.current == Some(k) {
                                Tint::CurrentMatch
                            } else {
                                Tint::Match
                            };
                            row.tints.push((c0, c1, tint));
                        }
                    }
                }
                if let Some((from, to)) = selection {
                    if line >= from.0 && line <= to.0 {
                        let a = if line == from.0 {
                            from.1.max(start)
                        } else {
                            start
                        };
                        let b = if line == to.0 {
                            to.1.min(row_end)
                        } else {
                            row_end
                        };
                        // A selection running past the line's end marks its newline with
                        // one cell, so a selected blank line is visible.
                        let newline = u16::from(line < to.0 && last_row_of_line);
                        let (c0, c1) = (col_of(a), col_of(b.max(a)) + newline);
                        if c1 > c0 {
                            row.tints.push((c0, c1, Tint::Selection));
                        }
                    }
                }
                out.push(row);
                r += 1;
            }
        }
        out
    }
}

/// The window row under `point`, `None` before the cell size is known. Row 0 is the header.
fn screen_row(point: [f32; 2], cells: WindowCells) -> Option<i64> {
    let ch = cells.cell[1];
    if ch <= 0.0 || !ch.is_finite() || !point[1].is_finite() {
        return None;
    }
    Some((point[1] / ch).floor() as i64)
}

/// Called for every char the UI thread reads out of a line (`Doc::chars_from`). A test
/// counts them, to prove a row costs its own chars and not the line's prefix; otherwise it is
/// a no-op.
fn walked(_: &char) {
    #[cfg(test)]
    CHARS_WALKED.with(|n| n.set(n.get() + 1));
}

#[cfg(test)]
thread_local! {
    /// Chars `Doc::chars_from` has yielded on this thread.
    static CHARS_WALKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn to_u16(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

/// The text of a key that types into the search bar: printable, no control chars, and none
/// of AppKit's function-key private-use chars.
fn printable(input: &KeyInput) -> Option<&str> {
    input.text.as_deref().filter(|t| {
        !t.is_empty()
            && t.chars()
                .all(|c| !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(&c))
    })
}

/// Display width of `s` in columns, by the grid's rule.
fn str_cols(s: &str) -> usize {
    s.chars().map(|c| c.width().unwrap_or(1)).sum()
}

/// `s` if it fits in `max` columns, else `…` and the longest tail that does (D5: the head
/// is truncated).
fn tail_fit(s: &str, max: usize) -> String {
    if str_cols(s) <= max {
        return s.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let room = max - 1;
    let mut used = 0usize;
    let mut start = s.len();
    for (i, c) in s.char_indices().rev() {
        let w = c.width().unwrap_or(1);
        if used + w > room {
            break;
        }
        used += w;
        start = i;
    }
    format!("…{}", &s[start..])
}

/// Header row 0 (D5): the `~`-shortened path, head-truncated with `…` to fit, then the
/// language and the line count once the document is known, then `STOPPED` once the worker
/// has died under it (D9). The layer draws it from column 1, so one column is kept free at
/// each end.
fn header(path: &Path, doc: Option<&Doc>, stopped: bool, cols: u16) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let shown = crate::sidebar_model::display_cwd(path, home.as_deref());
    let avail = usize::from(cols.saturating_sub(2));
    let suffix = doc.map_or_else(String::new, |d| {
        let n = d.lines.len();
        let unit = if n == 1 { "line" } else { "lines" };
        let notice = if stopped {
            format!("  · {STOPPED}")
        } else {
            String::new()
        };
        format!("  {}  {n} {unit}{notice}", d.language)
    });
    let suffix_w = str_cols(&suffix);
    if str_cols(&shown) + suffix_w <= avail {
        format!("{shown}{suffix}")
    } else if avail > suffix_w + 1 {
        format!("{}{suffix}", tail_fit(&shown, avail - suffix_w))
    } else {
        tail_fit(&shown, avail)
    }
}

// ---------------------------------------------------------------------------------------
// Test hooks (R5.6, R8.5, R8.6)
// ---------------------------------------------------------------------------------------

/// What `#[cfg(test)]` keeps about the overlay's last worker, and how a test reshapes it.
#[cfg(test)]
#[derive(Default)]
struct TestHooks {
    /// Applied to every `Open` before its worker spawns (a blocking highlighter, a
    /// stride gate).
    open_hook: Option<Box<dyn Fn(Open) -> Open>>,
    /// The last worker's handle, kept so a test can see it exit (R5.6).
    worker: Option<std::thread::JoinHandle<()>>,
    /// The last worker's requests, whose `closed` flag a test reads (R5.6).
    requests: Option<Arc<Requests>>,
    /// A sender into the last open's channel, for injecting results (R8.6).
    tx: Option<mpsc::Sender<WorkerResult>>,
    /// Make the next spawn fail (D9's `no thread available`).
    fail_spawn: bool,
    /// How many times `poll` found the worker gone (logged once each).
    lost: usize,
}

#[cfg(test)]
impl FileViewerOverlay {
    fn with_open_hook(mut self, hook: impl Fn(Open) -> Open + 'static) -> FileViewerOverlay {
        self.test.open_hook = Some(Box::new(hook));
        self
    }

    /// Whether the last worker's `closed` flag is set.
    fn worker_closed(&self) -> bool {
        self.test.requests.as_ref().is_some_and(|r| r.is_closed())
    }

    /// Whether the last worker's thread has exited within `limit`.
    fn worker_finished_within(&self, limit: std::time::Duration) -> bool {
        let Some(handle) = &self.test.worker else {
            return false;
        };
        let deadline = std::time::Instant::now() + limit;
        while std::time::Instant::now() < deadline {
            if handle.is_finished() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        handle.is_finished()
    }

    /// How many `Search` requests the open view has put (R8.5).
    fn search_puts(&self) -> usize {
        self.view.as_ref().map_or(0, |v| v.search.puts)
    }

    fn inject(&self, result: WorkerResult) {
        if let Some(tx) = &self.test.tx {
            let _ = tx.send(result);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_doc::{stride_gate, BlockingHighlighter, Step};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    use winit::keyboard::{KeyCode, ModifiersState as M, PhysicalKey};

    const WAIT: Duration = Duration::from_secs(5);
    /// R5.6: a closed worker's `JoinHandle::is_finished()` within 2 s.
    const EXIT: Duration = Duration::from_secs(2);
    const CELLS: WindowCells = WindowCells {
        cols: 80,
        rows: 31,
        cell: [10.0, 20.0],
    };

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "crewterm-viewer-{}-{tag}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            TempDir(dir)
        }

        fn file(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, text).expect("write temp file");
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn overlay() -> (FileViewerOverlay, FileViewHandle) {
        let handle = FileViewHandle::new();
        let wake: file_doc::Wake = Arc::new(|| {});
        (FileViewerOverlay::new(wake, handle.clone()), handle)
    }

    fn open(o: &mut FileViewerOverlay, path: &Path) {
        let cmd = OverlayCommand::OpenFile {
            path: path.to_path_buf(),
            line: None,
            col: None,
            cells: CELLS,
        };
        assert_eq!(o.on_command(&cmd), Handled::Consumed);
    }

    fn poll_until(
        o: &mut FileViewerOverlay,
        h: &FileViewHandle,
        what: &str,
        done: impl Fn(&FileViewModel) -> bool,
    ) {
        let deadline = Instant::now() + WAIT;
        loop {
            o.poll();
            if done(&h.model()) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn loaded(m: &FileViewModel) -> bool {
        m.message.is_none() && !m.rows.is_empty()
    }

    fn key(key: Key, text: Option<&str>, mods: M) -> KeyInput {
        KeyInput {
            key,
            text: text.map(str::to_owned),
            mods,
            physical: PhysicalKey::Code(KeyCode::KeyA),
        }
    }

    fn ch(s: &str) -> KeyInput {
        key(Key::Character(s.into()), Some(s), M::empty())
    }

    fn cmd(s: &str) -> KeyInput {
        key(Key::Character(s.into()), None, M::SUPER)
    }

    fn named(k: NamedKey) -> KeyInput {
        key(Key::Named(k), None, M::empty())
    }

    fn press(o: &mut FileViewerOverlay, input: &KeyInput) -> Handled {
        let mut pty: Vec<u8> = Vec::new();
        let mut ctx = AppCtx::new(&mut pty, 1, 0, None);
        o.on_key(input, &mut ctx)
    }

    fn counter(h: &FileViewHandle) -> String {
        h.model().search_bar.map(|b| b.counter).unwrap_or_default()
    }

    /// R5.6 (overlay half), parked after highlighting: Esc closes that worker, which exits.
    #[test]
    fn r5_6_esc_closes_a_parked_worker() {
        let dir = TempDir::new("parked");
        let (mut o, h) = overlay();
        open(&mut o, &dir.file("a.rs", "fn a() {}\n"));
        poll_until(&mut o, &h, "the document", loaded);
        std::thread::sleep(Duration::from_millis(50));
        assert!(!o.worker_closed());
        assert!(
            !o.worker_finished_within(Duration::from_millis(20)),
            "parked until close"
        );
        assert_eq!(press(&mut o, &named(NamedKey::Escape)), Handled::Consumed);
        assert!(!o.visible());
        assert!(o.worker_closed(), "Esc set the worker's closed flag");
        assert!(o.worker_finished_within(EXIT));
    }

    /// R5.6 (overlay half), inside a highlight chunk held by the blocking highlighter.
    #[test]
    fn r5_6_esc_closes_a_worker_inside_a_chunk() {
        let dir = TempDir::new("chunk");
        let (highlighter, entered, release) = BlockingHighlighter::gate();
        let slot = std::cell::RefCell::new(Some(highlighter));
        let (o, h) = overlay();
        let mut o = o.with_open_hook(move |open| match slot.borrow_mut().take() {
            Some(hl) => open.with_highlighter(hl),
            None => open,
        });
        open(&mut o, &dir.file("a.txt", &"x\n".repeat(3_000)));
        poll_until(&mut o, &h, "the document", loaded);
        assert_eq!(entered.recv_timeout(WAIT), Ok(0));
        assert_eq!(press(&mut o, &named(NamedKey::Escape)), Handled::Consumed);
        assert!(o.worker_closed());
        drop(release);
        assert!(o.worker_finished_within(EXIT));
        assert!(
            entered.try_recv().is_err(),
            "no second chunk after the close"
        );
    }

    /// R5.6 (overlay half), inside a search stride held by the stride gate.
    #[test]
    fn r5_6_esc_closes_a_worker_inside_a_search_stride() {
        let dir = TempDir::new("stride");
        let (hook, entered, release) = stride_gate();
        let (o, h) = overlay();
        let mut o = o.with_open_hook(move |open| open.with_stride_hook(Arc::clone(&hook)));
        open(&mut o, &dir.file("a.txt", "abc\nabd\n"));
        poll_until(&mut o, &h, "the document", loaded);
        press(&mut o, &cmd("f"));
        press(&mut o, &ch("a"));
        assert_eq!(entered.recv_timeout(WAIT), Ok(1));
        // Esc closes the bar first, then the viewer.
        press(&mut o, &named(NamedKey::Escape));
        assert!(o.visible() && !o.worker_closed());
        press(&mut o, &named(NamedKey::Escape));
        assert!(!o.visible());
        assert!(o.worker_closed());
        drop(release);
        assert!(o.worker_finished_within(EXIT));
    }

    /// R8.6 (overlay half): with a Matches for the latest seq and one for an older seq in
    /// the channel, only the latest reaches the counter.
    #[test]
    fn r8_6_a_stale_matches_is_dropped() {
        let dir = TempDir::new("stale");
        let (hook, entered, release) = stride_gate();
        let (o, h) = overlay();
        let mut o = o.with_open_hook(move |open| open.with_stride_hook(Arc::clone(&hook)));
        open(&mut o, &dir.file("a.txt", "ab ab ab\n"));
        poll_until(&mut o, &h, "the document", loaded);
        press(&mut o, &cmd("f"));
        press(&mut o, &ch("a"));
        // The real worker is held inside seq 1's first stride, so it answers nothing.
        assert_eq!(entered.recv_timeout(WAIT), Ok(1));
        press(&mut o, &ch("b"));
        // Latest first, so a poll that kept the stale one would end on it.
        o.inject(WorkerResult::Matches {
            seq: 2,
            list: vec![(0, 0, 2)],
            capped: false,
        });
        o.inject(WorkerResult::Matches {
            seq: 1,
            list: vec![(0, 0, 1), (0, 3, 4), (0, 6, 7)],
            capped: false,
        });
        assert!(o.poll());
        assert_eq!(counter(&h), "1/1");
        press(&mut o, &named(NamedKey::Escape));
        press(&mut o, &named(NamedKey::Escape));
        drop(release);
        assert!(o.worker_finished_within(EXIT));
    }

    /// A stale relayout is dropped too: only the latest `WindowCells`' answer applies.
    #[test]
    fn a_stale_relayout_is_dropped() {
        let dir = TempDir::new("relayout");
        let (mut o, h) = overlay();
        open(&mut o, &dir.file("a.txt", &"abcdefghij".repeat(3)));
        poll_until(&mut o, &h, "the document", loaded);
        let narrow = WindowCells { cols: 13, ..CELLS };
        o.on_command(&OverlayCommand::WindowCells(narrow));
        // The worker's answer for seq 1 is the current one: 10 text columns, 3 rows.
        poll_until(&mut o, &h, "the relayout", |m| m.rows.len() == 3);
        // A forged answer for the superseded seq 0 changes nothing.
        let before = h.model();
        o.inject(WorkerResult::Relayout {
            seq: 0,
            rows: RowMap {
                rows: vec![(0, 0), (0, 1)],
                bytes: vec![0, 1],
            },
            cols: 13,
        });
        assert!(!o.poll(), "the stale relayout changed the model");
        assert_eq!(h.model(), before);
    }

    /// R8.2 (overlay half): a capped result reads `1/10000+`.
    #[test]
    fn r8_2_a_capped_search_reads_1_of_10000_plus() {
        let dir = TempDir::new("cap");
        let (mut o, h) = overlay();
        let text = vec!["x".repeat(100); 120].join("\n");
        open(&mut o, &dir.file("x.txt", &text));
        poll_until(&mut o, &h, "the document", loaded);
        press(&mut o, &cmd("f"));
        press(&mut o, &ch("x"));
        poll_until(&mut o, &h, "the matches", |m| {
            m.search_bar.as_ref().is_some_and(|b| !b.counter.is_empty())
        });
        assert_eq!(counter(&h), "1/10000+");
    }

    /// R8.5 (overlay half): a preedit is shown but puts no `Search`; ← changes nothing.
    #[test]
    fn r8_5_preedit_puts_no_search() {
        let dir = TempDir::new("preedit");
        let (mut o, h) = overlay();
        open(&mut o, &dir.file("a.txt", "a\n"));
        poll_until(&mut o, &h, "the document", loaded);
        press(&mut o, &cmd("f"));
        press(&mut o, &ch("a"));
        assert_eq!(o.search_puts(), 1);
        let rev = h.revision();
        assert_eq!(
            o.on_command(&OverlayCommand::ImePreedit("ㅎ".into())),
            Handled::Consumed
        );
        assert_eq!(o.search_puts(), 1, "a preedit does not search");
        assert!(h.revision() > rev);
        let bar = h.model().search_bar.expect("the bar is open");
        assert_eq!((bar.query.as_str(), bar.preedit.as_str()), ("a", "ㅎ"));
        let before = h.model();
        press(&mut o, &named(NamedKey::ArrowLeft));
        assert_eq!(h.model(), before);
        assert_eq!(o.search_puts(), 1);
        // The commit is what searches.
        o.on_command(&OverlayCommand::ImeCommit("한".into()));
        assert_eq!(o.search_puts(), 2);
    }

    /// D9: a worker that cannot start is logged and shown, never a panic.
    #[test]
    fn a_failed_spawn_shows_no_thread_available() {
        let dir = TempDir::new("spawn");
        let (mut o, h) = overlay();
        o.test.fail_spawn = true;
        open(&mut o, &dir.file("a.rs", "x"));
        let m = h.model();
        assert!(m.visible);
        assert_eq!(
            m.message.as_deref(),
            Some("Cannot open a.rs: no thread available")
        );
        assert!(m.header.ends_with("a.rs"), "{}", m.header);
        assert!(!o.poll());
    }

    /// Poll until `poll` has found the worker gone (counted in the test hooks, so a test need
    /// not guess which model change marks it).
    fn poll_until_lost(o: &mut FileViewerOverlay) {
        let deadline = Instant::now() + WAIT;
        while o.test.lost == 0 {
            o.poll();
            assert!(
                Instant::now() < deadline,
                "timed out waiting for the lost worker"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Never silence: a worker that dies (a panic in syntect, fancy-regex or two-face)
    /// before anything reached the viewer is `Cannot read {name}`, not `Loading…` forever,
    /// and it is logged once.
    #[test]
    fn a_worker_that_dies_before_the_document_shows_cannot_read() {
        let dir = TempDir::new("died-early");
        let (o, h) = overlay();
        let mut o = o.with_open_hook(|open| {
            open.with_step_hook(Arc::new(|step| {
                assert_ne!(step, Step::Stat, "the test worker dies after its stat");
            }))
        });
        open(&mut o, &dir.file("a.rs", "fn a() {}\n"));
        // The injector is a sender too; without it the channel is the worker's alone.
        o.test.tx = None;
        assert_eq!(h.model().message.as_deref(), Some(LOADING));
        poll_until(&mut o, &h, "the failure", |m| {
            m.message.as_deref().is_some_and(|t| t != LOADING)
        });
        let m = h.model();
        assert_eq!(m.message.as_deref(), Some("Cannot read a.rs"));
        assert!(m.visible && m.header.ends_with("a.rs"), "{}", m.header);
        assert_eq!(o.test.lost, 1);
        assert!(!o.poll(), "nothing more to drain");
        assert_eq!(o.test.lost, 1, "logged once");
    }

    /// Never silence, after the document too: a worker that dies once the document is shown
    /// leaves it on screen, and the header and the search counter say that highlighting and
    /// search stopped. Logged once.
    #[test]
    fn a_worker_that_dies_after_the_document_keeps_it_shown() {
        let dir = TempDir::new("died-late");
        let (o, h) = overlay();
        let mut o = o.with_open_hook(|open| {
            open.with_stride_hook(Arc::new(|_| panic!("the test worker dies in a search")))
        });
        open(&mut o, &dir.file("a.txt", "abc\nabd\n"));
        o.test.tx = None;
        poll_until(&mut o, &h, "the document", loaded);
        let shown = h.model().rows;
        let live_header = h.model().header;
        assert!(!live_header.contains(STOPPED), "{live_header}");
        press(&mut o, &cmd("f"));
        press(&mut o, &ch("a"));
        assert_eq!(counter(&h), "", "unanswered, and the worker still alive");
        poll_until_lost(&mut o);
        let m = h.model();
        assert_eq!(m.message, None, "no failure replaces the document");
        assert_eq!(m.rows, shown);
        // The notice follows the language and line count; the path gives way to it.
        assert!(
            m.header
                .ends_with(&format!("Plain Text  3 lines  · {STOPPED}")),
            "{}",
            m.header
        );
        assert_eq!(counter(&h), SEARCH_UNAVAILABLE);
        assert!(!o.poll());
        assert_eq!(o.test.lost, 1, "logged once");
        // A new query has nobody to answer it either.
        press(&mut o, &ch("b"));
        assert_eq!(counter(&h), SEARCH_UNAVAILABLE);
        assert!(!o.poll());
        assert_eq!(o.test.lost, 1);
        // An emptied query says nothing, as before.
        press(&mut o, &named(NamedKey::Backspace));
        press(&mut o, &named(NamedKey::Backspace));
        assert_eq!(counter(&h), "");
    }

    /// D11 with the bar closed: a `Matches` that lands after Esc is kept for Cmd+G but does
    /// not scroll the view under the hidden bar. Cmd+G then goes to it.
    #[test]
    fn a_late_matches_after_esc_does_not_scroll() {
        let dir = TempDir::new("late");
        let (mut o, h) = overlay();
        let mut text = vec!["x"; 200];
        text[149] = "needle";
        open(&mut o, &dir.file("a.txt", &text.join("\n")));
        poll_until(&mut o, &h, "the document", loaded);
        press(&mut o, &cmd("f"));
        press(&mut o, &ch("n"));
        // Esc before any poll: the worker's answer can only land after the bar closed.
        press(&mut o, &named(NamedKey::Escape));
        assert!(o.visible() && h.model().search_bar.is_none());
        let deadline = Instant::now() + WAIT;
        while !o.view.as_ref().is_some_and(|v| v.search.answered) {
            o.poll();
            assert!(
                Instant::now() < deadline,
                "timed out waiting for the matches"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            h.model().rows.first().and_then(|r| r.gutter),
            Some(1),
            "the hidden bar's answer moved the view"
        );
        press(&mut o, &cmd("g"));
        assert_eq!(counter(&h), "1/1", "the matches were kept");
        assert!(
            h.model().rows.iter().any(|r| r.gutter == Some(150)),
            "Cmd+G places the kept match"
        );
    }

    /// The Constraints: the UI thread does no layout beyond `RowMap` lookups. On one line of
    /// 2,000,000 chars, drawing the last screen walks exactly the chars on it, and mapping a
    /// pointer cell walks at most one row's — never the line's prefix.
    #[test]
    fn a_row_deep_in_a_long_line_walks_only_its_own_chars() {
        const CHARS: usize = 2_000_000;
        let dir = TempDir::new("long");
        let text: String = "abcdefghi가".chars().cycle().take(CHARS).collect();
        let (mut o, h) = overlay();
        open(&mut o, &dir.file("long.txt", &text));
        poll_until(&mut o, &h, "the document", loaded);
        let walked = || CHARS_WALKED.with(|n| n.replace(0));

        walked();
        press(&mut o, &named(NamedKey::End));
        let on_screen = walked();
        let view = o.view.as_ref().expect("open");
        let doc = view.doc.as_ref().expect("loaded");
        let top = view.top(CELLS);
        let top_start = doc.rows.rows[top].1;
        assert!(
            top_start > CHARS - 3_000,
            "scrolled to the end: {top_start}"
        );
        assert_eq!(
            on_screen,
            CHARS - top_start,
            "the rows on screen, and nothing before"
        );
        assert!(on_screen <= view.text_rows(CELLS) * doc.text_width());

        // What was drawn is those rows' text, sliced at their byte starts.
        let all: Vec<char> = text.chars().collect();
        let model = h.model();
        assert_eq!(model.rows.len(), doc.rows.len() - top);
        for (k, row) in model.rows.iter().enumerate() {
            let (_, range) = doc.rows.row_range(top + k, &doc.lines).expect("a row");
            let drawn: String = row.runs.iter().map(|(t, _)| t.as_str()).collect();
            assert_eq!(
                drawn,
                all[range].iter().collect::<String>(),
                "row {}",
                top + k
            );
        }

        // A press on screen row 20, 10.2 columns into the text.
        let r = top + 19;
        let (_, range) = doc.rows.row_range(r, &doc.lines).expect("a row");
        let x = (f32::from(doc.gutter()) + 10.2) * CELLS.cell[0];
        let y = 20.5 * CELLS.cell[1];
        walked();
        let pos = view.pos_at([x, y], CELLS).expect("a position");
        let hit = walked();
        assert!(hit <= range.len() + 1, "walked {hit} for one row");
        assert_eq!(pos.0, 0);
        assert!(range.contains(&pos.1), "{pos:?} in {range:?}");
    }

    #[test]
    fn the_header_truncates_the_head_and_keeps_language_and_count() {
        let doc = Doc {
            lines: Arc::from(vec!["a".to_owned(); 3]),
            language: "Rust".into(),
            rows: RowMap::default(),
            map_cols: 80,
            spans: Vec::new(),
        };
        let path = Path::new("/very/long/directory/name/file.rs");
        assert_eq!(
            header(path, Some(&doc), false, 80),
            "/very/long/directory/name/file.rs  Rust  3 lines"
        );
        let short = header(path, Some(&doc), false, 30);
        // 28 columns: the 15-column suffix leaves 13 for `…` and the path's tail.
        assert_eq!(short, "…name/file.rs  Rust  3 lines", "{short}");
    }
}
