//! The file viewer overlay through the crate's public API (file-viewer R5.1, R5.7, R6.5, R7,
//! R8.3, R8.4, R8.5, R8.7, R9.1–R9.3, R12.1, and D9's target line). Every test drives a real
//! `FileViewerOverlay` over a real temp file, with its real worker, and reads what the layer
//! would draw from the published `FileViewModel`.
//!
//! The overlay halves of R5.6 and R8.6, R8.2's `1/10000+` counter and R8.5's count of
//! `Search` puts need `#[cfg(test)]` accessors or `file_doc`'s gates, and are unit tests in
//! `crates/app/src/viewer.rs`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{
    feature_overlays, no_deadline, AppCtx, FileViewerOverlay, Handled, KeyInput, Overlay,
    OverlayCommand, WheelDelta, WindowCells,
};
use renderer::file_view_model::{FileViewHandle, FileViewModel, Tint, ViewRow};
use winit::keyboard::{Key, KeyCode, ModifiersState as M, NamedKey, PhysicalKey};

/// The bounded wait for the worker.
const WAIT: Duration = Duration::from_secs(5);
const CW: f32 = 10.0;
const CH: f32 = 20.0;
/// 80 × 31 cells: the header and 30 text rows (29 with the search bar open).
const CELLS: WindowCells = WindowCells {
    cols: 80,
    rows: 31,
    cell: [CW, CH],
};

/// RAII temporary directory under `std::env::temp_dir()`.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "crewterm-file-viewer-it-{}-{tag}-{}",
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

/// A viewer, the handle its layer would read, and its wake count.
fn viewer() -> (FileViewerOverlay, FileViewHandle, Arc<AtomicUsize>) {
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&wakes);
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let handle = FileViewHandle::new();
    let o = FileViewerOverlay::new(wake, handle.clone())
        .with_clipboard_reader(|| None)
        .with_copy_sink(|_| {});
    (o, handle, wakes)
}

fn open_at(o: &mut FileViewerOverlay, path: &Path, line: Option<u32>, cells: WindowCells) {
    let cmd = OverlayCommand::OpenFile {
        path: path.to_path_buf(),
        line,
        col: None,
        cells,
    };
    assert_eq!(
        o.on_command(&cmd),
        Handled::Consumed,
        "OpenFile is the viewer's"
    );
}

fn open(o: &mut FileViewerOverlay, path: &Path) {
    open_at(o, path, None, CELLS);
}

/// Poll until `done` holds of the published model, for at most [`WAIT`].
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
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {:?}",
            h.model()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn loaded(m: &FileViewModel) -> bool {
    m.message.is_none() && !m.rows.is_empty()
}

/// Open `text` as `name` and wait for its document.
fn opened(dir: &TempDir, name: &str, text: &str) -> (FileViewerOverlay, FileViewHandle) {
    let (mut o, h, _) = viewer();
    open(&mut o, &dir.file(name, text));
    poll_until(&mut o, &h, "the document", loaded);
    (o, h)
}

