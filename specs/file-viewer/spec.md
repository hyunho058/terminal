# Spec: file-viewer

## Meta
- **Created**: 2026-12-01
- **Type**: dev
- **Status**: approved
- **Approved by**: user
- **Approved at**: 2026-12-02

## Goal
A read-only file viewer inside Crewterm, opened by ⌘-clicking a file path shown in the
terminal. It shows a text/code file full-window with line numbers and syntax
highlighting, and supports scrolling, search, and selecting/copying text. No editing and
no saving.

## Non-goals
- Editing or saving files (the user chose read-only, 2026-12-01).
- Rendered markdown, images and binary files: an unopenable file gets a message, not a renderer.
- Opening by a shell command or a file-picker chord. ⌘-click is the only entry point.
- Multiple open files or tabs inside the viewer.
- The image viewer an earlier attempt on this branch built by mistake. It was discarded
  2026-12-01, and its patch is kept outside the repo as a design reference.

## Confirmed Goal
⌘-hover lights a file path printed in the terminal, and ⌘-click opens that file in a
**full-window, read-only overlay** drawn over the terminal.
- **The overlay shows:** line numbers and syntax-highlighted text.
- **Navigation:** the wheel, arrow keys, PgUp/PgDn and Home/End scroll it.
- **Search:** Cmd+F searches, with next and previous match.
- **Copy:** a mouse drag selects text and Cmd+C copies it.
- **Close:** Esc returns to the shell.

**Paths it opens:**
- absolute (`/…`);
- home-relative (`~/…`);
- **relative**, resolved against the current tab's working directory (inferred, confirmed),
  because compiler, grep and agent output mostly prints `src/main.rs`.

**Line suffixes:** `path:line` and `path:line:col` open the file scrolled to that line,
with the line highlighted (inferred, confirmed).

**Files that cannot be shown:** binary, too large, missing, or a directory. Each one shows
a message in the viewer and never crashes (inferred, confirmed).

**Done when:**
- ⌘-clicking a path in real output (e.g. a `cargo build` error `src/x.rs:12:5`) opens the
  file at that line, highlighted;
- search and copy work;
- ⌘-click on a URL still opens the browser exactly as before;
- every behaviour has a test, including a pixel test that the text reaches the captured frame.

## Research
- **⌘-hover / ⌘-click today is URL-only.**
  - `term_core::link_at(snap, col, row) -> Option<LinkSpan>` resolves `http(s)://` with an
    ASCII case-insensitive scheme over the hovered row's soft-wrapped run, built by
    `wrap_run` (`crates/term-core/src/links.rs:95`, `:147`, `:186-197`).
  - `LinkSpan { start, end, url }` holds the inclusive cells and the text (`links.rs:68`).
- **The app side of the hover and click.**
  - `HoverState` scans on pointer, modifier and snapshot edges (`crates/app/src/hyperlink.rs:114-199`).
  - `url_to_open(ClickInput)` decides the open from ⌘ held at press *and* release, no drag,
    and the lit span (`hyperlink.rs:247-273`).
  - `Opener` hands the URL to NSWorkspace (`hyperlink.rs:283-300`).
  - The single open site is the last statement of the left-release arm guarded by
    `ReleaseTarget::Selection` (`crates/app/src/terminal_app.rs:3041-3098`).
- **A tab's working directory.** `Session::cwd(meta)` returns the published cwd (tmux-aware),
  else the shell pid's (`crates/app/src/session.rs:340-341`). The app already calls it with
  `self.tabmeta_snapshot.get(id)` (`terminal_app.rs:1106`). Relative paths can resolve
  against it.
- **Overlay seam** (`crates/app/src/seam.rs:274-372`):
  - methods: `priority`, `visible`, `on_key`, `on_wheel(delta, cell_h)`,
    `on_press(point, ctx)`, `on_hover(Option<point>)`, `covers_window`, `layer`, `poll`;
  - app→overlay commands go through `OverlayCommand` (`seam.rs:757`) via
    `OverlayHost::command` (`seam.rs:676`).
  - **There is no release or drag callback.** A covering overlay gets the press
    (`terminal_app.rs:2829-2836`) and pointer moves through `hover_covering`
    (`terminal_app.rs:2736-2739`), but never the button-up. Drag-selection inside the
    viewer needs a seam addition.
- **Full-window overlay precedent.**
  - `FlowOverlay` (overview) is priority 300 and `covers_window`.
  - `input::pointer_owner` gives every press, wheel and hover to it while visible
    (`crates/app/src/input.rs:793-803`).
  - Its layer `OverviewPanel` sits at z 110 over an opaque backdrop
    (`crates/renderer/src/overview_panel.rs`).
  - It is registered in `feature_overlays` with a proxy-built `flow_wake`
    (`crates/app/src/lib.rs:248-260`).
  - The discarded image-viewer attempt added a second covering overlay at priority 400, and
    had to update `crates/app/tests/{wiring,tt1_graph_keys,tt3_graph_monitor}.rs`, which
    assume exactly one.
- **Drawing text in a layer.**
  - `FrameCtx` hands every layer the grid atlas (`ctx.atlas`), the `FontSet`, cell size,
    viewport and scale (`crates/renderer/src/lib.rs:139-175`).
  - `tab_bar::layout_line` / `layout_line_in` lay a string out on cell-width columns through
    the font-fallback chain, so Hangul resolves (`crates/renderer/src/tab_bar.rs:82-110`).
  - The ai-monitor draws its text through these into a resident instance buffer
    (`crates/renderer/src/monitor_panel.rs:584-630`).
  - Per-glyph colour is already part of those instances (sidebar and overview themes).
- **Copy.** `copy::write_clipboard_string(&str)` writes NSPasteboard (`crates/app/src/copy.rs:28-35`).
  `CopyHandler` consumes Cmd+C for the grid selection. It is an InputHandler, so an overlay
  that swallows keys sees Cmd+C first.
- **Search.** There is no search feature in the app today (no Cmd+F matcher or find bar
  anywhere in `crates/app/src`), so viewer search is new.
- **Highlighting.** No syntax-highlighting crate is in the tree (`Cargo.lock` has no `syntect`
  or `tree-sitter`; `regex` 1.13.1 is present). `syntect` with its pure-Rust
  `fancy-regex` backend needs no C toolchain. `tree-sitter` compiles C grammars per language.
- **Pixel-test exemplar.** `crates/renderer/tests/golden_frame.rs` asserts captured pixels
  through `Renderer::capture`. CLAUDE.md requires a render change to be covered that way.
- **Discarded attempt (design reference only).** The patch at `/private/tmp/claude-501/-Users-hyunhokim-IdeaProjects-terminal-feat-file-viewer/441e1c0a-5f28-4c4e-98f9-ac1537ed2af6/scratchpad/image-viewer-discarded.patch` (outside the repo, and
  possibly cleared by a reboot) holds the reusable parts:
  - `term_core::image_path_at` (absolute/`~/` path tokenizer over `wrap_run`);
  - `click_target` (URL vs path; schemes must stay case-insensitive);
  - the hover fallback;
  - the `ViewImage` command;
  - the latest-request worker with a decode gate.

  Its verification lesson: every resource bound the spec states must be enforced in code,
  not argued by construction.

## Decisions

