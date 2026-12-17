# 0054. The file-size review threshold

- Status: Rejected (2026-12-13)
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
Standards §1.3: "A file over ~400 lines, or a function over ~60, gets reviewed for a split." The rule names no moment
at which the review happens, so a file that crossed the line long ago is neither split nor flagged. The architectural
review of 2026-12-09 counted 81 of 328 production source files over 400 lines, 21 over 800 and 10 over 1,000 (#192);
its command was not recorded. The restructuring plans since then split many files.

Measured at df77ddfb, production source being every tracked `.rs` file under `crates/`, `apps/` and `tools/` except
files under a `tests/` or `benches/` folder and files named `tests.rs` or `*tests.rs`:

```sh
git ls-files -- crates apps tools | grep -E '\.rs$' | grep -vE '(^|/)(tests|benches)/|tests\.rs$' \
  | xargs wc -l | grep -v ' total$' \
  | awk '{n++} $1>400{a++} $1>800{b++} $1>1000{c++} END{print "files", n, "over 400", a, "over 800", b, "over 1000", c}'
```

| Commit | Files | Over 400 | Over 800 | Over 1,000 |
|---|---|---|---|---|
| 7bce084 (the review's) | 379 | 95 | 26 | 12 |
| df77ddfb | 632 | 152 | 39 | 17 |

The same filter at 7bce084 lists 379 files, not 328, so the review's own filter differed; the rows above compare
like with like. The count of files grew by two thirds while the share over 400 lines fell from 25% to 24%.

The whole-file count includes in-file test modules. Counting only the lines above a file's inline
`#[cfg(test)] mod tests {` (the whole file where it has none) gives 88 over 400, 11 over 800 and 3 over 1,000:

```sh
git ls-files -- crates apps tools | grep -E '\.rs$' | grep -vE '(^|/)(tests|benches)/|tests\.rs$' \
  | xargs awk 'FNR==1{if(f)print n,f; f=FILENAME; n=0; d=0} !d && /^#\[cfg\(test\)\]$/{c=FNR; next} !d && c && FNR==c+1 && /^mod tests \{/{n=c-1; d=1} !d{n=FNR; c=0} END{print n,f}' \
  | awk '{n++} $1>400{a++} $1>800{b++} $1>1000{c++} END{print "files", n, "over 400", a, "over 800", b, "over 1000", c}'
```

The 17 files over 1,000 lines at df77ddfb: `crates/witty-render/src/grid.rs` (1778),
`crates/witty-core/src/lifecycle.rs` (1647), `crates/witty-ui/src/input_router.rs` (1543),
`crates/witty-context/src/host.rs` (1493), `crates/witty-ui/src/layering.rs` (1471, a test-only module),
`crates/witty-ui/src/app/raise.rs` (1450), `crates/witty-ui/src/select_mode.rs` (1441),
`crates/witty-server/src/session.rs` (1355), `crates/witty-ui/src/app.rs` (1306),
`tools/witty-latency-probe/src/measure.rs` (1202), `crates/witty-ui/src/app/keys.rs` (1181),
`crates/witty-tray/src/policy.rs` (1126), `crates/witty-render/src/atlas.rs` (1058), `crates/witty-ui/src/search.rs`
(1032), `crates/witty-server/src/router/panics.rs` (1027), `crates/witty-ui/src/app/test_support.rs` (1008, a
test-only module) and `crates/witty-agents/src/claude/monitor.rs` (1002).

## Decision
Proposed; §1.3 is unchanged until the owner accepts one of these.

1. **Keep ~400 as a trigger that binds only the change that crosses it.** The change that takes a file over ~400
   lines reviews it for a split, and its commit or review says what the review found. A file already over is not
   debt by itself.
2. **Raise it**, for example to ~800 lines.
3. **Add a ceiling** (for example 1,000 lines, by the whole-file command above) above which a file needs an open issue
   naming its split. One issue may name the splits of several files. The ceiling counts every file that command
   lists, test-only modules included (`crates/witty-ui/src/layering.rs`, `crates/witty-ui/src/app/test_support.rs`):
   a test module that large is split like code (§3). Exempting test-only modules would need a third filter, by
   reading each file's `#[cfg(test)]` declaration, and leaves 15 files over today.

**Recommendation: 1 and 3 together.** The trigger keeps the review cheap and at the moment it is useful: the session
that grows the file knows why it grew. The ceiling catches what the trigger lets through, with a fixed backlog: 17
files at df77ddfb, the two test-only modules included, each with an issue or a split. Raising the number alone
(option 2) still leaves 39 files over 800 and keeps the rule's problem: no change is ever the one that must act.

## Alternatives considered
- **Option 2 alone.** Fewer files over the line, but the rule still binds no one, so the count grows again.
- **Count only the code above inline tests.** It measures what a reader works in, but it needs the second command
  instead of `wc -l`, and §3 already moves large test modules into `tests.rs` files, which the first command skips.

## Consequences
- Accepted as recommended: §1.3 states the trigger and the ceiling and points here for the command, and an issue is
  opened for each file over the ceiling that no open issue names.
- Whichever option is taken, the function threshold (~60 lines) is unchanged.
