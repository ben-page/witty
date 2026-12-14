# Latency Probe Measure Split Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `tools/jetty-latency-probe/src/measure.rs` (1,202 lines: 564 of code, 637 of tests at 260e250a) becomes a
module root with an `error` module, a `launch` module (the ports a target implements), an `anchor` module (the
samples' `CLOCK_MONOTONIC` stamps) and a `block` module (one measured block). Its tests move to child files. The
tool's command line, its output, the files it writes, and every existing test stay the same.

**Architecture:**
- **`measure.rs` stays the module root**, as `target.rs` and `probe.rs` are. It keeps the module doc, the option,
  result and progress types (`MeasureOptions`, `CompareOptions`, `BlockResult`, `CompareReport`, `Progress`), `even`,
  `run` and `compare`, and re-exports the rest so every public path under `jetty_latency_probe::measure` stays.
- **`measure/error.rs`:** `MeasureError` and `is_cancelled`, unchanged (the `probe/error.rs` and `target/error.rs`
  pattern).
- **`measure/launch.rs`:** the `Launch` and `Alive` ports, unchanged.
- **`measure/anchor.rs`:** `SampleTimes` (with its `Display`, the probe log's line) and `MonotonicNs`, unchanged.
- **`measure/block.rs`:** `Ports` and its `block` and `measure`. `run` and `compare` today build the same `Ports`
  literal twice; `Ports::new` builds it once (the one change beyond paths and visibility, argued below).
- **Tests:** the fakes and rigs (`FakeTarget`, `FakeRunning`, `Rig`, `EvictingSource`, `options`, `ms`,
  `parse_sample_line`) move to `measure/test_support.rs` (`#[cfg(test)]`, the `target/test_support.rs` pattern).
  Block tests go to `measure/block/tests.rs`; `even` and the comparison tests go to `measure/tests.rs`.
- **Not changed:** `src/linux.rs`, `src/lib.rs`, `src/target.rs` and `src/target/`, `tests/live.rs`, the scripts,
  every public path under `jetty_latency_probe::measure`, and `MeasureError`'s variants and messages.

**Tech Stack:** Rust 1.100, edition 2024; `rand`, `thiserror`. No new dependency. Linux only (the crate is
`#![cfg(target_os = "linux")]`).

**Spec:** issue #9, last bullet ("`measure.rs` and `target.rs` exceed ~400 lines including inline tests"); `target.rs`
was split by `2026-12-12-latency-probe-split.md` (retired; `git show
758c95dc:docs/superpowers/plans/2026-12-12-latency-probe-split.md`), whose shape this plan follows. **Binding:**
`docs/engineering/standards.md` §1.3, §2, §3 (line 87: a file over ~400 lines is reviewed for a split; line 165:
when the tests outweigh the code, they move to `<module>/tests.rs`).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| Where the block logic lives | `Ports` and its two methods (about 150 lines) sit in `measure.rs` beside the public API. | `measure/block.rs`. Without it the root stays near 400 lines of code. `run` and `compare` are the public entry points; `block` is how one block runs. | Keep `Ports` in the root: about 400 lines of code in one file, which the standard asks to split. |
| How the root builds `Ports` | `run` and `compare` each write the same seven-field `Ports { .. }` literal, `clock: MonotonicNs::now()` included. | `Ports::new(source, keyboard, time, options, rng, progress) -> Ports` takes `MonotonicNs::now()` itself. A child module's private fields are not visible to its parent, so the literal cannot stay in the root unless every field becomes `pub(super)`. | Seven `pub(super)` fields and the duplicated literal stay. |
| How the tests split | 15 tests and their fakes, 637 lines, inline. | Fakes to `measure/test_support.rs`; the 11 tests that drive one block (through `run`) to `measure/block/tests.rs`; `even_rounds_odd_counts_up` and the three `compare_*` tests to `measure/tests.rs`. No test file passes 400 lines. | One 637-line `measure/tests.rs`: over the ~400-line review mark. |
| What gets newly pinned | `MeasureError`'s messages and `MonotonicNs::ns` before its pair are not tested. | Task 1 pins every `MeasureError` message; Task 2 pins `MonotonicNs::ns` on both sides of its pair. Both are moved, so a test guards the move. | The move is checked only by review. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh measure-split` (`~/Solutions/jetty-measure-split`, branch
  `plan/measure-split`). Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit. Report counts ("Passed: N, Failed: 0").
- **A characterization test** pins code that already works, so it passes at once. Show it failing once against a
  deliberate break of the unit (named in the step or in the ledger), then revert the break.
- Conventional Commits, scope `jetty-latency-probe`. Stage by path. Every code commit carries `Refs #9`.
- **A restructuring.** One cut per task; the build and the crate's tests stay green at every commit.
  - No behaviour change. A moved function keeps its body; only paths and visibility (`pub(super)`) change, plus
    `Ports::new` (Task 3).
  - A moved test keeps its name and assertions; only its `use` lines change.
  - A difference found on the way is pinned by a test of today's behaviour and recorded as a ruling. A bug found is
    a new issue, not a fix.
- **Untouched:** `git diff main...HEAD -- tools/jetty-latency-probe/src/linux.rs tools/jetty-latency-probe/src/lib.rs
  tools/jetty-latency-probe/src/target.rs tools/jetty-latency-probe/src/target tools/jetty-latency-probe/tests scripts`
  prints nothing at every task.
- Standards: no `unwrap`/`expect` outside tests; `thiserror` errors; no sleep as synchronisation in a test. Every file's
  non-test code stays under about 400 lines; every module file starts with a `//!` line; no intra-doc link from a
  public item to a private one (`RUSTDOCFLAGS="-D warnings" cargo doc -p jetty-latency-probe --no-deps` stays clean).
- Another plan, `2026-12-12-latency-probe-lifecycle.md`, may run at the same time. It touches only
  `src/target/process.rs`, `src/target/process/` and `src/target/spike.rs`; this plan touches none of those.
- Keep a ledger of rulings (deviation, reason, cost if wrong). At the end, write it into this file as
  "## Ledger of rulings" and report it.
- The closing task (Task 4): rebase onto `main`, `scripts/check.sh` green with counts, land with `scripts/land.sh`,
  comment on #9 with the landed sha, and remove the worktree and branch.

## Review Focus

1. **The safety order in a block.** `check_alive` before every calibration attempt, again before sampling, and
   before every sample key; the target stopped on every path, its `stop` error reported as `NotSaved`. Moved
   verbatim; pinned by `dead_target_is_never_typed_into`, `target_exiting_mid_sampling_stops_typing`,
   `failed_calibration_types_nothing_more` and `calibration_is_not_retried_after_the_target_exits`.
2. **One clock offset per run.** `compare` calls `Ports::new` once, before its loop, so every block shares one
   `MonotonicNs` pair, as today. No test can pin it: on Linux `Instant` reads `CLOCK_MONOTONIC` too, so a second pair
   differs from the first only by its few hundred nanoseconds of read jitter. Review checks it.
3. **What the user and the scripts read.** `MeasureError`'s messages (Task 1) and the probe log's line
   (`SampleTimes`'s `Display`, pinned by `samples_are_logged_in_the_monotonic_clock` and
   `a_timed_out_sample_is_logged_without_a_seen_time`).
4. **Public paths.** `linux.rs`, `lib.rs`, `target.rs`, `target/jetty.rs` and `tests/live.rs` compile unchanged.
5. **Real measurements with a display** reach only the ignored live tests. The closing report names
   `cargo test -p jetty-latency-probe --test live -- --ignored --nocapture` as the owner's check: NOT MEASURED.

## Out of scope

- #9's other bullets (the lifecycle plan takes three of them), `probe.rs`, `capture/`.
- `compare`'s `#[expect(clippy::too_many_arguments)]`: its reason still holds.
- Renaming or regrouping the public types.

## File structure (after Task 3)

| File | Holds |
|---|---|
| `src/measure.rs` | Module doc; `mod` and `pub use` lines; `MeasureOptions` (+ `Default`), `CompareOptions`, `BlockResult`, `CompareReport`, `Progress`, `even`, `run`, `compare`; `#[cfg(test)] mod test_support; mod tests;` |
| `src/measure/error.rs` | `MeasureError`, `is_cancelled`; the messages test |
| `src/measure/launch.rs` | `Launch`, `Alive` |
| `src/measure/anchor.rs` | `SampleTimes` + `Display`, `MonotonicNs`; the conversion test |
| `src/measure/block.rs` | `Ports` (fields private), `Ports::new`, `block`, `measure`; `#[cfg(test)] mod tests;` |
| `src/measure/block/tests.rs` | The 11 block tests |
| `src/measure/tests.rs` | `even_rounds_odd_counts_up` and the three `compare_*` tests |
| `src/measure/test_support.rs` | `#[cfg(test)]`: the fakes, `Rig`, `EvictingSource`, `options`, `ms`, `parse_sample_line` (`pub(super)`) |

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record its counts and
      `cargo test -p jetty-latency-probe --lib` (144 passed at 260e250a) in the ledger.
- [ ] `git log --oneline 260e250a..main -- tools/jetty-latency-probe`. For each commit listed, read its diff and
      adjust the tasks with a ruling (the lifecycle plan's commits touch only `target/`).
- [ ] Re-locate: `wc -l tools/jetty-latency-probe/src/measure.rs` (1202); `grep -n '^#\[cfg(test)\]'` (565);
      `grep -c '#\[test\]'` (15). Users of `measure::`: `git grep -n 'measure::' tools/jetty-latency-probe ':!*/measure.rs'`
      shows `lib.rs:27`, `linux.rs:19`, `target.rs:14`, `target/jetty.rs:10`, `target/jetty/tests.rs:3`,
      `tests/live.rs:14`. Record both outputs.

## Task 1: The tests leave the file; `MeasureError` moves to `measure/error.rs`

- **Files:** Create `src/measure/test_support.rs`, `src/measure/tests.rs`, `src/measure/error.rs`. Modify `src/measure.rs`.
- **Requirement:**
  1. A pure move: the test module becomes `measure/tests.rs` and its fakes and helpers `measure/test_support.rs`
     (`pub(super)`), loaded by `#[cfg(test)] mod test_support;` and `#[cfg(test)] mod tests;`. Commit it alone.
  2. A test pins `MeasureError`'s messages. Then `MeasureError` and `is_cancelled` move to `error.rs`, re-exported
     `pub use error::MeasureError;`.
- **Interfaces:** Produces `measure::test_support::{FakeTarget, FakeRunning, Rig, EvictingSource, options, ms,
  parse_sample_line}` (`pub(super)`, fields as the tests need them) and `pub use error::MeasureError;`.
- **Tests:** `every_measure_error_reads_as_before` (in `error.rs` after the move). Sources:
  `TargetError::Io { context: "reading /proc/net/unix", source: io::Error::other("x") }` and
  `ProbeError::Cancelled`. One `assert_eq!` on `to_string()` per variant:
  - `Cancelled` → `cancelled`
  - `Launch { label: "jetty", .. }` → `starting jetty`
  - `TargetExited { label: "jetty", .. }` → `jetty is not running; stopped before typing into it`
  - `Probe { label: "jetty", .. }` → `measuring jetty`
  - Adversarial: `is_cancelled()` is true only for `Cancelled` (assert false for the other three).
- [ ] Move the tests and fakes. Run `cargo test -p jetty-latency-probe --lib measure::`: 15 passed. Untouched check,
      `scripts/check.sh`. Commit: `refactor(jetty-latency-probe): the measure tests load from their own files`.
- [ ] Write the error test in `measure/tests.rs`. Run `cargo test -p jetty-latency-probe --lib every_measure_error`:
      1 passed. Show it failing once with `TargetExited`'s message changed, then restore.
- [ ] Move the enum and the test to `error.rs`. Run `cargo test -p jetty-latency-probe --lib measure::`: 16 passed.
      Untouched check, `scripts/check.sh`. Commit:
      `refactor(jetty-latency-probe): the measure error moves to its own module`.

## Task 2: `measure/launch.rs` and `measure/anchor.rs`

- **Files:** Create `src/measure/launch.rs`, `src/measure/anchor.rs`. Modify `src/measure.rs`.
- **Requirement:** `Launch` and `Alive` move to `launch.rs`; `SampleTimes` (with `Display`) and `MonotonicNs` move to
  `anchor.rs`. Re-exported: `pub use launch::{Alive, Launch};`, `pub use anchor::{MonotonicNs, SampleTimes};`. Docs
  that link across (`Alive::record_samples` names `probe-<n>.log`; `MonotonicNs` links `jetty_platform::monotonic_ns`)
  keep resolving.
- **Tests (new, in `anchor.rs`):** `monotonic_ns_converts_both_sides_of_its_pair`. State: a
  `MonotonicNs { at, ns: 1_000_000 }` built in the test from `at = Instant::now()`.
  - `ns(at)` → `1_000_000`
  - `ns(at + 5 µs)` → `1_005_000`
  - `ns(at - 3 µs)` → `997_000` (only if `at.checked_sub(3 µs)` is `Some`; it is, on Linux)
  - Adversarial: with `ns: 1_000`, `ns(at - 5 µs)` → `0` (saturates, never wraps).
  - Show it failing once with the `else` branch's `saturating_sub` turned into `saturating_add`, then revert.
- [ ] Write the test in `measure/tests.rs` first: 1 passed; then move it with the code.
- [ ] Run `cargo test -p jetty-latency-probe --lib measure::`: 17 passed. `cargo doc` with `-D warnings` clean.
      Untouched check, `scripts/check.sh`. Commit:
      `refactor(jetty-latency-probe): the measure ports and the sample stamps are their own modules`.

## Task 3: `measure/block.rs`

- **Files:** Create `src/measure/block.rs`, `src/measure/block/tests.rs`. Modify `src/measure.rs`,
  `src/measure/tests.rs`.
- **Requirement:**
  - `Ports`, `block` and `measure` move to `block.rs`, bodies unchanged. `Ports`'s fields stay private.
  - `pub(super) fn Ports::new(source: &'a mut S, keyboard: &'a mut K, time: &'a C, options: &'a MeasureOptions,
    rng: &'a mut R, progress: &'a mut dyn FnMut(Progress<'_>)) -> Self` sets `clock: MonotonicNs::now()`.
    `pub(super) fn block<L: Launch>(&mut self, target: &L, block: usize, of: usize) -> Result<BlockResult, MeasureError>`.
  - `run` is `Ports::new(..).block(target, 1, 1)`; `compare` builds one `Ports` with `Ports::new` before its loop.
  - The 11 tests that drive one block move to `block/tests.rs`: `only_evictions_while_sampling_are_reported`,
    `samples_are_logged_in_the_monotonic_clock`, `a_timed_out_sample_is_logged_without_a_seen_time`,
    `run_calibrates_samples_and_drops_target`, `failed_calibration_types_nothing_more`,
    `dead_target_is_never_typed_into`, `target_exiting_mid_sampling_stops_typing`,
    `calibration_is_retried_after_an_unstable_region`, `calibration_gives_up_after_three_attempts`,
    `calibration_is_not_retried_after_the_target_exits` and `cancel_before_launch_starts_nothing`.
    `even_rounds_odd_counts_up` and the three `compare_*` tests stay in `measure/tests.rs`.
- **Tests:** moved only; none new (Review Focus item 2 says why `Ports::new`'s single call is review-only).
- [ ] Move the code and the tests. Run `cargo test -p jetty-latency-probe --lib measure::`: 17 passed; the lib: 146
      passed (144 + 2). `wc -l` each `src/measure*` file; non-test code under ~400 lines, no test file over ~400.
- [ ] Untouched check, `cargo doc` with `-D warnings`, `scripts/check.sh`. Commit:
      `refactor(jetty-latency-probe): one measured block is its own module`.

## Task 4: Close the plan

- [ ] Rebase: `git -c rerere.enabled=false rebase main`; `git log --oneline <old-base>..main -- tools/jetty-latency-probe`
      and re-read each change against the moved code. Rebuild, `scripts/check.sh` with every count, the untouched
      check and Task 3's `wc -l`.
- [ ] Write "## Ledger of rulings" into this file: the base sha, Task 0's counts, each ruling. Commit:
      `docs(plans): the latency probe measure split plan's ledger of rulings` (`Refs #9`).
- [ ] Land: `scripts/land.sh` from the worktree; it prints `land: LANDED <sha> on main`. Remove the worktree and the
      `plan/measure-split` branch.
- [ ] Comment on #9 with the landed sha: `measure.rs` is split (the module map); with the `target.rs` split
      (758c95dc) the bullet "`measure.rs` and `target.rs` exceed ~400 lines" is done.
- [ ] Report: the ledger, the counts, and Review Focus item 5's owner check, marked NOT MEASURED.

## Ledger of rulings

Base `cd7a3470`. Task 0: `scripts/check.sh` green (cargo tests Passed: 6208, Failed: 0, Ignored: 40; script tests
Passed: 251, Failed: 0; `cargo deny` ok). `cargo test -p jetty-latency-probe --lib`: Passed: 149, Failed: 0.
`measure.rs` 1202 lines, `#[cfg(test)]` at 565, 15 tests; the `measure::` users were the six the plan names. The
seven commits since `260e250a` (the lifecycle plan) touch only `target/alacritty.rs`, `target/process.rs`,
`target/process/tests.rs` and `target/spike.rs`, so no task changed.

1. The worktree and branch are `probe-measure-split` / `plan/probe-measure-split`, as the owner's session prompt
   named them, not `measure-split`. Cost if wrong: none.
2. The crate's lib count was 149 at the base, not 144: the lifecycle plan added 5 tests. The targets became 150
   after Task 1 and 151 after Tasks 2 and 3; the `measure::` counts (15, 16, 17) are as planned. Cost if wrong:
   none.
3. Task 2's `ns(at - 3 µs)` case takes `at.checked_sub(..).expect(..)` instead of skipping when the subtraction
   fails, so the else branch is always asserted. Cost if wrong: a panic on a host up less than 3 µs.
4. Task 3: `measure.rs`'s module doc links `Probe::sample_while` as `crate::probe::Probe::sample_while`. `Probe` is
   no longer imported in the root, and the old link failed `cargo doc` with `-D warnings`. Cost if wrong: none.
5. The plan calls the 11 tests in `block/tests.rs` the ones that "drive one block (through `run`)". Three of them
   (`only_evictions_while_sampling_are_reported`, `samples_are_logged_in_the_monotonic_clock`,
   `cancel_before_launch_starts_nothing`) call `compare`. `a_timed_out_sample_is_logged_without_a_seen_time` tests
   only `SampleTimes`'s `Display`. The split follows the plan's list of names; nothing was moved again. Cost if
   wrong: four tests to move.
6. The final review's minors were taken in one commit: the long `//!` line was rewrapped, and `FakeRunning`'s fields
   and `EvictingSource::tick` lost a `pub(super)` that nothing outside `test_support.rs` used. Not taken, as the
   final review triaged them:
   - the error test pins `Display` only, as planned (the `#[source]` attributes moved verbatim);
   - no boundary case for `ns(instant == at)`: both branches return `self.ns` there;
   - no mutation test of the first branch's `saturating_add`: it differs from `+` only on `u64` overflow;
   - `use` order: `cargo fmt --check` is clean.
7. Task 4: `main` had not moved, so the rebase was a no-op. `scripts/check.sh` green (cargo tests Passed: 6210,
   Failed: 0, Ignored: 40; script tests Passed: 251, Failed: 0; `cargo deny` ok); lib Passed: 151, `measure::`
   Passed: 17; the untouched check printed nothing. File sizes: `measure.rs` 253, `block.rs` 186, `anchor.rs` 101,
   `error.rs` 86, `launch.rs` 52, `block/tests.rs` 342, `test_support.rs` 185, `tests.rs` 128.
8. Not measured: the owner's live check, `cargo test -p jetty-latency-probe --test live -- --ignored --nocapture`
   (Review Focus 5).
