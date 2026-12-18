# Report: file-tree-browser

**Outcome:** built and verified on branch `feat/folder-viewer`, 2026-12-16. Nothing is committed.
This replaces the report of the earlier stop at Spec Review; the user approved the spec on
2026-12-15.

**Pattern:** independent test writers in parallel (TT1–TT11), then T2 → T3 → T4 and T5, then T6.

**Verification:** passed (2 iterations)

| Gate | Result |
|---|---|
| fmt, clippy `-D warnings`, release build | clean |
| `cargo test --workspace` | 2871 passed, 0 failed, 20 ignored |
| Acceptance tests changed since their writers delivered them | 0 |
| Surviving mutants | 0 (4 found, each now has a test; 4 timeouts, which are stalls) |
| Changes to `Cargo.lock`, manifests, `term-core` | 0 |
| Separate checker: spec, docs, fit | 9/10 each |

The checker found two D4 rules no test held (stale request ids, and collapse taking a waiting job
back). Both have tests now, each confirmed to fail when its rule is broken. Its scores were given
before those fixes.

The mutation run used only the library tests and the 11 acceptance files, without `tabmeta` and
`tabsession`. The two tests above came after the full run; `Tree::land`, edited with them, was
run again (8 of 8 caught).

**Left for a person:** R0.1, R0.2, R0.3 (Korean input source) and R7.5 in the running app. No
automated test covers the launch-time window size or the app arm that opens the viewer.

**Seen on the way, not changed:**
- The file viewer's worker does not wake the app when it dies, so `Loading…` can stay (Known Gaps).
- `a_missing_start_time_downgrades_the_tier_instead_of_discarding_the_pid` failed once under heavy
  load and passed 5 of 5 alone. It reads a counter the whole test process shares.

## Revision 2026-12-17 (after this report)

The user replaced the full-window tree with a dock beside the sidebar, from a design mock
(spec `## Revision 2026-12-17`, D14–D18): priority 250 and z 40 under the overview, a
folder button in the sidebar header, keyboard focus only after opening or a press in the
band, and the open tree following the active tab's folder on `cd` or a tab switch.
Everything above about priority 350, z 115, `WindowCells` reaching the tree and the header
hints describes the first build, not the current one.

Checks at the revision: `cargo test --workspace` 2903 passed, 0 failed, 20 ignored; clippy
`-D warnings` and `cargo fmt --check` clean; release build OK; `Cargo.lock` unchanged.
Mutation testing of the first dock build left 0 survivors in `tree_view.rs` and 161 in
`file_dock.rs`, every one because no renderer-crate test drew the dock or ran at scale 2.
Scale-2 layout tests, two plan snapshots and `crates/renderer/tests/file_dock_frame.rs`
were added for them; the rerun was still in progress when this was committed.