/// `n` lines `line {i}`.
fn numbered(n: usize) -> String {
    (0..n)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n")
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

fn cmd_shift(s: &str) -> KeyInput {
    key(Key::Character(s.into()), None, M::SUPER | M::SHIFT)
}

fn named(k: NamedKey) -> KeyInput {
    key(Key::Named(k), None, M::empty())
}

fn named_with(k: NamedKey, mods: M) -> KeyInput {
    key(Key::Named(k), None, mods)
}

fn space(mods: M) -> KeyInput {
    key(Key::Named(NamedKey::Space), Some(" "), mods)
}

fn esc() -> KeyInput {
    key(Key::Named(NamedKey::Escape), Some("\u{1b}"), M::empty())
}

fn press_key(o: &mut FileViewerOverlay, input: &KeyInput) -> Handled {
    let mut pty: Vec<u8> = Vec::new();
    let mut ctx = AppCtx::new(&mut pty, 1, 0, None);
    let handled = o.on_key(input, &mut ctx);
    assert!(pty.is_empty(), "the viewer wrote to the shell");
    handled
}

fn press_at(o: &mut FileViewerOverlay, point: [f32; 2]) -> Handled {
    let mut pty: Vec<u8> = Vec::new();
    let mut ctx = AppCtx::new(&mut pty, 1, 0, None);
    o.on_press(point, &mut ctx)
}

/// The centre of window cell `(col, row)`.
fn cell(col: u16, row: u16) -> [f32; 2] {
    [(f32::from(col) + 0.5) * CW, (f32::from(row) + 0.5) * CH]
}

/// The 1-based line number on the top text row.
fn top_line(h: &FileViewHandle) -> Option<u32> {
    h.model().rows.first().and_then(|r| r.gutter)
}

fn row_text(row: &ViewRow) -> String {
    row.runs.iter().map(|(s, _)| s.as_str()).collect()
}

fn counter(h: &FileViewHandle) -> Option<String> {
    h.model().search_bar.map(|b| b.counter)
}

fn query(h: &FileViewHandle) -> Option<String> {
    h.model().search_bar.map(|b| b.query)
}

fn has_tint(row: &ViewRow, tint: Tint) -> bool {
    row.tints.iter().any(|t| t.2 == tint)
}

// ---- R5: loading, failures, reopen ----

#[test]
fn r5_1_open_file_shows_loading_then_the_document() {
    let dir = TempDir::new("r5-1");
    let path = dir.file("a.rs", "fn a() {}\nfn b() {}\nfn c() {}");
    let (mut o, h, wakes) = viewer();
    open(&mut o, &path);

    let m = h.model();
    assert!(m.visible, "the viewer is visible right after OpenFile");
    assert!(o.visible());
    assert!(m.header.ends_with("a.rs"), "header: {}", m.header);
    assert_eq!(m.message.as_deref(), Some("Loading…"));
    assert!(m.rows.is_empty());

    poll_until(&mut o, &h, "the document", loaded);
    let m = h.model();
    assert_eq!(m.message, None);
    let gutters: Vec<_> = m.rows.iter().map(|r| r.gutter).collect();
    assert_eq!(gutters, vec![Some(1), Some(2), Some(3)]);
    assert_eq!(row_text(&m.rows[1]), "fn b() {}");
    assert!(
        m.header.contains("a.rs") && m.header.contains("3 lines"),
        "{}",
        m.header
    );
    assert_eq!(m.gutter_cols, 3, "digits(3) + 2");
    assert_eq!(m.theme, app::view_theme(), "the theme comes from D7's");
    assert!(
        wakes.load(Ordering::SeqCst) >= 1,
        "the worker woke the loop"
    );
}

/// D9 through the overlay: a failure is a centred message, with the header still drawn.
#[test]
fn r5_2_a_failure_shows_its_message_under_the_header() {
    let dir = TempDir::new("r5-2");
    let (mut o, h, _) = viewer();
    open(&mut o, &dir.0.join("gone.rs"));
    poll_until(&mut o, &h, "the failure", |m| {
        m.message.as_deref() != Some("Loading…")
    });
    let m = h.model();
    assert_eq!(m.message.as_deref(), Some("File not found: gone.rs"));
    assert!(m.header.ends_with("gone.rs"), "{}", m.header);
    assert!(m.rows.is_empty());
    assert!(o.visible(), "a failure shows; it does not close");
}

#[test]
fn r5_7_a_reopen_shows_only_the_new_file() {
    let dir = TempDir::new("r5-7");
    let a = dir.file("a.rs", "alpha one\nalpha two");
    let b = dir.file("b.rs", "beta one");
    let (mut o, h, _) = viewer();
    open(&mut o, &a);
    // Let a's worker finish into the channel, unpolled.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(press_key(&mut o, &esc()), Handled::Consumed);
    assert!(!o.visible());
    open(&mut o, &b);
    poll_until(&mut o, &h, "b's document", loaded);
    // Anything still on its way is drained too.
    std::thread::sleep(Duration::from_millis(100));
    o.poll();
    let m = h.model();
    assert!(
        m.header.contains("b.rs") && !m.header.contains("a.rs"),
        "{}",
        m.header
    );
    let texts: Vec<_> = m.rows.iter().map(row_text).collect();
    assert_eq!(texts, vec!["beta one".to_owned()]);
}

// ---- R6.5: the anchor survives a relayout ----

#[test]
fn r6_5_a_resize_keeps_the_top_lines_text_at_the_top() {
    let dir = TempDir::new("r6-5");
    // 30-char lines in a 100-line file (a 5-column gutter): one row each at 80 window
    // columns, four at 14 (9 text columns).
    let text = (0..100)
        .map(|i| format!("{i:02}{}", "x".repeat(28)))
        .collect::<Vec<_>>()
        .join("\n");
    let (mut o, h) = opened(&dir, "w.txt", &text);
    for _ in 0..40 {
        press_key(&mut o, &named(NamedKey::ArrowDown));
    }
    assert_eq!(
        top_line(&h),
        Some(41),
        "the Given: (line 40, char 0) at the top"
    );

    let narrow = WindowCells { cols: 14, ..CELLS };
    assert_eq!(
        o.on_command(&OverlayCommand::WindowCells(narrow)),
        Handled::Consumed
    );
    // The relayout has arrived once a line spans several rows.
    poll_until(&mut o, &h, "the relayout", |m| {
        m.rows.get(1).is_some_and(|r| r.gutter.is_none())
    });
    let m = h.model();
    assert_eq!(
        m.rows[0].gutter,
        Some(41),
        "the top row is still line 40's start"
    );
    assert!(row_text(&m.rows[0]).starts_with("40"), "{:?}", m.rows[0]);
}

// ---- R7: keys, IME, pointer ----

#[test]
fn r7_1_esc_closes_and_every_other_key_is_swallowed() {
    let dir = TempDir::new("r7-1");
    let (mut o, _h) = opened(&dir, "a.txt", "a\nb");
    for (name, k) in [
        ("a", ch("a")),
        ("Cmd+W", cmd("w")),
        ("Cmd+T", cmd("t")),
        ("Cmd+1", cmd("1")),
        (
            "Tab",
            key(Key::Named(NamedKey::Tab), Some("\t"), M::empty()),
        ),
        ("Cmd+Shift+F", cmd_shift("f")),
    ] {
        assert_eq!(press_key(&mut o, &k), Handled::Consumed, "{name}");
        assert!(o.visible(), "{name} closed the viewer; only Esc may");
    }
    assert_eq!(press_key(&mut o, &esc()), Handled::Consumed);
    assert!(!o.visible(), "Esc closes the viewer");
}

#[test]
fn r7_2_scroll_keys_move_by_rows_and_pages_clamped() {
    let dir = TempDir::new("r7-2");
    let (mut o, h) = opened(&dir, "a.txt", &numbered(200));
    assert_eq!(top_line(&h), Some(1));
    let steps = [
        ("↓", named(NamedKey::ArrowDown), 1),
        ("PgDn", named(NamedKey::PageDown), 30),
        ("End", named(NamedKey::End), 170),
        ("↑", named(NamedKey::ArrowUp), 169),
        ("Home", named(NamedKey::Home), 0),
        ("Space", space(M::empty()), 29),
        ("Shift+Space", space(M::SHIFT), 0),
        ("Cmd+↓", named_with(NamedKey::ArrowDown, M::SUPER), 170),
        ("Cmd+↑", named_with(NamedKey::ArrowUp, M::SUPER), 0),
    ];
    for (name, k, top) in steps {
        assert_eq!(press_key(&mut o, &k), Handled::Consumed, "{name}");
        assert_eq!(top_line(&h), Some(top + 1), "top row after {name}");
    }
    // Clamped at both ends.
    press_key(&mut o, &named(NamedKey::PageUp));
    assert_eq!(top_line(&h), Some(1));
    press_key(&mut o, &named(NamedKey::End));
    press_key(&mut o, &named(NamedKey::PageDown));
    assert_eq!(top_line(&h), Some(171));
    assert_eq!(
        h.model().rows.len(),
        30,
        "only the visible rows are published"
    );
}

#[test]
fn r7_3_the_wheel_scrolls_three_rows_per_notch_clamped() {
    let dir = TempDir::new("r7-3");
    let (mut o, h) = opened(&dir, "a.txt", &numbered(200));
    assert_eq!(o.on_wheel(WheelDelta::Lines(-1.0), CH), Handled::Consumed);
    assert_eq!(top_line(&h), Some(4));
    assert_eq!(o.on_wheel(WheelDelta::Lines(1.0), CH), Handled::Consumed);
    assert_eq!(top_line(&h), Some(1));
    assert_eq!(o.on_wheel(WheelDelta::Lines(1.0), CH), Handled::Consumed);
    assert_eq!(top_line(&h), Some(1));
}

#[test]
fn r7_4_ime_text_is_swallowed_while_the_bar_is_closed() {
    let dir = TempDir::new("r7-4");
    let (mut shown, h) = opened(&dir, "a.txt", "a");
    let before = h.model();
    for c in [
        OverlayCommand::ImeCommit("한".into()),
        OverlayCommand::ImePreedit("ㅎ".into()),
    ] {
        assert_eq!(shown.on_command(&c), Handled::Consumed, "{c:?}");
    }
    assert_eq!(
        h.model(),
        before,
        "with the bar closed, IME text changes nothing"
    );

    let (mut hidden, _, _) = viewer();
    for c in [
        OverlayCommand::ImeCommit("한".into()),
        OverlayCommand::ImePreedit("ㅎ".into()),
    ] {
        assert_eq!(hidden.on_command(&c), Handled::Passthrough, "{c:?}");
    }
}

#[test]
fn r7_5_a_hidden_viewer_passes_everything_through() {
    let (mut o, h, _) = viewer();
    for k in [
        ch("a"),
        esc(),
        cmd("f"),
        cmd("c"),
        named(NamedKey::PageDown),
    ] {
        assert_eq!(press_key(&mut o, &k), Handled::Passthrough, "{k:?}");
    }
    assert_eq!(
        o.on_wheel(WheelDelta::Lines(-1.0), CH),
        Handled::Passthrough
    );
    assert_eq!(press_at(&mut o, cell(5, 5)), Handled::Passthrough);
    for c in [
        OverlayCommand::Cancel,
        OverlayCommand::RestoreMonitor {
            cwd: None,
            shell_pid: None,
        },
    ] {
        assert_eq!(o.on_command(&c), Handled::Passthrough, "{c:?}");
    }
    assert!(!o.visible());
    assert!(!h.model().visible);
}

/// D4: `Cancel` (a tab switch) passes through and does not close the viewer; `WindowCells`
/// is consumed visible or not.
#[test]
fn d4_cancel_passes_through_and_window_cells_is_always_consumed() {
    let dir = TempDir::new("d4");
    let (mut o, _h) = opened(&dir, "a.txt", "a");
    assert_eq!(o.on_command(&OverlayCommand::Cancel), Handled::Passthrough);
    assert!(o.visible(), "Cancel closed the viewer");
    assert_eq!(
        o.on_command(&OverlayCommand::WindowCells(CELLS)),
        Handled::Consumed
    );
    let (mut hidden, _, _) = viewer();
    assert_eq!(
        hidden.on_command(&OverlayCommand::WindowCells(CELLS)),
        Handled::Consumed
    );
}

/// D9: `path:line` puts the line a third of the way down the text area, tinted.
#[test]
fn d9_the_target_line_sits_a_third_down_tinted() {
    let dir = TempDir::new("d9");
    let path = dir.file("a.txt", &numbered(200));
    let (mut o, h, _) = viewer();
    open_at(&mut o, &path, Some(100), CELLS);
    poll_until(&mut o, &h, "the document", loaded);
    let m = h.model();
    // 30 text rows: a third is row 10.
    assert_eq!(m.rows[10].gutter, Some(100));
    assert!(has_tint(&m.rows[10], Tint::TargetLine));
    assert_eq!(
        m.rows
            .iter()
            .filter(|r| has_tint(r, Tint::TargetLine))
            .count(),
        1
    );
    // A line past the end clamps to the last line, and the view to the scroll range.
    open_at(&mut o, &path, Some(9_999), CELLS);
    poll_until(&mut o, &h, "the document", loaded);
    let m = h.model();
    assert_eq!(
        m.rows.first().and_then(|r| r.gutter),
        Some(171),
        "200 − 30 rows"
    );
    assert!(has_tint(m.rows.last().expect("rows"), Tint::TargetLine));
}

// ---- R8: search ----

#[test]
fn r8_3_the_current_match_is_the_first_at_or_after_the_top_row() {
    let dir = TempDir::new("r8-3");
    let text = (0..200)
        .map(|i| {
            if i == 5 || i == 120 {
                format!("line {i} needle")
            } else {
                format!("line {i}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let cells = WindowCells { rows: 32, ..CELLS };
    let (mut o, h, _) = viewer();
    open_at(&mut o, &dir.file("a.txt", &text), None, cells);
    poll_until(&mut o, &h, "the document", loaded);
    for _ in 0..50 {
        press_key(&mut o, &named(NamedKey::ArrowDown));
    }
    assert_eq!(top_line(&h), Some(51), "the Given: the top at line 50");
    press_key(&mut o, &cmd("f"));
    for c in "needle".chars() {
        press_key(&mut o, &ch(&c.to_string()));
    }
    poll_until(&mut o, &h, "the matches", |m| {
        m.search_bar.as_ref().is_some_and(|b| !b.counter.is_empty())
    });
    assert_eq!(counter(&h).as_deref(), Some("2/2"));
    let m = h.model();
    assert_eq!(m.rows.len(), 30, "30 text rows with the bar open");
    // Line 120 (gutter 121) starts a third of the way down: row 10.
    assert_eq!(m.rows[10].gutter, Some(121));
    assert!(has_tint(&m.rows[10], Tint::CurrentMatch));

    assert_eq!(
        press_key(&mut o, &named(NamedKey::Enter)),
        Handled::Consumed
    );
    assert_eq!(
        counter(&h).as_deref(),
        Some("1/2"),
        "Enter wraps to the first"
    );
    let m = h.model();
    assert_eq!(
        top_line(&h),
        Some(1),
        "line 5 placed a third down, clamped to the top"
    );
    assert!(has_tint(&m.rows[5], Tint::CurrentMatch));
    // Shift+Enter goes back, wrapping the other way.
    press_key(&mut o, &named_with(NamedKey::Enter, M::SHIFT));
    assert_eq!(counter(&h).as_deref(), Some("2/2"));
}

#[test]
fn r8_4_the_search_bars_text_model() {
    let dir = TempDir::new("r8-4");
    let (mut o, h) = opened(&dir, "z.txt", "z1\nz2\nz3");
    press_key(&mut o, &cmd("f"));
    assert_eq!(query(&h).as_deref(), Some(""), "Cmd+F opens the bar");
    press_key(&mut o, &ch("a"));
    press_key(&mut o, &ch("b"));
    press_key(&mut o, &named(NamedKey::Backspace));
    assert_eq!(query(&h).as_deref(), Some("a"));
    assert_eq!(
        o.on_command(&OverlayCommand::ImeCommit("한".into())),
        Handled::Consumed
    );
    assert_eq!(query(&h).as_deref(), Some("a한"));
    poll_until(&mut o, &h, "no matches", |m| {
        m.search_bar
            .as_ref()
            .is_some_and(|b| b.counter == "no matches")
    });

    press_key(&mut o, &esc());
    assert!(o.visible(), "the first Esc closes only the bar");
    assert_eq!(h.model().search_bar, None);

    press_key(&mut o, &cmd("f"));
    let bar = h.model().search_bar.expect("Cmd+F reopens the bar");
    assert_eq!(bar.query, "a한", "the query was kept");
    assert!(bar.replace_on_type);
    press_key(&mut o, &ch("z"));
    let bar = h.model().search_bar.expect("open");
    assert_eq!((bar.query.as_str(), bar.replace_on_type), ("z", false));
    poll_until(&mut o, &h, "1/3", |m| {
        m.search_bar.as_ref().is_some_and(|b| b.counter == "1/3")
    });
    // Matches are tinted while the bar is open.
    let m = h.model();
    assert!(has_tint(&m.rows[0], Tint::CurrentMatch));
    assert!(has_tint(&m.rows[1], Tint::Match));

    press_key(&mut o, &esc());
    assert_eq!(h.model().search_bar, None);
    assert!(
        h.model().rows.iter().all(|r| r.tints.is_empty()),
        "the match tints go with the bar"
    );
    press_key(&mut o, &cmd("g"));
    assert_eq!(
        counter(&h).as_deref(),
        Some("2/3"),
        "Cmd+G reopens and moves on"
    );
    press_key(&mut o, &cmd_shift("g"));
    assert_eq!(counter(&h).as_deref(), Some("1/3"));

    // Space typed into the open bar goes to the query, not to paging.
    press_key(&mut o, &space(M::empty()));
    assert_eq!(query(&h).as_deref(), Some("z "));
    assert_eq!(top_line(&h), Some(1));
}

#[test]
fn r8_4_cmd_g_with_no_query_does_nothing() {
    let dir = TempDir::new("r8-4-none");
    let (mut o, h) = opened(&dir, "z.txt", "z1");
    assert_eq!(press_key(&mut o, &cmd("g")), Handled::Consumed);
    assert_eq!(h.model().search_bar, None);
}

#[test]
fn r8_5_preedit_shows_in_the_bar_and_left_right_do_nothing() {
    let dir = TempDir::new("r8-5");
    let (mut o, h) = opened(&dir, "a.txt", &numbered(100));
    press_key(&mut o, &cmd("f"));
    press_key(&mut o, &ch("a"));
    assert_eq!(
        o.on_command(&OverlayCommand::ImePreedit("ㅎ".into())),
        Handled::Consumed
    );
    let bar = h.model().search_bar.expect("open");
    assert_eq!((bar.query.as_str(), bar.preedit.as_str()), ("a", "ㅎ"));
    let before = h.model();
    for k in [named(NamedKey::ArrowLeft), named(NamedKey::ArrowRight)] {
        assert_eq!(press_key(&mut o, &k), Handled::Consumed);
    }
    assert_eq!(
        h.model(),
        before,
        "←/→ change neither the query nor the view"
    );
}

#[test]
fn r8_7_cmd_v_appends_the_clipboards_first_line() {
    let dir = TempDir::new("r8-7");
    let clip: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(Some("bc\r\nde".into())));
    let read = Rc::clone(&clip);
    let (o, h, _) = viewer();
    let mut o = o.with_clipboard_reader(move || read.borrow().clone());
    open(&mut o, &dir.file("a.txt", "abc"));
    poll_until(&mut o, &h, "the document", loaded);
    press_key(&mut o, &cmd("f"));
    press_key(&mut o, &ch("a"));

    assert_eq!(press_key(&mut o, &cmd("v")), Handled::Consumed);
    assert_eq!(
        query(&h).as_deref(),
        Some("abc"),
        "no \\r, and only the first line"
    );

    *clip.borrow_mut() = None;
    assert_eq!(press_key(&mut o, &cmd("v")), Handled::Consumed);
    assert_eq!(query(&h).as_deref(), Some("abc"));

    assert_eq!(press_key(&mut o, &cmd("f")), Handled::Consumed);
    assert!(h.model().search_bar.is_some_and(|b| b.replace_on_type));
    *clip.borrow_mut() = Some("xy".into());
    assert_eq!(press_key(&mut o, &cmd("v")), Handled::Consumed);
    let bar = h.model().search_bar.expect("open");
    assert_eq!((bar.query.as_str(), bar.replace_on_type), ("xy", false));
}

// ---- R9: selection and copy ----

/// A viewer whose Cmd+C lands in the returned log.
fn copying(
    dir: &TempDir,
    text: &str,
    cells: WindowCells,
) -> (FileViewerOverlay, FileViewHandle, Rc<RefCell<Vec<String>>>) {
    let copied = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&copied);
    let (o, h, _) = viewer();
    let mut o = o.with_copy_sink(move |s| log.borrow_mut().push(s.to_owned()));
    open_at(&mut o, &dir.file("a.txt", text), None, cells);
    poll_until(&mut o, &h, "the document", loaded);
    (o, h, copied)
}

#[test]
fn r9_1_a_drag_across_a_wrapped_line_copies_logical_text() {
    let dir = TempDir::new("r9-1");
    // Two lines: a 3-column gutter, so 9 window columns leave 6 text columns.
    let cells = WindowCells {
        cols: 9,
        rows: 10,
        cell: [CW, CH],
    };
    let (mut o, h, copied) = copying(&dir, "\tlet x = 1;\ny", cells);
    let m = h.model();
    let gutters: Vec<_> = m.rows.iter().map(|r| r.gutter).collect();
    assert_eq!(
        gutters,
        vec![Some(1), None, None, Some(2)],
        "the Given: wrapped"
    );
    assert_eq!(
        row_text(&m.rows[0]),
        "    le",
        "the tab is expanded in the drawn row"
    );

    // The first row's text start, then the cell after `y`.
    assert_eq!(
        press_at(&mut o, [3.0 * CW + 1.0, 1.5 * CH]),
        Handled::Consumed
    );
    o.on_hover(Some(cell(4, 4)));
    assert!(
        has_tint(&h.model().rows[1], Tint::Selection),
        "the drag extends the selection"
    );
    o.on_release(cell(4, 4));
    press_key(&mut o, &cmd("c"));
    assert_eq!(*copied.borrow(), vec!["\tlet x = 1;\ny".to_owned()]);
}

#[test]
fn r9_2_cmd_a_selects_all_and_a_click_clears() {
    let dir = TempDir::new("r9-2");
    let (mut o, _h, copied) = copying(&dir, "one\ntwo\nthree", CELLS);
    press_key(&mut o, &cmd("a"));
    press_key(&mut o, &cmd("c"));
    assert_eq!(*copied.borrow(), vec!["one\ntwo\nthree".to_owned()]);

    press_at(&mut o, cell(5, 2));
    o.on_release(cell(5, 2));
    press_key(&mut o, &cmd("c"));
    assert_eq!(
        copied.borrow().len(),
        1,
        "after a click, Cmd+C copies nothing"
    );
}

#[test]
fn r9_3_a_press_in_the_gutter_clamps_to_the_line_start() {
    let dir = TempDir::new("r9-3");
    let (mut o, _h, copied) = copying(&dir, "aaa\nbbb\nccc\nddd\neee", CELLS);
    // Line 3 is window row 3; its gutter is columns 0..3.
    press_at(&mut o, cell(0, 3));
    // Line 4's text, after its second char: gutter 3, then `dd`.
    o.on_hover(Some([5.0 * CW + 1.0, 4.5 * CH]));
    o.on_release([5.0 * CW + 1.0, 4.5 * CH]);
    press_key(&mut o, &cmd("c"));
    assert_eq!(*copied.borrow(), vec!["ccc\ndd".to_owned()]);

    // The header clamps to the top text row.
    press_at(&mut o, cell(4, 0));
    o.on_release(cell(5, 1));
    press_key(&mut o, &cmd("c"));
    assert_eq!(copied.borrow().last().map(String::as_str), Some("a"));
}

/// D8: dragging below the text area scrolls a row per pointer event.
#[test]
fn d8_dragging_past_the_bottom_scrolls_a_row_per_event() {
    let dir = TempDir::new("d8");
    let (mut o, h, _) = copying(&dir, &numbered(200), CELLS);
    press_at(&mut o, cell(5, 1));
    for _ in 0..3 {
        o.on_hover(Some(cell(5, 40)));
    }
    assert_eq!(top_line(&h), Some(4));
    o.on_release(cell(5, 40));
}

// ---- R12.1: registration ----

#[test]
fn r12_1_the_viewer_is_registered_first_at_400_covering_the_window() {
    let overlays = feature_overlays(None, no_deadline());
    let first = overlays.first().expect("overlays are registered");
    assert_eq!(first.priority(), 400);
    assert!(first.covers_window());
    assert!(!first.visible(), "never restored open");
    let covering: Vec<i32> = overlays
        .iter()
        .filter(|o| o.covers_window())
        .map(|o| o.priority())
        .collect();
    assert_eq!(covering, vec![400, 300]);
    assert_eq!(
        first.layer().z_order(),
        renderer::file_view_layer::FILE_VIEW_Z
    );
}
