# Links Core Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** none. #254's form (a `[links] editor_in_tab` setting) is the owner's triage pick. Every other choice
below is the plan's, with its cost in the table.

**Goal:** A `[links] editor` template can't reach a shell through a wrapper (#410). The plain-text detector and the
resolver stop at their known edge cases, and the detector's speed is pinned by a work count, not a clock (#259). A
template for a terminal editor Jetty doesn't know can open in a tab (#254). The non-UI test gaps of #260 and the
non-UI structure items of #261 are closed.

**Architecture:**
- jetty-core: `runs_shell_command` looks for a shell anywhere in the command line, so no wrapper hides one.
  `looks_like_path` and `resolve_uri` tighten. `detect` runs through a metered twin, which the tests read.
  `host_is_remote` becomes one public function, which the server reuses.
- jetty-platform: `EditorSetting::TemplateInTab`. `from_template` refuses whatever `editor_template_is_valid`
  refuses, so the planner and the config share one rule.
- jetty-config: `LinksSettings::editor_in_tab: bool`, plus one additive catalogue entry (a Switch row in the
  settings dialog, rendered generically).
- jetty-ui: `editor_setting` (in `app/links.rs`) maps the two settings to the `EditorSetting`. This is the only
  production line this plan changes in links-window's files.
- jetty-vt, jetty-term, jetty-preview, jetty-pty, jetty-platform `unix/files.rs`: test splits, test fixes, one
  removed `debug_assert`.

**Tech Stack:** Rust 1.100, edition 2024. No new dependency.

**Spec:** the issues, paraphrased:
- #410: `env sh -c '…{file}…'`, `busybox sh -c`, `nice sh -c`, `setsid sh -c` pass `editor_template_is_valid`
  (`jetty-core/src/command_line.rs:72-101`), because only the program word is checked.
- #259: in `crates/jetty-core/src/links.rs`:
  - `looks_like_path` (`:284`) accepts `e.g`, `i.e` and `//`;
  - `C:\foo.rs` is a bare name and gets joined onto the folder;
  - a `file://` URL keeps `?query`/`#fragment` in its path (`resolve_uri`, `:351-366`);
  - `~user/x` resolves as relative;
  - `a_4096_byte_word_is_none_without_a_quadratic_scan` (`links/tests.rs:151`) asserts 50 ms. Wanted: a bound on
    work instead.
- #254: a template whose program `EDITORS` doesn't know always starts detached (`editors.rs:283-296`). Wanted: a way
  to force a tab, a settings doc entry, and a jetty-platform test.
- #260, the items this plan takes:
  - jetty-vt `distinct_links_are_collected` (`tests/sequences/osc.rs:463`): its bound comment is wrong in general,
    and it can't see the link table;
  - `line_text` (now `jetty-vt/src/query/line_text.rs`): no visit counter for the walk, and `row_window` with
    `max_rows == 0` is unchecked;
  - jetty-term: a detected link ending in a wide character at the last column (`query.rs:151`) is untested;
  - the profile-override half of the `TERM_PROGRAM` tests was never shown failing;
  - the planner's half of the empty-program-word pair;
  - `a_fifo_is_not_a_file`'s 100 ms bound (`jetty-preview/src/local/tests.rs:131-154`).
- #261, the items this plan takes:
  - split `jetty-vt/tests/sequences/osc.rs` (572 lines) and `jetty-vt/src/grid/link.rs` (450);
  - `TERM_PROGRAM_VERSION` (`jetty-pty/src/env.rs:132`);
  - one host check (`jetty_core::links` against `jetty-server/src/query/link.rs:173`);
  - `Style` `#[non_exhaustive]`;
  - `open_regular`'s `debug_assert` (now `jetty-platform/src/unix/files.rs:149-156`).

**Left to links-window** (its files):
- #260: the non-ASCII URL scheme test (`open.rs`), the `spawn_detached` half of the empty-program pair, the jetty-ui
  wrapped/off-screen waiting link, and bare `image/`.
- #261: the `links_tests.rs` (1554 lines) and `link_worker.rs` (498) splits, XDG dirs passed in, the
  `spawn_reaped` zombie, the default-app cache refresh, and `open.rs:46` (125 columns).

**Already done (close or trim at landing):**
- #260 ssh copy: `crates/jetty-server/tests/queries.rs:750-755` writes a `#!/bin/sh` script named `ssh`.
- #261 `router/queries.rs`: 137 lines; the lookup lives in `crates/jetty-server/src/query/link.rs`.
- #261 blank line: `links_editor_defaults_to_auto` sits at `crates/jetty-config/src/schema/links.rs:52`, with a
  blank line before it.
- #261 sizes: jetty-ui `links.rs` 303, `app/pointer.rs` 367, `app/links.rs` 330 lines (`wc -l`).
- #261 long lines: `awk 'length>120'` over `editors.rs` and `app/link_worker*.rs` prints nothing. Only `open.rs:46`
  remains, and that is links-window's.

