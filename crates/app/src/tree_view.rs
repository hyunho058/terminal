//! The file tree (`file-tree-browser`): a read-only tree of one folder, in a dock beside the
//! sidebar (R2).
//!
//! `Cmd+Shift+E` and the sidebar header's folder button open it on the active tab's project
//! with the tab's folder revealed; a ⌘-clicked folder opens it there. It reserves its band
//! the way the ai-monitor reserves its own, so the terminal narrows beside it, and it owns
//! the keyboard only while it has focus: opening it or pressing in it gives it focus, and a
//! press anywhere else gives the keyboard back to the terminal. A file opened from it shows
//! in the file viewer, which covers the window, and `Esc` comes back to the dock (D9).
//!
//! [`Tree`] is the model: folders that are open, the selected row and the scroll. It does no
//! I/O. [`View`] joins it to the open's worker (`file_tree`), and [`FileTreeOverlay`] to the
//! app. The UI thread never touches the file system (D4).

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use renderer::file_dock::{
    layout, DockGeom, DockHandle, DockHit, DockModel, DockRow, DockRowKind, FileDockLayer,
};
use renderer::DrawLayer;
use winit::keyboard::{Key, NamedKey};

use crate::file_tree::{
    self, display_name, Entry, EntryKind, Jobs, Listed, Lister, Listing, OpenAt, Wake, WorkerResult,
};
use crate::input::{self, WheelDelta};
use crate::seam::{AppCtx, Handled, KeyInput, Overlay, OverlayCommand};

/// Below the overview (300), which covers the window and so the dock with it, and above
/// the rename field (200) (R2).
const PRIORITY: i32 = 250;

/// Shown centred until the tree arrives, and under a folder until its listing does.
const LOADING: &str = "Loading…";
/// The title row's note, and a folder's row, once the worker has died (D10).
const STOPPED: &str = "listing stopped";
const NO_FOLDER: &str = "No folder to show";

/// The band before the app has said where it is: 30 rows of the default layout, so an
/// overlay driven without an app lays out as if one had.
pub(crate) const DEFAULT_DOCK: DockGeom = DockGeom {
    x: 0.0,
    w: 300.0,
    h: 990.0,
    scale: 1.0,
};

/// The overlay. Registered in `feature_overlays` (R2).
pub struct FileTreeOverlay {
    /// Handed to each worker, which calls it after every result.
    wake: Wake,
    handle: DockHandle,
    home: Option<PathBuf>,
    lister: Lister,
    /// The dock's band, from the last `DockGeometry`.
    geom: DockGeom,
    /// `Some` exactly while the tree is showing. Closing drops everything (D12).
    view: Option<View>,
    /// Whether the dock owns the keyboard (R2).
    focused: bool,
    /// The wheel's sub-row remainder.
    wheel_accum: f32,
    /// The model last handed to the layer.
    published: DockModel,
    #[cfg(test)]
    fail_spawn: bool,
}

