# loop.md — Loop Contract

pre-approved-unattended-spec: yes
gate-fingerprint: sha256:847cd24f4df639a447b1147f717b2f73873aebaeed5abd109f4fc922741c671a

## Goal
Verify that `crates/term-core/src/parser.rs::csi_dispatch` runs a plain arm only for an
intermediate-free CSI (plus `CSI ? Ps J/K`), so Claude Code's trust-dialog redraw lands on the
menu's own rows. The implementation must not violate `specs/csi-private-marker-u/spec.md`.

## Scope & non-goals
- In: `crates/term-core/src/parser.rs` (the guard and its comment), `specs/csi-private-marker-u/evidence.md`.
- Out: every test file listed in `specs/csi-private-marker-u/gwt-tests.md` (never modified),
  the `?` `h`/`l` block, `esc_dispatch`, any crate other than `term-core`, and the spec's Non-goals.

## Out of Scope (parked)
(none)

---

## Gate 1 — Pass/Fail  (100% required, binary)

| Check | Command |
|-------|---------|
| build | `cargo build --workspace` |
| typecheck | covered by `cargo build` / `cargo clippy` (Rust) |
| lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| format | `cargo fmt --check` |
| tests | `cargo test --workspace --no-fail-fast` |

## Gate 2 — Quantitative  (measured vs threshold)

| Metric | Threshold | How measured |
|--------|-----------|--------------|
| TT acceptance tests passing | `= 19/19` | `cargo test -p term-core --no-fail-fast --test tt1_csi_intermediate_guard_tests --test tt2_csi_kept_forms_tests --test tt3_claude_trust_dialog_replay_tests` |
| mutants missed on the diff | `= 0` | `cargo mutants -p term-core --in-diff <(git diff origin/main -- crates/term-core/src/parser.rs) -j 4` |
| TT files matching recorded sha256 | `= 4/4` | `shasum -a 256` vs `gwt-tests.md` |
| lines changed outside the guard block in parser.rs | `= 0` | `git diff origin/main -- crates/term-core/src/parser.rs` hunk ranges |

## Gate 3 — Qualitative  (score + grounds + action)

- **Spec alignment** — does the guard implement D1/D2/D3 exactly (empty intermediates, or exactly `[b'?']` with `J`/`K`)?
- **Comment quality** — does the guard comment state both bugs, the J/K exception, and the placement rule (D3)?
- **Architecture fit** — single early-return guard, `h`/`l` block untouched, no new deps, term-core GPU-free?
- **Test fidelity** — do the TT tests assert the spec's Thens without over-specifying?

```
<item>: <score>/10
  grounds: <specific, checkable observation>
  action: <change that raises it | "none — meets bar" + why>
```

---

## Autonomy Boundary

**✅ Auto-fix (stay in the loop):** lint/type/format, docs/comments, local renames,
behaviour-preserving refactors. Never a file listed in `gwt-tests.md`.

**🛑 STOP — call a human (escalate):**
- DB schema changes
- Data-loss-capable migrations
- Auth / permission / access-control policy changes
- Payment / security-sensitive changes (secrets, crypto, billing)
- Anything conflicting with this contract's Goal or the spec

## Exit criteria
The loop exits only when **every** gate above passes and the Evidence Report is
emitted. Hitting a 🛑 boundary ends the loop in escalation, not completion.

---

## Lessons  (self-learning — carried across runs of THIS contract)

<!-- Append entries below. A fresh contract has none. -->