**Binding:** `docs/engineering/standards.md` §1.2, §2, §3 (file size: a file over ~400 lines is split before it
grows); ADR-0036 (revised by Task 3).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #410: how wrappers are caught | Only the program word is checked against `SHELLS`. | A shell word anywhere, followed later by an option holding `c` or `C`, refuses the template. A word with whitespace is split and checked too, as is the value of an `--opt=value` word: this catches `env -S 'sh -c …'`. A trailing version (`zsh-5.9`, `bash5`) is stripped. `SHELLS` gains `ash hush yash oksh loksh posh rbash pwsh nu xonsh elvish`. No wrapper list, so `sudo`, `doas`, `flatpak-spawn` and `systemd-run` are caught too. | A wrapper list: open-ended, and each wrapper has its own option grammar (`ionice -c 3`, `timeout 5`). "Placeholder after `-c`": refuses `kate -l {line} -c {col} {file}`. Known false positive kept, fail closed: `tool --lang sh --color {file}`. |
| #410: other interpreters (`python -c`, `perl -e`, `node -e`) | Not checked. | Out of scope. The rule stays about shells, as documented. The closing task files an issue. | Mixing them in now widens the refusal with no design. |
| #254: what `editor_in_tab = true` does | No setting. | A template always runs in a tab, known GUI editors included. `false` keeps today's rule: the table decides, and an unknown program runs detached. It never moves a terminal editor out of a tab, and has no effect with `auto`. | Forcing only unknown programs: the switch would do nothing, silently, for `code -g …`. |
| #254: the dialog row | None. | One additive catalogue entry: `links.editor_in_tab`, a Switch on the Terminal page, right after `links.editor`. The dialog renders it generically, so no settings-dialog file changes. `every_documented_key_has_an_entry` requires the row once the doc names the key. | A filed follow-up: the key would go on the test's exclusion list, and the setting would be hidden from the dialog. |
| #254: the API | `EditorSetting::{Auto, Template(&str)}` | Add `EditorSetting::TemplateInTab(&str)`. | A `{ command, in_tab }` field: it rewrites every template test for no gain. |
| #254 / #260: what the planner refuses | `from_template` checks the placeholder and the shell, but not an empty program or a missing `{file}`. | `from_template` plans `Desktop` whenever `!editor_template_is_valid(template)`, so config and planner share one rule. | Two rules drift: an empty program word gets planned and is refused only at the spawn. |
| #259: `e.g`, `i.e` | Paths. | Not paths: `e.g`, `i.e`, `a.k.a`, `n.b`, `p.s`, case-insensitive. | A one-letter stem and extension rule: refuses `a.c` and `x.h`, real compiler output. |
| #259: `//`, `/.`, `/..` | Paths; `//` normalises to `/`, a folder that exists. | Not paths: an absolute path needs a character other than `/` and `.`, as a relative one already does. | `//` in a code comment underlines and opens `/`. |
| #259: `C:\foo.rs`, `C:/foo.rs` | Joined onto the folder. | Not links: a drive letter then `\` or `/` starts a Windows path, which means nothing resolved against a Unix folder. The Windows port (#21) revisits this. | A link to a file that can't exist. |
| #259: `~user/x` | Relative. | Not a link (a leading `~` not followed by `/`). Pure jetty-core can't look up another user's home. | A passwd lookup in the server for a rare form. Cost of this choice: a real folder named `~x` isn't linked when written relatively. |
| #259: `file://` query and fragment | Kept, then decoded. | `rest` is cut at the first `?` or `#` before the host and path are split and the path decoded, so `%23` stays a `#` in the name (RFC 3986). | A program that writes an unencoded `#` in a file name gets the prefix. RFC 8089 says to encode it. |
| #259: the speed bound | Wall clock: 50 ms and 100 ms. | `fn detect_metered(line, at, work: &mut usize)` behind `detect`. `work` adds one per loop step, and `len` for each slice a library search scans (`match_indices`, `matches().count()`, `rfind`). Tests assert `work <= 32 * line.len()`. | A `#[cfg(test)]` counter in the logic: against the standards. |
| #261 `TERM_PROGRAM_VERSION` | jetty-pty's crate version. | Kept. Every crate and app inherits the workspace version (`grep -L 'version.workspace = true' crates/*/Cargo.toml apps/*/Cargo.toml` prints nothing), so it is the app's version. `env.rs` says so in one doc line. | Threading it from `apps/server` through jetty-server, jetty-term and `PtySpawner`, which are other plans' files, for no visible change. |
| #261 `Style` `#[non_exhaustive]` | Not marked. | Not marked. jetty-vt's own integration tests build `Style { bg, ..Style::default() }` (`tests/ops/sgr.rs:12`, `erase.rs:45`), which `#[non_exhaustive]` forbids outside the crate. In-workspace, a new field already fails to compile where it matters. | Builders for a struct nothing outside the workspace uses. |
| #261 host check | Two copies. | `pub fn host_is_remote(host: &str, local_host: &str) -> bool` in `jetty_core::links`, used by `resolve_uri`. `query/link.rs` replaces its fn with `pub(crate) use jetty_core::host_is_remote;`, so `query.rs:23` and `router/queries.rs:19` keep compiling unchanged. | Editing `query.rs` and `router/queries.rs`, which other wave-2 plans own. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh links-core` (`~/Solutions/jetty-links-core`, branch
  `plan/links-core`), then `cd` there or use absolute paths. Never the EnterWorktree tool. Never commit on `main`.