impl FileTreeOverlay {
    /// `wake` is called by the worker when a result is ready; `handle` is the model the
    /// overlay's own layer draws.
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>, handle: DockHandle) -> FileTreeOverlay {
        FileTreeOverlay {
            wake,
            handle,
            home: std::env::var_os("HOME").map(PathBuf::from),
            lister: Arc::new(file_tree::list_dir),
            geom: DEFAULT_DOCK,
            view: None,
            focused: false,
            wheel_accum: 0.0,
            published: DockModel::default(),
            #[cfg(test)]
            fail_spawn: false,
        }
    }

    /// Replace `$HOME`.
    pub fn with_home(mut self, home: Option<PathBuf>) -> FileTreeOverlay {
        self.home = home;
        self
    }

    /// Replace the function that reads one folder. It runs on the worker thread.
    pub fn with_lister(
        mut self,
        list: impl Fn(&Path) -> io::Result<Listing> + Send + Sync + 'static,
    ) -> FileTreeOverlay {
        self.lister = Arc::new(list);
        self
    }

    /// Cmd+Shift+E, the overview's matcher shape (D2).
    fn is_toggle(input: &KeyInput) -> bool {
        let mods = input.mods;
        mods.super_key()
            && mods.shift_key()
            && !mods.control_key()
            && !mods.alt_key()
            && matches!(&input.key, Key::Character(s) if s.eq_ignore_ascii_case("e"))
    }

    /// The entry rows that fit in the band.
    fn height(&self) -> usize {
        layout(self.geom).rows
    }

    /// Start one open, replacing any tree already showing, with the keyboard (D4, D12, R2).
    fn open(&mut self, at: OpenAt) {
        self.close();
        let subject = match &at {
            OpenAt::Project { cwd, home } => cwd.clone().or_else(|| home.clone()),
            OpenAt::Folder(dir) => Some(dir.clone()),
        };
        let jobs = Arc::new(Jobs::default());
        let (results, rx) = mpsc::channel();
        let mut view = View {
            subject,
            stage: Stage::Opening,
            jobs: Arc::clone(&jobs),
            rx: None,
            next_id: 0,
        };
        match self.spawn(at, jobs, results) {
            Ok(()) => view.rx = Some(rx),
            Err(error) => {
                tracing::warn!(%error, "file tree: cannot start the worker thread");
                view.stage = Stage::Message(
                    view.about(|name| format!("Cannot open {name}: no thread available")),
                );
            }
        }
        self.view = Some(view);
        self.focused = true;
    }

    /// Open again on `cwd`'s project with `cwd` revealed (D18): the tab moved under an open
    /// tree. Unlike [`open`](Self::open) it keeps the keyboard where it was — a `cd` is
    /// typed in the terminal — and keeps the old tree on screen until the new one lands, so
    /// following a `cd` does not flash `Loading…`.
    fn follow(&mut self, cwd: PathBuf) {
        let focused = self.focused;
        let shown = self.view.take().map(|mut view| {
            view.jobs.close();
            std::mem::replace(&mut view.stage, Stage::Opening)
        });
        self.open(OpenAt::Project {
            cwd: Some(cwd),
            home: self.home.clone(),
        });
        self.focused = focused;
        if let (Some(view), Some(stage @ Stage::Tree(_))) = (self.view.as_mut(), shown) {
            if matches!(view.stage, Stage::Opening) {
                view.stage = stage;
            }
        }
    }

    fn spawn(
        &self,
        at: OpenAt,
        jobs: Arc<Jobs>,
        results: mpsc::Sender<WorkerResult>,
    ) -> io::Result<()> {
        #[cfg(test)]
        if self.fail_spawn {
            return Err(io::Error::other("spawn refused by the test"));
        }
        let (wake, lister) = (Arc::clone(&self.wake), Arc::clone(&self.lister));
        file_tree::spawn_worker(at, jobs, results, wake, lister)
    }

    /// Hide the tree and stop its worker, which is never joined (D4).
    fn close(&mut self) {
        if let Some(view) = self.view.take() {
            view.jobs.close();
        }
        self.focused = false;
        self.wheel_accum = 0.0;
    }

    /// Rebuild the model and hand it to the layer if it changed, bumping `revision`.
    /// Returns whether it changed.
    fn publish(&mut self) -> bool {
        let mut model = match &self.view {
            Some(view) => view.model(self.home.as_deref(), self.focused, self.height()),
            None => DockModel::default(),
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

impl Overlay for FileTreeOverlay {
    fn priority(&self) -> i32 {
        PRIORITY
    }

    fn visible(&self) -> bool {
        self.view.is_some()
    }

    /// D2, D7, R2. Hidden, only the chord is the tree's. Open without focus, too. With
    /// focus, its own keys act, `Esc` closes it, a Cmd chord it does not use goes on and
    /// takes the keyboard back to the terminal, and every other key stops here.
    fn on_key(&mut self, input: &KeyInput, ctx: &mut AppCtx) -> Handled {
        let height = self.height();
        let toggle = Self::is_toggle(input);
        match self.view.as_mut() {
            None if toggle => self.open(OpenAt::Project {
                cwd: ctx.active_cwd.clone(),
                home: self.home.clone(),
            }),
            None => return Handled::Passthrough,
            Some(_) if toggle => self.close(),
            Some(_) if !self.focused => return Handled::Passthrough,
            Some(_) if input.key == Key::Named(NamedKey::Escape) => self.close(),
            Some(view) => match TreeKey::of(input) {
                Some(key) => view.key(key, height, ctx),
                None if input.mods.super_key() => {
                    self.focused = false;
                    if self.publish() {
                        ctx.request_redraw();
                    }
                    return Handled::Passthrough;
                }
                None => {}
            },
        }
        if self.publish() {
            ctx.request_redraw();
        }
        Handled::Consumed
    }

    /// The tree's three commands are taken open or not; IME text only while it has the
    /// keyboard. `Cancel` passes through: the tree shows a folder, not a tab (D2, D11, R2).
    fn on_command(&mut self, cmd: &OverlayCommand) -> Handled {
        match cmd {
            OverlayCommand::OpenFolder { path } => self.open(OpenAt::Folder(path.clone())),
            OverlayCommand::ToggleFileTree { cwd } => match self.view {
                Some(_) => self.close(),
                None => self.open(OpenAt::Project {
                    cwd: cwd.clone(),
                    home: self.home.clone(),
                }),
            },
            OverlayCommand::FollowCwd(cwd) if self.visible() => self.follow(cwd.clone()),
            OverlayCommand::DockGeometry(geom) => {
                let before = self.height();
                self.geom = *geom;
                let after = self.height();
                if let Some(tree) = self.view.as_mut().and_then(View::tree_mut) {
                    tree.resize(before, after);
                }
            }
            OverlayCommand::ImeCommit(_) | OverlayCommand::ImePreedit(_)
                if self.visible() && self.focused => {}
            _ => return Handled::Passthrough,
        }
        self.publish();
        Handled::Consumed
    }

    fn docks_left(&self) -> bool {
        true
    }

    /// R2: a press outside the dock gives the keyboard back.
    fn on_press_elsewhere(&mut self) {
        if self.focused {
            self.focused = false;
            self.publish();
        }
    }

    /// D8: three rows a notch, without moving the selection or the focus. A trackpad's
    /// pixels are counted in the dock's own rows, not the terminal's cells.
    fn on_wheel(&mut self, delta: WheelDelta, _cell_h: f32) -> Handled {
        let row_h = layout(self.geom).row_h;
        let height = self.height();
        let Some(view) = self.view.as_mut() else {
            return Handled::Passthrough;
        };
        let lines = input::wheel_lines(delta, row_h, &mut self.wheel_accum);
        if let Some(tree) = view.tree_mut() {
            tree.scroll(-(lines as isize), height);
        }
        self.publish();
        Handled::Consumed
    }

    /// D8, R2: a press in the dock gives it the keyboard; on a row it selects the row and
    /// acts as Enter on it; on the close button it closes the dock.
    fn on_press(&mut self, point: [f32; 2], ctx: &mut AppCtx) -> Handled {
        let height = self.height();
        let Some(hit) = layout(self.geom).hit(point) else {
            return Handled::Passthrough;
        };
        let Some(view) = self.view.as_mut() else {
            return Handled::Passthrough;
        };
        match hit {
            DockHit::Close => self.close(),
            DockHit::Row(row) => {
                self.focused = true;
                view.press(row, height, ctx);
            }
            DockHit::Panel => self.focused = true,
        }
        if self.publish() {
            ctx.request_redraw();
        }
        Handled::Consumed
    }

    fn layer(&self) -> Box<dyn DrawLayer> {
        Box::new(FileDockLayer::new(self.handle.clone()))
    }

    /// Apply what the worker sent. A channel that disconnects while the tree is open means
    /// the worker died (D10): it leaves on its own only after a close.
    fn poll(&mut self) -> bool {
        let height = self.height();
        let Some(view) = self.view.as_mut() else {
            return false;
        };
        loop {
            match view.rx.as_ref().map(Receiver::try_recv) {
                Some(Ok(result)) => view.apply(result, height),
                Some(Err(TryRecvError::Disconnected)) => view.worker_lost(height),
                Some(Err(TryRecvError::Empty)) | None => break,
            }
        }
        self.publish()
    }
}

/// D7's keys, with the modifiers already checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TreeKey {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Right,
    Left,
    Enter,
    Copy,
    Refresh,
}

impl TreeKey {
    fn of(input: &KeyInput) -> Option<TreeKey> {
        let mods = input.mods;
        if mods.control_key() || mods.alt_key() {
            return None;
        }
        match &input.key {
            Key::Named(named) if !mods.super_key() => match named {
                NamedKey::ArrowUp => Some(TreeKey::Up),
                NamedKey::ArrowDown => Some(TreeKey::Down),
                NamedKey::PageUp => Some(TreeKey::PageUp),
                NamedKey::PageDown => Some(TreeKey::PageDown),
                NamedKey::Home => Some(TreeKey::Home),
                NamedKey::End => Some(TreeKey::End),
                NamedKey::ArrowRight => Some(TreeKey::Right),
                NamedKey::ArrowLeft => Some(TreeKey::Left),
                NamedKey::Enter => Some(TreeKey::Enter),
                _ => None,
            },
            Key::Character(s) if mods.super_key() && !mods.shift_key() => {
                match s.to_ascii_lowercase().as_str() {
                    "c" => Some(TreeKey::Copy),
                    "r" => Some(TreeKey::Refresh),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------------
// One open
// ---------------------------------------------------------------------------------------

enum Stage {
    Opening,
    /// A failure (D10). Only `Esc` and the chord act on it.
    Message(String),
    Tree(Tree),
}

/// Whether the app should tell the open dock that the active tab's folder moved (D18).
///
/// `last` is the folder the dock last stood for, kept by the app; `now` is the active tab's
/// folder as the metadata worker last published it. A closed dock forgets, so the next open
/// starts from the folder it opened on: the first folder seen while open is recorded and
/// not sent, because the open itself already used it. Every later change is sent once.
pub(crate) fn follow_cwd(
    last: &mut Option<PathBuf>,
    open: bool,
    now: Option<&Path>,
) -> Option<PathBuf> {
    if !open {
        *last = None;
        return None;
    }
    let now = now?;
    if last.as_deref() == Some(now) {
        return None;
    }
    let first = last.is_none();
    *last = Some(now.to_path_buf());
    (!first).then(|| now.to_path_buf())
}

/// What the app keeps between frames to keep the dock in step (file-tree-browser R2, D18):
/// the band and the folder it last told the tree about.
#[derive(Debug, Default)]
pub struct DockSync {
    geom: Option<DockGeom>,
    cwd: Option<PathBuf>,
}

/// What one frame's [`DockSync::sync`] asks of the app.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DockSyncOutcome {
    /// The grid's size moved: refit every tab.
    pub refit: bool,
    /// Something on screen moved: mark the frame dirty.
    pub redraw: bool,
}

impl DockSync {
    /// Keep the dock's band in step with the tree, at the top of every frame: reserve it
    /// while the tree is showing, tell the tree where its band is whenever that moves, and
    /// tell the open tree when the active tab's folder moves (D18). `window_h` is the
    /// framebuffer's height; `cwd` is the active tab's folder as last **published**, never
    /// a pid lookup, because this runs every frame.
    ///
    /// Every way of opening or closing the tree, and every resize, sidebar drag or
    /// collapse that moves the band, reaches the tree here before the frame is drawn.
    pub fn sync(
        &mut self,
        renderer: &mut renderer::Renderer,
        overlays: &mut crate::seam::OverlayHost,
        window_h: f32,
        cwd: Option<&Path>,
    ) -> DockSyncOutcome {
        let mut out = DockSyncOutcome::default();
        let want = overlays.left_dock_visible();
        if want != renderer.file_dock_open() {
            let before = renderer.grid_size();
            renderer.set_file_dock_open(want);
            out.refit = input::needs_refit(before, renderer.grid_size());
            out.redraw = true;
        }
        let geom = DockGeom {
            x: renderer.sidebar_band(),
            w: renderer.left_dock(),
            h: window_h,
            scale: renderer.scale_factor() as f32,
        };
        if geom.w > 0.0 && self.geom != Some(geom) {
            self.geom = Some(geom);
            overlays.command(&OverlayCommand::DockGeometry(geom));
        }
        if let Some(cwd) = follow_cwd(&mut self.cwd, want, cwd) {
            overlays.command(&OverlayCommand::FollowCwd(cwd));
            out.redraw = true;
        }
        out
    }
}

/// One open: its worker's two ends and what has arrived.
struct View {
    /// What a failure before the root is known is about. `None` with no cwd and no home.
    subject: Option<PathBuf>,
    stage: Stage,
    jobs: Arc<Jobs>,
    /// `None` once the worker is gone, or was never started.
    rx: Option<Receiver<WorkerResult>>,
    next_id: u64,
}

impl View {
    fn tree_mut(&mut self) -> Option<&mut Tree> {
        match &mut self.stage {
            Stage::Tree(tree) => Some(tree),
            _ => None,
        }
    }

    /// A message about the subject.
    fn about(&self, text: impl Fn(String) -> String) -> String {
        match &self.subject {
            Some(path) => text(shown_name(path)),
            None => NO_FOLDER.to_owned(),
        }
    }

    /// Replace the tree with a message (D10). The worker has nothing left to do, and
    /// nothing more from it is wanted.
    fn fail(&mut self, message: String) {
        self.jobs.close();
        self.rx = None;
        self.stage = Stage::Message(message);
    }

    fn apply(&mut self, result: WorkerResult, height: usize) {
        match result {
            WorkerResult::Opened { root, listing, way } => {
                self.stage = Stage::Tree(Tree::new(root, listing, way, height));
            }
            WorkerResult::Failed { root, kind } => self.fail(failure(&root, kind)),
            WorkerResult::NoRoot => self.fail(NO_FOLDER.to_owned()),
            WorkerResult::Listed { id, dir, listed } => {
                let Some(tree) = self.tree_mut() else { return };
                if let Some(message) = tree.land(id, &dir, listed, height) {
                    self.fail(message);
                }
            }
        }
    }

    /// The worker died without a word (D10).
    fn worker_lost(&mut self, height: usize) {
        self.rx = None;
        match self.tree_mut() {
            Some(tree) => tree.stop(height),
            None => {
                self.stage = Stage::Message(self.about(|name| format!("Cannot read {name}")));
            }
        }
    }

    fn key(&mut self, key: TreeKey, height: usize, ctx: &mut AppCtx) {
        let Stage::Tree(tree) = &mut self.stage else {
            return;
        };
        let page = height.saturating_sub(1).max(1);
        match key {
            TreeKey::Up => tree.step(|at, _| at.saturating_sub(1), height),
            TreeKey::Down => tree.step(|at, _| at + 1, height),
            TreeKey::PageUp => tree.step(|at, _| at.saturating_sub(page), height),
            TreeKey::PageDown => tree.step(|at, _| at + page, height),
            TreeKey::Home => tree.step(|_, _| 0, height),
            TreeKey::End => tree.step(|_, last| last, height),
            TreeKey::Right => match tree.selected_folder() {
                Some(Fold::Closed) => self.toggle(height),
                Some(Fold::Open) => tree.step(|at, _| at + 1, height),
                None => {}
            },
            TreeKey::Left => match tree.selected_folder() {
                Some(Fold::Open) => self.toggle(height),
                _ => tree.select_parent(height),
            },
            TreeKey::Enter => self.enter(height, ctx),
            TreeKey::Copy => {
                if let RowKey::Entry(path) = &tree.selected {
                    ctx.copy_to_clipboard(path.display().to_string());
                }
            }
            TreeKey::Refresh => tree.refresh(&self.jobs, &mut self.next_id),
        }
    }

    /// Enter on the selected row, and what a press does (D7, D8).
    fn enter(&mut self, height: usize, ctx: &mut AppCtx) {
        let Some(tree) = self.tree_mut() else { return };
        let Some(entry) = tree.selected_entry() else {
            return;
        };
        match entry.kind {
            EntryKind::Dir => self.toggle(height),
            EntryKind::File => ctx.open_file(entry.path.clone()),
            EntryKind::Other | EntryKind::Broken => {}
        }
    }

    /// A press on the `row`th row under the header.
    fn press(&mut self, row: usize, height: usize, ctx: &mut AppCtx) {
        let Some(tree) = self.tree_mut() else { return };
        if row < height && tree.select_at(row) {
            self.enter(height, ctx);
        }
    }

    /// Fold or unfold the selected folder. Unfolding always reads it again (D4).
    fn toggle(&mut self, height: usize) {
        let Stage::Tree(tree) = &mut self.stage else {
            return;
        };
        let RowKey::Entry(path) = tree.selected.clone() else {
            return;
        };
        let stopped = tree.stopped;
        let Some(node) = tree.node_mut(&path) else {
            return;
        };
        if node.open.take().is_some() {
            self.jobs.cancel(&path);
        } else if stopped {
            node.open = Some(Folder::new(Body::Stopped));
        } else {
            let id = fresh(&mut self.next_id);
            let mut folder = Folder::new(Body::Loading);
            folder.awaited = Some(id);
            node.open = Some(folder);
            self.jobs.list(id, &path);
        }
        tree.clamp(height);
        tree.show(height);
    }

    fn model(&self, home: Option<&Path>, focused: bool, height: usize) -> DockModel {
        let mut model = DockModel {
            visible: true,
            focused,
            ..DockModel::default()
        };
        match &self.stage {
            Stage::Opening => model.message = Some(LOADING.to_owned()),
            Stage::Message(message) => model.message = Some(message.clone()),
            Stage::Tree(tree) => {
                model.root = tree.title(home);
                if tree.stopped {
                    model.note = STOPPED.to_owned();
                }
                model.rows = tree.dock_rows(height);
                model.scroll = (tree.offset, tree.rows().len());
            }
        }
        model
    }
}

/// The next request id.
fn fresh(next_id: &mut u64) -> u64 {
    *next_id += 1;
    *next_id
}

/// A root's name in a message: its last component, or the whole path when it has none.
fn shown_name(path: &Path) -> String {
    display_name(path.file_name().unwrap_or(path.as_os_str()))
}

/// Why the root cannot be shown (D10).
fn failure(root: &Path, kind: io::ErrorKind) -> String {
    let name = shown_name(root);
    match kind {
        io::ErrorKind::NotFound => format!("Folder not found: {name}"),
        io::ErrorKind::NotADirectory => format!("Not a folder: {name}"),
        _ => format!("Cannot read {name}: {kind}"),
    }
}

// ---------------------------------------------------------------------------------------
// The tree
// ---------------------------------------------------------------------------------------

/// An entry, and its contents while it is an expanded folder.
struct Node {
    entry: Entry,
    open: Option<Folder>,
}

/// An expanded folder.
struct Folder {
    body: Body,
    /// The id of the listing it waits for. Any other result is stale (D4).
    awaited: Option<u64>,
}

enum Body {
    Loading,
    Listed {
        children: Vec<Node>,
        truncated: bool,
    },
    Failed(io::ErrorKind),
    Stopped,
}

/// The text row under a folder, when it has one (D6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Loading,
    Empty,
    CannotRead(io::ErrorKind),
    More,
    Stopped,
}

impl Status {
    fn text(self) -> String {
        match self {
            Status::Loading => LOADING.to_owned(),
            Status::Empty => "(empty)".to_owned(),
            Status::CannotRead(kind) => format!("Cannot read: {kind}"),
            Status::More => "… more entries not shown (limit 10,000)".to_owned(),
            Status::Stopped => STOPPED.to_owned(),
        }
    }
}

impl Folder {
    fn new(body: Body) -> Folder {
        Folder {
            body,
            awaited: None,
        }
    }

    /// Take a fresh listing. A subfolder that is still there keeps its expansion, and its
    /// contents until its own listing lands (D4).
    fn fill(&mut self, listed: Listed) {
        let listing = match listed {
            Ok(listing) => listing,
            Err(kind) => {
                self.body = Body::Failed(kind);
                return;
            }
        };
        let mut open: HashMap<PathBuf, Folder> = HashMap::new();
        if let Body::Listed { children, .. } = &mut self.body {
            for node in children.drain(..) {
                if let Some(folder) = node.open {
                    open.insert(node.entry.path, folder);
                }
            }
        }
        let keep = |entry: Entry| Node {
            open: match entry.kind {
                EntryKind::Dir => open.remove(&entry.path),
                _ => None,
            },
            entry,
        };
        self.body = Body::Listed {
            children: listing.entries.into_iter().map(keep).collect(),
            truncated: listing.truncated,
        };
    }

    fn status(&self) -> Option<Status> {
        match &self.body {
            Body::Loading => Some(Status::Loading),
            Body::Failed(kind) => Some(Status::CannotRead(*kind)),
            Body::Stopped => Some(Status::Stopped),
            Body::Listed {
                truncated: true, ..
            } => Some(Status::More),
            Body::Listed { children, .. } if children.is_empty() => Some(Status::Empty),
            Body::Listed { .. } => None,
        }
    }

    /// Call `f` on this folder, at `dir`, and on every expanded folder under it.
    fn each_open(&mut self, dir: &Path, f: &mut dyn FnMut(&Path, &mut Folder)) {
        f(dir, self);
        if let Body::Listed { children, .. } = &mut self.body {
            for node in children {
                if let Some(folder) = &mut node.open {
                    folder.each_open(&node.entry.path, f);
                }
            }
        }
    }

    fn push_rows<'a>(&'a self, dir: &'a Path, depth: usize, out: &mut Vec<Row<'a>>) {
        if let Body::Listed { children, .. } = &self.body {
            for node in children {
                out.push(Row {
                    depth,
                    what: What::Entry(node),
                });
                if let Some(folder) = &node.open {
                    folder.push_rows(&node.entry.path, depth + 1, out);
                }
            }
        }
        if let Some(status) = self.status() {
            out.push(Row {
                depth,
                what: What::Status(dir, status),
            });
        }
    }
}

/// What the selection follows: an entry, or a folder's status row, never a row number (D7).
/// The status is part of the key, so a `Loading…` row is gone once it is replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
enum RowKey {
    Entry(PathBuf),
    Status(PathBuf, Status),
}

/// One displayed row.
struct Row<'a> {
    depth: usize,
    what: What<'a>,
}

enum What<'a> {
    Entry(&'a Node),
    Status(&'a Path, Status),
}

impl Row<'_> {
    fn key(&self) -> RowKey {
        match self.what {
            What::Entry(node) => RowKey::Entry(node.entry.path.clone()),
            What::Status(dir, status) => RowKey::Status(dir.to_path_buf(), status),
        }
    }

    fn is(&self, key: &RowKey) -> bool {
        match (&self.what, key) {
            (What::Entry(node), RowKey::Entry(path)) => node.entry.path == *path,
            (What::Status(dir, status), RowKey::Status(of, was)) => dir == of && status == was,
            _ => false,
        }
    }

    /// D6's row, as the dock draws it.
    fn dock(&self, selected: bool) -> DockRow {
        let depth = u16::try_from(self.depth).unwrap_or(u16::MAX);
        let node = match &self.what {
            What::Entry(node) => node,
            What::Status(_, status) => {
                return DockRow {
                    depth,
                    kind: DockRowKind::Status,
                    name: status.text(),
                    selected,
                    ..DockRow::default()
                };
            }
        };
        let Entry {
            name,
            kind,
            link,
            hidden,
            ..
        } = &node.entry;
        let kind_shown = match kind {
            EntryKind::Dir => DockRowKind::Folder {
                open: node.open.is_some(),
            },
            EntryKind::File => DockRowKind::File,
            EntryKind::Other | EntryKind::Broken => DockRowKind::Other,
        };
        let mut suffix = String::new();
        if let Some(target) = link {
            suffix = format!(" → {target}");
        }
        if *kind == EntryKind::Broken {
            suffix.push_str(" (broken)");
        }
        DockRow {
            depth,
            kind: kind_shown,
            name: name.clone(),
            suffix,
            dim: *hidden,
            selected,
        }
    }
}

/// Whether the selected folder is expanded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fold {
    Open,
    Closed,
}

/// The root's contents, the selection and the scroll. There is always at least one row: an
/// empty root shows `(empty)`.
struct Tree {
    root: PathBuf,
    top: Folder,
    selected: RowKey,
    /// The row number at the top of the window.
    offset: usize,
    /// The tree arrived while the window had no text rows, so it has not been placed (D10).
    unplaced: bool,
    /// The worker died: nothing more will be listed (D10).
    stopped: bool,
}

impl Tree {
    /// The opened tree (D3): every folder on `way` expanded and the last one selected a
    /// third of the way down, or the first row when there is no way.
    fn new(root: PathBuf, listing: Listing, way: Vec<(PathBuf, Listed)>, height: usize) -> Tree {
        let mut top = Folder::new(Body::Loading);
        top.fill(Ok(listing));
        let last = way.last().map(|(dir, _)| RowKey::Entry(dir.clone()));
        let mut tree = Tree {
            selected: RowKey::Entry(root.clone()),
            root,
            top,
            offset: 0,
            unplaced: true,
            stopped: false,
        };
        for (dir, listed) in way {
            if let Some(node) = tree.node_mut(&dir) {
                let mut folder = Folder::new(Body::Loading);
                folder.fill(listed);
                node.open = Some(folder);
            }
        }
        let first = tree.rows().first().map(Row::key);
        if let Some(key) = last.or(first) {
            tree.selected = key;
        }
        tree.place(height);
        tree
    }

    fn rows(&self) -> Vec<Row<'_>> {
        let mut rows = Vec::new();
        self.top.push_rows(&self.root, 0, &mut rows);
        rows
    }

    /// The node at `path`, if every folder above it is expanded. Each level is matched by
    /// its whole path: asking every sibling whether `path` starts with it is ten times as
    /// slow, which a refresh of many folders beside thousands of others would show.
    fn node_mut(&mut self, path: &Path) -> Option<&mut Node> {
        let mut at = self.root.clone();
        let mut folder = &mut self.top;
        for part in path.strip_prefix(&self.root).ok()? {
            at.push(part);
            let Body::Listed { children, .. } = &mut folder.body else {
                return None;
            };
            let node = children.iter_mut().find(|node| node.entry.path == at)?;
            if at == path {
                return Some(node);
            }
            folder = node.open.as_mut()?;
        }
        None
    }

    /// The expanded folder at `dir`, the root included.
    fn folder_mut(&mut self, dir: &Path) -> Option<&mut Folder> {
        if dir == self.root {
            return Some(&mut self.top);
        }
        self.node_mut(dir)?.open.as_mut()
    }

    fn selected_entry(&self) -> Option<&Entry> {
        self.selected_node().map(|node| &node.entry)
    }

    fn selected_node(&self) -> Option<&Node> {
        let selected = |row: &Row<'_>| row.is(&self.selected);
        match self.rows().into_iter().find(selected)?.what {
            What::Entry(node) => Some(node),
            What::Status(..) => None,
        }
    }

    /// Whether the selected row is a folder, and folded.
    fn selected_folder(&self) -> Option<Fold> {
        let node = self.selected_node()?;
        (node.entry.kind == EntryKind::Dir).then_some(match node.open {
            Some(_) => Fold::Open,
            None => Fold::Closed,
        })
    }

    /// The selection's row number, or 0.
    fn selected_row(&self) -> usize {
        let rows = self.rows();
        rows.iter()
            .position(|row| row.is(&self.selected))
            .unwrap_or(0)
    }

    fn on_screen(&self, row: usize, height: usize) -> bool {
        (self.offset..self.offset + height).contains(&row)
    }

    /// Move the selection to the row `to(current, last)` names, and show it.
    fn step(&mut self, to: impl Fn(usize, usize) -> usize, height: usize) {
        let last = self.rows().len().saturating_sub(1);
        self.select(to(self.selected_row(), last).min(last));
        self.show(height);
    }

    /// Select row number `row`. False when there is no such row.
    fn select(&mut self, row: usize) -> bool {
        let Some(key) = self.rows().get(row).map(Row::key) else {
            return false;
        };
        self.selected = key;
        true
    }

    /// Select the `row`th row on screen. False when there is none.
    fn select_at(&mut self, row: usize) -> bool {
        self.select(self.offset + row)
    }

    /// ← on anything but an expanded folder: the folder it is in, unless that is the root.
    fn select_parent(&mut self, height: usize) {
        let parent = match &self.selected {
            RowKey::Entry(path) => path.parent(),
            RowKey::Status(dir, _) => Some(dir.as_path()),
        };
        if let Some(key) = parent
            .filter(|dir| *dir != self.root)
            .map(|dir| RowKey::Entry(dir.to_path_buf()))
        {
            self.selected = key;
            self.show(height);
        }
    }

    fn scroll(&mut self, rows: isize, height: usize) {
        self.offset = self.offset.saturating_add_signed(rows);
        self.clamp(height);
    }

    /// No blank rows below the last one, unless everything fits.
    fn clamp(&mut self, height: usize) {
        self.offset = self.offset.min(self.rows().len().saturating_sub(height));
    }

    /// Scroll by the least amount that puts the selection on screen. With no text rows there
    /// is no such amount.
    fn show(&mut self, height: usize) {
        if height == 0 {
            return;
        }
        let row = self.selected_row();
        self.offset = self.offset.clamp((row + 1).saturating_sub(height), row);
    }

    /// Put the selection a third of the way down (D3), once there is a window to put it in.
    fn place(&mut self, height: usize) {
        if height == 0 {
            return;
        }
        self.unplaced = false;
        self.offset = self.selected_row().saturating_sub(height / 3);
        self.clamp(height);
    }

    /// The window's height changed (D9): a selection that was on screen stays on screen, and
    /// one that had no screen to be on comes back (D10).
    fn resize(&mut self, before: usize, height: usize) {
        if self.unplaced {
            return self.place(height);
        }
        let shown = before == 0 || self.on_screen(self.selected_row(), before);
        if height == 0 {
            return;
        }
        self.clamp(height);
        if shown {
            self.show(height);
        }
    }

    /// Change the rows without a key (D7), keeping what the user is looking at still: the
    /// selection on its screen row if it was on screen, else the top row at the top. A
    /// selection whose row is gone moves to the nearest folder above it.
    fn reflow(&mut self, height: usize, change: impl FnOnce(&mut Tree)) {
        let was = self.selected_row();
        let on_screen = self.on_screen(was, height);
        let top = self.rows().get(self.offset).map(Row::key);
        change(self);

        let rows = self.rows();
        let find = |key: &RowKey| rows.iter().position(|row| row.is(key));
        if let Some(now) = find(&self.selected) {
            let offset = if on_screen {
                Some((now + self.offset).saturating_sub(was))
            } else {
                top.as_ref().and_then(find)
            };
            self.offset = offset.unwrap_or(self.offset);
            self.clamp(height);
            return;
        }
        let gone = match &self.selected {
            RowKey::Entry(path) => path.parent(),
            RowKey::Status(dir, _) => Some(dir.as_path()),
        };
        let now = gone
            .into_iter()
            .flat_map(Path::ancestors)
            .find_map(|dir| find(&RowKey::Entry(dir.to_path_buf())))
            .unwrap_or(was.min(rows.len().saturating_sub(1)));
        self.select(now);
        self.clamp(height);
        if on_screen {
            self.show(height);
        }
    }

    /// A listing arrived (D4). One nobody waits for is dropped. Returns D10's message when
    /// it is the root's and it failed.
    fn land(&mut self, id: u64, dir: &Path, listed: Listed, height: usize) -> Option<String> {
        let folder = self.folder_mut(dir)?;
        if folder.awaited != Some(id) {
            return None;
        }
        if dir == self.root {
            if let Err(kind) = listed {
                return Some(failure(dir, kind));
            }
        }
        self.reflow(height, |tree| {
            if let Some(folder) = tree.folder_mut(dir) {
                folder.awaited = None;
                folder.fill(listed);
            }
        });
        None
    }

    /// Cmd+R (D4): list every expanded folder again, unless a listing is still awaited.
    fn refresh(&mut self, jobs: &Jobs, next_id: &mut u64) {
        let mut waiting = self.stopped;
        self.top.each_open(&self.root, &mut |_, folder| {
            waiting |= folder.awaited.is_some();
        });
        if waiting {
            return;
        }
        self.top.each_open(&self.root, &mut |dir, folder| {
            let id = fresh(next_id);
            folder.awaited = Some(id);
            jobs.list(id, dir);
        });
    }

    /// The worker died: what was loading never will be, and what is listed stays (D10).
    fn stop(&mut self, height: usize) {
        self.stopped = true;
        self.reflow(height, |tree| {
            tree.top.each_open(&tree.root, &mut |_, folder| {
                if matches!(folder.body, Body::Loading) {
                    folder.body = Body::Stopped;
                }
            });
        });
    }

    /// The title row's text: the root folder's own name, or the path when it has none.
    fn title(&self, home: Option<&Path>) -> String {
        match self.root.file_name() {
            Some(name) => display_name(name),
            None => crate::sidebar_model::display_cwd(&self.root, home),
        }
    }

    /// The rows on screen (D6).
    fn dock_rows(&self, height: usize) -> Vec<DockRow> {
        self.rows()
            .into_iter()
            .skip(self.offset)
            .take(height)
            .map(|row| {
                let selected = row.is(&self.selected);
                row.dock(selected)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlay() -> (FileTreeOverlay, DockHandle) {
        let handle = DockHandle::new();
        let overlay = FileTreeOverlay::new(Arc::new(|| {}), handle.clone());
        (overlay, handle)
    }

    /// R8.5: the thread that cannot start is reported, about the folder that was asked for.
    /// A dock that records every command it hears; `open` says whether it is showing.
    struct Recorder {
        open: std::rc::Rc<std::cell::Cell<bool>>,
        heard: std::rc::Rc<std::cell::RefCell<Vec<OverlayCommand>>>,
    }
    impl Overlay for Recorder {
        fn priority(&self) -> i32 {
            250
        }
        fn visible(&self) -> bool {
            self.open.get()
        }
        fn docks_left(&self) -> bool {
            true
        }
        fn on_key(&mut self, _: &KeyInput, _: &mut AppCtx) -> Handled {
            Handled::Passthrough
        }
        fn on_command(&mut self, cmd: &OverlayCommand) -> Handled {
            self.heard.borrow_mut().push(cmd.clone());
            Handled::Consumed
        }
    }

    /// R2 / D18: the frame's dock sync, against a real (headless) renderer at scale 2.
    #[test]
    fn the_dock_sync_reserves_the_band_tells_the_tree_and_follows_the_folder() {
        let Some(mut r) = renderer::testing::headless_scaled(
            2400,
            1000,
            2.0,
            &common::config::Config::default(),
            "the dock sync",
        ) else {
            return;
        };
        let open = std::rc::Rc::new(std::cell::Cell::new(false));
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut host = crate::seam::OverlayHost::default();
        host.register(Box::new(Recorder {
            open: open.clone(),
            heard: heard.clone(),
        }));
        let mut sync = DockSync::default();
        let take = || std::mem::take(&mut *heard.borrow_mut());
        let (a, b) = (Path::new("/p/a"), Path::new("/p/b"));

        // Closed: nothing is reserved and nothing is said.
        let none = DockSyncOutcome::default();
        assert_eq!(sync.sync(&mut r, &mut host, 1000.0, Some(a)), none);
        assert!(!r.file_dock_open());
        assert!(take().is_empty());

        // The tree shows: its band is reserved, the grid narrows, and it hears the band.
        open.set(true);
        let cols = r.grid_size().0;
        let out = sync.sync(&mut r, &mut host, 1000.0, Some(a));
        assert_eq!(
            out,
            DockSyncOutcome {
                refit: true,
                redraw: true
            }
        );
        assert!(r.file_dock_open());
        assert!(r.grid_size().0 < cols);
        let band = DockGeom {
            x: r.sidebar_band(),
            w: r.left_dock(),
            h: 1000.0,
            scale: 2.0,
        };
        assert_eq!((band.x, band.w), (680.0, 600.0));
        // The first folder is the one it opened on: recorded, not sent.
        assert_eq!(take(), vec![OverlayCommand::DockGeometry(band)]);

        // A steady frame: nothing to do and nothing said.
        assert_eq!(sync.sync(&mut r, &mut host, 1000.0, Some(a)), none);
        assert!(take().is_empty());

        // The window grows taller: the band moved, so the tree hears it, with no refit.
        assert_eq!(sync.sync(&mut r, &mut host, 1200.0, Some(a)), none);
        let taller = DockGeom { h: 1200.0, ..band };
        assert_eq!(take(), vec![OverlayCommand::DockGeometry(taller)]);

        // A `cd`: the tree follows, once.
        let out = sync.sync(&mut r, &mut host, 1200.0, Some(b));
        assert_eq!(
            out,
            DockSyncOutcome {
                refit: false,
                redraw: true
            }
        );
        assert_eq!(take(), vec![OverlayCommand::FollowCwd(b.to_path_buf())]);
        assert_eq!(sync.sync(&mut r, &mut host, 1200.0, Some(b)), none);

        // The tree closes: the band is given back, and a zero band is never sent.
        open.set(false);
        let out = sync.sync(&mut r, &mut host, 1200.0, Some(a));
        assert_eq!(
            out,
            DockSyncOutcome {
                refit: true,
                redraw: true
            }
        );
        assert!(!r.file_dock_open());
        assert_eq!(r.grid_size().0, cols);
        assert!(take().is_empty());
    }

    #[test]
    fn follow_cwd_sends_each_move_once_and_forgets_on_close() {
        let (a, b) = (Path::new("/a"), Path::new("/b"));
        let mut last = None;
        // Not published yet: nothing known, nothing sent.
        assert_eq!(follow_cwd(&mut last, true, None), None);
        assert_eq!(last, None);
        // The first folder seen while open is the one the open used.
        assert_eq!(follow_cwd(&mut last, true, Some(a)), None);
        assert_eq!(last.as_deref(), Some(a));
        assert_eq!(follow_cwd(&mut last, true, Some(a)), None, "unchanged");
        assert_eq!(
            follow_cwd(&mut last, true, None),
            None,
            "a gap is not a move"
        );
        assert_eq!(follow_cwd(&mut last, true, Some(b)), Some(b.to_path_buf()));
        assert_eq!(follow_cwd(&mut last, true, Some(b)), None, "sent once");
        // Closed: forgotten, and nothing is sent to a hidden tree.
        assert_eq!(follow_cwd(&mut last, false, Some(a)), None);
        assert_eq!(last, None);
        assert_eq!(follow_cwd(&mut last, true, Some(a)), None, "a fresh open");
    }

    #[test]
    fn a_failed_spawn_is_shown() {
        let (mut tree, handle) = overlay();
        tree.fail_spawn = true;
        let handled = tree.on_command(&OverlayCommand::OpenFolder {
            path: "/w/proj".into(),
        });
        assert_eq!(handled, Handled::Consumed);
        let model = handle.model();
        assert!(model.visible);
        assert_eq!(
            model.message.as_deref(),
            Some("Cannot open proj: no thread available")
        );
        assert!(model.rows.is_empty() && model.root.is_empty());
    }

    fn entry(path: &str, kind: EntryKind) -> Entry {
        let path = PathBuf::from(path);
        Entry {
            name: shown_name(&path),
            path,
            kind,
            link: None,
            hidden: false,
        }
    }

    /// A listing of `dir`: names ending in `/` are folders.
    fn listing(dir: &str, names: &[&str]) -> Listing {
        let of = |name: &&str| match name.strip_suffix('/') {
            Some(folder) => entry(&format!("{dir}/{folder}"), EntryKind::Dir),
            None => entry(&format!("{dir}/{name}"), EntryKind::File),
        };
        Listing {
            entries: names.iter().map(of).collect(),
            truncated: false,
        }
    }

    fn files(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("f{i:02}")).collect()
    }

    /// `/r` holding `names`, `height` rows high.
    fn tree(names: &[&str], height: usize) -> Tree {
        Tree::new("/r".into(), listing("/r", names), Vec::new(), height)
    }

    fn file_tree(n: usize, height: usize) -> Tree {
        let names = files(n);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        tree(&names, height)
    }

    /// Refresh, then land `listed` for the root.
    fn refresh_root(tree: &mut Tree, listed: Listed, height: usize) -> Option<String> {
        let mut id = 0;
        tree.refresh(&Jobs::default(), &mut id);
        tree.land(1, Path::new("/r"), listed, height)
    }

    fn selected(tree: &Tree) -> &str {
        match &tree.selected {
            RowKey::Entry(path) => path.to_str().expect("a test path"),
            RowKey::Status(..) => panic!("a status row is selected"),
        }
    }

    /// D10: a tree that arrived with no text rows is placed by D3 once there are some, and
    /// only then; after that a window with no rows brings the selection back by the least
    /// scroll.
    #[test]
    fn a_tree_that_arrived_in_a_window_with_no_rows_is_placed_later() {
        let names: Vec<String> = (0..50).map(|i| format!("d{i:02}/")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let way = vec![(PathBuf::from("/r/d30"), Ok(listing("/r/d30", &[])))];
        let mut tree = Tree::new("/r".into(), listing("/r", &names), way, 0);
        tree.resize(0, 0);
        tree.resize(0, 30);
        assert_eq!(tree.offset, 20, "30 / 3 rows above row 30");
        tree.resize(30, 0);
        tree.step(|_, _| 45, 0);
        tree.resize(0, 10);
        assert_eq!(tree.offset, 36, "row 45 is the last of 10");
    }

    /// D9: a selection scrolled off screen is not dragged back by a resize.
    #[test]
    fn a_resize_leaves_an_off_screen_selection_off_screen() {
        let mut tree = file_tree(100, 30);
        tree.scroll(50, 30);
        tree.resize(30, 20);
        assert_eq!(tree.offset, 50);
        tree.resize(20, 80);
        assert_eq!(tree.offset, 20, "clamped: no blank rows at the end");
    }

    /// D7: a vanished selection with no folder above it keeps its row number, and a view
    /// that was not showing it does not move.
    #[test]
    fn a_vanished_top_level_selection_keeps_its_row_number() {
        let mut tree = file_tree(100, 10);
        tree.step(|_, _| 3, 10);
        let mut fewer = listing("/r", &[]);
        fewer.entries = tree.rows().iter().filter_map(kept_but("/r/f03")).collect();
        assert_eq!(refresh_root(&mut tree, Ok(fewer.clone()), 10), None);
        assert_eq!((selected(&tree), tree.offset), ("/r/f04", 0));

        tree.scroll(50, 10);
        fewer.entries.retain(|e| e.path != Path::new("/r/f04"));
        assert_eq!(refresh_root(&mut tree, Ok(fewer), 10), None);
        assert_eq!((selected(&tree), tree.offset), ("/r/f05", 50));
    }

    fn kept_but(gone: &'static str) -> impl Fn(&Row<'_>) -> Option<Entry> {
        move |row| match row.what {
            What::Entry(node) if node.entry.path != Path::new(gone) => Some(node.entry.clone()),
            _ => None,
        }
    }

    /// D7: with the selection off screen and the top row gone, the scroll stays put.
    #[test]
    fn with_the_top_row_gone_too_the_scroll_stays() {
        let mut tree = file_tree(100, 10);
        tree.scroll(50, 10);
        let mut fewer = listing("/r", &[]);
        fewer.entries = tree.rows().iter().filter_map(kept_but("/r/f50")).collect();
        refresh_root(&mut tree, Ok(fewer), 10);
        assert_eq!((selected(&tree), tree.offset), ("/r/f00", 50));
    }

    /// D7: a vanished selection moves to the nearest folder still shown, however far up.
    #[test]
    fn a_vanished_selection_moves_to_the_nearest_folder_still_shown() {
        let way = vec![
            (PathBuf::from("/r/a"), Ok(listing("/r/a", &["n/"]))),
            (PathBuf::from("/r/a/n"), Ok(listing("/r/a/n", &["x"]))),
        ];
        let mut tree = Tree::new("/r".into(), listing("/r", &["a/", "z"]), way, 10);
        tree.step(|_, _| 2, 10);
        assert_eq!(selected(&tree), "/r/a/n/x");
        let mut id = 0;
        tree.refresh(&Jobs::default(), &mut id);
        assert_eq!(id, 3, "the root, a and a/n");
        tree.land(2, Path::new("/r/a"), Ok(listing("/r/a", &["y"])), 10);
        assert_eq!(selected(&tree), "/r/a");
        // `a/n` is gone, so its own answer has nowhere to land.
        let rows = tree.rows().len();
        tree.land(3, Path::new("/r/a/n"), Ok(listing("/r/a/n", &["x"])), 10);
        assert_eq!(tree.rows().len(), rows);
    }

    /// D4: a folder that came back as a file is not expanded.
    #[test]
    fn a_folder_replaced_by_a_file_loses_its_contents() {
        let way = vec![(PathBuf::from("/r/a"), Ok(listing("/r/a", &["x"])))];
        let mut tree = Tree::new("/r".into(), listing("/r", &["a/"]), way, 10);
        refresh_root(&mut tree, Ok(listing("/r", &["a"])), 10);
        assert_eq!(tree.rows().len(), 1);
    }

    /// D7's guards: ⌘ alone for `Cmd+C`, and no ⌃ or ⌥ on anything.
    #[test]
    fn keys_act_only_under_their_own_modifiers() {
        use winit::keyboard::ModifiersState as M;
        let of = |key: Key, mods| {
            TreeKey::of(&KeyInput {
                key,
                physical: crate::seam::NO_PHYSICAL,
                text: None,
                mods,
            })
        };
        let c = || Key::Character("c".into());
        assert_eq!(of(c(), M::SUPER), Some(TreeKey::Copy));
        for mods in [
            M::empty(),
            M::SUPER | M::SHIFT,
            M::SUPER | M::CONTROL,
            M::SUPER | M::ALT,
        ] {
            assert_eq!(of(c(), mods), None, "{mods:?}");
        }
        let down = || Key::Named(NamedKey::ArrowDown);
        assert_eq!(of(down(), M::SHIFT), Some(TreeKey::Down));
        for mods in [M::SUPER, M::CONTROL, M::ALT] {
            assert_eq!(of(down(), mods), None, "{mods:?}");
        }
    }

    /// D7: rows landing above an on-screen selection, in a scrolled view, leave it on its
    /// screen row.
    #[test]
    fn rows_landing_above_keep_the_selection_on_its_screen_row_when_scrolled() {
        let mut tree = file_tree(100, 10);
        tree.step(|_, _| 50, 10);
        assert_eq!(tree.offset, 41);
        let mut more = listing("/r", &["new1", "new2"]);
        more.entries
            .extend(tree.rows().iter().filter_map(kept_but("")));
        refresh_root(&mut tree, Ok(more), 10);
        assert_eq!((selected(&tree), tree.offset), ("/r/f50", 43));
    }

    /// D7: `Loading…` giving way to `(empty)` is a row disappearing, not the same row.
    #[test]
    fn a_selected_loading_row_replaced_by_empty_selects_its_folder() {
        let mut tree = tree(&["a/", "z"], 10);
        let mut folder = Folder::new(Body::Loading);
        folder.awaited = Some(1);
        tree.node_mut(Path::new("/r/a")).expect("a").open = Some(folder);
        tree.step(|_, _| 1, 10);
        assert_eq!(
            tree.selected,
            RowKey::Status("/r/a".into(), Status::Loading)
        );
        tree.land(1, Path::new("/r/a"), Ok(listing("/r/a", &[])), 10);
        assert_eq!(selected(&tree), "/r/a");
    }

    /// D8: the sliver under the last whole row of a window is not a row.
    #[test]
    fn a_press_under_the_last_text_row_does_nothing() {
        let mut view = View {
            subject: None,
            stage: Stage::Tree(file_tree(100, 10)),
            jobs: Arc::default(),
            rx: None,
            next_id: 0,
        };
        let mut pty: Vec<u8> = Vec::new();
        let mut ctx = AppCtx::new(&mut pty, 1, 0, None);
        view.press(10, 10, &mut ctx);
        assert!(ctx.take_requests().is_empty());
        assert_eq!(selected(view.tree_mut().expect("the tree")), "/r/f00");
        view.press(9, 10, &mut ctx);
        assert_eq!(selected(view.tree_mut().expect("the tree")), "/r/f09");
    }

    /// A view of `/r` holding folder `a` (selected) and file `z`, with no worker behind it.
    fn view() -> View {
        View {
            subject: None,
            stage: Stage::Tree(tree(&["a/", "z"], 10)),
            jobs: Arc::default(),
            rx: None,
            next_id: 0,
        }
    }

    /// D4: the answer to a request from before a collapse is dropped, and the answer to the
    /// newer request is the one that lands.
    #[test]
    fn an_answer_from_before_a_collapse_does_not_stand_in_for_the_new_one() {
        let mut view = view();
        for _ in 0..3 {
            view.toggle(10); // expand, collapse, expand
        }
        let land = |view: &mut View, id, names: &[&str]| {
            let result = WorkerResult::Listed {
                id,
                dir: "/r/a".into(),
                listed: Ok(listing("/r/a", names)),
            };
            view.apply(result, 10);
            let rows = view.tree_mut().expect("the tree").rows().len();
            rows
        };
        assert_eq!(land(&mut view, 1, &["old"]), 3, "still `Loading…`");
        assert_eq!(land(&mut view, 2, &["old", "new"]), 4);
    }

    /// D4: collapsing a folder takes its waiting job out of the queue.
    #[test]
    fn a_collapse_takes_the_waiting_job_back() {
        let mut view = view();
        view.toggle(10);
        assert!(view.jobs.is_waiting(Path::new("/r/a")));
        view.toggle(10);
        assert!(!view.jobs.is_waiting(Path::new("/r/a")));
    }
}
