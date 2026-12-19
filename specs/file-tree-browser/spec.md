# Spec: file-tree-browser

## Meta
- **Created**: 2026-12-14
- **Type**: dev
- **Status**: approved
- **Approved by**: user
- **Approved at**: 2026-12-15
- **Mode**: unattended
- **Revised**: 2026-12-17, by the user (a design mock and four answers): the tree docks
  beside the sidebar. See `## Revision 2026-12-17`; it overrides every decision it names.

## Revision 2026-12-17: a dock beside the sidebar

The user sent a design mock (a dark panel beside the tab sidebar: an icon strip with a files
tab and a close button, the root as a title row, rows with chevrons and folder icons, a
rounded highlight on the selected row, a scrollbar) and asked for a folder button in the
sidebar's top icon row. Their four answers, verbatim in substance:

1. **Placement**: dock it beside the sidebar and narrow the terminal (rows are cut, not
   rewrapped, as the ai-monitor's are — architecture G4).
2. **Strip**: only the files icon and the close button.
3. **Keyboard**: the panel has the keyboard only after it opens or is clicked; a click on the
   terminal gives it back; `Esc` closes only while the panel has it.
4. **Sidebar button**: a folder icon in the top icon row, beside filter, + and the panel
   icon, toggling the tree like `Cmd+Shift+E`.

### D14: A left dock between the sidebar and the grid, at priority 250 and z 40
- **Status**: resolved (user)
- **Replaces**: D1 entirely; D2's "owns all input" and "opens over the overview"; D6's
  header, colours and tint; D8's geometry; D9's `WindowCells` fan-out and launch send.
- **Rationale**: The renderer's left band splits in two. `sidebar_band` is the sidebar's own
  width and `left_dock` the dock's; `left_inset = sidebar_band + left_dock` stays the grid's
  origin, so opening the dock narrows the grid exactly as opening the ai-monitor does.
  `Renderer::set_file_dock_open` sets it; the width is `FILE_DOCK_WIDTH` (300 logical px),
  fitted by the ai-monitor's own `monitor_band_px` against a `FILE_DOCK_MIN_WIDTH` (180) and
  the grid's minimum. `FrameCtx` gains `left_dock`, and the sidebar's layers measure their
  width as `left_inset - left_dock`.
  - `FileTreeOverlay` is at **250**: under the overview (300), which covers it and keeps every
    key while open, and over the rename field (200). It no longer covers the window
    (`covers_window() == false`), so the covering set is `main`'s `[400, 300]` again. A new
    `Overlay::docks_left()` marks it; `OverlayHost::{left_dock_visible, press_dock,
    wheel_dock, press_elsewhere}` route the band's pointer events to it alone, and
    `input::pointer_owner` gains `PointerOwner::Dock`.
  - It is drawn by its own `renderer::file_dock::FileDockLayer` (`FILE_DOCK_Z = 40`, above
    the sidebar's chrome at 30 and below the ai-monitor's 100) from a `DockModel` through a
    `DockHandle`: root name, a note, `DockRow { depth, kind, name, suffix, dim, selected }`,
    a message, the scroll and whether it has the keyboard. Geometry is one pure function,
    `file_dock::layout(DockGeom)`, shared by the layer, the overlay's hit-test and its row
    count, so the drawn rows and the pressed rows cannot disagree. The app sends
    `OverlayCommand::DockGeometry` whenever the band changes.
  - The look is the mock's: a 48 px strip (files tab, close `×`), the root's name as a title
    row with a chevron and folder icon, 30 px rows indented 20 px a level with chevrons,
    folder and document icons, 14 px text, a 6 px rounded highlight (lighter while the dock
    has the keyboard, dimmer when it does not) and a scrollbar thumb when rows overflow.
    Hidden entries, status rows and the `→ target` suffix are muted. `DIR_COLOR` is gone.
  - Opening a file still stacks the full-window viewer (400) over everything, so `Esc`
    returns to the tree as before; the viewer sizes itself from its own `WindowCells`.
  - **Strongest case against**: G10 and the original Non-goals gave the left side to the tab
    list. The user's mock and answer decide it: the dock sits *beside* the list, not in it,
    and the tab cards keep their order.

### D15: Keyboard focus
- **Status**: resolved (user)
- **Rationale**: The dock has the keyboard after the chord, the sidebar button, `OpenFolder`
  or a press anywhere in its band. A left press anywhere else (`OverlayHost::press_elsewhere`)
  gives it back, keeping the selection. With the keyboard, D7's keys act, `Esc` closes, IME
  text is swallowed, and any other plain key is consumed; a ⌘ chord the tree does not use
  (`Cmd+T`, `Cmd+W`, …) gives the keyboard back and passes through, so the app's chords still
  work beside it. Without the keyboard every key passes through except the chord, which
  closes it.

### D16: The sidebar's folder button
- **Status**: resolved (user)
- **Rationale**: `ChromeRegion::FileTree` sits left of the filter in the header's button row
  and draws `Icon::Folder`, hover-aware like its neighbours. A press maps to
  `SidebarAction::ToggleFileTree`, which sends `OverlayCommand::ToggleFileTree { cwd }` with
  the active tab's folder: the same open as the chord (D3) when hidden, a close when shown.
  The search slot ends one gap left of the new button, so its floor at a 260 px sidebar drops
  from 128 to 92 logical px.

### D18: The open tree follows the tab's folder
- **Status**: resolved (user, 2026-12-17: "the folder viewer does not change when I `cd`")
- **Rationale**: While the dock is open, `sync_file_dock` reads the active tab's cwd from the
  metadata snapshot each frame (the published value only, never the pid lookup, so no
  syscall; the worker republishes the active tab every 500 ms). `tree_view::follow_cwd`
  records the first folder seen after an open and sends `OverlayCommand::FollowCwd(path)`
  once per later change, so a `cd` and a switch to another tab both move the tree. The tree
  opens again on that folder's project with it revealed (D3), keeps the keyboard where it was,
  and keeps the old tree on screen until the new one lands. A hidden tree passes the command
  through; a closed dock forgets the folder. Expansions are not carried over: the follow is a
  fresh open, as D12 makes every open.
  - **Rejected**: keeping the root and only revealing inside it, which cannot follow a `cd`
    into another project, and is the same open when the root does not change.

### D17: How the dock is tested
- **Status**: assumed
- **Rationale**: As D13, with the frame tests rewritten for the band: `tt11_tree_frame.rs`
  captures the renderer with the dock open and asserts the band's background where the grid
  used to start, ink in both names, the focused and the blurred highlight colours, and grid
  ink right of the band. Disabling the layer's draw turns all four red (checked).
  `tt12_tree_dock.rs` covers D15 and D16 through the overlay and the host.

## Goal
"file-tree browser as a full-window overlay" (`/harness-ops:specify … mode:unattended`,
2026-12-14, on branch `feat/folder-viewer`, after the user was given the open questions:
what "architecture" means, where it lives on screen, how it is opened).

## Non-goals
- Any change to the file system: no create, rename, delete, move, copy-file or permission
  change. The browser is read-only, as the file viewer is.
- `.gitignore` filtering and git status decorations (no `ignore`/`git2` crate is in the tree,
  and the browser runs no `git` process).
- Live refresh by watching the file system (`notify` is in `Cargo.lock` only transitively).
  A manual refresh exists instead (D4).
- A filter or search box inside the tree, and type-ahead jumping.
- File sizes, modification times, permissions or icons beyond the text markers in D6.
- ~~A docked or sidebar tree.~~ Reversed by the user on 2026-12-17 (D14): the tree docks
  beside the tab list. The right dock is still the ai-monitor's alone.
- A code-architecture map (crate or module dependency graph) or a static `tree`-style summary.
- Restoring the browser open at launch, or keeping its expansion state between opens.
- Opening files in an external editor or previewing them inside the tree.

## Confirmed Goal
A read-only **file-tree browser** inside Crewterm, drawn as a **full-window overlay** like the
file viewer and the overview. It shows one folder as an expandable tree: folders first, then
files, each folder's contents read from disk only when it is expanded. The user moves through
it with the keyboard or the pointer, and opening a file shows it in the existing file viewer.
`Esc` in the viewer returns to the tree as it was (inferred). It never changes anything on
disk.

**How it opens (inferred).**
- `Cmd+Shift+E` (the "Explorer" chord) opens it at the active tab's **project root**: the
  nearest folder containing `.git`, at or above the tab's working directory. The tab's own
  folder is expanded and selected. The chord, or `Esc`, closes it.
- ⌘-clicking a **folder** path in terminal output opens it rooted at that folder, the way
  ⌘-clicking a file path opens the viewer today.

**Done when:**
- `Cmd+Shift+E` in a tab sitting in `crates/app/src` of this repository shows a full-window
  tree rooted at the repository, with `crates/` › `app/` › `src/` expanded and `src/`
  selected, folders above files at each level.
- Arrow keys, Enter and clicks expand and collapse folders. Enter on `viewer.rs` opens it in
  the file viewer, and `Esc` returns to the same tree, with the same selection and scroll.
- ⌘-clicking `crates/renderer` printed by `ls -d crates/*` opens the tree rooted there.
- A folder that cannot be read, a folder with over 10,000 entries, a broken symlink and a
  missing root each show a message or a marked row, never a panic or a frozen `Loading…`.
- `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` pass,
  and `cargo mutants -f` on each new file leaves no survivor that is not argued equivalent.

## Research

### The file viewer is the template, and it is a full-window overlay
- `FileViewerOverlay` (`crates/app/src/viewer.rs:57`) is priority 400 (`viewer.rs:40`),
  `covers_window() == true` (`viewer.rs:284`), visible exactly while it holds a `View`
  (`viewer.rs:220`). It owns every key while visible and passes every key through while
  hidden (`viewer.rs:226-243`). It swallows IME commit/preedit only while visible
  (`viewer.rs:263-278`).
- It never touches the file system on the UI thread: each open spawns one worker
  (`file_doc::spawn_worker`, thread name `file-viewer`, `crates/app/src/file_doc.rs:672`),
  told to stop with `Requests::close` and never joined (`file_doc.rs:10-13`). Results reach
  the overlay over an `mpsc` channel drained in `Overlay::poll` (`viewer.rs:346`), and the
  worker calls a `wake` callback after each result (`viewer.rs:59-61`).
- A worker that dies is shown, never left as `Loading…` (`viewer.rs:340-345`). The viewer
  shows `Cannot open {name}: no thread available` when the spawn fails (`viewer.rs:120-121`).
- It publishes a `renderer::file_view_model::FileViewModel` (`crates/renderer/src/file_view_model.rs:68`)
  through a `FileViewHandle` and bumps `revision` only on a change (`viewer.rs:196-212`).
- The `FileViewModel` is generic enough to draw a tree. It has a `header` (row 0), `rows`
  (`ViewRow { gutter: Option<u32>, runs: Vec<(String, [u8;3])>, tints }`), a centred
  `message`, a `ViewTheme` and `gutter_cols` (`file_view_model.rs:30-91`).
  `Tint::Selection` exists (`file_view_model.rs:19-27`).
- `FileViewLayer` (`crates/renderer/src/file_view_layer.rs:277`) draws it. Its z is the
  constant `FILE_VIEW_Z = 120`, returned by `z_order` (`file_view_layer.rs:32, 342-344`),
  with a compile-time assert that it is above `OVERVIEW_PANEL_Z` (110) (`file_view_layer.rs:33`).
  It caches on `(revision, viewport, scale, cell, atlas epoch, generation)`, so an unchanged
  frame writes no buffer (`file_view_layer.rs:17-22`). The layout is the pure `plan` function
  (`file_view_layer.rs:167`): the backdrop, the header band, tints offset by the gutter width,
  then runs from column `gutter_width()`.
- A pixel test for the layer exists: `crates/renderer/tests/file_view_frame.rs`.
- The viewer's integration tests drive a real overlay with a real worker over a temp dir and
  read the published model: `crates/app/tests/file_viewer.rs:1-60`. That shape (`TempDir`, a
  `poll_until` with a 5 s bound, `CELLS` 80 × 31) is the test template here.

### Overlay seams
- `Overlay` trait: `crates/app/src/seam.rs:273-360` (`priority`, `visible`, `on_key`,
  `on_wheel`, `on_press`, `on_release`, `on_hover`, `covers_window`, `layer`, `on_command`,
  `poll`).
- `OverlayHost` sorts by priority, highest first (`seam.rs:523-529`). `dispatch` offers every
  key to every overlay, visible or not, and the first `Consumed` wins (`seam.rs:618-630`).
  `press_covering` and `wheel_covering` give the first visible covering overlay that consumes
  (`seam.rs:574-594`). `hover_covering` and `release_covering` reach **every** visible
  covering overlay (`seam.rs:596-619`).
- `OverlayHost::command` stops at the first `Consumed` and fans out only `Cancel`
  (`seam.rs:701-713`). The viewer **always consumes** `OverlayCommand::WindowCells`
  (`viewer.rs:259-263`, `seam.rs:846-849`), so today no overlay below 400 ever receives it.
- Registration order and the overlay set live in `feature_overlays` (`crates/app/src/lib.rs:252-310`):
  viewer 400, `FlowOverlay` (overview) 300, `RenameOverlay` 200, `AiMonitorOverlay` 100,
  then presenters and `CaptureOverlay`. No overlay uses 350.
- `RenameOverlay::on_command` matches every `OverlayCommand` variant explicitly, "so the next
  command added still forces a decision" (`crates/app/src/rename.rs:518-530`).
- `AppCtx` carries `active_cwd: Option<PathBuf>` into `on_key` and `on_press`
  (`seam.rs:94-95`, populated at `terminal_app.rs:921, 2354, 2397`). Requests are queued on it
  and drained after dispatch (`seam.rs:228-262`), then applied by `Running::apply_requests`
  (`terminal_app.rs:971-1035`). `AppRequest::CopyToClipboard` is the precedent for a
  test-observable clipboard write (`seam.rs:164-167`). `Running::window_cells()` is in the
  same `impl Running` (`terminal_app.rs:1713`).

### ⌘-click today lights only regular files
- `term_core::path_at` finds the token. `hyperlink::resolve_path` (`crates/app/src/hyperlink.rs:422`)
  resolves it with injected `is_file`/`exists` probes. It walks up to the first `.git`, to
  `$HOME`, or to `MAX_PARENT_LEVELS = 8` parents (`hyperlink.rs:405`).
- The app's resolver is `resolve_on_disk` (`hyperlink.rs:467`), whose probe is
  `is_regular_file` = `metadata().is_file()` (`hyperlink.rs:457`), so a directory never
  lights. That is file-viewer D2/R2.4. R2.4's test stubs `is_file` directly, so it does not
  depend on the app's probe (`specs/file-viewer/spec.md:677-681`).
- `LitTarget::File { path, line, col }` (`crates/renderer/src/link_layer.rs:63-72`) is turned
  into `ClickTarget` by `click_target` (`hyperlink.rs:473-494`). The release arm sends
  `OverlayCommand::OpenFile` (`crates/app/src/terminal_app.rs:3153-3165`). The hover builds its
  `cwd` from `tabs.active_cwd` and `home` from `$HOME` (`terminal_app.rs:2095-2110`).
  `click_target(` appears 4 times in the workspace.

### Chords
- Used `Cmd` chords: `Cmd+Shift+M` (monitor), `F` (overview), `R` (rename), `S` (sidebar),
  `G` (capture); `Cmd+C/V/T/W/A/G/F/0/=/-/1-9`; `Cmd+,`, `Cmd+H`, `Cmd+Q`, `Cmd+M` (native menu,
  `crates/app/src/settings_menu.rs:68-77, 179-268`). `Cmd+C` is matched case-folded, so
  `Cmd+Shift+C` is taken (`crates/app/src/copy.rs:21`). No matcher reads `e`/`E` with ⌘
  (`rename.rs:209` is Ctrl+E inside the rename field). The overview's matcher is the model:
  super+shift, no ctrl/alt, `Key::Character` equal to `f` ignoring case (`crates/app/src/flow.rs:372-381`).
- Under the Korean input source, `input::chord_key` swaps in the Roman key for idle Cmd
  chords (architecture G9). A chord matched through `KeyInput.key` inherits that.

### Dependencies and conventions
- No `ignore`, `globset`, `git2` or `gix` crate is in `Cargo.lock`. `walkdir` and `notify` are
  present only transitively. `crates/app/Cargo.toml` already has `unicode-width`. Nothing new
  is needed: `std::fs::read_dir` and `DirEntry::file_type` cover the listing.
- `input::wheel_lines` (`crates/app/src/input.rs:875`) is the shared wheel rule (3 rows per
  line notch).
- CLAUDE.md: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`,
  no `unwrap()` outside tests, `cargo mutants -f <file> -j 4` per changed file, with survivors
  recorded as a count. `.cargo/mutants.toml` sets `copy_vcs = true`.
- `crates/app/tests/` already holds `tt{n}_*.rs` acceptance files from earlier unattended runs
  (39 files). Cargo collects every top-level `tests/*.rs` as an integration test.
- `send_window_cells` runs on a font refit, a config reload, `Resized` and
  `ScaleFactorChanged` (`terminal_app.rs:1678, 2661, 3224, 3232`), **not** in `App::start`
  (`terminal_app.rs:412`). `OpenFile` carries its own `cells`, so the viewer never noticed.
- Tests that pin the overlay set: `crates/app/tests/wiring.rs` (`len() == 7`, the priority
  list, the covering set `[400, 300]`), `tt1_graph_keys.rs`, `tt3_graph_monitor.rs` and
  `file_viewer.rs` `r12_1_*` (the covering set again).
- `hyperlink.rs:1323` `resolve_on_disk_lights_a_real_file_and_never_a_directory` pins that a
  directory does not light.
- `term_core::path_at` accepts a token containing `/`, or a `.` past its first char. So
  `crates/renderer` and `src/` are candidates, a bare `src` is not, and a bare `/` is
  (`crates/term-core/src/links.rs:314-375`).
- Nothing in the workspace normalises Unicode (no `unicode-normalization` in `Cargo.lock`).
  macOS file names may hold Hangul as conjoining jamo (한 = U+1112 U+1161 U+11AB), which a
  one-glyph-per-char layout draws apart.
- `▸`, `▾`, `→`, `…` and `·` all have glyphs in Menlo (checked with CoreText, 2026-12-14).
- docs: `docs/domain.md` keeps one vocabulary row per shipped overlay ("file viewer", "lit
  path"), which this feature must extend.

## Decisions

Citations like "file-viewer D2" name another spec's decision. A bare `D2` is this spec's.

### D1: A third full-window overlay, at priority 350 and z 115, drawn by the viewer's layer
- **Status**: superseded by D14 (2026-12-17); kept for history
- **Rationale**: `FileTreeOverlay` (`crates/app/src/tree_view.rs`) has priority **350** and
  `covers_window() == true`. It sits above the overview (300 / z 110) and below the file
  viewer (400 / z 120). It publishes a `FileViewModel` through its **own** `FileViewHandle`,
  drawn by a second `FileViewLayer` built with a new `FileViewLayer::with_z(handle, z)` at
  `FILE_TREE_Z = 115`. Const asserts keep `OVERVIEW_PANEL_Z < FILE_TREE_Z < FILE_VIEW_Z`.
  It reserves no inset, so the grid never reflows.
  - Stacking under the viewer is what makes "Esc goes back to the tree" need no code: the
    viewer closes and the tree is still there.
  - **Strongest case against**: `FileViewModel` is named for files, and a tree that later
    wants icons or right-aligned sizes will outgrow it. Accepted, because everything D6 draws
    is coloured runs and a tinted row, which the model already holds, and the layer already
    has pixel tests and a frame cache. A separate layer can replace it later without touching
    `file_tree.rs`.
  - **Rejected**: a new layer type (copies about 670 lines of pipeline and cache code); a tree
    mode inside `FileViewerOverlay` (two state machines in one 1,843-line file); a docked
    panel (the request says full-window, and architecture G10 gives both docks owners).

### D2: `Cmd+Shift+E` toggles it, and it owns all input while open
- **Status**: assumed; input ownership superseded by D15, and the over-the-overview exception by D14 (2026-12-17)
- **Rationale**: The chord is ⌘ and ⇧ without ⌃ or ⌥, and `Key::Character` equal to `e`
  ignoring case, the overview's matcher shape. Hidden, the overlay consumes only that chord.
  Visible, it consumes **every** key, every press and every wheel event, and IME commits and
  preedits. `Esc` and the chord close it. `Cancel` passes through and does not close it.
  - Because 350 outranks 300, the chord also opens the tree **over an open overview**, and
    closing it returns there. This is a deliberate exception to "the overview owns every
    key". While the viewer is open, the viewer consumes the chord and nothing happens.
  - **Rejected**: `Cmd+Shift+O`, which has no Explorer meaning; a View-menu item, which
    neither the viewer nor the overview has.

### D3: The chord opens the active tab's project root, with the tab's folder revealed
- **Status**: assumed
- **Rationale**: The root is `project_root(cwd, home, exists)`: the first directory, starting
  at `cwd` and walking up, where `dir/.git` exists. The walk stops after testing `home` or
  after `MAX_PARENT_LEVELS` (8) parents, as `resolve_path` does. With no `.git` found the root
  is `cwd`. With no `cwd` it is `home`. With neither it is `None`, shown as `No folder to show`.
  - On open, every folder from the root down to `cwd` is expanded and `cwd`'s row is selected,
    placed a third of the way down the text area (clamped). When the root **is** `cwd`, or for
    a ⌘-clicked folder, nothing below the root is expanded and the first row is selected.
  - If a folder on the way down is missing from its parent's listing, or cannot be read, the
    reveal stops there. A **missing** folder leaves its parent expanded and selected (the
    first row when the parent is the root). An **unreadable** one, `cwd` included, is shown
    expanded over its `Cannot read: {reason}` row, and the folder's own row is selected.
  - **Rejected**: the root at `cwd` (in `crates/app/src` the rest of the project would be out
    of reach); remembering the last root (a tab switch would show the wrong project).

### D4: One worker thread per open does every file-system call; folders are read on expand
- **Status**: assumed
- **Rationale**: Each open spawns one thread named `file-tree`, the viewer's shape
  (file-viewer D6). It has a FIFO job queue and a `closed` flag under one `Mutex` + `Condvar`,
  an `mpsc` result channel drained in `poll`, and a `wake` callback after each send.
  - **Open job**: resolve the root (D3), list it, list each reveal folder, and send **one**
    result holding all of it, so the tree appears once and fully revealed.
  - **List job**: list one folder. Each carries a request id, and the folder's node remembers
    the id it awaits. A result whose id is not the awaited one, or whose folder is no longer
    expanded, is dropped. The queue holds at most **one waiting job per folder**: a newer
    request replaces it, and collapsing the folder removes it. So holding Enter, which the
    overlay cannot tell from pressing it (`KeyInput` carries no repeat flag), cannot build a
    backlog.
  - Expanding always reads the folder again. Collapsing forgets its subtree, so re-expanding
    shows current contents with nested folders closed.
  - **`Cmd+R`** lists the root and every expanded folder again. Old rows stay until each result
    lands. A result is merged by name: a folder that still exists keeps its expansion. `Cmd+R`
    is ignored while any listing is awaited, so a held key cannot queue thousands of jobs.
    A subfolder that now fails shows its `Cannot read` row. If the **root** now fails, the
    tree is replaced by D10's message for that failure, and the refresh's later results are
    dropped.
  - **Close** sets `closed`, wakes the worker and drops the receiver. The thread is never
    joined. It checks `closed` before each listing, reveal listings included, and before each
    send, which runs under the same lock as `close`. So at most one capped listing (D5)
    outlives a close, and nothing is sent after it.
  - **A panic also wakes the app.** `poll` runs only when something wakes the loop
    (`poll_all`, in the `UserEvent::OverlayPending` arm), and a dead worker sends nothing. So a
    drop guard in the thread calls `wake` once when it unwinds from a panic, **after** the
    `mpsc::Sender` has been dropped, so that the poll it causes sees the disconnect. A normal
    exit does not wake. The file viewer lacks this (Known Gaps).
  - Tests reach all of this through a public builder, `with_lister(...)`, which replaces the
    function that lists a folder. It is the viewer's `with_clipboard_reader` idea.
  - **Rejected**: reading on the UI thread (a network mount would freeze the terminal);
    walking the whole tree up front (`target/` alone can hold 100,000 files); watching the
    disk (a non-goal).

### D5: What a listing holds: classified, sorted, capped entries with safe names
- **Status**: assumed
- **Rationale**: `list_dir(dir)` returns `Listing { entries, truncated }`. An `Entry` has
  `name` (for display), `path` (the real one, used for every operation), `kind`, `link` and
  `hidden`.
  - **Kind**: `Dir`, `File`, `Other` (fifo, socket, device) or `Broken`. `DirEntry::file_type`
    decides without an extra `stat`. A symlink takes its **target's** kind, or `Broken` when
    the target cannot be reached. `link` holds its target passed through `display_name`,
    because a target can hold the same unsafe characters as a name. A symlinked folder can be
    expanded: a loop only grows one level per user action, so it cannot hang.
  - **Order**: `Dir` first, then everything else. Within each group by lower-cased name, then
    by exact name.
  - **Cap**: at most `READ_CAP = 10,000` entries are read per folder. One more sets
    `truncated`. Which 10,000 is the file system's choice, because sorting happens after.
  - **Names**: `display_name` decodes lossily, replaces control characters with `U+FFFD` (a
    name can hold a newline or an escape), and composes conjoining Hangul jamo into syllables
    by the Unicode arithmetic rule, so `한글.txt` from Finder does not show as loose jamo.
  - Dotfiles are shown, dimmed. An entry whose own type cannot be read is listed as `Broken`
    with `link: None`, and so is a symlink whose target text cannot be read.
  - **Rejected**: hiding dotfiles (`.claude/` and `.github/` matter in a terminal); the
    `unicode-normalization` crate for one script.

### D6: How a row looks
- **Status**: assumed; the row *texts* and status rows stand, the header, colours and tint are superseded by D14 (2026-12-17)
- **Rationale**: Row 0 is the header and the remaining `rows - 1` rows are the text area. Each
  row's text starts at column 1 (`gutter_cols = 1`, every `ViewRow.gutter` is `None`):

  | Row | Text after `2 × depth` spaces | Colour |
  |---|---|---|
  | collapsed folder | `▸ name/` | `DIR_COLOR` |
  | expanded folder | `▾ name/` | `DIR_COLOR` |
  | file | two spaces, then `name` | theme foreground |
  | other | two spaces, then `name` | dim |
  | symlink | as its kind, then ` → target` | the suffix dim |
  | broken symlink | two spaces, then `name → target (broken)` | dim |
  | broken, no `link` | two spaces, then `name (broken)` | dim |
  | status row | two spaces, then the text below | dim |

  - The root's children are depth 0; the root itself is only in the header. Dim is
    `ViewTheme::gutter`. `DIR_COLOR` is `[0x8f, 0xa1, 0xb3]`, base16-ocean's blue. A hidden
    entry's name is dim whatever its kind. The theme is `highlight::view_theme()`.
  - **Status rows** sit one level under their folder: `Loading…`, `(empty)`,
    `Cannot read: {reason}`, `… more entries not shown (limit 10,000)` (last) and
    `listing stopped`. They can be selected but do nothing. An empty or unreadable **root**
    differs: empty shows `(empty)` at depth 0, unreadable shows D10's message.
  - The selected row carries `Tint::Selection` over columns `0..cols - 1`.
  - **Header**: the root with `$HOME` as `~` (`sidebar_model::display_cwd`), then two spaces
    and `enter open  left/right fold  cmd+c copy path  cmd+r refresh  esc close`. When that
    does not fit in `cols - 2`, the hints are dropped. If the root alone does not fit, its
    head is cut with `…` (the viewer's `tail_fit`, made `pub(crate)`). D10's
    `  · listing stopped` is always kept: the hints go first, then the root's head is cut to
    the columns left, as the viewer's `header` does for its own suffix. The root's path here,
    and D10's `{name}`, pass through `display_name` before they are cut, so a Korean folder
    name reads the same in the header, a message and a row. `Cmd+C` and every file operation
    use the real path. The header is empty
    whenever a centred message is shown.
  - A row wider than the window is cut at the edge; there is no sideways scroll.

### D7: Keyboard
- **Status**: assumed
- **Rationale**: These act only with no ⌘, ⌃ or ⌥ held:

  | Key | Effect |
  |---|---|
  | ↑ / ↓ | previous / next row, stopping at the ends |
  | PageUp / PageDown | move by the text-area height minus 1 (at least 1), clamped |
  | Home / End | first / last row |
  | → | collapsed folder: expand. Expanded folder: go to the row below it. Else nothing |
  | ← | expanded folder: collapse. Else go to the parent folder's row; nothing at depth 0 |
  | Enter | folder: toggle. File: open (D9). Else nothing |

  With ⌘ alone, `Cmd+C` copies the selected entry's absolute path through
  `AppRequest::CopyToClipboard` (nothing on a status row) and `Cmd+R` refreshes (D4). `Esc`
  closes under any modifiers. Every other key is consumed and does nothing.
  - After a key moves the selection, the view scrolls by the least amount that shows it.
  - When rows change without a key (a listing lands, a refresh merges), a selection that was
    on screen stays on the **same screen row**. If it was off screen, the top visible row's
    entry stays at the top. If that row is gone, the old scroll offset stays. All are clamped.
  - The selection follows an **entry**, not a row number, so rows arriving above it do not
    move it. If its row disappears (a refresh, or `Loading…` being replaced), the nearest
    ancestor folder still shown is selected, else the old row number, clamped. In that case
    the old scroll offset is kept (clamped), and if the old selection was on screen the view
    then scrolls by the least amount that shows the new one.
  - **Rejected**: `hjkl` (letters are better kept for a later filter).

### D8: Pointer
- **Status**: assumed; rows are the dock's (D14), and the strip and title row do nothing but focus, except the close button
- **Rationale**: A left press on a row selects it and acts as Enter: a folder toggles, a file
  opens. A press on the header or below the last row does nothing. The wheel scrolls through
  `input::wheel_lines` (3 rows per notch), clamped, without moving the selection. Hover and
  release do nothing. That matters, because `hover_covering` and `release_covering` also
  reach the tree while the viewer is open above it.
  - **Rejected**: double-click to open (needs a timer, and the overview acts on one press).

### D9: Opening a file stacks the viewer, and window size reaches both overlays
- **Status**: assumed; the `WindowCells` fan-out is reverted, the dock is sized by `DockGeometry` (D14)
- **Rationale**: An overlay cannot command another, so a new `AppCtx::open_file(path)` queues
  `AppRequest::OpenFile(PathBuf)`. `Running::apply_requests` turns it into
  `OverlayCommand::OpenFile { path, line: None, col: None, cells: self.window_cells() }` and
  redraws. The tree stays visible under the viewer. Every file the viewer refuses (binary, too
  large) shows the viewer's own message, and `Esc` returns to the tree.
  - `OverlayHost::command` fans out `WindowCells` as it does `Cancel`. The viewer keeps
    returning `Consumed`, so its tests hold. Without this the tree would never be resized.
  - `App::start` sends `WindowCells` once, so the first chord uses the real window size.
  - On a resize the tree clamps its scroll and keeps a selection that was on screen on screen.

### D10: Failures are shown, never a panic, never an endless `Loading…`
- **Status**: assumed
- **Rationale**: `{name}` is the root's last component, or the whole path when it has none.
  `{reason}` is `io::ErrorKind`'s text, such as `permission denied`.

  | When | Shown |
  |---|---|
  | opening | centred `Loading…`, empty header |
  | no cwd and no home | centred `No folder to show` |
  | root missing | centred `Folder not found: {name}` |
  | root is not a folder | centred `Not a folder: {name}` |
  | root unreadable | centred `Cannot read {name}: {reason}` |
  | thread cannot start | centred `Cannot open {name}: no thread available` |
  | worker died before the tree | centred `Cannot read {name}` |
  | worker died after it | header gains `  · listing stopped` after the root. Folders showing `Loading…`, and folders expanded later, show `listing stopped`. Folders that were only being refreshed keep their rows. `Cmd+R` does nothing |
  | a subfolder unreadable | its `Cannot read: {reason}` row |

  - For the two rows that can precede root resolution, `{name}` is the ⌘-clicked folder's, or
    the cwd's, or home's. With a centred message, only `Esc` and the chord act.
  - **Tiny windows**: all size arithmetic saturates. With no text rows (0 or 1 window rows)
    the published `rows` is empty and keys still move the selection. When text rows come
    back, the view scrolls by the least amount that shows the selection, or uses D3's
    placement if the tree arrived while there were none. What the layer draws in such a window is the
    viewer's existing behaviour.
  - macOS privacy refusals (Desktop, Documents) arrive as `permission denied`, the same row.

### D11: ⌘-hover lights folders too, decided at hover
- **Status**: assumed (amends file-viewer D2, "only existing regular files light")
- **Rationale**: A pure `resolve_target(token, cwd, home, is_file, is_dir, exists)` returns
  `Option<PathTarget>`, with `PathTarget::{File, Folder}`. It runs `resolve_path` with
  `is_file` first, and only when that finds nothing runs it with `is_dir`. So **every token
  that lights a file today still lights that same file**. The cost is at most 36 probes, only
  on a miss, and D2's `(token, cwd)` cache still covers snapshot edges.
  - A token made only of `/` never resolves to a folder, or every lone slash in prose would
    light.
  - `LitTarget::Folder(PathBuf)` and `ClickTarget::Folder(PathBuf)` are new. A `:line` suffix
    on a folder is dropped. The release arm sends
    `OverlayCommand::OpenFolder { path, cells }`, which the tree always consumes, opening
    rooted there. The viewer and the rename field pass it through.
  - **Rejected**: one combined file-or-folder probe (a nearer folder could take over a token
    that lights a file today); deciding at click time (`click_target` promises that nothing is
    re-resolved).

### D12: Each open is fresh
- **Status**: assumed
- **Rationale**: Closing drops the tree, its expansion, selection and scroll. It is never
  restored at launch. `OpenFolder` while open replaces the tree. Rejected: keeping expansion
  between opens, which the overview does, because the root follows the active tab.

### D13: How it is tested
- **Status**: assumed
- **Rationale**: Pure functions are tested directly, and the overlay through its public API
  over real temp folders with its real worker, reading the published `FileViewModel` (the
  shape of `crates/app/tests/file_viewer.rs`). One test captures pixels, because a model test
  stays green over a blank frame (CLAUDE.md, "The exemplar"). New files are judged by
  `cargo mutants`. Rejected: exposing the tree's internals for tests.

## Constraints
- No file-system call for the tree on the UI thread, root resolution included. The one
  existing exception stays: the ⌘-hover probes (D11).
- Read-only: no call that creates, changes or removes anything.
- An unchanged visible frame writes no buffer. The overlay publishes only the rows on screen
  and bumps `revision` only on a change (architecture G1).
- `term-core` is not changed. `renderer` names no `app` type (dependency-direction rule).
- No new crate. `Cargo.lock` does not change.
- No `unwrap()` or `expect()` outside tests. A poisoned lock is recovered, as `Requests::lock` does.
- Every file that ⌘-hover lights today still lights, with the same target.
- Only names other code needs are re-exported from `crates/app/src/lib.rs`. No module becomes `pub`.
- `unsafe`, `#[cfg(target_os)]` and GUI crates are not used.

## Known Gaps
- In a folder of over 10,000 entries, which ones are shown is up to the file system (D5).
- A listing stuck on a dead network mount blocks later listings in that open. The UI stays
  live and closing works, but `Cmd+R` is ignored meanwhile (D4) and the thread lingers until
  the system call returns. Closing and reopening starts a fresh worker.
- Holding `Cmd+Shift+E` opens and closes the tree repeatedly, as holding `Cmd+Shift+F` does
  for the overview. Each abandoned worker leaves at its next `closed` check.
- The file viewer's own worker does not wake the app when it dies, so its `Loading…` can stay
  until some other event. Found while writing this spec; fixing it is separate work.
- Only Hangul is composed for display. A decomposed `é` may still draw as two glyphs.
- Very deep folders push names past the right edge (D6). `Cmd+C` still copies the full path.
- `Cmd+Shift+E` while a Hangul syllable is being composed relies on architecture G9's chord
  replay. It is checked by hand only.
- First expanding Desktop, Documents or Downloads may raise a macOS permission prompt.

## Requirements

Shared test setup. "The overlay" is an `app::FileTreeOverlay` built with `new(wake, handle)`,
`with_home(..)` and, where stated, `with_lister(..)`, driven through the `Overlay` trait.
`CELLS` is 80 × 31 cells of 10 × 20 px, so the text area has 30 rows. "Row text" is a published
`ViewRow`'s runs joined together. "Settled" means `poll()` was called until no row or message
reads `Loading…`, for at most 5 s. After `Cmd+R` that proves nothing, because old rows stay, so
"refreshed" means `poll()` was called until the stated result appears, for at most 5 s. Unless
a case says otherwise, `with_home` gets the **parent** of the temp root, so the header shows
`~/{root name}` and fits (a macOS temp path alone is wider than 80 columns). The chord is sent as `KeyInput` with ⌘⇧ and
`Key::Character("E")`, with `AppCtx`'s `active_cwd` as the tab's folder, after one
`OverlayCommand::WindowCells(CELLS)`.

**Since D14** the tests send `OverlayCommand::DockGeometry(DOCK)` instead, with `DOCK` a band
300 × 990 px at scale 1: the 48 px strip, the 30 px title row, then exactly 30 entry rows, the
same 30 as `CELLS`. "Row text" is rebuilt from a `DockRow` as D6 writes it (indent, `▸ `/`▾ `,
name, `/` for a folder, suffix), and "selected" is `DockRow::selected`. Where a case below
names the header, it now means `DockModel::root` (the root's own name) and `note`.

### R0: A folder can be browsed full-window, and its files read, without leaving the terminal — D1, D2, D3, D9, D11

#### R0.1: The chord browses this repository (manual)
- **Given**: the running app, with a tab in `crates/app/src` of this repository.
- **When**: the user presses `Cmd+Shift+E`, selects `viewer.rs`, presses Enter, then `Esc`.
- **Then**: a full-window tree rooted at the repository shows `src/` expanded and selected;
  the viewer shows `viewer.rs`; `Esc` returns to the same tree, selection and scroll.

#### R0.2: ⌘-clicking a folder path opens the tree there (manual)
- **Given**: `ls -d crates/*` printed at the repository root.
- **When**: the user holds ⌘ over `crates/renderer` and clicks.
- **Then**: the path is underlined on hover, and the tree opens with `…/crates/renderer` in
  its header.

#### R0.3: The chord opens the tree under the 2-Set Korean input source (manual)
- **Given**: the Korean input source, once idle and once with a syllable being composed.
- **When**: the user presses `Cmd+Shift+E`.
- **Then**: the tree opens both times, and a composed syllable is committed to the shell.

### R1: The chord opens the project root and reveals the tab's folder — D3

#### R1.1: `project_root` returns the nearest folder holding `.git`
- **Given**: an `exists` stub true only for `/w/.git`, and home `/Users/me`.
- **When**: `project_root(Some("/w/crates/app"), home, exists)` and `project_root(Some("/w"), ..)`
  are called.
- **Then**: both return `Some("/w")`.

#### R1.2: The walk stops at home and after 8 parents, and falls back to the cwd
- **Given**: in turn, `.git` only at `/Users/.git` with cwd `/Users/me/a` and home `/Users/me`;
  `.git` at `/Users/me/.git` with the same cwd and home; `.git` 8 parents above a cwd outside
  home; and `.git` 9 parents above it.
- **When**: `project_root` is called for each.
- **Then**: it returns `/Users/me/a`, `/Users/me`, the folder 8 parents up, and the cwd.

#### R1.3: With no cwd the root is home, and with neither there is none
- **Given**: an `exists` stub that is always false.
- **When**: `project_root(None, Some(home), ..)` and `project_root(None, None, ..)` are called.
- **Then**: they return `Some(home)` and `None`.

#### R1.4: Opening expands the way down to the tab's folder and selects it
- **Given**: a temp root holding `.git/` and folders `d00`…`d49`, with the cwd at `d30`, empty.
- **When**: the chord is sent to the overlay and it settles.
- **Then**: the header starts with `~/{root name}`; `▾ d30/` is on the 11th text row (30 / 3 = 10 rows
  above it) and is the only row with `Tint::Selection`; the row below it reads `(empty)` after
  its indent.

#### R1.5: With the root as the tab's folder, nothing is expanded and the first row is selected
- **Given**: a temp folder with no `.git` at or above it within the walk, used as `home` too,
  holding folder `a` and file `b.txt`.
- **When**: the chord is sent with that folder as the cwd and the overlay settles.
- **Then**: the rows are `▸ a/` and `  b.txt`, and the first is selected.

#### R1.6: A reveal that meets a missing or unreadable folder stops and still shows the tree
- **Given**: a root with `.git/` and `a/b/c`, cwd `a/b/c`, and a lister that, in turn, omits `b`
  from `a`'s listing, and returns `PermissionDenied` for `b`.
- **When**: the chord is sent and the overlay settles.
- **Then**: the first time `▾ a/` is selected. The second time `▾ b/` is selected, with
  `Cannot read: permission denied` in the row below it.

### R2: `list_dir` returns one folder's entries, classified, sorted, capped and safely named — D5

#### R2.1: Entries carry their kind, link target and hidden flag
- **Given**: a temp folder holding folder `d`, file `f`, a Unix socket `s`, `.h`, and symlinks
  `to_d` → `d`, `to_f` → `f` and `gone` → `nowhere`.
- **When**: `list_dir` is called on it.
- **Then**: the names read `d`, `to_d`, `.h`, `f`, `gone`, `s`, `to_f`, with kinds `Dir`,
  `Dir`, `File`, `File`, `Broken`, `Other`, `File`; only the symlinks have `link`, holding
  `d` (`to_d`), `f` (`to_f`) and `nowhere` (`gone`); only `.h` is `hidden`; each `path` is the
  folder joined with the real name.

#### R2.2: Folders come first, then names without regard to case
- **Given**: files `b`, `A`, `a`, `.z` and folders `Zed`, `alpha`.
- **When**: `sort_entries` is called on them in any order. (The default macOS volume cannot
  hold both `A` and `a`.)
- **Then**: the names read `alpha`, `Zed`, `.z`, `A`, `a`, `b`.

#### R2.3: One entry over the cap marks the listing truncated
- **Given**: folders with exactly 3 and exactly 4 files.
- **When**: `list_dir_with_cap(dir, 3)` is called on each.
- **Then**: both return 3 entries; `truncated` is false for the first and true for the second.
  `READ_CAP == 10_000`.

#### R2.4: Display names are safe and composed
- **Given**: the names `"a\nb\u{1b}[31m"`, `"\u{1112}\u{1161}\u{11ab}.txt"`,
  `"\u{1100}\u{1161}"`, `"한.txt"`, a lone `"\u{11ab}"`, and the bytes `b"x\xff"`.
- **When**: `display_name` is called on each.
- **Then**: it returns `"a\u{fffd}b\u{fffd}[31m"`, `"한.txt"`, `"가"`, `"한.txt"`, `"\u{11ab}"`
  and `"x\u{fffd}"`.

#### R2.5: A folder that cannot be listed is an error, not an empty listing
- **Given**: a missing path and a regular file.
- **When**: `list_dir` is called on each.
- **Then**: it returns `Err` with kind `NotFound` and `NotADirectory`.

#### R2.6: A symlink's target text is made safe like a name
- **Given**: a temp folder holding one symlink `l` whose target is `x\ny` (a real newline) and
  does not exist.
- **When**: `list_dir` is called on it.
- **Then**: the entry is `Broken` with `link` equal to `Some("x\u{fffd}y")`.

### R3: Folders are read on expand, on the worker, and stale work is dropped — D4

#### R3.1: Only expanded folders are listed, and only on the `file-tree` thread
- **Given**: a root with folders `a` and `b`, and a lister that records each path and
  `thread::current().name()`.
- **When**: the tree opens, then `a` is expanded with →, settling each time.
- **Then**: exactly the root and then `a` were listed, each on a thread named `file-tree`.

#### R3.2: Re-expanding reads the folder again, with nested folders collapsed
- **Given**: `a` expanded, with its subfolder `a/n` expanded.
- **When**: `a` is collapsed, file `a/new.txt` is created, and `a` is expanded and settles.
- **Then**: `new.txt` has a row and `n` reads `▸ n/`.

#### R3.3: A listing that lands after its folder was collapsed changes nothing
- **Given**: a lister blocked inside `a`, and `a`'s row showing `Loading…` below it.
- **When**: `a` is collapsed, the lister is released, and `poll()` runs for 200 ms.
- **Then**: the rows equal those before `a` was expanded.

#### R3.4: The queue holds at most one waiting job per folder
- **Given**: folders `a` and `b`, and a lister blocked inside `b`.
- **When**: `a` is expanded and collapsed four times and then expanded, and the lister is
  released and the tree settles.
- **Then**: `a` was listed exactly once.

#### R3.5: `Cmd+R` merges fresh listings into the tree
- **Given**: `a` and its subfolder `a/n` expanded, with file `a/old.txt` selected.
- **When**: `a/old.txt` is deleted, `a/new.txt` is created, and `Cmd+R` is sent and has refreshed.
- **Then**: `new.txt` has a row, `old.txt` has none, `n` still reads `▾ n/`, and `a` is
  selected. Before the results landed no row read `Loading…`.

#### R3.6: `Cmd+R` is ignored while a listing is awaited
- **Given**: a counting lister blocked inside `a`.
- **When**: `Cmd+R` is sent five times, then the lister is released and the tree settles.
- **Then**: the root was listed once and `a` once.

#### R3.7: Nothing is listed or sent after a close
- **Given**: a lister blocked inside `a`, with `b` queued behind it.
- **When**: `Esc` is sent, the wake count is read, and the lister is released.
- **Then**: 200 ms later `b` was never listed and the wake count has not changed.

#### R3.8: A refresh whose root fails replaces the tree with the message
- **Given**: an open root `p` with `a` expanded.
- **When**: `p` is deleted and `Cmd+R` is sent and has refreshed.
- **Then**: the message is `Folder not found: p` and no rows are published.

### R4: Each row and the header read as the design says — D6

#### R4.1: Row texts follow kind, depth and state
- **Given**: a root with folder `a` (expanded, holding `x.rs`), folder `b`, folder `e`
  (expanded, empty), file `f.txt`, and symlinks `lf` → `f.txt` and `lost` → `nowhere`.
- **When**: the tree settles.
- **Then**: the row texts are `▾ a/`, `    x.rs`, `▸ b/`, `▾ e/`, `    (empty)`, `  f.txt`,
  `  lf → f.txt` and `  lost → nowhere (broken)`. Every `gutter` is `None` and `gutter_cols`
  is 1. With a lister returning a `Broken` entry `z` with no `link`, its row is `  z (broken)`.

#### R4.2: Hidden entries are muted, and a link takes its target's kind (D14)
- **Given**: folder `d`, hidden folder `.g`, file `f`, hidden file `.h`, symlink `l` → `f`.
- **When**: the tree settles.
- **Then**: the rows are `.g` (closed folder, dim), `d` (closed folder), `.h` (file, dim), `f`
  (file) and `l` (file), and `l`'s suffix is ` → f`. The layer draws `dim` and the suffix in
  the muted colour.

#### R4.3: A truncated folder ends with the limit row, and an empty root says so
- **Given**: a lister returning `truncated: true` with two files; then an empty root.
- **When**: each tree settles.
- **Then**: the first ends with `  … more entries not shown (limit 10,000)`; the second has
  the single row `  (empty)`.

#### R4.4: The selected row is marked, and only it (D14)
- **Given**: a settled tree of three files.
- **When**: ↓ is sent.
- **Then**: `selected` is `[false, true, false]`, and the model is focused.

#### R4.5: The title row names the root (D14)
- **Given**: home `/h`, and a lister that serves an empty listing.
- **When**: `OpenFolder` opens `/h/proj`, then `/`.
- **Then**: the root is `proj` with an empty note, then `/`. The layer cuts a long name with
  `…` to the row's width.

#### R4.6: The header and messages compose Hangul as rows do
- **Given**: a temp root whose name is `\u{1112}\u{1161}\u{11ab}`, and a missing folder with
  the same name elsewhere.
- **When**: each is opened with `OpenFolder`.
- **Then**: the root reads `한`, and the message is `Folder not found: 한`.

### R5: The keyboard moves through the tree, and the open tree takes every key — D2, D7

#### R5.1: ↑ ↓ PageUp PageDown Home and End move and clamp
- **Given**: 100 files and the first selected.
- **When**: ↑, ↓, PageDown, End, ↓, PageUp and Home are sent in turn.
- **Then**: the selected files are numbers 0, 1, 30, 99, 99, 70 and 0, and each is on screen.

#### R5.2: The view scrolls by the least amount
- **Given**: 100 files with number 29 selected on the last text row.
- **When**: ↓ is sent, then ↑.
- **Then**: the top row is file 1 after both.

#### R5.3: → and ← fold, unfold and step between levels
- **Given**: a root with folder `a` holding `x.rs`, `a` selected and collapsed.
- **When**: → (then settle), →, →, ←, ← and ← are sent.
- **Then**: `a` expands with `a` selected; `x.rs` is selected; nothing changes; `a` is
  selected; `a` collapses; nothing changes.

#### R5.4: Enter toggles a folder, and does nothing on a status row
- **Given**: an empty folder `e`, selected.
- **When**: Enter is sent and settles, ↓, Enter, ↑, Enter.
- **Then**: `e` expands over `(empty)`; the status row's Enter changes nothing and queues no
  request; the last Enter collapses `e`.

#### R5.5: `Cmd+C` copies the selected entry's absolute path
- **Given**: `x.rs` selected, then a status row selected.
- **When**: `Cmd+C` is sent to each.
- **Then**: `AppCtx::take_requests()` is `[CopyToClipboard(<absolute path of x.rs>)]`, then
  empty.

#### R5.6: Every other key and IME text is taken, with nothing written to the shell
- **Given**: an open tree and a byte-recording writer in `AppCtx`.
- **When**: `j`, `Ctrl+C`, Tab, ⌥↓, `ImeCommit("한")` and `ImePreedit("ㅎ")` are sent.
  (`Cmd+T` and `Cmd+W` pass through since D15; R12.4.)
- **Then**: each returns `Consumed`, no byte is written, no request is queued and the
  published model does not change.

#### R5.7: A landing listing keeps the selection on its entry and its screen row
- **Given**: folders `a`, `b` and 60 files, a lister blocked inside `a`, and `a` expanded with
  `b` then selected; and the same again with the wheel having scrolled `b` off the top.
- **When**: `a`'s 20 files land.
- **Then**: `b` is selected both times. The first time its screen row is unchanged; the second
  time the top visible row is unchanged.

#### R5.8: Replacing a selected `Loading…` row selects its folder without a jump
- **Given**: folder `a` first of 40 rows, expanded with the lister blocked, and its `Loading…`
  row selected.
- **When**: `a`'s files land.
- **Then**: `a` is selected and the top row is still `▾ a/`.

### R6: A press acts on its row, and the wheel scrolls — D8

#### R6.1: A press on a folder selects and toggles it
- **Given**: rows `▸ a/` and `▸ b/`, the first selected.
- **When**: `on_press` is called at `[50.0, 50.0]` (text row 2) and the tree settles; then again.
- **Then**: `b` is selected and expanded; then collapsed.

#### R6.2: A press on a file selects it and asks to open it
- **Given**: a root with the single file `f.txt`.
- **When**: `on_press` is called at `[50.0, 30.0]`.
- **Then**: the requests are `[OpenFile(<absolute path of f.txt>)]` and `f.txt` is selected.

#### R6.3: A press on the strip, the title row or below the last row does nothing
- **Given**: two rows.
- **When**: `on_press` is called on the files tab `[20, 20]`, the title row `[50, 60]` and the
  fifth row's place `[50, 213]`.
- **Then**: each returns `Consumed`, queues nothing and leaves the model unchanged.

#### R6.4: The wheel scrolls three rows a notch, clamped, and leaves the selection
- **Given**: 100 files, the first selected.
- **When**: `on_wheel(Lines(-1.0))` is sent, then `Lines(100.0)`, then `Lines(-1000.0)`.
- **Then**: the top row is file 3, then 0, then 70; the first file stays the selection, shown
  by ↓ then selecting file 1 and scrolling to it.

#### R6.5: Hover and release change nothing
- **Given**: an open tree.
- **When**: `on_hover(Some([50.0, 50.0]))`, `on_hover(None)` and `on_release([50.0, 50.0])` run.
- **Then**: the published revision does not change.

### R7: Opening a file stacks the viewer, and both overlays learn the window size — D9

#### R7.1: Enter on a file queues one open request and keeps the tree
- **Given**: `f.txt` selected, and a symlink `lf` → `f.txt`.
- **When**: Enter is sent on each.
- **Then**: the requests are `[OpenFile(<path of f.txt>)]`, then `[OpenFile(<path of lf>)]`,
  and `visible()` stays true.

#### R7.2: The band reaches the tree and the cells the viewer (D14)
- **Given**: a hidden tree and a viewer.
- **When**: each is sent `DockGeometry(DOCK)` and `WindowCells(CELLS)`.
- **Then**: the tree consumes the first and passes the second; the viewer the reverse.

#### R7.3: Esc in a viewer above the tree leaves the tree as it was
- **Given**: an `OverlayHost` holding the tree, scrolled and with a selection, and a
  `FileViewerOverlay` opened above it with `OpenFile`.
- **When**: `dispatch` sends `Esc` twice.
- **Then**: the first hides the viewer and leaves the tree visible with the same model; the
  second hides the tree.

#### R7.4: A resize clamps the scroll and keeps an on-screen selection on screen
- **Given**: 100 files with file 99 selected at the bottom.
- **When**: `DockGeometry` arrives with a band of 10 rows, then of 200.
- **Then**: 10 rows are published with file 99 on screen; at 200 the top row is file 0.

#### R7.5: The app opens the viewer from a tree request and sizes overlays at launch (manual)
- **Given**: the running app, its window never resized.
- **When**: the user presses `Cmd+Shift+E` and opens a file from the tree.
- **Then**: the dock sits beside the sidebar on first open with the grid narrowed, and the
  viewer covers both with the file.

### R8: Every failure is shown — D10

#### R8.1: Opening shows `Loading…` until the tree arrives
- **Given**: a lister blocked on the root.
- **When**: the chord is sent.
- **Then**: the model is visible with message `Loading…` and an empty header. After release it
  has rows and no message.

#### R8.2: Each root failure has its message, and only Esc and the chord act on it
- **Given**: in turn, no cwd and no home; a missing folder `gone`; a regular file `f.txt`; and
  a lister returning `PermissionDenied` for `locked`.
- **When**: each is opened (the first by chord, the rest by `OpenFolder`), then ↓, Enter,
  `Cmd+C` and `Cmd+R` are sent.
- **Then**: the messages are `No folder to show`, `Folder not found: gone`,
  `Not a folder: f.txt` and `Cannot read locked: permission denied`. The four keys queue no
  request and change nothing; `Esc` closes.

#### R8.3: An unreadable subfolder shows its reason in the tree
- **Given**: a lister returning `PermissionDenied` for `a`.
- **When**: `a` is expanded and settles.
- **Then**: the row below `▾ a/` reads `    Cannot read: permission denied`, and the other rows
  remain.

#### R8.4: A worker that dies is reported, before and after the tree
- **Given**: a lister that panics on the root; then one that panics on `a` with `b` expanded.
- **When**: the first tree opens with `OpenFolder` on its root, the test waits for the wake count to rise without calling
  `poll()`, and then polls once. In the second, `a` is expanded, the same wait and single poll
  follow, then `c` is expanded and `Cmd+R` is sent.
- **Then**: the first shows `Cannot read {root name}`. The second's header holds
  `  · listing stopped`, the rows under `a` and `c` read `    listing stopped`, and `b`'s rows
  are unchanged. Both wakes come within 5 s.

#### R8.5: A thread that cannot start is reported (manual)
- **Given**: a spawn failure, forced by a `#[cfg(test)]` hook in `tree_view.rs`.
- **When**: the tree is opened.
- **Then**: the message is `Cannot open {name}: no thread available`. The unit test
  `a_failed_spawn_is_shown` in `tree_view.rs` proves it.

#### R8.6: Tiny windows do not panic
- **Given**: a settled tree with 10 rows.
- **When**: `DockGeometry` arrives with every band of heights 0, 50, 90, 119 and 120 px and
  widths 0, 1 and 2 px, each followed by ↓, PageDown, a press, a wheel notch and `Home`; then
  `DOCK` arrives.
- **Then**: nothing panics, `rows` is empty whenever the band holds no entry row (under
  120 px), and at `DOCK` all 10 rows are published again, the selected one among them.

### R9: ⌘-hover lights folders, and a click opens the tree there — D11

#### R9.1: A token that names a file resolves to that file, even when a nearer folder exists
- **Given**: cwd `/w/a` with folder `/w/a/src/x`, file `/w/src/x`, and `.git` at `/w`.
- **When**: `resolve_target("src/x", ..)` is called.
- **Then**: it returns `File("/w/src/x")`.

#### R9.2: A token that names only a folder resolves to it, and a lone slash does not
- **Given**: folders `/w/crates/app`, `/Users/me/p` and `/`, no files, cwd `/w`, home `/Users/me`.
- **When**: `resolve_target` is called with `crates/app`, `crates/app/`, `~/p`, `/`, `//` and
  `nope/x`.
- **Then**: the first three return `Folder` with paths equal to those folders; the rest `None`.

#### R9.3: A lit folder is classified as a folder, and `OpenFolder` opens the tree there
- **Given**: `LitTarget::Folder("/w/crates")`; and a hidden overlay with a temp folder `p`
  inside a repository.
- **When**: `click_target` is called; and `OpenFolder { path: p, cells: CELLS }` is sent and
  settles.
- **Then**: it returns `ClickTarget::Folder("/w/crates")`; and the command is `Consumed`, the
  root is `p` and not the repository, and the first row is selected.

#### R9.4: The hover state lights a folder span and caches it (manual)
- **Given**: ⌘ held over `crates/app:12` with a counting resolver that returns a folder.
- **When**: a pointer edge and then three snapshot edges arrive.
- **Then**: the target is `LitTarget::Folder` with no line, the span covers the suffix, and the
  resolver ran once. The unit test `r9_4_a_folder_lights_and_is_cached` in `hyperlink.rs`
  proves it (`HoverState` is private to the crate).

### R10: The overlay is registered as the left dock under the overview, hidden, and starts fresh — D14, D2, D12

#### R10.1: It is the one hidden left dock, at 250 and z 40, covering nothing
- **Given**: `feature_overlays(None, no_deadline())`.
- **When**: its priorities, covering set, visibility and layers are read.
- **Then**: there are 8 overlays, in priority order `[400, 300, 250, 200, 100, 0, 0, 0]`; the
  covering priorities are `[400, 300]`; exactly one `docks_left()`, at 250, hidden, and its
  `layer().z_order()` is `FILE_DOCK_Z`, which is 40.

#### R10.2: Hidden, it takes only its chord
- **Given**: a hidden overlay.
- **When**: `e`, `Cmd+E`, `Ctrl+Shift+E`, `Cmd+Ctrl+Shift+E`, `Cmd+Opt+Shift+E`, `Esc`,
  `ImeCommit("a")`, and then the chord as `e` and as `E`, are sent.
- **Then**: all but the last two pass through and leave it hidden; each of the last two, from
  hidden, returns `Consumed` and shows it.

#### R10.3: The chord and Esc close it, and Cancel does not
- **Given**: an open tree.
- **When**: `Cancel` is sent, then the chord; it is reopened, and `Esc` is sent.
- **Then**: `Cancel` passes through and it stays open; the chord and `Esc` each hide it and
  publish `visible: false`.

#### R10.4: A reopened tree remembers nothing
- **Given**: an open tree with `a` expanded and `b` selected.
- **When**: it is closed and opened again with the same cwd, and settles.
- **Then**: `a` is collapsed and the first row is selected.

### R11: The dock reaches the screen beside the sidebar, under the viewer, and costs nothing while still — D14, D17

Each case uses a headless `Renderer` at 1200 × 800 over a grid full of text, with
`set_file_dock_open(true)` and an overlay sized by `DockGeometry` to the band the renderer
reports (`left_inset - left_dock`, `left_dock`), settled on two folders, the first selected.

#### R11.1: The band, rows and selection are in the captured frame, and the grid moved right
- **Given**: that setup; before the dock opened, grid ink at the sidebar's edge.
- **When**: `Renderer::capture` runs.
- **Then**: `left_inset` grew by `left_dock`; the grid's old first column, below the rows, is
  the dock's background; both names have ink; the first row's highlight tail is the focused
  highlight colour and the second row's is the background; grid ink is right of the band.

#### R11.1b: A press elsewhere dims the highlight
- **Given**: that setup.
- **When**: `on_press_elsewhere()` runs and the frame is captured.
- **Then**: the model is unfocused and the first row's highlight tail is the blurred colour.

#### R11.2: A viewer opened above the dock hides it
- **Given**: that setup, with a visible `FileViewLayer` showing one row added **before** the
  dock's layer.
- **When**: the frame is captured.
- **Then**: the second row's name area holds only the viewer's background.

#### R11.3: An unchanged frame writes no buffer
- **Given**: a captured frame of a settled tree.
- **When**: `poll()`, `on_hover` and three more captures run.
- **Then**: the handle's `upload_count()` does not change; after ↓ and one capture it has
  grown by 1.

### R12: The dock has the keyboard only when it should, and the sidebar button toggles it — D15, D16

#### R12.1: Opening gives it the keyboard
- **Given**: a tree opened by the chord.
- **When**: ↓ and a plain `x` are sent.
- **Then**: the model is focused, ↓ moves the selection, and `x` is consumed with nothing
  written to the shell.

#### R12.2: A press elsewhere gives the keyboard back
- **Given**: an open, focused tree.
- **When**: `on_press_elsewhere()` runs, then ↓, Enter, `Esc`, `x`, `Cmd+C`, an IME commit,
  then the chord.
- **Then**: it stays visible and unfocused with its selection; each key and the IME text
  passes through and changes nothing; the chord closes it.

#### R12.3: A press in the band takes the keyboard again
- **Given**: an unfocused tree.
- **When**: the title row, or an entry row, is pressed, then `Esc`.
- **Then**: the press is consumed and focuses it; `Esc` closes it.

#### R12.4: An unknown ⌘ chord gives the keyboard back and passes
- **Given**: a focused tree.
- **When**: `Cmd+T` is sent.
- **Then**: it passes through; the tree stays visible and is unfocused.

#### R12.5: The close button closes, and a press outside the band is not taken
- **Given**: a focused tree.
- **When**: a point right of the band, then the close button's centre, is pressed.
- **Then**: the first passes through; the second is consumed, queues no request and hides it.

#### R12.6: The sidebar button toggles it at the tab's folder
- **Given**: a hidden tree; a root holding `.git`, `a/` and `b/`.
- **When**: `ToggleFileTree { cwd: root/b }` is sent twice.
- **Then**: the first shows it focused at the root (`root` is its name) with `b` selected; the
  second hides it.

#### R12.8: An open tree follows the tab's folder
- **Given**: projects `proj` (holding `.git`, `a/`, `b/`) and `other` (holding `.git` and
  `deep/er/`); a hidden tree.
- **When**: `FollowCwd(other/deep/er)` is sent hidden; then the tree opens at `proj/b` and loses
  the keyboard; then `FollowCwd(other/deep/er)`, then `FollowCwd(proj/a)`.
- **Then**: hidden, it passes through and stays hidden; right after the follow no `Loading…`
  is shown; it settles on root `other` with `er` selected and still unfocused; then on `proj`
  with `a` selected. The unit test `follow_cwd_sends_each_move_once_and_forgets_on_close`
  pins when the app sends it.

#### R12.7: The host routes band presses to the dock alone
- **Given**: a host holding the tree, opened by the chord.
- **When**: a row is pressed through `press`, then `press_elsewhere`, then `press_dock`.
- **Then**: `left_dock_visible()` and not `covering_visible()`; `press` passes through;
  `press_elsewhere` unfocuses; `press_dock` is consumed and focuses.

## Tasks

Every task ends with `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D
warnings` clean, and with no test failing that passed before it. Beyond that:
- a `TTn` task is done when its file compiles and each of its tests that fails does so on an
  assertion or a timeout about behaviour not built yet;
- T2–T5 are done when their own unit tests pass, and every `TTn` test of a requirement they
  fulfil passes, except those their text says a later task turns green;
- once T2, T3, T4 and T5 are all done, `cargo test --workspace` passes whole.

`cargo mutants` refuses to start while any test is red, so it runs **once**, when T2–T5 are all
done and before T6: `-f` on `file_tree.rs` and `tree_view.rs`, and on `hyperlink.rs` for the
functions T5 changed. It leaves 0 survivors that are not argued equivalent in a comment.
Private items that T1 and T2 add for a later task carry `#[allow(dead_code)]` with a comment
naming that task, because unit tests do not satisfy the lint in the library build.
`.rs` edits made through the shell skip the rustfmt hook, so run `cargo fmt`.

### T1: Seams, public types and an inert, registered overlay [infra]
- **Fulfills**: R7, R10, R11
- **Depends on**: (none)
- **Files**: `crates/renderer/src/file_view_layer.rs`, `crates/renderer/src/link_layer.rs`,
  `crates/app/src/{lib,seam,rename,hyperlink,terminal_app}.rs`, new
  `crates/app/src/{file_tree,tree_view}.rs`, and the tests that pin the overlay set.
- Its purpose is that every acceptance test compiles, and fails for the right reason, before
  the behaviour exists. Finished here:
  - `FileViewLayer::with_z(handle, z)`, with `new` as `with_z(handle, FILE_VIEW_Z)`;
    `pub const FILE_TREE_Z: i32 = 115` and its two const asserts.
  - `WindowCells` fans out in `OverlayHost::command`; `App::start` calls
    `running.send_window_cells()` before its final `redraw()`.
  - `AppRequest::OpenFile(PathBuf)`, `AppCtx::open_file(PathBuf)` and the `apply_requests` arm.
  - `OverlayCommand::OpenFolder { path: PathBuf, cells: WindowCells }`, with a pass-through arm
    in `rename.rs`; `LitTarget::Folder(PathBuf)` and `ClickTarget::Folder(PathBuf)` with the
    `click_target` and release arms.
  - `FileTreeOverlay` registered second in `feature_overlays`, with its own wake and handle,
    priority 350, `covers_window`, its layer, and nothing else: hidden, passing everything.
  - The overlay-set tests updated to 8 overlays and covering `[400, 350, 300]`: `wiring.rs`,
    `tt1_graph_keys.rs`, `tt3_graph_monitor.rs`, and `r12_1_*` in `file_viewer.rs`.
- Signatures only, returning empty values until T2 and T5. All are re-exported by name from
  `lib.rs`:
  ```rust
  // file_tree.rs
  pub const READ_CAP: usize = 10_000;
  pub const DIR_COLOR: [u8; 3] = [0x8f, 0xa1, 0xb3];
  pub enum EntryKind { Dir, File, Other, Broken }
  pub struct Entry { pub name: String, pub path: PathBuf, pub kind: EntryKind,
                     pub link: Option<String>, pub hidden: bool }
  pub struct Listing { pub entries: Vec<Entry>, pub truncated: bool }
  pub fn project_root(cwd: Option<&Path>, home: Option<&Path>,
                      exists: impl Fn(&Path) -> bool) -> Option<PathBuf>;
  pub fn list_dir(dir: &Path) -> io::Result<Listing>;
  pub fn list_dir_with_cap(dir: &Path, cap: usize) -> io::Result<Listing>;
  pub fn sort_entries(entries: &mut [Entry]);
  pub fn display_name(name: &OsStr) -> String;
  // tree_view.rs
  impl FileTreeOverlay {
      pub fn new(wake: Arc<dyn Fn() + Send + Sync>, handle: FileViewHandle) -> Self;
      pub fn with_home(self, home: Option<PathBuf>) -> Self;       // default: $HOME
      pub fn with_lister(self, list: impl Fn(&Path) -> io::Result<Listing>
                               + Send + Sync + 'static) -> Self;   // default: list_dir
  }
  // hyperlink.rs
  pub enum PathTarget { File(PathBuf), Folder(PathBuf) }
  pub fn resolve_target(token: &str, cwd: Option<&Path>, home: Option<&Path>,
                        is_file: impl Fn(&Path) -> bool, is_dir: impl Fn(&Path) -> bool,
                        exists: impl Fn(&Path) -> bool) -> Option<PathTarget>;
  ```
  The new types derive `Clone, Debug, PartialEq, Eq` (`EntryKind` also `Copy`).

### TT1: acceptance tests for R1's GWTs
- **Fulfills**: R1 (tests)
- **Depends on**: T1
- **Files**: new `crates/app/tests/tt1_tree_root.rs`

### TT2: acceptance tests for R2's GWTs
- **Fulfills**: R2 (tests)
- **Depends on**: T1
- **Files**: new `crates/app/tests/tt2_tree_listing.rs`

### TT3: acceptance tests for R3's GWTs
- **Fulfills**: R3 (tests)
- **Depends on**: T1
- **Files**: new `crates/app/tests/tt3_tree_worker.rs`

### TT4: acceptance tests for R4's GWTs
- **Fulfills**: R4 (tests)
- **Depends on**: T1
- **Files**: new `crates/app/tests/tt4_tree_rows.rs`

### TT5: acceptance tests for R5's GWTs
- **Fulfills**: R5 (tests)
- **Depends on**: T1
- **Files**: new `crates/app/tests/tt5_tree_keys.rs`

### TT6: acceptance tests for R6's GWTs
- **Fulfills**: R6 (tests)
- **Depends on**: T1
- **Files**: new `crates/app/tests/tt6_tree_pointer.rs`

### TT7: acceptance tests for R7's GWTs
- **Fulfills**: R7 (tests)
- **Depends on**: T1
- **Files**: new `crates/app/tests/tt7_tree_stacking.rs`

### TT8: acceptance tests for R8's GWTs
- **Fulfills**: R8 (tests)
- **Depends on**: T1
- **Files**: new `crates/app/tests/tt8_tree_failures.rs`

### TT9: acceptance tests for R9's GWTs
- **Fulfills**: R9 (tests)
- **Depends on**: T1
- **Files**: new `crates/app/tests/tt9_tree_links.rs`

### TT10: acceptance tests for R10's GWTs
- **Fulfills**: R10 (tests)
- **Depends on**: T1
- **Files**: new `crates/app/tests/tt10_tree_registration.rs`

### TT11: acceptance tests for R11's GWTs
- **Fulfills**: R11 (tests)
- **Depends on**: T1
- **Files**: new `crates/app/tests/tt11_tree_frame.rs`
- Uses `renderer::testing::headless`, whose skip policy applies: skip with no GPU adapter,
  fail on a wrong frame.

### T2: Root, listing, names and the worker [vertical]
- **Fulfills**: R1, R2, R3
- **Depends on**: T1, TT1, TT2, TT3
- **Files**: `crates/app/src/file_tree.rs`
- `project_root`, `list_dir`, `list_dir_with_cap`, `sort_entries` and `display_name`, and the
  crate-private worker: the job queue (an open job, and list jobs keyed by folder), `closed`,
  the single opened result, listed results with their request ids, and the panic wake guard
  (D4). Unit-test the queue rules here. R1.4–R1.6 and all of R3 turn green only with T3, which wires the worker up.

### T3: The overlay: open, rows, keyboard, refresh and failures [vertical]
- **Fulfills**: R0, R1, R3, R4, R5, R6, R8, R9, R10, R11
- **Depends on**: T1, T2, TT1, TT3, TT4, TT5, TT6, TT8, TT9, TT10, TT11
- **Files**: `crates/app/src/tree_view.rs`, `crates/app/src/viewer.rs` (`tail_fit` and
  `str_cols` become `pub(crate)`), `crates/app/src/file_tree.rs` (removing
  `#[allow(dead_code)]` only)
- The tree model (folding, rows, selection, scroll), the chord, `OpenFolder`, `WindowCells`, `poll`, publishing and D7's keys
  except Enter on a file, which T4 adds. Includes the unit test `a_failed_spawn_is_shown`.
  It includes `on_wheel` (R5.7 needs it). `on_press` returns `Consumed` while visible and does
  nothing until T4, so R8.6's press step is a no-op until then. R6.1–R6.3 turn green with T4,
  and R9.1 and R9.2 with T5. Remove every
  `#[allow(dead_code)]` that T1 and T2 left.

### T4: Presses, and opening files in the viewer [vertical]
- **Fulfills**: R0, R6, R7
- **Depends on**: T3, TT6, TT7
- **Files**: `crates/app/src/tree_view.rs`
- `on_press` (D8), and Enter on a file through `AppCtx::open_file` (D7, D9).

### T5: ⌘-hover lights folders [vertical]
- **Fulfills**: R0, R9
- **Depends on**: T1, TT9  ← parallel with T2, T3 and T4
- **Files**: `crates/app/src/hyperlink.rs`
- `resolve_target`; `Resolve` and the `(token, cwd)` cache carry `Option<PathTarget>`;
  `resolve_on_disk` probes real files and folders; `HoverState` builds `LitTarget::Folder`.
  Replace `resolve_on_disk_lights_a_real_file_and_never_a_directory` with one asserting that
  `src` resolves to a folder, and add `r9_4_a_folder_lights_and_is_cached`. R9.3's overlay half
  turns green with T3.

### T6: Documentation [vertical]
- **Fulfills**: R0
- **Depends on**: T3, T4, T5
- **Files**: `docs/domain.md`, `docs/architecture.md`, `specs/file-viewer/spec.md`
- `domain.md`: a **file tree** row; "lit path" says folders light too; the file viewer's row
  says it can be opened from the tree. `architecture.md`: G10's "owns the keyboard" notes that
  the tree's chord opens over the overview. `file-viewer/spec.md`: one line under D2 saying
  that this spec's D11 amends it.

## External Dependencies

### Pre-work
(none)

### Post-work
- Check R0.1–R0.3 and R7.5 by hand in the running app (`/run-term`), R0.3 under the Korean
  input source.

## Spec Review
- **Verdict**: NEEDS_FIX
- **Reviews**: 3 + fix confirmation
- **Fixed**:
  - [Testability] R3.5, R3.8 — "refreshed" is defined apart from "settled", which passed on stale rows
  - [Task order] T3 / R5.7 — `on_wheel` moved into T3
  - [Testability] R1.4, R8.4 / D6 — tests shorten the root through `with_home`; the stopped notice is always kept
  - [Readiness] T1, T2 — temporary `#[allow(dead_code)]` allowed, removed by T3
  - [Coverage] R0 — T3, T4 and T5 fulfil it
  - [Task order] T3 — `file_tree.rs` added to its files
  - [Readiness] D5, D6 — broken entries with no link, and unsafe link targets, have a defined text (R2.6)
  - [Consistency] D4, D10, R8.4, T2 — a worker that panics wakes the app
  - [Consistency] D6, D10 — the header and messages compose Hangul as rows do (R4.6)
  - [Readiness] Tasks preamble — completion rules for tests written before the behaviour
- **Open**: (none). The fix confirmation left two issues in the Tasks preamble, both fixed on
  2026-12-15 at the user's instruction and not re-reviewed:
  - the whole suite is required green once T2–T5 are all done, not "after T5"
  - `cargo mutants` runs once, after T2–T5, because it aborts while any test is red