- TDD. Show each new test failing once against the break its step names, then revert the break.
- The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0"). It takes up to an
  hour here. Between commits inside a task, the touched crates' `cargo test -p <crate>`, `cargo clippy -p <crate>
  --all-targets -- -D warnings`, `cargo fmt` and `cargo doc -p <crate> --no-deps` are enough. The full gate runs at
  each task's end and in `land.sh`.
- Conventional Commits scoped by crate (`jetty-core`, `jetty-config`, `jetty-platform`, `jetty-ui`, `jetty-vt`,
  `jetty-term`, `jetty-preview`, `jetty-pty`, `jetty-server`, `adr`, `docs`, `plans`). Stage by path. Each commit
  carries `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation. Nothing here runs on a PTY read loop or the
  render loop except `plan_open`, which stays allocation-light and pure.
- Shared files, edited additively:
  - `crates/jetty-core/src/lib.rs`: `host_is_remote` added to the `pub use links::{…}` list;
  - `crates/jetty-config/src/schema/catalogue.rs`: one `Entry` after `links.editor`;
  - `catalogue/tests.rs`: one assertion changed (the last Terminal entry);
  - `docs/user/settings.md`: the `[links]` section only;
  - `docs/adr/0036-links-window-asks-server.md`: one bullet, plus a `## Revisions` entry;
  - `crates/jetty-vt/tests/sequences/main.rs`: one `mod` line.
- links-window's files: in `crates/jetty-ui/src/app/links.rs`, only `editor_setting` and its one call. Plus one UI
  test, placed by Task 5's rule.
- **Untouched:** `git diff --stat main...HEAD -- crates/jetty-ui crates/jetty-platform/src/open.rs
  crates/jetty-platform/src/desktop crates/jetty-platform/src/desktop.rs crates/jetty-platform/src/x11
  crates/jetty-config/src/schema/profiles crates/jetty-config/src/schema/profiles.rs crates/jetty-config/src/schema/edit
  crates/jetty-config/src/schema/edit.rs crates/jetty-config/src/schema/settings crates/jetty-vt/src/query/search
  crates/jetty-vt/src/query/search.rs crates/jetty-term/src/query.rs crates/jetty-server/src/query.rs
  crates/jetty-server/src/router apps crates/jetty-protocol tools` names only `crates/jetty-ui/src/app/links.rs` and
  Task 5's test file, at every task.
- Keep a ledger of rulings (deviation, reason, cost if wrong). Write it into this file as "## Ledger of rulings" at
  the end.

## Review Focus

1. **Templates people really write still load.** Each of these is accepted: `nvim -c 'set ft=sh' {file}`,
   `bash {file}`, `env FOO=1 nvim {file}`, `kate -l {line} -c {col} {file}`, `code -g {file}:{line}:{col}`.
   Pinned in Task 1.
2. **A wrapper never hides a shell.** `sudo -u me bash -lc`, `env -S "sh -c '…'"`,
   `env --split-string="sh -c '…'"`, `/usr/bin/zsh-5.9 -c` are refused at load and planned as `Desktop`. Pinned in
   Tasks 1 and 3.
3. **An old config** without `editor_in_tab` loads unchanged. A bad `editor` next to `editor_in_tab = true` drops
   the whole `[links]` table, as any bad key does (`parse.rs:400-403`: one top-level key at a time). Pinned in
   Task 4.
4. **`editor_in_tab` only forces.** A known terminal editor stays in a tab when it is `false`. With `auto` the switch
   changes nothing. Pinned in Task 3.
5. **Linear detection on hostile lines.** `"a" + ")" * 4096` today trims one `)` per pass, and each pass runs
   `paren_suffix`'s `rfind` over the whole token, so it is quadratic. Task 2's meter must catch this case, and the
   trim becomes linear.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record the counts in the ledger.
- [ ] `git log --oneline f40bc55b..main -- crates/jetty-core/src/links.rs crates/jetty-core/src/links
      crates/jetty-core/src/command_line.rs crates/jetty-platform/src/editors.rs crates/jetty-platform/src/editors
      crates/jetty-config/src/schema/links.rs crates/jetty-config/src/schema/catalogue.rs docs/user/settings.md
      crates/jetty-ui/src/app/links.rs crates/jetty-ui/src/app/links_tests.rs crates/jetty-vt/tests/sequences
      crates/jetty-vt/src/grid/link.rs crates/jetty-vt/src/query crates/jetty-server/src/query/link.rs
      docs/adr/0036-links-window-asks-server.md`. Read each diff, and note whether links-window or settings-dialog
      has landed.
- [ ] Re-locate with `grep -n`: `fn runs_shell_command`, `fn editor_template_is_valid`, `fn looks_like_path`,
      `fn resolve_uri`, `fn detect_path`, `fn paren_suffix`, `fn from_template`, `fn editor_setting`,
      `fn host_is_remote`, `fn logical_within`, `fn row_window`, `fn is_wide_head`, `debug_assert` in
      `jetty-platform/src/unix/files.rs`, `fn facts_within_100ms`, and
      `git grep -n 'fn ctrl_click_on_a_gui_editor_or_no_editor_goes_through_the_worker' crates/jetty-ui`. Run
      `wc -l` on every test file a task adds to. Record all of it in the ledger.

