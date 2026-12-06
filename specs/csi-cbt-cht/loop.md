# Loop Contract — csi-cbt-cht

- **Goal**: Verify the implementation of `specs/csi-cbt-cht/spec.md` (unimplemented ECMA-48 / xterm CSI `CBT`/`CHT`/`CNL`/`CPL`/`HPA`/`HPR`/`VPR`/`REP`, `ESC E` NEL, and C0 `VT`/`FF` sequences in `term-core`).
- **Spec**: `specs/csi-cbt-cht/spec.md`
- **GWT Test Mapping**: `specs/csi-cbt-cht/gwt-tests.md` (do not modify any test file listed in `gwt-tests.md`)
- pre-approved-unattended-spec: yes

## Out of Scope (parked)
- (none)

## Gate 1 — Pass/Fail (100% required)
1. Build: `cargo build --workspace`
2. Tests: `cargo test --workspace`
3. Lint: `cargo clippy --workspace --all-targets -- -D warnings`
4. Format: `cargo fmt --check`

## Gate 2 — Quantitative
| Metric | Threshold |
|--------|-----------|
| Acceptance tests (`TT1`–`TT5`) passing | 17 / 17 (100%) |
| Non-equivalent mutation survivors (`cargo mutants --in-diff` on `grid.rs`, `parser.rs`) | 0 |
| Compiler / clippy warnings | 0 |

## Gate 3 — Qualitative (checker-scored, threshold >= 8/10 each)
1. **Spec & ECMA-48 semantic alignment**: Every decision (D1–D7), requirement (R0–R5), and constraint in `specs/csi-cbt-cht/spec.md` is faithfully implemented; `GridSnapshot` is unchanged; private-marker/intermediate guards are preserved.
2. **Code clarity, safety & no-unwrap adherence**: Idiomatic Rust in `grid.rs` and `parser.rs`, overflow-safe arithmetic (`saturating_*`/`checked_sub`), accurate doc comments, and zero `unwrap()` outside tests.
3. **Test & regression thoroughness**: Both 138-column `agy` CBT wrap regressions, boundary/clamping cases, `pending_wrap`, DECSTBM+BCE, wide chars, and negative intermediate-guard cases are covered with clear assertions.

## Autonomy Boundary
- **Auto-fix**: lint/formatting/type errors, doc/comment fixes, local refactors with no behavior change, adding unit tests in `grid.rs`/`parser.rs` (NEVER modifying files listed in `specs/csi-cbt-cht/gwt-tests.md`).
- **STOP / Escalate**: schema/migration/auth/payment/security changes, or anything conflicting with `specs/csi-cbt-cht/spec.md`.