### D1: A full-window, read-only overlay at priority 400 / z 120
- **Status**: resolved (user: full-window, read-only, 2026-12-01)
- **Rationale**:
  - **Shape.** `FileViewerOverlay` (app) implements `Overlay` with `covers_window() == true`.
    While it is visible it owns every key, press, wheel and hover (`input::pointer_owner`).
    It is registered **first** in `feature_overlays`, at priority 400, above the overview's
    300.
  - **Layer.** `FileViewLayer` (renderer) draws at z 120, over the overview's 110. It paints
    an opaque backdrop and reserves no inset, so the grid never reflows. It is never
    restored open at launch.
  - **Rejected:**
    - **`less +N path` / `view` in a new tab.** This is the strongest alternative: read-only,
      inside the app, and it reuses the grid's selection, copy, IME, scrollback and search
      with no new dependency, seam change or worker. It loses on what the user asked for:
      - syntax highlighting, which `less` lacks without an external `lesspipe` or `bat`
        that this repo cannot assume is installed;
      - a tinted target line;
      - a gutter that is not copied with the text;
      - Esc returning to the *same* shell, scroll position and prompt instead of a tab to
        close.

      **The accepted cost:** the viewer covers the output the user clicked from, so the
      error and the code cannot be read side by side. Esc and ⌘-click on the next path is
      the workflow.

      Running `less +N` in the **current** tab loses for a further reason: the foreground
      program is often not a shell (an agent's terminal UI, a running build), so no command
      can be typed into it safely;
    - a docked side panel, which would reflow the grid (G4's truncating resize);
    - a separate native window, which would need a second surface and goes against the
      no-GUI-crates rule;
    - sharing `FlowOverlay`, which is a different surface with its own state machine.

### D2: ⌘-hover lights a path token only when it resolves to an existing regular file
- **Status**: resolved (user: "Only existing files"; parent-directory fallback, 2026-12-01)
- **Amended by**: `specs/file-tree-browser` D11 — a token that names no file but an existing
  folder lights too, and opens the file tree. Every token that lit a file still does.
- **Rationale**:
  - **Tokenizer** (term-core, pure, no filesystem). `term_core::path_at(snap, col, row) ->
    Option<PathSpan>` works over the same soft-wrapped run as `link_at` (`wrap_run`).
    - A candidate is a maximal run of non-whitespace characters, split at quotes,
      backticks, `<`/`>` and `(`/`)`/`[`/`]`/`{`/`}`.
    - Trailing `.,;:!?` are trimmed.
    - It is a path candidate only if it contains `/` or a `.` past its first character, or
      starts with `~/`.
    - A trailing `:LINE` or `:LINE:COL` (decimal, LINE ≥ 1) is split off into
      `line`/`col`.
    - `PathSpan { start, end, path: String, line: Option<u32>, col: Option<u32> }`. The span
      covers the suffix too, so the whole `src/x.rs:12:5` is underlined.
    - The span must cover the queried cell.
  - **Resolution** (app, pure function plus injected `is_file` and `exists` probes).
    `resolve_path(token, cwd: Option<&Path>, home: Option<&Path>, is_file, exists) ->
    Option<PathBuf>`. Both probes are injected (`Fn(&Path) -> bool`); the app passes
    `metadata().is_file()` and `exists()`.
    - `/abs` is tried as is.
    - `~/x` expands against `$HOME`; with no home, `None`.
    - Anything else is joined onto the tab's cwd (`Session::cwd(meta)` of the **active**
      tab), then onto each **parent** of that cwd, walking up to and including the first
      directory where `dir/.git` **exists** (a directory in a normal clone, a *file* in a
      git worktree or submodule, as in this very repo), or `$HOME`, or at most **8**
      levels, whichever comes first. The first one for which `is_file` returns true wins.
    - This catches `cargo`/`tsc`/`pytest` output, which prints workspace-root-relative
      paths from a subfolder.
    - **Cost.** Each candidate directory costs one `is_file` probe and, when that misses,
      one `exists` probe for `.git`, so a resolution costs at most **18** probes in total
      (9 directories × 2). A directory, a missing path or a non-regular file never lights.
    - **Cache.** `HoverState` keeps the last `(token, cwd) → Option<PathBuf>` result. A
      **snapshot** edge (streaming output under a held ⌘) whose token and cwd are unchanged
      reuses it with no `stat`. Only a pointer or modifier edge, or a changed token or cwd,
      resolves again.
    - **Whose cwd.** It is the active tab's `Session::cwd(meta)`, which under tmux is the
      active pane's published cwd. A path printed in a non-active pane cannot be hovered
      anyway: the grid shows only the active pane.
  - **Hover.** `HoverState`'s scan tries `link_at` first. Only when it returns `None` does
    it try `path_at` and then `resolve_path`. The lit span carries the resolved target.
    The ⌘ gate and the edge logic are unchanged.
  - **Rejected:**
    - lighting any path-shaped token, which leaves dead links;
    - slash-only tokens, which misses `notes.txt`;
    - only the cwd, which leaves cargo-workspace output dark;
    - walking without a cap, which costs unbounded `stat`s per edge.

### D3: ⌘-click routes a lit path to the viewer and a lit URL to `Opener`, exactly as before
- **Status**: resolved
- **Rationale**:
  - The release arm's last statement (`terminal_app.rs:3096-3098`) becomes a match on
    `ClickTarget`:
    - `Url(u)` calls `opener.open(&u)`;
    - `File { path, line, col }` sends `OverlayCommand::OpenFile { path, line, col, cells }`
      (with `cells` from D5's `WindowCells`), then requests a redraw.
  - The decision is still made by `url_to_open`'s gate (⌘ at press and at release, no
    drag) against the lit span. Nothing is re-resolved at release: what is underlined is
    what opens (hyperlinks D19/D20).
  - URL schemes keep `link_at`'s ASCII case-insensitive match. That was the discarded
    attempt's regression.
  - **Rejected:** re-running `resolve_path` at release, because the file could change
    between hover and click, but the user clicked what was underlined.

### D4: The viewer's keys, pointer and IME
- **Status**: resolved (user: smart-case search; assumed key set)
- **Rationale**: these apply while the viewer is visible.
  - **Keys:**
    - **Esc** closes the search bar if it is open, otherwise closes the viewer.
    - **↑/↓** scroll one row; **PgUp/PgDn** (and Space / Shift+Space) one page less one row.
    - **Home/End** and **Cmd+↑/Cmd+↓** go to the top or bottom.
    - **Cmd+F** opens the search bar, or focuses it with its text selected.
    - **Enter / Cmd+G** go to the next match, **Shift+Enter / Cmd+Shift+G** to the previous one.
    - **Cmd+A** selects the whole file; **Cmd+C** copies the selection (D8).
    - Every other key is swallowed, **including Cmd chords** such as Cmd+W, Cmd+T, Cmd+1–9
      and font zoom, as `FlowOverlay` does. Overlays get keys before the tab chords
      (`terminal_app.rs:2319` vs `:2400`), so the tab under the viewer cannot close while
      the viewer is up.
  - **Search bar focus.** While the search bar is open it is focused:
    - printable text, including Space, and Backspace edit the query;
    - Cmd+V takes the clipboard text's first line (up to the first `\n`, with a trailing
      `\r` stripped), read through an injected reader (default
      `clipboard::read_clipboard_string`). It **appends** it to the query, or **replaces**
      a query marked replace-on-type and clears the mark, like typed text;
    - ↑/↓, PgUp/PgDn, Home/End and the wheel still scroll the view;
    - Enter / Shift+Enter / Cmd+G / Cmd+Shift+G navigate;
    - Esc closes the bar and keeps the matches' tint off. An Esc the input method takes to
      cancel a composition never reaches the app.

    Space and Shift+Space page the view **only** while the bar is closed.
  - **The search bar's text model.** The query has no caret:
    - typing appends, and Backspace deletes the last char;
    - ←/→ do nothing in the bar;
    - Cmd+F on an open bar marks the query **replace-on-type**: the next printable text or
      commit replaces it, and Backspace clears it;
    - Cmd+A and Cmd+C always act on the **document** selection, never on the query;
    - Esc hides the bar and the match tints but **keeps** the query;
    - Cmd+F later reopens the bar with that query marked replace-on-type, and re-searches;
    - Cmd+G / Cmd+Shift+G with the bar closed and a non-empty query reopen it and move to
      the next or previous match. With no query they do nothing.
  - **IME** (2-Set Korean). `ImePreedit` is shown after the query in the bar but does
    **not** search. `ImeCommit` appends to the query. Both are swallowed while the bar is
    closed.
  - **Commands** (`on_command`). The viewer sees every command first at priority 400:
    - `OpenFile` and `WindowCells` are always consumed (D5);
    - `ImeCommit` and `ImePreedit` are consumed only while visible;
    - `RestoreMonitor` and `BeginRename` always pass through, so the ai-monitor's launch
      restore is never lost (`rename.rs:518-523`);
    - `Cancel` (tab switch, session death) passes through and does **not** close the
      viewer: it shows a file, not a tab.
  - **When search runs.** Every change to the committed query sends a `Search` request.
    Typing faster than the worker answers costs nothing extra: the latest request
    overwrites (D6). An empty query clears the matches.
  - **Pointer:**
    - the wheel scrolls three rows per line notch (the grid's `wheel_lines` rule);
    - a press starts a selection, pointer moves extend it, and the release ends it (D8);
    - a click without movement clears the selection.
  - **Closing.** Esc is the only way to close: a click is a selection, so it cannot also
    mean close.
  - **Rejected:** closing on click (the image viewer's rule), which conflicts with
    selection; vi keys (j/k), which are unrequested and invisible.

### D5: Soft-wrapped layout with a gutter, a header and an optional search bar
- **Status**: resolved (user: soft-wrap); layout assumed
- **Amended by**: `specs/file-tree-browser` D9 — `WindowCells` now reaches every overlay,
  because the file tree needs it too, and it is also sent once at launch.
- **Rationale**:
  - **Grid.** The viewer uses the **terminal's** font, atlas and cell size, so it reads
    like the terminal. Its grid covers the whole window:
    `cols = floor(viewport_w / cell_w)` and `rows = floor(viewport_h / cell_h)`, in
    physical px, with the origin at the window's top-left.
  - **Where the size comes from.** The app sends `OverlayCommand::WindowCells { cols, rows,
    cell: [f32; 2] }`:
    - inside the open: `OpenFile { path, line, col, cells: WindowCells }`;
    - again whenever the viewport or the cell size changes: window resize, scale-factor
      change, font zoom (`do_font_action`) and config reload. It is an ordinary first-wins
      command. The viewer, at priority 400, sees it first and **always** consumes it,
      visible or not, and no other overlay needs it. `OverlayHost::command` is unchanged.

    The overlay turns press and move points into `(col, row)` with `cell`.
  - **Widths.** The worker's text width is `max(cols − gutter_w, 2)`, where `gutter_w =
    digits(line count) + 2`. A wide char that cannot fit on an empty row takes that row
    anyway, so `layout` always finishes, including at widths 0, 1 and 2. That is why `Relayout { cols }` carries **window** columns and the worker,
    which knows the line count, subtracts the gutter.
  - **Header.** Row 0 holds the path, with `$HOME` shortened to `~` and the head truncated
    with `…` to fit. After it come the language name and `N lines`.
  - **Search bar.** When open, the bottom row holds `Find: {query}` and `{i}/{n}`, or
    `no matches`, or `10000+`.
  - **Gutter.** Line numbers are right-aligned in a gutter `digits(last line) + 2` columns
    wide. A logical line longer than the text width soft-wraps onto continuation rows, whose
    gutter is blank.
  - **Tabs** expand to the next multiple of **4** columns.
  - **Wide characters.** A wide (CJK) character takes 2 columns and never splits across a
    wrap.
  - **Scroll position.** Scrolling moves by **display rows**, clamped to
    `[0, total_rows - text_rows]`. The position is **anchored** to the top row's
    `(line, start char)`, not stored as a bare row index. After a relayout the anchor maps
    back to the row containing it, so a resize keeps the same text at the top and D9's
    target line stays in view.
  - **The layout function** is pure (app), `layout(lines, width_cols) -> RowMap`. It maps
    display row ↔ `(line, start char)`.
  - **Who builds it.** The **worker** builds it (D6), because a 16 MiB one-line file costs
    time linear in characters:
    - for the open's width, as part of the open;
    - again on a `Relayout { cols }` request (window columns) whenever `WindowCells.cols`
      changes.

    Until the new map arrives, the overlay keeps drawing with the previous map (the rows may
    be the wrong width for one frame or a few). The UI thread only looks rows up in the map
    (binary search).
  - **Rejected:** horizontal scrolling (the user chose wrap); a toggle, since it is not
    needed yet.

### D6: One worker per open: read, decode, highlight, search; latest request only
- **Status**: resolved (user: refuse over a limit); mechanics assumed
- **Rationale**:
  - **Lifetime.** Each `OpenFile` spawns a fresh worker with `std::thread::Builder`. A spawn
    failure becomes a message, not a panic. The worker has its own `mpsc` channel and one
    `Requests` state behind a Mutex + Condvar:
    - a `layout: Option<Relayout>` slot and a `search: Option<Search>` slot, each where
      `put` overwrites;
    - a `closed` flag.

    **Close** sets `closed` and calls `notify_all`, then drops the receiver. A worker
    parked on the Condvar wakes and exits. A worker busy in a chunk or a search sees
    `closed` at its next check and exits.
  - **Where it checks.** The worker checks `closed`:
    - after **each open step** (stat, the bounded read, the UTF-8 decode, the line split,
      the first `RowMap`);
    - inside `layout`, every **4,096 lines or 1,048,576 chars**, whichever comes first;
    - between highlight chunks (1,000 lines);
    - inside search, every 4,096 lines.

    It also checks `closed` **immediately before every send**, so nothing is sent after a
    close, even when a chunk finishes after it. So **no worker outlives its close by more
    than one step, chunk or stride**, each bounded by the 16 MiB input. A parked worker exits at once. It never joins.
  - **Open request.** The worker:
    - `stat`s and refuses a file over **16 MiB** (16,777,216 bytes);
    - reads with `take(LIMIT + 1)`, and refuses as too large if the extra byte arrives,
      so a log that grew between the `stat` and the read is never shown as a silent prefix;
    - refuses it as binary if a NUL byte is in its first **8 KiB**;
    - decodes it with `String::from_utf8_lossy`;
    - splits it on `\n`, stripping a trailing `\r`.

    It builds the `RowMap` for the open's width and sends `Document { path, lines:
    Arc<[String]>, language, rows: RowMap, cols }`, where `cols` is the window columns the
    map was built for, so the text shows at once.

    Then it highlights in chunks of **1,000** lines, sending `Highlighted { from, spans }`
    after each. **Between chunks** it first serves a pending `Relayout`, then a pending
    `Search`, so Cmd+F and a resize never wait for the whole highlighting pass. After the
    last chunk it parks on the Condvar for requests until close.
  - **Search request.** `Search { seq, query }` runs on the same worker against
    `Arc<[String]>`. It is smart-case: case-insensitive unless the query contains an
    uppercase character (D11). It stops after **10,000** matches. Every **4,096** lines it
    checks for `closed`, a newer pending search, and a pending `Relayout`. It abandons a
    superseded or closed scan. It serves a relayout first and then **restarts** the search,
    so a resize never waits behind a search.
    It replies `Matches { seq, list, capped }`.
  - **Latest request wins.** `poll` drops a result whose `seq` is stale, and a newer query
    overwrites an untaken one.
  - **Rejected:**
    - reading or searching on the UI thread, which a 16 MiB scan in debug would stall;
    - one long-lived worker, which would keep a thread parked while closed;
    - streaming arbitrarily large files (the user chose refuse);
    - opening a truncated prefix (the user chose refuse).

### D7: Highlighting with `syntect` (pure-Rust regex) and one built-in dark theme
- **Status**: resolved (user: built-in dark theme)
- **Rationale**:
  - **Crates.** Add to `app`:
    - `syntect = { version = "5.3.0", default-features = false, features = ["parsing",
      "default-themes", "regex-fancy"] }`;
    - `two-face = { version = "0.5.3", default-features = false, features =
      ["syntect-fancy"] }`, checked on crates.io 2026-12-01.

    Syntaxes come from `two_face::syntax::extra_newlines()`. That is bat's extended set,
    which adds TypeScript, TOML, Dockerfile, Swift, Kotlin and more, all missing from
    syntect's own 2017-era set (this repo's `Cargo.toml` would otherwise be plain).
    Everything is pure Rust: no Oniguruma C build and no GUI.
  - **Binary size gate.** The release `crewterm` binary may grow by at most **12 MiB**
    against `main`, measured by a task. Over that, the task stops and the choice goes back
    to the user (syntect's own set alone is the fallback).
  - **Language.** It is chosen by extension (`find_syntax_by_extension`), then by first
    line (shebang, `find_syntax_by_first_line`), else plain text.
  - **Theme.** `base16-ocean.dark`. The backdrop, gutter and header colours come from the
    same theme's background and foreground (gutter at 50% foreground).
  - **Long lines.** A line longer than **10,000** characters is not highlighted: it is drawn
    in the theme foreground and the parse state carries over, because syntect's regexes are
    superlinear on minified lines.
  - **Spans.** Each line's spans are `(byte range, RGB)`. Bold and italic theme styles are
    ignored. The grid atlas would carry them, but the theme barely uses them.
  - **Rejected:**
    - syntect's built-in syntax set alone, which lacks TypeScript and TOML, both named
      targets here;
    - `tree-sitter`, which needs a C grammar per language and a C toolchain;
    - mapping onto the ANSI palette or a config key (the user chose a fixed theme);
    - highlighting on the UI thread.

### D8: Selection and copy work on logical text, not display rows
- **Status**: assumed
- **Rationale**:
  - **Model.** A selection is `(line, char) .. (line, char)` in document coordinates.
  - **Press and drag.** A press maps window px → display row/col → `(line, char)` through
    the `RowMap`, and so does each move while the button is down. The gutter and header
    rows clamp to the nearest text position.
  - **Copy.** Cmd+C writes the selected text through `copy::write_clipboard_string`: lines
    joined with `\n`, with **no** newline inserted at a soft wrap, and tabs copied as
    `\t`, not expanded.
  - **Select all.** Cmd+A selects `(0,0) .. (last line, len)`.
  - **Dragging past an edge** scrolls the view by one row per pointer event while the
    pointer is above or below the text area.
  - **Seam addition.** `Overlay::on_release(&mut self, point)`, default a no-op. The app
    calls it on a left release while a covering overlay is visible **and no grid selection
    drag is armed**, before and instead of the selection/URL release arm, so a release over
    the viewer never opens a link. A grid drag armed **before** the overlay opened (e.g.
    Cmd+Shift+F pressed mid-drag) still ends through the selection arm, which clears
    `dragging` as today.
  - **The overview is unaffected.** Its release already hit `ReleaseTarget::Neither`,
    because its press never arms a grid drag (`input::release_target`), and it keeps the
    default no-op. A test asserts that a release over the open overview changes nothing.
  - **Rejected:** copying display rows, which would put wrap newlines into code; and
    double-click word selection, which is unrequested.

### D9: The target line, and failures shown as messages
- **Status**: resolved (user confirmed path:line, binary/missing → message); placement assumed
- **Rationale**:
  - **The target line.** `OpenFile { line: Some(n) }` scrolls so line `n` (clamped to
    `1..=last`) starts on the display row one third of the way down the text area (clamped
    to the scroll range). The line's rows get a highlight tint that lasts until the viewer
    closes. `col` puts nothing more on screen than that line, and the cursor cell at `col` is
    not drawn.
  - **Failure messages.** Each failure is centred, with the header still drawn:
    - missing: `File not found: {name}`;
    - folder or other non-regular file: `Not a regular file: {name}`;
    - too large: `{name} is {size} — too large to view (limit 16.0 MB)`. When the
      `take(LIMIT + 1)` extra byte catches a file that grew after its `stat`, the message is
      `{name} is over 16.0 MB — too large to view`;
    - unreadable: `Cannot read {name}`;
    - binary: `{name} looks like a binary file`;
    - the worker thread could not start: `Cannot open {name}: no thread available`.

    Here `{name}` is the file name (the last path component) and `{size}` is base 1024
    with one decimal. The header always carries the full `~`-shortened path.
  - **The worker dies.** A worker that disconnects without a `Failed` (a panic in a
    dependency) before the document arrives shows `Cannot read {name}`. One that dies
    after the document is shown leaves it on screen, appends
    `  · highlighting and search stopped` to the header, and the search counter reads
    `search unavailable` for any query it never answered. (Amended 2026-12-06: the
    first build left the late case to the log alone.)
  - **Logging.** Each failure is logged once with `tracing::warn!`, naming the path and the
    error.
  - **Before the document arrives.** From the open until the document or a failure
    arrives, the viewer shows the header and a centred `Loading…` (U+2026).
  - **Empty file.** It shows one empty line 1.
  - **Rejected:** opening binary files as hex, which is out of scope.

### D10: Tests: pure functions first, a pixel test for the frame
- **Status**: resolved (CLAUDE.md)
- **Rationale**:
  - **Pure functions get unit and acceptance tests:** `path_at`, `resolve_path`
    (`is_file` and `exists` injected), `click_target`, `layout`/`RowMap`, smart-case search, selection
    text, the message strings and the request slot.
  - **The overlay is tested headless** through `Overlay` calls and its published model.
  - **The render path** is asserted from `Renderer::capture`, following
    `golden_frame.rs`. The checks are:
    - backdrop pixels;
    - ink in the gutter and text columns;
    - a highlighted token's colour reaching the frame;
    - an unchanged visible frame writing no buffer.
  - **Mutation runs** (`cargo mutants -f <file>`) on each new file are post-work.

### D11: Units, the published model and the cache key
- **Status**: assumed
- **Rationale**:
  - **Units:**
    - **char**: a Unicode scalar index within one line (Rust `char`). Selection, search
      matches and the `RowMap`'s start positions all use it.
    - **column**: a display cell. A char is 1 or 2 columns, by the same width rule the grid
      uses for wide characters. A tab is 1–4 columns (D5).
    - **byte**: used only inside the worker. syntect's byte ranges are converted to char
      ranges before they are sent.
  - **Smart-case.** The query is case-sensitive iff any of its chars satisfies
    `char::is_uppercase`. Case-insensitive comparison folds **each haystack char and each
    query char** with `to_lowercase()` and compares the folded sequences char by char.
    Matches are recorded in **haystack** char indices `(line, start, end)`, so a fold that
    changes length (`İ` → `i̇`) never misplaces a range. A match must start at the start of
    a haystack char's folded form and end at the end of one. A match that begins or ends
    inside one char's fold (query `i` against `İ`) is dropped.
  - **The current match.** When a new `Matches` arrives, the current match is the first
    one at or after the top visible row's anchor, wrapping to the file's first match. If it
    is off screen, the view scrolls to it with the one-third placement below.
  - **The counter.** `{i}` counts from 1. The bar reads `{i}/{n}`, or `{i}/10000+` when
    capped, or `no matches`.
  - **Drawing search matches.** Every match on screen is tinted, and the current match more
    strongly. Next and previous wrap around at the ends. Jumping to a match already on
    screen does not scroll. One off screen is placed like D9's target line, one third
    down.
  - **Published model** (`renderer::file_view_model`, plain data, like `overview_model`):
    `FileViewModel { visible, header: String, rows: Vec<ViewRow>, search_bar:
    Option<SearchBar>, message: Option<String>, theme: ViewTheme, revision: u64 }`.
    - `ViewTheme { background, foreground, gutter, selection, find_match, current_match,
      target_line: [u8; 3] }` is filled by the app from D7's theme, since the renderer
      cannot import the app's `highlight.rs`.
      - `selection`, `find_match` and `target_line` come from base16-ocean.dark's
        `selection`, `find_highlight` and `line_highlight` settings.
      - `current_match` is `find_match` blended 50% toward the foreground, so it differs
        from `find_match`.
      - A setting the theme lacks falls back to the foreground blended 25% over the
        background.
    - `SearchBar { query: String, preedit: String, counter: String, replace_on_type:
      bool }`. `counter` is the finished `{i}/{n}`, `{i}/10000+` or `no matches` text;
      the layer draws `preedit` after `query` in the foreground at 50% (the styling R8.5
      checks).
    - `ViewRow { gutter: Option<u32>, runs: Vec<(String, [u8; 3])>, tints: Vec<(u16, u16,
      Tint)> }` holds only the **visible** rows, already wrapped. Runs carry tabs
      **already expanded to spaces** (D5's 4-column rule), so the renderer lays out one
      column per narrow char. `\t` survives only in the copy path (D8). Tints are column
      ranges in those expanded columns.
      `Tint` is one of `Selection`, `Match`, `CurrentMatch`, `TargetLine`.
    - The app bumps `revision` on every change.
  - **Cache key.** The layer rebuilds its instance buffers only when `(revision, viewport,
    scale_factor, cell, atlas epoch, atlas generation)` changes. An unchanged visible frame
    writes no buffer, and a test asserts that through an upload counter.

## Constraints
- **URL ⌘-click is unchanged.** A plain click, a drag-select and ⌘-click on a URL behave
  exactly as before, with schemes matched ASCII case-insensitively as `link_at` does. A lit
  URL always wins over a path on the same cell.
- **term-core stays pure.** `path_at` does no filesystem access, and term-core gains no
  wgpu or winit dependency (`.claude/rules/dependency-direction.md`).
- **No GUI crates.** `syntect` is a parsing and highlighting library, built without the
  Oniguruma C backend (`.claude/rules/no-gui-crates.md`).
- **The UI thread never reads, decodes, highlights or searches file contents.** Its only
  filesystem work is ≤ 18 `stat`s per uncached hover resolution (D2). It does no layout of
  its own beyond `RowMap` lookups.
- **Every stated bound is enforced by code a test can break**, not argued "by
  construction" (lesson L1 of the discarded attempt):
  - 16 MiB file;
  - 8 KiB binary sniff;
  - 18 stats / 8 levels, with the hover cache;
  - 1,000-line chunks and 4,096-line search strides;
  - a closed worker exits within one chunk or stride, and a parked one exits at once;
  - `take(LIMIT + 1)`;
  - 10,000 matches;
  - a 10,000-character highlight cap.
- **No `unwrap()` outside tests.** Errors are logged once, and every failure becomes a
  message in the viewer, never a panic or silence.
- **Existing tests stay true to their guards.** `crates/app/tests/wiring.rs`,
  `tt1_graph_keys.rs` and `tt3_graph_monitor.rs` assume a single covering overlay. They are
  updated to pick `FlowOverlay` by `priority() == 300` and to assert that the covering
  overlays are exactly `{400, 300}`.
- **macOS ARM64 only.** No `#[cfg]` branches for other platforms.

## Known Gaps
- L2 assumed:
  - the key set (D4);
  - layout details (D5);
  - chunk and cap sizes (D6, D7);
  - selection semantics (D8);
  - the target-line placement (D9).
- **New network dependency.** `syntect` 5.3.0 and `two-face` 0.5.3, with their
  dependencies (`fancy-regex`, `bincode`, `flate2`, …), need network access once. The
  binary growth is bounded by D7's 12 MiB gate, and is measured rather than estimated.
- **Syntaxes lost under fancy-regex.** A few of bat's syntaxes use Oniguruma-only regex
  features, and `two-face`'s fancy build leaves them out. A file in such a language shows
  as plain text.
- **Paths it won't find:**
  - paths containing spaces;
  - MSVC-style `file(12,5)` suffixes;
  - `file:12-15` ranges;
  - `a/b.rs:12: error` where the suffix is followed by prose (the suffix is still parsed,
    since the trim drops the trailing `:`).
- **Stale tmux cwd.** Under tmux, the active pane's published cwd may lag a `cd` until the
  next tabmeta poll. A relative path can then resolve against the previous directory
  (tmux-pane-cwd D2).
- **Search** matches within a single line only. A query containing `\n` matches nothing.

## Requirements

### R0: A path in terminal output opens in the viewer at its line — D1, D2, D3, D9

#### R0.1: ⌘-click on a cargo error path opens the file at that line (manual)
- **Given**: in the running app, `cargo build` in a workspace subfolder prints
  `--> crates/app/src/lib.rs:10:5`.
- **When**: the user holds ⌘, hovers that text and ⌘-clicks it.
- **Then**:
  - the text is underlined while hovered;
  - the viewer opens full-window on `lib.rs` with highlighted code;
  - line 10 sits one third of the way down, tinted;
  - Esc returns to the same shell screen.

#### R0.2: Search, copy and Korean input work in the live viewer (manual)
- **Given**: the viewer is open on a source file, with the 2-Set Korean input source
  available.
- **When**: the user does all of the following:
  - presses Cmd+F and types a query, including a Hangul one;
  - presses Enter;
  - drags across two lines and presses Cmd+C;
  - pastes into another app.
- **Then**:
  - the matches are tinted and the counter advances;
  - the pasted text is exactly the two selected source lines, with no line numbers.

### R1: `term_core::path_at` finds a path token under a cell — D2

#### R1.1: An absolute, `~/` or relative path token resolves at every cell it covers
- **Given**: a snapshot whose row 0 is `see /tmp/a.rs and ~/b/c.toml and src/x.rs`.
- **When**: `path_at(snap, col, 0)` is called for each cell of each token.
- **Then**: it returns the token's `PathSpan` with `path` exactly `/tmp/a.rs`, `~/b/c.toml`
  and `src/x.rs`. Spaces and the words `see` and `and` return `None`.

#### R1.2: A `:LINE` or `:LINE:COL` suffix is split off and covered by the span
- **Given**: the rows `src/x.rs:12:5`, `src/x.rs:12` and `src/x.rs:0`.
- **When**: `path_at` is called on a cell of each.
- **Then**:
  - the first gives `path == "src/x.rs"`, `line == Some(12)`, `col == Some(5)`, with the
    span ending on the `5`;
  - the second gives `line == Some(12)` and `col == None`;
  - the third gives `path == "src/x.rs:0"` with no line, because LINE must be ≥ 1.

#### R1.3: Delimiters and trailing punctuation are not part of the token
- **Given**: the rows `"src/x.rs"`, `(src/x.rs)`, `` `src/x.rs` ``, `src/x.rs,`, `src/x.rs.`
  and `<src/x.rs>`.
- **When**: `path_at` is called on the `x`.
- **Then**: every one returns `path == "src/x.rs"`.

#### R1.4: A token with no `/`, no inner `.` and no `~/` prefix is not a candidate
- **Given**: the rows `Makefile`, `.bashrc`, `error` and `12:5`.
- **When**: `path_at` is called on their first cell.
- **Then**: it returns `None` for each. `.bashrc`'s only `.` is its first character.

#### R1.5: A soft-wrapped path and a Hangul path resolve; off-grid coordinates return `None`
- **Given**: a path soft-wrapped across rows 0 and 1, and a row `문서/메모.txt`.
- **When**: `path_at` is called on a cell of each, and at `(cols, 0)` and `(0, rows)`.
- **Then**:
  - the wrapped path resolves whole from either row;
  - `문서/메모.txt` resolves with its wide characters;
  - both off-grid calls return `None` without panicking.

### R2: `resolve_path` turns a token into an existing regular file — D2

#### R2.1: Absolute and `~/` tokens resolve directly
- **Given**: an `is_file` stub that is true only for `/tmp/a.rs` and `/Users/me/b/c.toml`,
  and `home = /Users/me`.
- **When**: `resolve_path` is called with `/tmp/a.rs`, then `~/b/c.toml`, then `~/b/c.toml`
  with `home = None`.
- **Then**: it returns `Some("/tmp/a.rs")`, then `Some("/Users/me/b/c.toml")`, then `None`.

#### R2.2: A relative token resolves against the cwd, then its parents up to the git root
- **Given**: cwd `/w/crates/app`; `/w/.git` exists; `is_file` is true only for
  `/w/crates/app/src/lib.rs`.
- **When**: `resolve_path("crates/app/src/lib.rs", cwd)` and `resolve_path("src/lib.rs", cwd)`
  are called.
- **Then**: both return `Some("/w/crates/app/src/lib.rs")`. The first is found at the
  parent `/w`, the second at the cwd.

#### R2.3: The walk stops at the git root, at `$HOME`, or after 8 levels, within 18 stats
- **Given**: a cwd 12 levels deep with no `.git`, where the file exists only at the
  filesystem root, and counting `is_file` and `exists` probes.
- **When**: `resolve_path` is called; then again with `.git` present one level up, once as
  a directory and once as a **file** (a git worktree).
- **Then**:
  - the first call returns `None` after trying the cwd and its 8 parents only, and the two
    probes together count at most 18 calls;
  - with `.git` one level up, in either form, the walk stops after that level.

#### R2.4: Directories and missing paths never resolve
- **Given**: an `is_file` stub that is false for a directory `src` and for a missing
  `nope.rs`.
- **When**: `resolve_path("src", …)` and `resolve_path("nope.rs", …)` are called.
- **Then**: both return `None`.

### R3: ⌘-hover lights URLs first, then existing paths, and caches the resolution — D2, D3

#### R3.1: The hover scan lights a resolved path when no URL is under the pointer
- **Given**: `HoverState` with ⌘ held, over a snapshot `/tmp/a.rs https://a.com/x`, with
  a resolver that finds `/tmp/a.rs`.
- **When**: the pointer moves onto the path, then onto the URL.
- **Then**:
  - over the path, the update lights that span, with the target `/tmp/a.rs`;
  - over the URL, it lights the URL;
  - with ⌘ up, nothing lights and nothing is scanned.

#### R3.2: An unresolvable path does not light
- **Given**: ⌘ held over `src/nope.rs`, with a resolver that finds nothing.
- **When**: the pointer moves onto it.
- **Then**: the update is `Set(None)`.

#### R3.3: A snapshot edge with an unchanged token and cwd reuses the cached resolution
- **Given**: ⌘ held over a lit path, and a counting resolver.
- **When**: three snapshot edges arrive with the same token under the pointer, then a
  pointer edge onto a different token.
- **Then**: the resolver is called 0 times for the snapshot edges and once for the
  pointer edge.

### R4: ⌘-click routes a path to the viewer and a URL to `Opener` — D3

#### R4.1: `click_target` classifies the lit target
- **Given**: lit targets `https://a.com`, `HTTPS://A.COM`, `http://b.c` and a resolved
  file `/tmp/a.rs` with line 12 and col 5.
- **When**: `click_target` is called on each.
- **Then**:
  - the three URLs give `Url` with their text unchanged;
  - the file gives `File { path: /tmp/a.rs, line: Some(12), col: Some(5) }`.

#### R4.2: The release arm sends `OpenFile` for a path and gives `Opener` only URLs (manual)
- **Given**: the running app, with a lit path and, separately, a lit URL.
- **When**: each is ⌘-clicked: ⌘ held at press and release, with no drag.
- **Then**:
  - the path opens the viewer, and the browser does not open;
  - the URL opens the browser exactly as before, and the viewer does not open;
  - a plain click and a drag-select behave as before.

### R5: An open loads off the UI thread and turns every failure into a message — D6, D9

#### R5.1: `OpenFile` shows `Loading…`, then the document
- **Given**: a `FileViewerOverlay` and a 3-line file `a.rs`.
- **When**: `on_command(OpenFile{path, None, None, cells})` is called, then `poll()` is
  drained.
- **Then**:
  - right after the command, the published model is visible, with the header and the
    message `Loading…`;
  - after the poll, it shows rows for lines 1–3 and no message;
  - the wake callback fired at least once.

#### R5.2: Each failure maps to its exact message
- **Given**: in turn:
  - a missing `gone.rs`;
  - a directory `src`;
  - a 16 MiB + 1 byte file `big.log`;
  - a file with a NUL in its first 8 KiB, `bin.dat`;
  - a mode-000 file `secret.txt`.
- **When**: each is opened and polled.
- **Then**: the messages are, in order:
  - `File not found: gone.rs`;
  - `Not a regular file: src`;
  - `big.log is 16.0 MB — too large to view (limit 16.0 MB)`;
  - `bin.dat looks like a binary file`;
  - `Cannot read secret.txt`.

#### R5.3: A file of exactly 16 MiB opens; a NUL after the first 8 KiB does not make it binary
- **Given**: a text file of exactly 16,777,216 bytes, and a text file with a NUL at byte
  9,000.
- **When**: each is opened and polled.
- **Then**: both show a document, not a message.

#### R5.4: A file that grows between the stat and the read is refused, not truncated
- **Given**: the worker's read step, with `stat` reporting 10 bytes and a reader yielding
  16 MiB + 1 bytes.
- **When**: the open step runs.
- **Then**: the result is the too-large error, whose message is
  `{name} is over 16.0 MB — too large to view`.

#### R5.5: Invalid UTF-8, CRLF and an empty file are shown, not refused
- **Given**: three files:
  - one with the bytes `a\xffb\r\nc`;
  - one with no bytes at all;
  - one with the bytes `x\n`.
- **When**: each is opened and polled.
- **Then**:
  - the first shows lines `a\u{FFFD}b` and `c`;
  - the empty file shows one empty line 1;
  - `x\n` shows lines `x` and an empty line 2.

#### R5.6: The worker exits on close, at every phase
- **Given**: an open whose worker is held at a known phase by a test gate, one of:
  - parked after highlighting;
  - inside a highlight chunk, held by a **blocking `Highlighter` stub** that waits on a
    test channel;
  - inside a search stride, held by a **per-stride search hook** that waits on a test
    channel.

  The worker's results go through an **injected sender** that counts sends.
- **When**:
  - **(worker half, `file_doc.rs`)** the worker's own close is called (set `closed`,
    `notify_all`), and then the gate is released;
  - **(overlay half, `viewer.rs`)** a visible `FileViewerOverlay` gets Esc.
- **Then**:
  - each worker's `JoinHandle::is_finished()` is true within 2 s, and the counting sender
    records no send after the close;
  - Esc invokes that same close on the overlay's worker, observed through a
    `#[cfg(test)]` accessor that keeps the overlay's last `JoinHandle` and closed flag.

#### R5.7: A stale result is dropped, and a reopen shows only the new file
- **Given**: an open of `a.rs`, then at once a close and an open of `b.rs`, both
  completed.
- **When**: `poll()` drains everything.
- **Then**: the model shows `b.rs`'s header and rows only.

### R6: Layout maps display rows to text, wraps long lines, and keeps the anchor — D5, D11

#### R6.1: `layout` wraps at the text width with a blank-gutter continuation
- **Given**: lines `abcdefghij` (10 chars) and `xy`, at width 4.
- **When**: `layout(lines, 4)` is called.
- **Then**: the rows are:
  - `(line 0, start 0)`, `(0, 4)` and `(0, 8)`;
  - then `(1, 0)`.

  Only the first row of each line is marked as carrying a line number.

#### R6.2: Tabs expand to 4 columns, and a wide char never splits across a wrap
- **Given**: the line `\tab` at width 8, and the line `가나다` (each char 2 columns) at
  width 5.
- **When**: `layout` is called.
- **Then**:
  - `\tab` takes 6 columns on one row;
  - `가나다` wraps as `가나`, then `다`.

#### R6.3: `layout` finishes at widths 0, 1 and 2
- **Given**: the line `가a` at widths 0, 1 and 2.
- **When**: `layout` is called.
- **Then**: it returns with every char placed. A wide char takes a row of its own when it
  cannot fit.

#### R6.4: The gutter width and text width follow the line count
- **Given**: `WindowCells { cols: 80 }` and a 1,234-line file.
- **When**: the open's layout is built.
- **Then**:
  - the gutter is 6 columns (4 digits + 2);
  - the text width is 74;
  - with `cols: 5`, the text width is 2.

#### R6.5: A resize keeps the top line's text at the top
- **Given**: an open file scrolled so the top row starts at `(line 40, char 0)`.
- **When**: `on_command(WindowCells{cols changed})` is called and the relayout is polled.
- **Then**: the top row still contains `(line 40, char 0)`.

### R7: The open viewer owns keys, IME and the pointer, and scrolls — D4, D1

#### R7.1: Esc closes, and every other non-viewer key is swallowed
- **Given**: a visible viewer with the search bar closed.
- **When**: `on_key` gets `a`, Cmd+W, Cmd+T, Cmd+1 and Tab, then Esc.
- **Then**:
  - every key returns `Consumed`;
  - the viewer stays visible until the Esc, and then becomes hidden.

#### R7.2: The scroll keys move the view by rows and pages, clamped
- **Given**: a 200-row document in a 30-row text area, at the top.
- **When**: the following keys are pressed in turn: ↓, PgDn, End, ↑, Home, Space,
  Shift+Space, Cmd+↓, Cmd+↑.
- **Then**: the top row is, after each key:
  - 1, 30, 170, 169, 0;
  - 29, 0, 170, 0.

  The page step is text rows − 1, and the view is clamped to `[0, 170]`.

#### R7.3: The wheel scrolls three rows per line notch, clamped
- **Given**: the same document.
- **When**: `on_wheel(Lines(-1))` is called, then `on_wheel(Lines(1))` twice.
- **Then**: the top row goes to 3, then 0, then stays at 0, and every call returns
  `Consumed`.

#### R7.4: IME text is swallowed while the search bar is closed
- **Given**: a visible viewer with the bar closed, and a hidden viewer.
- **When**: each gets `ImeCommit("한")` and `ImePreedit("ㅎ")`.
- **Then**: the visible one returns `Consumed` and the hidden one `Passthrough`.

#### R7.5: A hidden viewer passes everything through
- **Given**: a hidden viewer.
- **When**: it gets keys, `on_wheel` and `on_press`.
- **Then**: every call returns `Passthrough`.

### R8: Search: smart-case, worker-run, current-match rule, bar text model — D4, D6, D11

#### R8.1: `find_matches` is smart-case and reports haystack char ranges
- **Given**: the lines `Error error ERROR` and `İstanbul`.
- **When**: `find_matches(lines, q, 10_000)` is called with `error`, `Error` and `i`.
- **Then**:
  - `error` matches 3 ranges on line 0;
  - `Error` matches 1, at chars 0..5;
  - `i` matches nothing in `İstanbul`. `İ` folds to `i` + U+0307, so a match of `i` would
    end inside that char's fold and is dropped, and the rest of the word has no `i`.

#### R8.2: The match cap is 10,000
- **Given**: a file with 12,000 occurrences of `x`.
- **When**: the search for `x` completes.
- **Then**: the result holds 10,000 matches with `capped == true`, and the bar reads
  `1/10000+`.

#### R8.3: The current match is the first at or after the top row, and the view scrolls to it
- **Given**: matches on lines 5 and 120, the view's top at line 50, and 30 text rows.
- **When**: the `Matches` result is polled.
- **Then**:
  - the current match is the one on line 120, and the bar reads `2/2`;
  - line 120 starts one third of the way down;
  - Enter moves to `1/2` on line 5, wrapping around.

#### R8.4: The search bar's text model
- **Given**: a visible viewer on the document `z1\nz2\nz3`, scrolled to the top.
- **When**: the following happens, with `poll()` drained after each query change:
  - Cmd+F; typing `ab`; Backspace; `ImeCommit("한")`; Esc;
  - Cmd+F again; typing `z`;
  - Esc; then, with the bar closed, Cmd+G.
- **Then**:
  - after Backspace, the query is `a`; after the commit, `a한`;
  - after the first Esc, the bar is hidden and the query kept;
  - the second Cmd+F shows `a한` marked replace-on-type, so `z` makes the query `z`, and
    the counter reads `1/3`;
  - after the second Esc the bar is hidden. Cmd+G reopens it with the counter at `2/3`.

  Space typed while the bar is open goes into the query, not to paging.

#### R8.5: Preedit shows in the bar but does not search; ←/→ do nothing there
- **Given**: an open bar with the query `a`.
- **When**: `ImePreedit("ㅎ")` arrives, then ← is pressed.
- **Then**:
  - the bar shows `aㅎ` (the model's `SearchBar { query: "a", preedit: "ㅎ" }`), and the
    overlay's `#[cfg(test)]` count of `Search` puts is unchanged;
  - ← changes neither the query nor the view.

#### R8.6: A newer query supersedes a running search
- **Given**:
  - **(worker half, `file_doc.rs`)** a search for `a` held mid-stride by the per-stride
    search hook;
  - **(overlay half, `viewer.rs`)** a `FileViewerOverlay` whose channel holds a `Matches`
    for an older `seq` and one for the latest `seq`.
- **When**: a search for `b` is put and the hook is released; and, in the overlay half,
  `poll()` drains the channel.
- **Then**:
  - the `a` scan is abandoned at its next stride check, so the hook sees no further stride
    for `a`, and the worker answers `b`;
  - the overlay's published counter comes from the latest `seq` only; the older one is
    dropped.

#### R8.7: Cmd+V in the open bar appends the clipboard's first line
- **Given**: an open search bar with the query `a`, and an injected clipboard reader
  returning `bc\r\nde`.
- **When**: Cmd+V is pressed; then, with the reader returning `None`, Cmd+V again; then
  Cmd+F (marking the query replace-on-type), and Cmd+V with the reader returning `xy`.
- **Then**:
  - the query is `abc`, with no `\r`;
  - it stays `abc` after the second press;
  - the marked query is replaced, giving `xy` with the mark cleared;
  - every key is `Consumed`.

### R9: Selection and copy work on logical text; the release reaches the overlay — D8

#### R9.1: A drag across a wrapped line selects text; copy has no wrap newlines and keeps tabs
- **Given**: the line `\tlet x = 1;` wrapped at width 6, and the next line `y`.
- **When**:
  - `on_press` at the first row's text start;
  - `on_hover` (button held) moves to the cell after `y`;
  - `on_release` there;
  - Cmd+C.
- **Then**: the copy sink receives `\tlet x = 1;\ny`.

#### R9.2: Cmd+A selects the whole file, and a click without movement clears the selection
- **Given**: a 3-line file.
- **When**: Cmd+A, then Cmd+C; then a press and release at the same point, then Cmd+C.
- **Then**:
  - the first copy is the whole file, joined with `\n`;
  - after the click, Cmd+C copies nothing (the sink is not called).

#### R9.3: A press in the gutter or header clamps to the nearest text position
- **Given**: a visible viewer.
- **When**: a drag starts in the gutter of line 3 and ends in the text of line 4.
- **Then**: the selection starts at `(line 3, char 0)`.

#### R9.4: The app routes a left release to a visible covering overlay, not the grid's release arm
- **Given**: the routing function `input::release_target(resize_armed, selection_armed,
  covering_visible)`, and an `OverlayHost` holding a visible covering overlay, a hidden
  covering overlay and a non-covering overlay, each recording `on_release` calls.
- **When**: `release_target` is called with:
  - `(false, false, true)`;
  - `(false, true, true)`;
  - `(true, false, true)`;
  - `(false, false, false)`.

  Separately, `OverlayHost::release_covering(p)` is called.
- **Then**:
  - the four calls return `Overlay`, `Selection`, `Resize` and `Neither`;
  - `release_covering` reaches only the visible covering overlay;
  - an overlay that keeps the default (`FlowOverlay`) records nothing and changes
    nothing.

### R10: Highlighting colours tokens with the bundled syntax set — D7

#### R10.1: A Rust and a TOML file get coloured spans
- **Given**: `a.rs` containing `fn main() {}` and `Cargo.toml` whose line 1 is `name = "app"`.
  *Amended 2026-12-02 during T5:* the original `[package]` line is TOML but renders in one
  colour, because base16-ocean.dark has no rule for two-face's table-header scopes.
- **When**: each is opened and highlighting is polled to completion.
- **Then**:
  - each has at least two distinct span colours on line 1;
  - the `language` is `Rust` and `TOML`.

#### R10.2: The language is chosen by extension, then shebang, else plain
- **Given**: a file `run` whose first line is `#!/bin/bash`, and a file `notes.xyz`.
- **When**: each is opened.
- **Then**: `run` is `Bourne Again Shell (bash)` and `notes.xyz` is `Plain Text`.

#### R10.3: A line over 10,000 chars is not highlighted, and highlighting resumes after it
- **Given**: a `.js` file whose line 1 is 20,000 chars, followed by line 2 `var a = 1;`.
- **When**: highlighting completes.
- **Then**: line 1 is one span in the theme foreground, and line 2 has at least two
  colours.

#### R10.4: Highlighting arrives in chunks after the text, and search is served between chunks
- **Given**: a 5,000-line file, and a blocking `Highlighter` stub that pauses after each
  chunk until the test releases it.
- **When**: it is opened, and the results are received one at a time. While the stub is
  paused after chunk 1, a `Search` is put, then the stub is released.
- **Then**:
  - the `Document` arrives before any `Highlighted`;
  - the `Highlighted` results start at lines 0, 1,000, 2,000, 3,000 and 4,000;
  - the search's `Matches` arrives after the first `Highlighted` and before the second.

#### R10.5: The release binary grows by at most 12 MiB
- **Given**: `cargo build --release -p app` on `main`, and on this branch.
- **When**: the two `target/release/crewterm` sizes are compared.
- **Then**: the difference is ≤ 12 MiB (12,582,912 bytes), and is recorded in the PR.

### R11: The layer puts the file on screen — D1, D5, D10, D11

#### R11.1: The backdrop, gutter digits and text ink reach the captured frame
- **Given**: the headless renderer, with a visible `FileViewModel` of 3 rows (`fn a()` in
  two colours, plus gutter numbers) and the header.
- **When**: `Renderer::capture` runs.
- **Then**:
  - a pixel in an empty area equals the theme background;
  - the gutter column and the text columns carry ink;
  - a pixel inside the `fn` glyphs is closer to the `fn` span's colour than to the
    background.

#### R11.2: The tints reach the frame
- **Given**: a model with a `TargetLine` tint on row 1 and a `CurrentMatch` tint on
  columns 2..4 of row 2.
- **When**: the frame is captured.
- **Then**: the background pixels of those cells differ from the plain backdrop, and the
  two tints differ from each other.

#### R11.3: A hidden viewer draws nothing, and a message is centred
- **Given**: a hidden model; then a visible model whose message is `File not found: x`.
- **When**: each is captured over a known grid frame.
- **Then**:
  - the hidden frame equals the frame without the layer;
  - the message frame has ink in the centre rows and no gutter ink.

#### R11.4: An unchanged visible frame writes no buffer
- **Given**: a visible model that has already been drawn once.
- **When**: two more frames are recorded with nothing changed.
- **Then**: the layer's upload counter does not increase. A `revision` bump makes it
  increase by one.

### R12: Registration and wiring — D1, D8

#### R12.1: The viewer is registered first, at priority 400, covering the window
- **Given**: `feature_overlays(...)`.
- **When**: the set is built.
- **Then**:
  - its first overlay has `priority() == 400` and `covers_window()`;
  - `wiring.rs`'s counts rise by one overlay and one layer;
  - the covering overlays are exactly `{400, 300}`;
  - `tt1_graph_keys.rs` and `tt3_graph_monitor.rs` find `FlowOverlay` by
    `priority() == 300`.

#### R12.2: The viewer layer is at z 120
- **Given**: the viewer's `layer()`.
- **When**: `z_order()` is read.
- **Then**: it returns 120, above the overview's 110.

## Tasks

### T1: Seam, model types, dependencies and module skeletons [infra]
- **Fulfills**: R12.2
- **Depends on**: (none)
- **Files**:
  - `crates/app/Cargo.toml`, plus the lockfile cargo writes;
  - `crates/app/src/seam.rs`, `crates/app/src/rename.rs`, `crates/app/src/lib.rs`;
  - new stubs `crates/app/src/viewer.rs`, `crates/app/src/file_doc.rs` and
    `crates/app/src/highlight.rs`;
  - `crates/app/src/hyperlink.rs`: stubs for `resolve_path`, `click_target` and
    `ClickTarget` only;
  - `crates/renderer/src/link_layer.rs`: add `LitTarget` and `LitSpan` as data types only.
    `LinkHandle` is switched over to them in T3;
  - `crates/renderer/src/lib.rs`, new `crates/renderer/src/file_view_model.rs` and new
    `crates/renderer/src/file_view_layer.rs`.
- **Work**:
  1. Add `syntect` and `two-face` exactly as D7 states. Also add `unicode-width = "0.2.0"`,
     the crate term-core's grid uses (`crates/term-core/src/grid.rs:9`), for D11's column
     rule. `cargo build` must fetch them.
  2. In `seam.rs`:
     - drop `Eq` from `OverlayCommand`'s derive (`seam.rs:756`), since `f32` is not `Eq`
       and every existing use needs only `PartialEq`;
     - add `#[derive(Clone, Copy, Debug, PartialEq)] pub struct WindowCells { pub cols:
       u16, pub rows: u16, pub cell: [f32; 2] }`;
     - add `OverlayCommand::OpenFile { path: PathBuf, line: Option<u32>, col: Option<u32>,
       cells: WindowCells }` and `OverlayCommand::WindowCells(WindowCells)`;
     - add `Overlay::on_release(&mut self, _point: [f32; 2]) {}` (default no-op) and
       `OverlayHost::release_covering(point)`.
  3. Give `rename.rs`'s `on_command` match explicit `Passthrough` arms for the two new
     commands.
  4. Write `file_view_model.rs` as D11's plain data types (`FileViewModel`, `ViewRow`,
     `Tint`, `SearchBar`, `ViewTheme`) and a `FileViewHandle` (`Rc<RefCell<…>>`, `set`, `model`,
     `revision`, `upload_count`), shaped like the overview's handle.
  5. Write `file_view_layer.rs` with `FILE_VIEW_Z = 120` and a `FileViewLayer` whose
     `record` draws nothing yet.
  6. Declare the app modules `pub(crate)` with `todo`-free stubs that compile. Clippy
     `-D warnings` must pass: use `#[allow(dead_code)]` with a `// consumer: T<n>` note,
     and remove it once used.
  7. Add to `lib.rs` **now** every `pub use` the later integration tests need, so T3, T4
     and T5, which run in parallel, never edit `lib.rs`:
     - `file_doc::{read_document, layout, find_matches, LoadError, RowMap, Document}`;
     - `highlight::{highlight_lines, language_of}`;
     - `hyperlink::{resolve_path, click_target, ClickTarget}`, and
       `renderer::link_layer::{LitTarget, LitSpan}` (re-exported);
     - `seam::WindowCells`;
     - `viewer::FileViewerOverlay`.

     Stubs keep these names compiling until their task fills them in. The worker's
     internals (`spawn_worker`, `Requests`, the `Highlighter` trait and the test gates) are
     **not** exported. R5.6, R8.6 and R10.4 are tested as unit tests inside `file_doc.rs`
     (and `highlight.rs`), where `#[cfg(test)]` gates are visible.
- **Parallel with**: T2.

### T2: `term_core::path_at` [vertical]
- **Fulfills**: R1
- **Depends on**: (none)
- **Files**: `crates/term-core/src/links.rs`, `crates/term-core/src/lib.rs` (export
  `path_at` and `PathSpan`), and new `crates/term-core/tests/file_path_at.rs`.
- **Work**:
  - Implement D2's tokenizer over `wrap_run`: delimiters, trailing trim, the candidate
    rule and the `:LINE[:COL]` split.
  - It must do no filesystem access.
  - Unit tests in `links.rs` cover each rule; the integration tests cover R1.1–R1.5 from
    a `vte`-fed `Terminal`.
- **Parallel with**: T1, T4, T6.

### T3: Resolve, hover, click routing and release routing [vertical]
- **Fulfills**: R0, R2, R3, R4, R9.4
- **Depends on**: T1, T2
- **Files**: `crates/app/src/hyperlink.rs`, `crates/app/src/input.rs`,
  `crates/app/src/terminal_app.rs`, `crates/renderer/src/link_layer.rs`, and new
  `crates/app/tests/file_click.rs`.
- **Work**:
  1. In `hyperlink.rs`, add `resolve_path(token, cwd, home, is_file, exists)` per D2. The
     git-root walk stops where `exists(dir/.git)` (worktrees and submodules have a `.git`
     file), and both probes are injected so tests count calls.
  2. `HoverState` falls back to `path_at` + `resolve_path` after `link_at`, and keeps the
     `(token, cwd)` cache from D2.
     - **Where the lit target lives.** It is still the renderer's `LinkHandle`, which now
       holds `Option<LitSpan>`, where `LitSpan { start, end, target: LitTarget }` and
       `LitTarget::Url(String)` or `LitTarget::File { path, line, col }`.
       `link_layer.rs` draws the underline from `start`/`end` exactly as today.
     - **The resolver.** `HoverInput` gains `cwd: Option<&Path>`, `home: Option<&Path>` and
       `resolve: &dyn Fn(&str, Option<&Path>, Option<&Path>) -> Option<PathBuf>`. The app
       passes a closure over `resolve_path` with the real probes; tests pass stubs. The
       `(token, cwd)` cache is checked **before** `resolve` is called, which is what
       R3.3's call count measures.
     - **Typing.** `Update::Set` carries `Option<LitSpan>`, and `ClickInput.lit` reads it.
       `LitSpan` lives in `renderer::link_layer`, since the renderer may depend on
       term-core but not on the app.
  3. Add `click_target(lit: &LitTarget) -> ClickTarget`. It maps `Url(u)` to
     `ClickTarget::Url(u)` and a file to `ClickTarget::File { path, line, col }`. It is the
     seam the release arm matches on. URL detection stays in `link_at`, which matches
     schemes ASCII case-insensitively.
  4. In `input.rs`, add `ReleaseTarget::Overlay`. `release_target` returns it when a
     covering overlay is visible **and no selection drag is armed**. An armed grid drag
     still ends through the `Selection` arm, which clears `dragging`, as today. A unit test
     covers the case where a drag armed before an overlay opened still releases as
     `Selection`.
  5. In `terminal_app.rs`:
     - a left release with `ReleaseTarget::Overlay` calls `overlays.release_covering(p)`
       and returns;
     - the selection arm's last statement matches `click_target`: `Url` goes to `Opener`,
       and `File` goes to `OverlayCommand::OpenFile` with the current `WindowCells`;
     - send `OverlayCommand::WindowCells` from **every** place the cell size or the
       viewport changes:
       - `WindowEvent::Resized` (`terminal_app.rs:3148`);
       - a new `WindowEvent::ScaleFactorChanged` arm (there is none today);
       - `do_font_action` (`terminal_app.rs:1667`);
       - the config-reload path: the `crate::settings::apply(…)` call in the `UserEvent`
         config-reload arm (`terminal_app.rs`, around line 2614).

       Pick one helper, `send_window_cells()`, that all four call;
     - the hover scan passes the active tab's `Session::cwd(tabmeta_snapshot.get(id))`
       and `$HOME`.
- **Parallel with**: T4, T6.

### T4: The document worker: read, limits, layout, search, close [vertical]
- **Fulfills**: R5.2, R5.3, R5.4, R5.5, R5.6, R6.1, R6.2, R6.3, R6.4, R8.1, R8.2, R8.6
- **Depends on**: T1
- **Files**: `crates/app/src/file_doc.rs` and new `crates/app/tests/file_doc.rs`.
- **Work**:
  1. Write the pure functions:
     - `read_document(path)`, with D6's checks in order, `take(LIMIT + 1)` and an
       injectable reader for R5.4;
     - `layout(lines, cols) -> RowMap`, per D5/D11, with the gutter maths and
       `max(…, 2)`;
     - `find_matches(lines, query, cap)`, smart-case with the fold-boundary rule (D11);
     - `LoadError` with D9's `message(name)` strings and `format_size`.
  2. Write the worker. `Requests` (layout and search slots, the `closed` flag,
     Mutex + Condvar) and `spawn_worker(open, tx, wake) -> io::Result<JoinHandle>`
     (`thread::Builder`) implement D6's loop:
     - the open steps, checking `closed` after each;
     - then highlight chunks through a `Highlighter` trait object, a no-op until T5;
     - serving relayout, then search, between chunks;
     - parking when done.
  3. Check `closed` at every point D6 lists. Unit tests break each bound: 16 MiB, 8 KiB,
     the `LIMIT + 1` read, 10,000 matches, the 4,096-line stride and exit from each phase.
  4. Provide the test gates R5.6, R8.6 and R10.4 use, as `#[cfg(test)] pub(crate)` items
     in `file_doc.rs`, so `viewer.rs`'s unit tests can use them too. The worker halves are
     tested by unit tests in `file_doc.rs`:
     - a `Highlighter` stub that blocks on a channel;
     - a per-stride search hook (`Fn(u64 /*seq*/)` called before each stride);
     - an injected `Sender` wrapper that counts sends.
- **Parallel with**: T2, T3, T6.

### T5: Highlighting with syntect + two-face [vertical]
- **Fulfills**: R10
- **Depends on**: T4
- **Files**: `crates/app/src/highlight.rs`, `crates/app/src/file_doc.rs` (plug in the real
  `Highlighter`), and new `crates/app/tests/file_highlight.rs`.
- **Work**:
  - Load `two_face::syntax::extra_newlines()` once into a `OnceLock`, along with
    `base16-ocean.dark` from syntect's default themes.
  - Choose the language by extension, then the first line, then plain text.
  - Highlight line by line, converting byte ranges to char ranges. Lines over 10,000
    chars stay unhighlighted, and the parse state carries over.
  - Export `view_theme() -> renderer::file_view_model::ViewTheme`, which applies D11's
    settings, fallback and blend rules in one function. T7 calls it to fill
    `FileViewModel.theme`.
  - Measure R10.5: build `--release` on `main` (in a temporary worktree) and on this
    branch, and compare the sizes of `target/release/crewterm`. Over 12 MiB, stop and
    report rather than proceed (D7).
- **Parallel with**: T6.

### T6: `FileViewLayer` draws the model [vertical]
- **Fulfills**: R11, R12.2
- **Depends on**: T1
- **Files**: `crates/renderer/src/file_view_layer.rs`, `crates/renderer/src/file_view_model.rs`
  (helpers only), and new `crates/renderer/tests/file_view_frame.rs`.
- **Work**:
  - Draw, in order:
    1. the opaque backdrop (theme background from the model);
    2. row tints (selection, match, current match, target line) as cell-rect quads;
    3. the gutter digits in the gutter colour;
    4. the coloured text runs through `tab_bar::layout_line_in` against `ctx.atlas`;
    5. the header and the search bar;
    6. a centred message.
  - The cache key is D11's. `upload_count` counts **rebuilds**: one per cache-key change,
    however many buffers that rebuild writes.
  - Pixel tests follow `golden_frame.rs`, through `Renderer::capture` /
    `renderer::testing::headless`. They skip only when no GPU adapter exists.
- **Parallel with**: T2, T3, T4, T5.

### T7: `FileViewerOverlay`: state, input, search, selection, registration [vertical]
- **Fulfills**: R0, R5.1, R5.6, R5.7, R6.5, R7, R8.2, R8.3, R8.4, R8.5, R8.6, R8.7, R9.1, R9.2, R9.3, R12.1
- **Depends on**: T1, T3, T4, T5, T6
- **Files**:
  - `crates/app/src/viewer.rs`, `crates/app/src/lib.rs` (`feature_overlays`);
  - `crates/app/src/clipboard.rs` (make `read_clipboard_string` `pub(crate)` for Cmd+V
    into the query);
  - the existing tests `crates/app/tests/wiring.rs`, `crates/app/tests/tt1_graph_keys.rs`
    and `crates/app/tests/tt3_graph_monitor.rs`;
  - new `crates/app/tests/file_viewer.rs`.
- **Work**:
  1. Implement `Overlay` for `FileViewerOverlay` per D4, D5, D8, D9 and D11:
     - keys, the search bar's focus and text model, IME;
     - wheel, press, hover-drag and release selection; Cmd+C through an injected copy
       sink (default `copy::write_clipboard_string`); Cmd+A;
     - `poll` dropping stale `seq`s;
     - scroll anchored to `(line, char)`, and target-line placement.
  2. Publish `FileViewModel` with only the visible rows, bumping `revision` on change.
  3. Close drops the worker handle: set `closed`, `notify_all`, drop the receiver. Under
     `#[cfg(test)]`, the overlay keeps the last `JoinHandle`, the closed flag and a count
     of `Search` puts, for R5.6's overlay half and R8.5. Its unit tests in `viewer.rs`
     cover the overlay halves of R5.6 and R8.6.
  4. Register it first in `feature_overlays`, with a proxy-built wake like `flow_wake`.
  5. Update the three existing tests as the Constraints state:
     - counts rise by one overlay and one layer;
     - priority lists gain a leading 400;
     - `FlowOverlay` is picked by `priority() == 300`;
     - the covering set is exactly `{400, 300}`.
- **Parallel with**: (none). It is the last task.

## External Dependencies

### Pre-work
- Network access for `cargo` to fetch `syntect` 5.3.0, `two-face` 0.5.3 and their
  dependencies. The crates.io index was reachable 2026-12-01.

### Post-work
- **Manual checks** with `/run-term`, after a `cargo build`. Do not rebuild between
  setting up and checking.
  - R0.1, R0.2 and R4.2.
  - Repeat R0.2's search with the 2-Set Korean input source.
- **Mutation runs.** `cargo mutants -f <file> -j 4` on `crates/term-core/src/links.rs`,
  `crates/app/src/hyperlink.rs`, `crates/app/src/file_doc.rs`, `crates/app/src/highlight.rs`,
  `crates/app/src/viewer.rs` and `crates/renderer/src/file_view_layer.rs`. Record the
  survivor counts in the PR.
- **Binary size.** Record R10.5's measured growth in the PR.
- **Docs.** Add a **file viewer** entry to the vocabulary table in `docs/domain.md`: the
  ⌘-click entry point, the full-window overlay at z 120 / priority 400, path resolution
  with the git-root walk, and the worker per open.

## Spec Review
- **Verdict**: NEEDS_FIX on the 3rd (final) review. Every issue it raised was then fixed in
  the spec, but those last fixes were not re-reviewed: interactive runs have no fix
  confirmation, and the Final Approval gate stands in for it.
- **Reviews**: 3. The L2-reviewer also ran again after the decision edits.
- **Fixed**:
  - **Grounding:**
    - `OverlayCommand` drops `Eq`, and `WindowCells` gets `pub` fields;
    - the `unicode-width` dependency is added;
    - stubs are created in `hyperlink.rs`, and `LitTarget`/`LitSpan` live in
      `renderer::link_layer`;
    - the scale-factor arm is added, and the config-reload site names `settings::apply`;
    - the discarded-patch path is given.
  - **Readiness:**
    - T1 makes every integration-test export up front;
    - the worker's test gates are `#[cfg(test)] pub(crate)` in `file_doc.rs`;
    - T5 exports `view_theme()`, and `ViewTheme` is in T1;
    - the `HoverInput` resolver shape and where its cache sits are defined;
    - Cmd+V reads through an injected reader, and `clipboard.rs` is in T7;
    - the `on_command` arms are specified (`RestoreMonitor` and `BeginRename` pass through,
      `Cancel` does not close the viewer).
  - **Consistency:**
    - D2's `.git` probe is "exists", which covers worktrees and submodules, and
      `resolve_path` takes 5 arguments everywhere;
    - `WindowCells` is first-wins, always consumed by the viewer;
    - a release routes to the overlay only when no grid drag is armed (D8, T3, R9.4);
    - runs carry tabs already expanded;
    - `closed` is checked before every send;
    - `find_matches` takes 3 arguments.
  - **Testability:**
    - R5.6, R8.6 and R10.4 use test gates;
    - R5.6 and R8.6 are split into a worker half and an overlay half;
    - R8.4 gets the missing Esc and a 3-match document;
    - R8.5 observes a count of `Search` puts;
    - R8.7 (paste) is added;
    - R9.4 tests `release_target` and `release_covering`;
    - `upload_count` counts rebuilds.
  - **Task order:** T7 depends on T3, and R8.2 is added to T7.
- **Open**: (none known). The 3rd review's fixes are unconfirmed by a fresh reviewer.