## Task 1: A shell is refused wherever it stands in a template (jetty-core, jetty-config, #410)

- **Files:** `crates/jetty-core/src/command_line.rs` (in-file tests; 221 lines, so they stay),
  `crates/jetty-config/src/schema/links.rs` (tests), `docs/user/settings.md` (the #410 sentence).
- **Interfaces:** `runs_shell_command(words: &[String]) -> bool` keeps its signature. The new rule:
  - flatten `words`: each word, plus the value after the first `=` of a word starting with `-`, plus each of those
    split again by `split` when it holds whitespace, recursively, depth ≤ 4;
  - a word whose file name, with trailing `[0-9.-]` stripped, is in `SHELLS`, followed later in the flat list by a
    word starting with `-` that holds `c` or `C`, makes it `true`.

  The doc comment names the wrappers it was written against, and the false positive kept.
- **Tests (`a_shell_running_a_command_string_is_no_template`, extended):**
  - Refused:
    - `env sh -c 'nvim {file}'`, `env FOO=1 bash -lc 'x {file}'`, `/usr/bin/env -i sh -c 'x {file}'`;
    - `busybox sh -c 'x {file}'`, `busybox ash -c 'x {file}'`;
    - `nice -n 5 sh -c 'x {file}'`, `nohup sh -c 'x {file}'`, `setsid -f sh -c 'x {file}'`;
    - `stdbuf -oL sh -c 'x {file}'`, `timeout 5 sh -c 'x {file}'`;
    - `sudo -u me bash -c 'x {file}'`, `flatpak-spawn --host sh -c 'x {file}'`;
    - `env -S "sh -c 'x {file}'"`, `env --split-string="sh -c 'x {file}'"`;
    - `/usr/bin/zsh-5.9 -c 'x {file}'`, `pwsh -Command 'x {file}'`, `nu -c 'x {file}'`;
    - the false positive: `tool --lang sh --color {file}`.
  - Accepted: the Review Focus 1 list, plus `bash-language-server {file}` and `nvim -c 'set ft=rust' {file}`.
  - Break: scan only `words[0]`, as today. Every wrapper case fails.
  - `invalid_links_editor_values_are_rejected` (jetty-config) gains `env sh -c 'nvim {file}'` and
    `busybox sh -c 'x {file}'`.
- [ ] Red, implement, break. In `settings.md`, replace "a shell reached through a wrapper (…) isn't caught yet
      (#410)" with the rule as built. Run the crate checks, then `scripts/check.sh`. Commits:
      - `fix(jetty-core): a template's shell is refused behind any wrapper` (`Refs #410`);
      - `test(jetty-config): wrapped shells are refused at load` (`Refs #410`).

## Task 2: Detector and resolver edges, a work bound, one host check (jetty-core, jetty-server, #259, #261)

- **Files:**
  - `crates/jetty-core/src/links.rs`;
  - `links/tests.rs`: first move `fn r` through the end (the resolve tests) to `links/tests/resolve.rs`, with
    `mod resolve;`. Pure move, equal test counts;
  - `crates/jetty-core/src/lib.rs`;
  - `crates/jetty-server/src/query/link.rs` (the fn becomes a `use`; its test `only_another_machine_is_remote` moves
    to `links/tests/resolve.rs`).
- **Interfaces:**
  - `pub fn host_is_remote(host: &str, local_host: &str) -> bool` (re-exported from `lib.rs`).
  - `fn detect_metered(line: &str, at: usize, work: &mut usize) -> Option<Detected>`: private; `detect` calls it with
    a local.
- **Tests (detection, `links/tests.rs`):**
  - `abbreviations_are_not_paths`: `e.g`, `i.e.`, `E.g`, `a.k.a`, `n.b`, `p.s` → `None`. `a.c:3:1` and `x.h` are
    still paths.
  - `slashes_and_dots_alone_are_not_paths`: `//`, `///`, `/.`, `/..`, `//.` → `None`. `/a` and `//srv/x` are still
    paths.
  - `windows_paths_are_not_links`: `C:\foo.rs`, `C:/foo.rs`, `c:\x` → `None`; so does `C:\foo.rs:3` once its
    suffix is split off. `a:b/c.rs` (no slash right after the colon) is still a path.
  - `a_tilde_user_path_is_not_a_link`: `~user/x` → `None`; `~/x` is unchanged.
  - `detection_work_is_linear` replaces both wall-clock tests and the `Instant` import. For every case and each
    `at` in `[0, len/2, len-1]`: `work <= 32 * len`. Cases:
    - `"a" * 4096`, `"(" * 4096`, `"a" + ")" * 4096`;
    - the three URL tokens of `adversarial_url_tokens_stay_fast`;
    - `"src/a.rs:" + "1:" * 2000`.

    If an honestly counted linear path exceeds 32 × len, raise the constant with a ruling, never above 64.
  - Red on today's code: `"a" + ")" * 4096` fails, because the trim runs `paren_suffix` (an `rfind` over the token)
    once per `)`. Make the trim linear: the last `(` before `end` only moves left, so find it once and keep it.
    Break: put the per-pass `rfind` back, and the case fails again.
- **Tests (resolve, `links/tests/resolve.rs`):**
  - `a_file_url_drops_its_query_and_fragment`:
    - `file:///a/b.rs#L3` → `/a/b.rs`;
    - `file:///a/b.rs?x=1#y` → `/a/b.rs`;
    - `file:///a/b%23c.rs` → `/a/b#c.rs`;
    - `file://localhost?x` → `None`;
    - `file://elsewhere#/x` → `Refused(RemoteHost("elsewhere"))`.
  - `only_another_machine_is_remote` (moved): its asserts unchanged, now against `jetty_core::host_is_remote`.
  - Break: decode before cutting at `?`/`#`, and the `%23` case fails.
- [ ] Move the tests and compare counts. Red, implement, breaks. Run `cargo test -p jetty-core` and
      `-p jetty-server`, then `scripts/check.sh`. Commits:
      - `refactor(jetty-core): resolve tests load from their own file` (`Refs #259`);
      - `fix(jetty-core): abbreviations, bare slashes, Windows and ~user paths are not links` (`Refs #259`);
      - `fix(jetty-core): a file URL's query and fragment leave its path` (`Refs #259`);
      - `test(jetty-core): detection is bounded by counted work, not the clock` (`Refs #259`);
      - `refactor(jetty-server): the host check is jetty-core's` (`Refs #261`).

## Task 3: The planner shares the config's rule and can force a tab (jetty-platform, #254, #260)

- **Files:**
  - `crates/jetty-platform/src/editors.rs`;
  - `editors/tests.rs` (381 lines): first move the template tests (`template_substitutes` through
    `a_template_never_fills_its_program_word`) to `editors/tests/template.rs`, with `mod template;`. Pure move,
    equal counts.
- **Interfaces:**
  - `EditorSetting::TemplateInTab(&'a str)`: as `Template`, but a usable template plans `InTab` with the display
    name the table gives, else the program's file name.
  - `from_template(template, in_tab: bool, …)`: the first line becomes
    `if !editor_template_is_valid(template) { return OpenPlan::Desktop }`. The separate placeholder and shell
    checks go.
  - The `plan_open` doc names both variants.
- **Tests (`editors/tests/template.rs`):**
  - `a_template_forced_into_a_tab_runs_there`:
    - `TemplateInTab("myed +{line} {file}")` → `InTab { argv: [myed, +8, /f], name: "myed" }`;
    - `TemplateInTab("code -g {file}:{line}:{col}")` → `InTab`, name `VS Code`;
    - `Template("nvim +{line} {file}")` → `InTab`: the switch never takes a tab away.
  - `an_invalid_template_is_desktop_in_either_form`: for both variants, `'' {file}`, `vim`, `sh -c 'x {file}'`,
    `env sh -c 'x {file}'` and `{file} x` → `Desktop`.
  - Break: `TemplateInTab` mapped to `Template`. Then the old checks restored in place of the validity call: the
    `''` and `vim` cases fail.
- [ ] Move, red, implement, breaks, `cargo test -p jetty-platform`, `scripts/check.sh`. Commits:
      - `refactor(jetty-platform): template tests load from their own file` (`Refs #254`);
      - `feat(jetty-platform): a template can be forced into a tab; the planner refuses what the config refuses`
        (`Refs #254 #260`).

## Task 4: The `editor_in_tab` setting, its row and its docs (jetty-config, docs, #254)

- **Files:** `crates/jetty-config/src/schema/links.rs`, `schema/catalogue.rs`, `schema/catalogue/tests.rs` (one
  assertion), `docs/user/settings.md`, `docs/user/links.md` (only if `grep -n -i 'gui\|detached' docs/user/links.md`
  finds a sentence this makes false), `docs/adr/0036-links-window-asks-server.md`.
- **Interfaces:**
  - `LinksSettings::editor_in_tab: bool`, default `false`, with rustdoc.
  - Catalogue entry, right after `links.editor`:
    - key `links.editor_in_tab`, `Category::Terminal`, `Kind::Switch`, `Applies::Now`, `previews: false`;
    - label "Editor runs in a tab";
    - hint "For a template whose terminal editor Jetty doesn't know; not used with Automatic".
- **Tests:**
  - `schema/links.rs`:
    - `links_editor_in_tab_defaults_to_false_and_loads`: default `false`; `[links]\neditor_in_tab = true` → `true`;
      a file with no `[links]` → `false`.
    - `a_bad_editor_drops_the_whole_links_table`: `editor = 'sh -c x'` with `editor_in_tab = true` → one
      `links.editor` error, and `s.links == LinksSettings::default()`.
    - `editor_in_tab = "yes"` → one error, default kept.
    - `the_editor_in_tab_entry_follows_the_editor`: the entry's kind, category and applies, and
      `index_of("links.editor_in_tab") == index_of("links.editor") + 1`.
  - `catalogue/tests.rs` `the_list_and_template_entries`: the last Terminal entry is now `links.editor_in_tab`.
  - The generic catalogue tests cover the rest: `defaults_match_settings_default`, `write_then_read_round_trips`,
    `every_documented_key_has_an_entry`, `doc_values_by_form`. Show `every_documented_key_has_an_entry` failing
    with the entry in place and no doc row yet.
- [ ] `settings.md` `[links]`:
      - add the row `` | `editor_in_tab` | `false` | `true` or `false`; with a template, `true` runs it in a new tab
        even when Jetty doesn't know its program as a terminal editor; no effect with `auto`; applies at once | ``;
      - replace "(#254 tracks forcing a tab)" with a pointer to the row;
      - name the dialog row ("Editor runs in a tab", on the Terminal page).
- [ ] ADR-0036, per `docs/rules/process/docs-and-rules.md`. The `plan_open` bullet now reads:
      - a template runs in a tab when the table knows its program as a terminal editor, or when `editor_in_tab` is
        set;
      - a shell running a command string is refused wherever it stands in the template.

      Add `; revised 2026-12-14 (#254, #410)` to the status line, and a `## Revisions` entry quoting the replaced
      sentence.
- [ ] Red, implement, `cargo test -p jetty-config`, `scripts/check.sh`. Commits:
      - `feat(jetty-config): [links] editor_in_tab, with its settings row` (`Refs #254`);
      - `docs(adr): ADR-0036 names editor_in_tab and the wrapped-shell rule` (`Refs #254 #410`).

## Task 5: The window honours `editor_in_tab` (jetty-ui, #254)

- **Files:** `crates/jetty-ui/src/app/links.rs`: `editor_setting` and its call in `text_plan` only. The test goes
  beside `ctrl_click_on_a_gui_editor_or_no_editor_goes_through_the_worker` (Task 0 located it):
  - if that file stays under ~400 lines with the test added, the test goes in that file;
  - otherwise it goes in a child module file, `<that file's stem>/editor_in_tab.rs`, with one `mod editor_in_tab;`
    line, using the parent's helpers through `super::`.
- **Interfaces:** `fn editor_setting(links: &LinksSettings) -> EditorSetting<'_>`: `"auto"` → `Auto` whatever the
  switch; else `TemplateInTab` when `editor_in_tab`, else `Template`.
- **Tests:** `ctrl_click_on_an_editor_forced_into_a_tab_launches_it`. State from
  `ctrl_click_on_a_gui_editor_or_no_editor_goes_through_the_worker`: `app_with` a text file `/r/a.rs`, `hovering`,
  `ctrl_click`.
  - `editor = "myed +{line} {file}"`, `editor_in_tab = true` → `launches(..) == [(launch_of(["myed", "+3",
    "/r/a.rs"]), LaunchPlace::NewTab)]` and `opened(&desktop) == []`.
  - Adversarial:
    - the same template with `false` → `DesktopCall::Spawn` of that argv, and no launch;
    - `auto` with `true`, no `$VISUAL`/`$EDITOR` and an unknown desktop text app → `DesktopCall::Path`, as today.
  - Break: `editor_setting` ignores the switch.
- [ ] Red, implement, break, `cargo test -p jetty-ui --lib links`, the untouched check, `scripts/check.sh`. Commit
      `feat(jetty-ui): Ctrl+click honours [links] editor_in_tab` (`Refs #254`).

## Task 6: jetty-vt link tests split, the link table seen, the line walk counted (jetty-vt, #260, #261)

- **Files:**
  - `crates/jetty-vt/tests/sequences/osc.rs`: move `fn link` through the end (the OSC 8 tests and their helpers)
    to `tests/sequences/hyperlinks.rs`; `main.rs` gets `mod hyperlinks;`;
  - `crates/jetty-vt/src/grid/link.rs`: its in-file tests move to `grid/link/tests.rs`;
  - `src/terminal/tests.rs`, `src/grid/style.rs` (`COLLECT_FLOOR` becomes `pub(crate)`);
  - `src/query/lines.rs`, `src/query/line_text.rs`.
- **Requirements:**
  - The two moves are pure: names and assertions unchanged, equal counts
    (`cargo test -p jetty-vt --test sequences`, `--lib grid::link`).
  - `distinct_links_are_collected` moves out of `hyperlinks.rs` into `src/terminal/tests.rs`, and its comment is
    rewritten. The styles table holds at most `max(COLLECT_FLOOR, 2 × live) + 1` with
    `live ≤ cells + 8 + 1`. The link table collects when its bytes pass `max(4 MiB, 2 × held)`.
  - It then asserts:
    - `t.styles().len()` within that bound;
    - `t.state.links.len() < 100_000` (it collected on its own);
    - after `ops::sgr::collect(&mut t.state)`, `t.state.links.len() <= SCROLLBACK + ROWS + 8`;
    - the oldest-row and newest-row URI checks it has today.
  - `fn wrap_walk(row: i64, top: i64, bottom: i64, wraps: impl FnMut(i64) -> bool) -> RangeInclusive<i64>` in
    `lines.rs` holds `logical_within`'s two loops, and `logical_within` calls it.
- **Tests:**
  - `lines.rs`: `the_wrap_walk_visits_at_most_its_reach`. The closure says every row of `-1_000_000..=1_000_000`
    wraps, and counts its calls. `wrap_walk(0, -16, 16, closure)` → `-16..=16`, with ≤ 34 calls. Break: ignore
    `top`/`bottom`, and it walks two million rows.
  - `line_text.rs` (in-file tests): `row_window_of_zero_rows_is_the_row`: `row_window(0, 99, 50, 0) == (50, 50)`,
    `row_window(0, 99, 0, 0) == (0, 0)`, `row_window(5, 5, 5, 0) == (5, 5)`. Break: drop `.max(1)`.
  - Break for the moved collection test: `ops::sgr::collect_if_due` never collects links (`Links::wants_collect`
    returns `false`). The `< 100_000` assertion fails.
- [ ] Moves, then red, implement, breaks. Run `cargo test -p jetty-vt`, then `scripts/check.sh`. Commits:
      - `refactor(jetty-vt): OSC 8 tests and the link table's tests load from their own files` (`Refs #261`);
      - `test(jetty-vt): the link table is seen to shrink; the line walk is counted` (`Refs #260`).

## Task 7: Small test gaps across crates (jetty-term, jetty-preview, jetty-pty, jetty-platform, #260, #261)

One commit per crate.
- **jetty-term** (`src/tests/links.rs`): `a_link_never_extends_past_the_last_column`.
  - Autowrap off (`\x1b[?7l`). Print a URL that ends in the last column, then a wide character. The wide character
    is dropped, and the hit's range ends at `(0, cols - 1)`.
  - With autowrap on, the same input wraps the wide character to row 1, and the link's last range ends on its
    spacer at `(1, 1)`.
  - Break: `is_wide_head` returns `true` for every cell. The end moves to `cols`.
  - Commit `test(jetty-term): a link's end stays in its row at the last column` (`Refs #260`).
- **jetty-preview** (`src/local/tests.rs`): rename `facts_within_100ms` to `facts_or_stuck`, with a 10 s bound
  (`const STUCK: Duration`). A blocking open never returns, so the bound still catches it. Break: drop `NONBLOCK`
  from `open_regular`'s flags locally; the FIFO test fails at 10 s. Revert. Commit
  `test(jetty-preview): the FIFO test's bound catches a hang, not a slow machine` (`Refs #260`).
- **jetty-pty:**
  - Show `the_spec_cannot_override_term_or_term_program` and `the_child_sees_term_program_jetty` failing once,
    with `child_env` applying `spec_env` after the fixed four. Revert, and record both failures in the ledger.
  - Add the one-line doc on `TERM_PROGRAM_VERSION` from the decision table.
  - Commit `docs(jetty-pty): TERM_PROGRAM_VERSION is the workspace's version` (`Refs #260 #261`).
- **jetty-platform** (`src/unix/files.rs`): delete `open_regular`'s `debug_assert!` and nothing else.
  `open_regular_takes_files_and_refuses_fifos_devices_and_folders` still passes. Commit
  `refactor(jetty-platform): open_regular drops a debug_assert that only lists file types` (`Refs #261`).
- [ ] `scripts/check.sh` with counts.

## Task 8: Close the plan

- [ ] **Follow-ups.** Do the ones under half a day that need no owner ruling and stay in this plan's files, for
      example a review finding in `links.rs` or `editors.rs`. File the rest, and record the numbers in the ledger:
      1. "A `[links] editor` template can pass `{file}` into an interpreter's code string (`python -c`,
         `perl -e`, `node -e`)", with Task 1's rule as the model.
      2. A comment on #21: drive-letter paths are not links until the Windows port resolves them.
      3. Any links-window item of #260/#261 still open when this plan lands: comment on its issue, no new issue.
- [ ] Rebase: `git -c rerere.enabled=false rebase main`. Then `git log --oneline <old-base>..main --` over the
      Task 0 path list. Re-read each change against this plan, especially:
      - links-window's split of `links_tests.rs` (re-home Task 5's test beside its sibling);
      - settings-dialog's edits to `catalogue.rs` and `settings.md` (keep both entries and both texts).

      Rebuild. Run `scripts/check.sh` with every count, and the untouched check.
- [ ] Write "## Ledger of rulings" into this file: the base sha, Task 0's counts and locations, each ruling, and the
      failures shown. Commit `docs(plans): the links core plan's ledger of rulings` (`Refs #259`).
- [ ] Land: `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] Issues, each comment carrying the sha:
      - close #410, #259 and #254 with `gh issue close N --comment "Landed in <sha>: <one line>"`;
      - comment on #260 and #261: what landed here, what "Already done" found, what is links-window's. Close either
        one once nothing is left.
- [ ] Retire this plan per `docs/rules/process/specs-and-plans.md`, walking it section by section:
      - what shipped lives in ADR-0036, `settings.md` and the module docs;
      - each open item goes to its issue;
      - `git grep -n 2026-12-14-links-core`, and de-link each hit;
      - delete the file. Commit `docs(plans): retire the links core plan`, naming the sha that holds it, and land it
        with `scripts/land.sh`.
- [ ] Remove the worktree and the `plan/links-core` branch. Report the ledger, the counts and the issues filed.

## Ledger of rulings

- **Base:** 8bd794d2; rebased onto 9b41d819 before landing (no `main` change touched this plan's paths).
- **Task 0:** gate green at base: Passed: 6350, Failed: 0, Ignored: 40; script tests Passed: 299, Failed: 0.
  links-window and settings-dialog had not landed. Every location the plan names was where it said (sizes:
  `links.rs` 419, `editors/tests.rs` 381, `links_tests.rs` 1554, `osc.rs` 572, `grid/link.rs` 450 lines).
- **Rulings:**
  - R1: the resolver (`resolve`, `resolve_uri`, `percent_decode`, `normalise`, `host_is_remote`) moved to
    `links/resolve.rs` first, a pure move: `links.rs` was already 419 lines. Its tests are that module's own
    (`links/resolve/tests.rs`), not `links/tests/resolve.rs`. Cost if wrong: one refactor commit.
  - R2/R4: `links_tests.rs` gets the `mod editor_in_tab;` line and one `//!` line naming the child
    (`layering::module_docs` requires it); the untouched check names that file. Cost: two lines for links-window to
    rebase over.
  - R3: Task 6's break (`Links::wants_collect` → `false`) cannot fail: the styles trigger collects links too. The
    break shown instead: `collect_styles` skips `links.collect`. Cost: none.
  - R5: the styles bound is style.rs's full rule, `max(FLOOR, 2 × live, live + walked / 8) + 1`; the plan's formula
    lacked the walked term. That bound exceeds 100 000, so `held < 100_000` stays beside it. Cost: none.
  - R6: the NONBLOCK break is caught by `a_missing_file_a_folder_or_a_fifo_has_no_head` (its own 100 ms bound), not
    `a_fifo_is_not_a_file` (it stats before opening); both now use the 10 s `STUCK`. Cost: none.
  - R7: the `TERM_PROGRAM_VERSION` note is a `//` comment: `///` on an array element warns. Cost: none.
  - R8: the final review found `env -S'sh -c …'` (attached value), `env -S '${SHELL} -c …'` and `env -S 'sh\_-c\_…'`
    still accepted and the depth limit fail-open. Fixed here, fail-closed, inside the owner's shell rule. Cost if
    wrong: odd templates refused.
  - R9: the two host checks disagreed on case (`file://BOX/x` on machine `box`; filed as #628). `host_is_remote`
    compares without case and `jetty_term::is_local_host` delegates to it. Cost if wrong: a one-line revert.
  - R10: programs that parse their argument as code (`python -c`, `su -c`, `tmux`, `nvim -c 'e {file}'`) are not
    caught; the rule stays about shells. Filed as #629 with a generic rule to rule on; `settings.md` warns.
  - R11: left as is: a duplicate push in `flatten` (harmless), `links.rs` at 401 lines (down from 419), the
    `nvim -c 'setf sh'` false positive (fail-closed, on #629), the pill cache key ignoring `editor_in_tab` (same
    name either way), a `docs/user/links.md` sentence on `~user` and drive letters (links-window's file; nothing
    false).
  - R12: the fix wave added two fail-closed guards: unbalanced quotes fall back to a whitespace split (GNU `env -S`
    runs such a line), and flattening has a 64 KiB budget. Cost if wrong: odd templates refused.
  - R13: a shell word starting with `$` counts as a shell, which refuses `nvim -c 'cd $HOME' -c e {file}`; only
    `${` is expanded by `env -S`, so `${` alone would do. Kept fail-closed; on #629 for the owner.
- **Failures shown:** every new test failed once against its named break. Task 1: the wrapper cases with only
  `words[0]` scanned. Task 2: `"a" + ")" * 4096` cost 8 415 259 work for 4 097 bytes before the linear trim (max
  after: 13.26 per byte); the per-pass `rfind` restored fails again; decode-before-cut fails `%23`. Task 3: both
  breaks (the `''` case). Task 4: `every_documented_key_has_an_entry` with the entry and no doc row. Task 5:
  `editor_setting` ignoring the switch. Task 6: `wrap_walk` ignoring its bounds; `row_window` without `.max(1)` gave
  `(50, 49)`; R3's break (`100000 links held`). Task 7: jetty-term end offset 20 vs 19; the FIFO head test hung to
  10 s; jetty-pty `the_spec_cannot_override_term_or_term_program` (left `Some("vt100")`, right
  `Some("xterm-256color")`) and `the_child_sees_term_program_jetty` ("timed out waiting for the variables"). Fix
  wave: each `env -S` form, the depth case and `("BOX", "box")`.
- **Gates:** each task's `scripts/check.sh` was green; the last before rebase (91591f36): Passed: 6365, Failed: 0;
  script tests Passed: 299, Failed: 0. One run hit a jetty-dbus flake under load (#630); its rerun passed.
- **Filed:** #628 (fixed here), #629, #630.
