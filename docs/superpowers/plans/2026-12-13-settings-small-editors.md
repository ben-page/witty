# Settings Small Editors Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The settings dialog edits `font.fallbacks` (Fallback fonts), `shell` (Shell) and `links.editor` (Open files
in). Their foot notes go. `jetty-config` gains the command split/join pair that the Profiles editor (plan 5) will use.

**Architecture:**
- **Lists become catalogue entries.** `SettingValue` gains `List(Vec<String>)`. `Kind` gains `FontList`, `Command`
  and `EditorTemplate`. The three keys become `Entry`s, so the draft, the search, the dots, Save, rebase and
  `without_save` handle them with no new path. `edit_text` learns that a top-level string array (`shell = [...]`) is
  one setting. `Entry::check` runs the loader on one value, so the dialog shows the loader's own message.
- **Typed text is kept apart from the draft.** A new pure model, `settings_dialog::field_text`, holds a field's text
  and its problem. Only text that parses and passes `Entry::check` reaches the draft. While any field has a problem,
  Save is disabled. Showing a value never rewrites what the user is typing, so nothing reflows under the caret.
- **Reusable pieces for plans 4 and 5**: `ListOp` (pure list moves), `list_rows` (an ordered list's rows with
  ↑ ↓ ×), `text_field` plus `field_message` (a validated one-line field and its fixed-height message area), and
  `split_command`/`join_command`. "For plans 4 and 5" below names them.

**Tech Stack:** Rust 2024 (toolchain pinned in `rust-toolchain.toml`); egui/eframe as pinned in `Cargo.lock`;
`toml_edit`; `thiserror`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-13-tabs-menus-and-full-settings-design.md`, item 5, "Small editors" only:
the Fallback fonts, Shell and Open files in rows, and the command split/join. The Menu shortcut keys row is plan 4.
Mockup: the brainstorm companion's `small-editors` (row copy is quoted in Global Constraints). Closes #253 (the spec
puts the row on the Terminal page, not in the Links category that #253 suggests; the spec wins).

**Runs after:** nothing. It may run beside plan 2 (tab bar and menu bar), which also adds catalogue entries and rows
to `docs/user/settings.md`. Task 1 and the closing task look for that overlap.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| The split grammar | `jetty_core::command_line::split` (`split_command_line`) already splits `links.editor` templates, in the loader and in `jetty-platform/src/editors.rs`. It is POSIX-style: inside double quotes, a backslash escapes only `"` `\` `$` `` ` ``. | `split_command` wraps it, so a command field and an editor template split the same way. Only `join_command` is new code. | A second splitter in `jetty-config` makes two grammars, and they would drift apart. |
| The split error | `split` returns `None` for an unclosed quote and for a trailing backslash alike. | `CommandSplitError::Unterminated`, one variant, `#[non_exhaustive]`: "An unclosed quote, or a backslash at the end". | To name which case it is, `jetty-core`'s `split` would have to return a `Result`, which changes its `jetty-platform` callers. |
| How `join_command` quotes | none | A word is quoted only when it is empty or holds whitespace (`char::is_whitespace`), `'`, `"` or `\`. With no `'` in it, it goes in single quotes. Otherwise it goes in double quotes, with `"` and `\` escaped. `$`, `~` and globs stay bare, because nothing expands them. | Always quoting is safe but noisy. Quoting `$` suggests the shell expands it, and it does not. |
| How lists are held | Lists have no `Kind`. The catalogue header and standards §4 say they get no entry. | `SettingValue::List(Vec<String>)`. `Kind::FontList { max }`, `Kind::Command { max_args, max_bytes }` and `Kind::EditorTemplate` (a `Str`). An empty list, `""` or `"auto"` removes the key. | Rows drawn by the page itself, outside the catalogue: search, dots, rebase and the doc ties would each need a second path. |
| A top-level array in `edit_text` | `apply` refuses any top-level array or table (`edit.rs`, "is a table or a list"). | A top-level inline array of strings (empty included) is one setting: it can be set or removed. Tables, inline tables and arrays of tables are still refused. | A special case for the `shell` key only: the next top-level list would hit the same refusal. |
| What the field holds while typing | `Kind::Text` rebuilds its text from the draft every frame. | `FieldText` keeps the typed text. Its value reaches the draft only when it parses and passes `Entry::check`. A text with a problem is kept even when the value changes underneath it (a reload). A valid text follows the value. | Rebuilding from the draft re-quotes `zsh "a b"` to `zsh 'a b'` while the user types, and drops an unfinished `'`. |
| The message under a field | none | Under each Shell and Open files in row, a message area two `SMALL_PT` lines high is always reserved. It is empty while the text is valid. A longer message is cut with "…" and shown whole on hover. | Show it only while invalid: the rows below move on a key press, which the owner's rule forbids. An overlay hides the row below. |
| Save while a text is invalid | none | Save is disabled, with the hover text `"<label> has an error: fix it to save"`. `save_settings` also refuses. | Save the last valid value: the user sees one text and the file gets another. |
| The fonts "+ Add font" offers | The Font row offers monospace families. The Emoji font row offers all families. | All families (`FontFamilies::all`), minus the names already listed and any name over `MAX_FONT_FALLBACK_BYTES`. Picking a font appends it. | Monospace only: CJK and symbol fonts, the usual fallbacks, are not monospace. |
| The Shell placeholder | none | `"Your login shell (<path>)"` with the user database's shell, else `"Your login shell"`. The composition root reads it once (`jetty_platform::login_shell()`), as it reads `home`. | A lookup in the UI is file or NSS I/O on the UI thread (standards §1.1). Without the path, the placeholder does not name the shell. |
| Where the rows go | none | Fallback fonts comes after Emoji font. Shell comes after Default profile. Open files in is last on Terminal. | Any order works. These keep each row beside the rows on the same subject. |
| The Open files in text | none | Leading and trailing whitespace is trimmed. Blank or `auto` means automatic, which removes the key (the loader refuses `""`). | Write `"auto"`: the file gets a line nobody asked for. |
| Comments inside a multi-line list | none | A list the dialog changes is rewritten on one line. Its trailing comment stays. Comments inside the brackets are lost, and `docs/user/settings.md` says so. | Element-wise edits keep the comments, at the cost of a diff algorithm for one list. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh settings-small-editors`. Never commit on `main`. Never base
  the work on an unlanded branch.
- TDD: show each new test failing once before you trust it. The gate is `scripts/check.sh`. Report counts
  ("Passed: N, Failed: 0"), never "tests pass". If the keeper tests fail on a missing `target/debug/jetty-keeper.d`,
  run `cargo build -p jetty-keeper-app` once and re-run.
- Use Conventional Commits scoped by crate (`feat(jetty-config): …`, `feat(jetty-ui): …`). Stage by path. Task 6's
  commit says `Fixes #253`.
- Keep a ledger of rulings: each deviation, the reason, and the cost if wrong. The closing task writes it into this
  file before retiring it.
- `jetty-config` has no GUI. `jetty-core` is untouched. The UI does no file or process I/O on the UI thread
  (standards §1.1). A parse or `Entry::check` runs only when a field's text changes, never every frame.
- **Nothing moves on a key press.** Disabled buttons are drawn, not hidden, and the message area is reserved.
- UI taste: roomy rows, bordered controls, quiet fills, no lines between areas. Errors use the dialog banner's colours
  (`prompt.rs` `ERROR_ON_DARK` / `ERROR_ON_LIGHT`; widen to `pub(super)`).
- Copy (the mockup's, as the spec approved it):
  - Fallback fonts: label `"Fallback fonts"`, hint `"Tried in order for characters the font lacks"`, add control
    `"+ Add font"`, the cap's hover text `"At most 16 fonts"` (formatted from `MAX_FONT_FALLBACKS`).
  - Shell: label `"Shell"`, hint `"Program and arguments; blank uses your login shell"`, placeholder as decided above.
  - Open files in: label `"Open files in"`, hint `"Ctrl+click on a file path; use {file}, {line} and {col}"`,
    placeholder `"Automatic"`.
- Vocabulary (ADR-0006): window, workspace, tab, terminal, session.

## Review Focus

1. **Showing a value must not edit it.** Take a file with `shell = ["/opt/my tools/sh", "it's", ""]`, an explicit
   `editor = "auto"`, and a fallback that is not installed. Clicking into each field and out again leaves the draft
   clean, and Save writes nothing. *Task 6: `an_untouched_field_makes_no_edit`; Task 7:
   `an_uninstalled_fallback_is_shown_and_kept`.*
2. **A key press moves nothing.** A field goes valid, then invalid, then valid. The row below does not move.
   *Task 6: `an_invalid_text_shows_the_message_and_moves_nothing`.*
3. **Save cannot send an invalid text**, not even from another page or by calling `save_settings` directly.
   *Task 6: `save_is_disabled_while_a_field_is_invalid`.*
4. **A list survives a round trip.** It holds words with whitespace, quotes, backslashes, empty words and Unicode
   whitespace (U+00A0, U+3000). `split(join(v)) == v`, and a Save after an edit writes exactly those words.
   *Task 2: `join_then_split_round_trips`; Task 6: `save_writes_the_shell_and_the_editor`.*
5. **The file changes under an edit in progress.** A valid, unchanged field follows the file. A text with a problem
   stays. A changed list keeps its edit. *Task 5: `a_text_with_a_problem_survives_a_value_change`; Task 6:
   `a_reload_under_an_invalid_text_keeps_it`.*

## For plans 4 and 5

These names are this plan's hand-off. Each is produced by the task named.

- `jetty_config::SettingValue::List(Vec<String>)`, saved through `edit_text`, for a table's key or a top-level
  string array (Task 3). Plan 4's `menus.chord_modifiers` is such a list.
- `jetty_config::Entry::check(&self, v: &SettingValue) -> Result<(), String>`: the loader's message for one value
  (Task 4).
- `jetty_config::{split_command, join_command, CommandSplitError}` (Task 2): plan 5's Command field.
- `crate::settings_dialog::field_text::FieldText` (Task 5): a validated field's text over a value. It is not tied to
  `Entry`, so plan 5 can hold one per profile field. `FieldTexts` maps the catalogue rows.
- `crate::settings_dialog::list_op::ListOp` (Task 5): `Up`, `Down` and `Remove`. Plan 5 adds `Duplicate` there.
- `app/settings_dialog/editors.rs`: `list_rows` (Task 7), and `text_field` and `field_message` (Task 6).
- **Not built here:** saving a `[keys]` line or a `[[profiles]]` table. `SettingEdit::key` is `&'static str`.
  Plan 4's `keys.<action>` edits need a static string per action, or a key form with a table part. Plan 5's
  array of tables needs its own edit form. `SettingValue` is `#[non_exhaustive]`, so a `Tables` variant can join
  `to_toml` and `apply`'s rule there.

---

## Task 1: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`, and stop if it is not green. Record its counts, plus the
      `jetty-config` and `jetty-ui` counts (`cargo test -p <crate> 2>&1 | grep 'test result'`), in the ledger.
- [ ] Check the claims this plan relies on. Each command, and what it must show:
      `git grep -n 'have no entry' crates/jetty-config/src/schema/catalogue.rs` (the header);
      `git grep -n '"font.fallbacks"\|"shell"\|"links.editor"' crates/jetty-config/src/schema/catalogue/tests.rs` (the
      exclusions); `git grep -n 'is a table or a list' crates/jetty-config/src/schema/edit.rs` (the root refusal);
      `git grep -n 'split as split_command_line' crates/jetty-core/src/lib.rs` (then read the grammar in
      `command_line.rs`'s doc); `git grep -n 'non_exhaustive' crates/jetty-config/src/schema/edit.rs
      crates/jetty-config/src/schema/catalogue.rs` (on `SettingValue` and `Kind`);
      `git grep -n 'fn page_note' -A8 crates/jetty-ui/src/app/settings_dialog/page.rs` (the Appearance and Terminal
      notes); `git grep -n 'login_shell' crates/jetty-platform/src/lib.rs` (exported under `cfg(unix)`);
      `git grep -n 'AppOptions {' -- apps crates tools tests` (each place that builds one); `git grep -n
      'editor_env' crates/jetty-ui/src/app/new.rs crates/jetty-ui/src/app/headless.rs` (how a composition-root value
      reaches `ClientApp`); `gh issue view 253 --json state` (open). Record each difference as a ruling and adapt the
      task it touches.
- [ ] Look for overlap: `git log --oneline 7a06b293..main -- crates/jetty-config/src/schema crates/jetty-ui/src/app/settings_dialog crates/jetty-ui/src/settings_dialog docs/user/settings.md docs/engineering/standards.md`.
      If plan 2 or another plan has landed new entries, place this plan's rows by the decisions table, relative to
      whatever is there now.

## Task 2: The command split/join pair

**Files:** Create `crates/jetty-config/src/schema/command.rs`. Modify `crates/jetty-config/src/schema.rs` (the
module) and `crates/jetty-config/src/lib.rs` (the re-exports).

**Interfaces:**
- Consumes: `jetty_core::split_command_line(&str) -> Option<Vec<String>>`.
- Produces:
  - `pub fn split_command(line: &str) -> Result<Vec<String>, CommandSplitError>`.
  - `pub fn join_command(words: &[String]) -> String`.
  - `#[non_exhaustive] #[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)] pub enum CommandSplitError { #[error("An unclosed quote, or a backslash at the end")] Unterminated }`.
  - All three are re-exported at the crate root.

- [ ] **Step 1: Write the failing tests** in `command.rs`'s `mod tests`:
  - `split_reads_quotes_and_backslashes`: `"a 'b c' \"d e\" f\\ g"` gives `["a","b c","d e","f g"]`, and `"a '' b"`
    gives `["a","","b"]`.
  - `split_of_blank_is_no_words`: `""` and `" \t "` both give `[]`.
  - `split_refuses_an_unterminated_line`: `"vim 'x"`, `"a \"b"` and `"a \\"` each give `Err(Unterminated)`.
  - `join_leaves_plain_words_bare`: `["zsh","-l"]` gives `"zsh -l"`. `["日本語","naïve","🙂","$HOME","~","*.rs","--a=b"]`
    joins with single spaces and no quotes. `[]` gives `""`.
  - `join_quotes_words_that_need_it`, as exact strings: `["a b"]` gives `"'a b'"`; `[""]` gives `"''"`; `["it's"]`
    gives `"\"it's\""`; `[r"a\b"]` gives `r"'a\b'"`; `[r#"say "hi""#]` gives `r#"'say "hi"'"#`; `[r#"it's "x"\"#]`
    gives `r#""it's \"x\"\\""#`; `["a\u{3000}b"]` gives `"'a\u{3000}b'"`.
  - `join_then_split_round_trips`: for each of `[]`, `[""]`, `["", ""]`, `["a\tb","c\nd"]`, `["\u{a0}"]`, `["'"]`,
    `["\""]`, `["\\"]`, `["\\\""]`, `["it's \"x\" \\ y"]`, `["/opt/my tools/sh","-l"]`, `["x", "", "y"]`,
    `split_command(&join_command(&v)) == Ok(v)`.
- [ ] **Step 2:** Run `cargo test -p jetty-config schema::command`. Expected: it fails to compile, because
      `split_command` is not defined.
- [ ] **Step 3:** Implement the three items. `split_command` maps `None` to `Unterminated`. `join_command` follows
      the decisions table. The module doc says the grammar is `jetty_core`'s, and that join is split's inverse but
      split is not join's (`"a  b"` joins back as `"a b"`).
- [ ] **Step 4:** Run `cargo test -p jetty-config`. Expected: all pass. Record the count.
- [ ] **Step 5:** Commit: `feat(jetty-config): split a command line into words and join it back`.

## Task 3: A list value in the edit path

**Files:** Modify `crates/jetty-config/src/schema/edit.rs` (`SettingValue`, `to_toml`, `apply`'s top-level rule, and
the tests).

**Interfaces:**
- Produces `SettingValue::List(Vec<String>)`, written as a one-line TOML array of strings. `apply` accepts setting
  or removing a top-level key whose current item is an inline array of strings, including an empty one. Every
  other top-level table, inline table or array (array of tables included) is still refused with `ConfigError::Edit`.

- [ ] **Step 1: Write the failing tests** in `edit.rs`'s `mod tests`:
  - `a_list_is_written_as_an_array`: on `""`, the edit `("font.fallbacks", List(["Noto Sans CJK JP","Symbols Nerd Font Mono"]))`
    gives exactly `"[font]\nfallbacks = [\"Noto Sans CJK JP\", \"Symbols Nerd Font Mono\"]\n"`, and `loaded`
    reads both names back in order.
  - `special_characters_in_a_list_round_trip`: `["a\"b", r"c\d", "日本", ""]` set as `font.fallbacks`, then read
    back with `toml_edit` (not the loader, which refuses `""`), gives the same four strings.
  - `a_root_string_array_is_one_setting`: on `"shell = [\"zsh\"] # mine\n\n[font]\nsize_px = 15.0\n"`, setting
    `List(["fish","-l"])` gives `"shell = [\"fish\", \"-l\"] # mine\n\n[font]\nsize_px = 15.0\n"`. Removing the key
    leaves no `shell` line, and the text ends with `"[font]\nsize_px = 15.0\n"` byte for byte. `shell = []` can be
    replaced in the same way.
  - `a_list_edits_inline_and_dotted_forms`: `font = { size_px = 15.0 }` and `font.size_px = 15.0` each take
    `font.fallbacks` and keep their form (the same assertions as `write_updates_inline_and_dotted_forms`).
  - `a_multi_line_list_is_replaced_whole`: `"[font]\nfallbacks = [\n  \"A\", # first\n  \"B\",\n] # mine\n"`, set to
    `List(["B","A"])`, gives `"[font]\nfallbacks = [\"B\", \"A\"] # mine\n"`.
  - Change `a_root_key_that_is_an_inline_table_or_array_is_not_removed_or_replaced` and rename it
    `a_root_table_or_array_of_tables_is_not_removed_or_replaced`. Drop its `shell` row. Add
    `("profiles", "profiles = [{ name = \"a\" }]\n")` and `("profiles", "[[profiles]]\nname = \"a\"\n")`, and add
    `Some(List(["x"]))` to the values tried. All must still be refused. Record the dropped row in the ledger.
- [ ] **Step 2:** Run `cargo test -p jetty-config schema::edit`. Expected: it fails to compile (no `List`). Once the
      variant exists, `a_root_string_array_is_one_setting` fails with `ConfigError::Edit`.
- [ ] **Step 3:** Add the variant and its `to_toml` arm. Narrow `apply`'s top-level refusal to the rule above. Update
      the doc comments on `SettingValue`, `apply` and `edit_text`.
- [ ] **Step 4:** Run `cargo test -p jetty-config`. Expected: all pass. Record the count.
- [ ] **Step 5:** Commit: `feat(jetty-config): a list value, and a top-level string array as one setting`.

## Task 4: Catalogue entries for the three keys

**Files:** Modify `crates/jetty-config/src/schema/catalogue.rs` (the header doc, `Kind`, `Entry::edit`,
`Entry::check`, three entries), `crates/jetty-config/src/schema/catalogue/tests.rs`, and
`docs/engineering/standards.md` §4 ("Settings catalogue", the line saying lists get no entry).

**Interfaces:**
- Consumes `SettingValue::List` (Task 3) and `edit_text` and `parse` (existing).
- Produces:
  - `Kind::FontList { max: usize }`: a `List` of family names, at most `max` (`MAX_FONT_FALLBACKS`).
  - `Kind::Command { max_args: usize, max_bytes: usize }`: a `List`, the program then its arguments
    (`MAX_PROFILE_ARGS`, `MAX_PROFILE_TEXT`).
  - `Kind::EditorTemplate`: a `Str`, where `"auto"` means automatic.
  - `Entry::edit` removes the key for an empty `List` of either list kind, and for `""` or `"auto"` of
    `EditorTemplate`, as it already does for an empty `Font`/`Profile` string.
  - `pub fn check(&self, v: &SettingValue) -> Result<(), String>`: `Ok` when `edit_text` on an empty text with
    `self.edit(v)` succeeds. Otherwise `Err` with the error's `message()`, or its `Display` when there is no message.
    It does no I/O.
  - The entries:
    - `font.fallbacks`: `Appearance`, after `emoji_font`, `previews: true`, `Applies::Now`.
    - `shell`: `Terminal`, after `default_profile`, `previews: false`, `Applies::NewTerminals`. It reads `None` as
      `List([])`, and an empty list writes `None`.
    - `links.editor`: `Terminal`, last, `previews: false`, `Applies::Now`. Its write turns `""` into `"auto"`.
    - Labels and hints are as in Global Constraints.

- [ ] **Step 1: Write the failing tests** in `catalogue/tests.rs`:
  - `the_list_and_template_entries`: each of the three keys has the kind, category, `applies` and `previews` above,
    and `entries()` gives the order above (the index of `font.fallbacks` is one more than `emoji_font`'s, and so on).
  - `list_limits_match_the_loader`, for each `FontList` and `Command` entry, through `load_with`:
    - `max` (or `max_args`) items load and read back. One more is refused.
    - A `FontList` name of `MAX_FONT_FALLBACK_BYTES` bytes loads. One byte more is refused. An empty name is refused.
    - A `Command` word of `max_bytes` loads. One byte more is refused. `List([""])` is refused, with
      "shell must name a program".
    - Both kinds must be checked at least once.
  - `the_editor_template_matches_the_loader`: `"nvim +{line} {file}"` and `"code -g {file}:{line}:{col}"` load and
    read back. Each invalid value from `links.rs`'s `invalid_links_editor_values_are_rejected` other than `""` gives
    `check` an `Err` containing `"links.editor"`.
  - `empty_lists_and_automatic_remove_the_key`: `edit` of `List([])` for `font.fallbacks` and `shell`, and of `""`
    and `"auto"` for `links.editor`, each gives `value: None`. Writing `""` to `links.editor` leaves `"auto"`.
  - `check_gives_the_loader_message`: `check` is `Ok` for every entry's `other_value`. It is `Err` for 17 fallbacks
    (contains `"at most 16"`), for `shell = List([""])`, and for `links.editor = Str("nvim")`. No message starts
    with `"config.toml:"`.
  - `doc_values_by_form` gains `` "`[]`" `` → `List([])` and `` "`[\"ctrl\", \"alt\"]`" `` → `List(["ctrl","alt"])`.
  - `every_documented_key_has_an_entry` gains an assertion, first: no key is both an entry and in `excluded`. It
    fails until Step 3 removes the three exclusions.
- [ ] **Step 2:** Run `cargo test -p jetty-config catalogue`. Expected: it fails to compile on the new `Kind`s.
      Once they compile, the new tests fail on the missing entries, and then on the overlap with `excluded`.
- [ ] **Step 3:** Implement the `Kind`s, the `edit` rule, `check` and the three entries. Remove the three keys and
      their comments from `excluded`. Extend the test helpers: `other_value` gives `List(["Jetty Test Font"])`,
      `List(["/bin/sh","-l"])` and `Str("nvim +{line} {file}")`. `numeric_ranges_match_the_loader` skips the new
      kinds. `doc_value` reads a TOML array cell as a `List`. In `defaults_match_settings_default`, a `none` cell is
      `List([])` for the list kinds. Rewrite the module header: single values and string lists have entries; tables
      (`[keys]`, `[[profiles]]`) do not yet. Change the standards §4 line to match.
- [ ] **Step 4:** Run `cargo test -p jetty-config`, then `cargo test -p jetty-ui` (`control`'s `_ => None` arm
      leaves the new rows without a control until Tasks 6 and 7). Expected: all pass. Record the counts.
- [ ] **Step 5:** Commit: `feat(jetty-config): catalogue entries for font fallbacks, the shell and the link editor`.

## Task 5: The dialog's field and list models

**Files:** Create `crates/jetty-ui/src/settings_dialog/field_text.rs` and `crates/jetty-ui/src/settings_dialog/list_op.rs`.
Modify `crates/jetty-ui/src/settings_dialog.rs` (the module list and its `//!` list, which the module-docs scan
checks) and `crates/jetty-ui/src/settings_dialog/search.rs` (its tests).

**Interfaces:**
- Consumes `Entry::check`, `Kind`, `split_command`, `join_command` and `CommandSplitError`.
- Produces, `pub(crate)`:
  - `struct FieldText` with:
    - `fn new(text: String, shown_for: SettingValue) -> Self`
    - `fn text(&self) -> &str`
    - `fn problem(&self) -> Option<&str>`
    - `fn follow(&mut self, value: &SettingValue, show: impl FnOnce(&SettingValue) -> String)`: when `value` differs
      from the value the text was made from or last produced, and the text has no problem, the text becomes
      `show(value)`.
    - `fn edit(&mut self, text: String, parse: impl FnOnce(&str) -> Result<SettingValue, String>) -> Option<SettingValue>`:
      keeps the text. `Ok` clears the problem and returns the value. `Err` keeps the message and returns `None`.
  - `struct FieldTexts` (`Default`) with:
    - `fn field(&mut self, e: &'static Entry, value: &SettingValue) -> &mut FieldText`: creates the field from
      `entry_text`, or calls `follow` on an existing one.
    - `fn first_problem(&self) -> Option<&'static Entry>`.
  - `fn entry_text(e: &Entry, v: &SettingValue) -> String`: `Command` joins the words. `EditorTemplate` shows
    `"auto"` as `""`. Anything else shows its string, or `""`.
  - `fn parse_entry_text(e: &Entry, text: &str) -> Result<SettingValue, String>`:
    - `Command`: `split_command`, with its `Display` as the message, then `e.check`.
    - `EditorTemplate`: the text trimmed; `""` or `"auto"` gives `Str("auto")`; anything else is checked with
      `e.check`.
  - `enum ListOp { Up(usize), Down(usize), Remove(usize) }` (`Clone, Copy, Debug, PartialEq, Eq`), with
    `fn apply<T>(self, items: &mut Vec<T>) -> bool` (false, and nothing changes, for an index out of range,
    `Up(0)` or `Down(last)`).

- [ ] **Step 1: Write the failing tests.**
  - In `field_text.rs`:
    - `a_new_field_shows_the_value`: shell `List(["/opt/my tools/sh","-l"])` shows `"'/opt/my tools/sh' -l"`;
      `links.editor` `"auto"` shows `""` and `"nvim {file}"` shows itself.
    - `a_valid_edit_gives_the_value_and_keeps_the_text`: `"zsh  -l"` gives `Some(List(["zsh","-l"]))`. After
      `follow(&List(["zsh","-l"]))`, the text is still `"zsh  -l"`.
    - `an_invalid_edit_gives_nothing_and_keeps_the_problem`: `"zsh 'x"` gives `None`, with
      `problem() == Some("An unclosed quote, or a backslash at the end")`. `"''"` gives a problem containing
      `"shell must name a program"`. For `links.editor`, `"nvim"` gives a problem containing `"links.editor"`.
    - `a_value_changed_elsewhere_replaces_a_valid_text`.
    - `a_text_with_a_problem_survives_a_value_change`.
    - `blank_and_auto_are_automatic`: `""`, `"auto"` and `"  auto  "` each give `Str("auto")`.
    - `blank_shell_is_the_login_shell`: `"   "` gives `List([])`.
    - `first_problem_names_the_field`.
  - In `list_op.rs`:
    - `moves_and_removes`: `[a,b,c]` with `Up(2)` gives `[a,c,b]`, with `Down(0)` gives `[b,a,c]`, and with
      `Remove(1)` gives `[a,c]`.
    - `edge_and_out_of_range_ops_do_nothing`: `Up(0)`, `Down(2)`, `Remove(3)`, and any op on `[]`, each return
      false and leave the list as it was.
  - In `search.rs`, `the_list_and_template_rows_are_found`: `"fallback"` finds `font.fallbacks`; `"shell"` finds
    `shell`; `"editor"` and `"open files"` find `links.editor`.
- [ ] **Step 2:** Run `cargo test -p jetty-ui settings_dialog::`. Expected: it fails to compile (missing modules).
      The search test fails only if Task 4's labels are wrong.
- [ ] **Step 3:** Implement the two modules. Each gets a `//!` doc saying what it models, and that it is pure.
- [ ] **Step 4:** Run `cargo test -p jetty-ui settings_dialog::`, then `cargo test -p jetty-ui layering`. Expected:
      all pass.
- [ ] **Step 5:** Commit: `feat(jetty-ui): the settings dialog's field text and list moves`.

## Task 6: The Shell and Open files in rows

**Files:**
- `crates/jetty-ui/src/app/settings_dialog.rs`: `SettingsDialog` gains `fields: FieldTexts` and
  `login_shell: Option<String>`; `open_settings` fills `login_shell`.
- `app/settings_dialog/controls.rs`: the `RowCtx` bundle, and the `Command`/`EditorTemplate` arms.
- New `app/settings_dialog/editors.rs`: `text_field` and `field_message`.
- `app/settings_dialog/page.rs`: `row` reserves the message area; the Terminal note goes.
- `app/settings_dialog/draw.rs`: Save is gated on field problems.
- `app/settings_dialog/save.rs`: `save_settings` refuses while a field has a problem.
- `app/settings_dialog/prompt.rs`: the error colours become `pub(super)`.
- `crates/jetty-ui/src/app/options.rs` and `crates/jetty-ui/src/app.rs`: `AppOptions::login_shell` and
  `ClientApp::login_shell`, set in `app/new.rs` and `app/headless.rs` the way `editor_env` is.
- `apps/client/src/main.rs`: `login_shell: jetty_platform::login_shell()`, beside `home`.
- Tests in a new `app/settings_dialog/tests/editors.rs` (declared in `tests.rs` beside `drop_down`).
- `docs/user/settings.md`.

**Interfaces:**
- Consumes `FieldText`, `FieldTexts`, `entry_text`, `parse_entry_text` (Task 5) and `Entry::check` (Task 4).
- Produces:
  - `pub(super) struct RowCtx<'a> { draft: &'a mut Draft, fields: &'a mut FieldTexts, fonts: &'a FontFamilies, profiles: &'a [Profile], login_shell: Option<&'a str>, chrome: &'a ChromeColors }`.
    `control(ui, e, &mut RowCtx) -> bool` and `row(ui, e, &mut RowCtx) -> bool` take it in place of their loose
    parameters.
  - `pub(super) fn text_field(ui: &mut Ui, id_salt: impl Hash, field: &mut FieldText, placeholder: &str, parse: impl FnOnce(&str) -> Result<SettingValue, String>) -> Option<SettingValue>`:
    a one-line monospace `TextEdit`, the control column's width, with `placeholder` as its hint text and a border
    in the error colour while `field.problem()` is some.
  - `pub(super) fn field_message(ui: &mut Ui, problem: Option<&str>, chrome: &ChromeColors)`: a message area of
    `MESSAGE_LINES = 2` lines at `SMALL_PT`, starting at the label column and running across the row. Its height is
    the same with or without a problem. The text is cut with "…" and shown whole on hover.
  - `pub(crate) fn has_field_text(kind: Kind) -> bool` in `settings_dialog/field_text.rs`: true for `Command` and
    `EditorTemplate`. `row` calls `field_message` for those kinds.

- [ ] **Step 1: Write the failing tests** in `tests/editors.rs`. The state comes from `dialog_with` (set
      `d.category = Category::Terminal` and `d.login_shell`), `show_dialog`, `control(out, label)` and `click`, and
      typing as in `a_text_entry_edits_its_draft`. Saving uses `saving_app`, `click_button`, `closes` and
      `read_back`, as in `save_writes_the_draft_and_closes_on_ok`. Reloads use `on_settings_loaded`, as in
      `a_reload_while_open_keeps_previewing_the_draft`.
  - `the_terminal_page_shows_the_shell_and_open_files_rows`: with `login_shell = Some("/bin/test-sh")`, the page draws
    `"Your login shell (/bin/test-sh)"` and `"Automatic"`. With `None`, it draws `"Your login shell"`. It never
    draws `"The shell command is in config.toml."`.
  - `typing_a_shell_command_edits_the_draft_as_words`: typing `fish -l 'a b'` makes the draft
    `List(["fish","-l","a b"])`, and the field still draws `fish -l 'a b'`.
  - `an_invalid_text_shows_the_message_and_moves_nothing`: record the `"Scrollback"` label's rect, type `zsh '`,
    and check that the message text is drawn, that `"Scrollback"`'s rect is unchanged, and that the draft is not
    dirty. Type `'` to close the quote: the message is gone, the rect is unchanged, and the draft is
    `List(["zsh",""])`.
  - `save_is_disabled_while_a_field_is_invalid`: with `zsh '` typed into a `saving_app`, clicking Save writes
    nothing and the dialog stays open. The same holds after switching the page to Appearance. Calling
    `app.save_settings()` directly also sends nothing (`app.settings.is_saving()` stays false). Closing the quote
    and clicking Save writes the file.
  - `an_untouched_field_makes_no_edit`: the base is `shell = Some(["/opt/my tools/sh","it's",""])` and
    `links.editor = "auto"`. Click into each field, then on the page background: `!draft.is_dirty()`.
  - `save_writes_the_shell_and_the_editor`: the file is
    `"shell = [\"zsh\"] # mine\n\n[links]\neditor = \"nvim +{line} {file}\"\n"`. Set the Shell field to
    `fish -l` and clear Open files in. After Save, the file holds `shell = ["fish", "-l"] # mine` and no `editor`
    line, and `read_back` gives `shell == Some(["fish","-l"])` and `links.editor == "auto"`.
  - `blank_shell_removes_the_key_on_save`.
  - `a_reload_under_an_invalid_text_keeps_it`: type `zsh '` into Shell, then reload a file with
    `shell = ["nu"]` and `editor = "hx {file}"`. The Shell field still draws `zsh '` with its message. Open files
    in draws `hx {file}`.
  - `open_settings_hands_the_login_shell_to_the_dialog`: start from `ClientApp::for_test()` and set
    `app.login_shell` first.
- [ ] **Step 2:** Run `cargo test -p jetty-ui settings_dialog::tests::editors`. Expected: it fails to compile on the
      missing fields. Once they compile, the drawing tests fail (no control is drawn).
- [ ] **Step 3:** Implement per the Interfaces. In `control`, the two kinds do the following: `fields.field(e, &value)`,
      then `text_field` with `parse_entry_text`, then on `Some(v)` the usual `draft.set`. The Shell placeholder
      follows the decisions table. `draw.rs` disables Save when `d.fields.first_problem()` is some, with that
      entry's hover text.
- [ ] **Step 4:** Update the docs in `docs/user/settings.md`:
  - "The Settings dialog": the dialog now edits `shell` and `links.editor`; `[keys]`, `[[profiles]]`,
    `font.fallbacks` and `menus.chord_modifiers` stay in the file for now. Add that a field with an error shows the
    loader's message under it, and Save waits until it is fixed.
  - Under the top-level table: the Shell field is one line, split the way a shell splits it (spaces separate, single
    and double quotes group, a backslash escapes; nothing expands). Showing a list joins it back, quoting the words
    that need it. Blank uses your login shell. Comments inside a multi-line list are lost when the dialog changes
    the list.
  - Under `[links]`, replace "The settings dialog has no entry for `editor` yet (#253); set it in the file." with
    the Terminal page's Open files in row: blank or `auto` is automatic.
  - Keep every table cell the catalogue tests read.
- [ ] **Step 5:** Run `cargo test -p jetty-ui`, `cargo test -p jetty-config` and `cargo build -p jetty-client-app`. Expected:
      all pass. Record the counts. Run `cargo test -p jetty-ui layering`: `login_shell` and `fields` have one
      writer file each.
- [ ] **Step 6:** Commit: `feat(jetty-ui): Shell and Open files in rows in the settings dialog` (`Fixes #253`).

## Task 7: The Fallback fonts row

**Files:**
- `app/settings_dialog/editors.rs`: `list_rows` and `font_list`.
- `app/settings_dialog/drop_down.rs`: `pick_name`.
- `app/settings_dialog/controls.rs`: the `FontList` arm.
- `app/settings_dialog/page.rs`: a top-aligned control column for list kinds; the Appearance note goes.
- `crates/jetty-ui/src/chrome.rs`: the glyph test.
- Tests in `tests/editors.rs`.
- `docs/user/settings.md`.

**Interfaces:**
- Consumes `ListOp` (Task 5), and `RowCtx` and `field_message` (Task 6).
- Produces:
  - `pub(super) fn list_rows<T>(ui: &mut Ui, id_salt: impl Hash, items: &[T], chrome: &ChromeColors, cell: impl FnMut(&mut Ui, &T)) -> Option<ListOp>`.
    Each item is a bordered row in the field fill, with `cell`'s content truncated with "…", then ↑, ↓ and ×
    buttons. ↑ is disabled on the first row and ↓ on the last; both are drawn.
  - `pub(super) fn pick_name<'a>(ui: &mut Ui, key: &'static str, shown: &str, list: impl Iterator<Item = &'a str> + Clone, chrome: &ChromeColors) -> Option<String>`:
    a drop-down labelled `shown` whose popup holds only `list`. It reuses `name_rows`, so long lists stay
    virtualised.
  - `fn font_list(ui: &mut Ui, e: &'static Entry, now: &[String], max: usize, cx: &RowCtx) -> Option<SettingValue>`:
    `list_rows`, then `pick_name("+ Add font")` over `fonts.all` minus the names already listed and the names over
    `MAX_FONT_FALLBACK_BYTES`. The add control is disabled when `now.len() >= max`, with the cap's hover text.

- [ ] **Step 1: Write the failing tests.** The state comes from `dialog_with`, with `d.fonts` set as in
      `an_uninstalled_font_is_shown_and_kept`, on the Appearance page. Use one helper in the test file,
      `button_on_row(out, name, glyph) -> Rect`: the drawn `glyph` text on `name`'s line.
  - `the_fallback_list_shows_each_font_with_its_buttons`: with the base
    `["Symbols Nerd Font Mono","Noto Sans CJK JP"]`, both names are drawn in order in the control column, each with
    ↑ ↓ ×. `"+ Add font"` is below them. `"Font fallbacks are in config.toml."` is not drawn. The `"Cursor shape"`
    label's top is below `"+ Add font"`'s bottom.
  - `moving_and_removing_fonts_edits_and_previews`: with the base `[A,B,C]`, ↓ on A gives the draft `[B,A,C]` and
    `app.settings.get().font.fallbacks == [B,A,C]` (a preview). × on C then gives `[B,A]`.
  - `moving_back_clears_the_edit`: ↓ on A then ↑ on A leaves `!draft.is_dirty()` and no dot.
  - `the_first_up_and_last_down_do_nothing`.
  - `add_font_offers_unlisted_families_and_appends_the_pick`: `fonts.all` is
    `["DejaVu Sans Mono","Noto Sans CJK JP","Symbols Nerd Font Mono"]` and the base is `["Symbols Nerd Font Mono"]`.
    Open `"+ Add font"`: the popup draws the first two names and not the third. Picking `"Noto Sans CJK JP"` gives
    `["Symbols Nerd Font Mono","Noto Sans CJK JP"]`.
  - `add_font_is_disabled_at_the_cap`: with 16 names in the base, clicking `"+ Add font"` opens no popup
    (`!Popup::is_any_open`) and the draft is unchanged.
  - `an_uninstalled_fallback_is_shown_and_kept`: a name missing from `fonts.all` is drawn, the draft is clean, and
    it stays through a move.
  - `save_writes_the_fallbacks`: in a `saving_app` with `"[font]\nfallbacks = [\"A\", \"B\"] # mine\n"`, ↓ on A
    then Save gives `fallbacks = ["B", "A"] # mine`.
  - `chrome_glyphs_render_with_jetty_fonts` (in `chrome.rs`) adds `"↑"`, `"↓"` and `"+ Add font"`. If it passes at
    once, record in the ledger that it is a guard. If it fails, pick glyphs the chrome font has and record the ruling.
- [ ] **Step 2:** Run `cargo test -p jetty-ui settings_dialog::tests::editors`. Expected: the new tests fail
      (`FontList` has no control yet).
- [ ] **Step 3:** Implement per the Interfaces. For list kinds, `row` gives the control a top-down column,
      right-aligned to the other rows' controls, and its height is the list's. A `ListOp` or a pick builds the new
      `Vec`, then `draft.set(e, List(new))`.
- [ ] **Step 4:** Update the docs in `docs/user/settings.md`. "The Settings dialog" drops `font.fallbacks` from
      what stays in the file. The `fallbacks` paragraph names the Appearance row: "+ Add font" offers the installed
      families, ↑ ↓ reorder, × removes, and it holds at most 16.
- [ ] **Step 5:** Run `cargo test -p jetty-ui`, then `cargo test -p jetty-ui layering`. Expected: all pass. Record
      the counts. Check `wc -l` on each file this plan touched under `app/settings_dialog/`. One past ~400 non-test
      lines is split where its types separate, or says why in its module doc (standards §1.3).
- [ ] **Step 6:** Commit: `feat(jetty-ui): the Fallback fonts row in the settings dialog`.

## Task 8: Close: rebase, gate, land, retire

- [ ] `git tag backup/settings-small-editors-pre-rebase HEAD`, then `git -c rerere.enabled=false rebase main`. List
      the files both sides changed: `git diff --name-only <old-base>..main -- crates/jetty-config crates/jetty-ui apps/client docs/user docs/engineering`.
      Re-read each one; plan 2 may have added entries or doc rows beside these. Rebuild.
- [ ] Run `scripts/check.sh`. Record "Passed: N, Failed: 0" for the script tests and for cargo, and the
      `jetty-config` and `jetty-ui` counts beside Task 1's.
- [ ] Run the done-when checks and record their output:
      `git grep -n 'Font fallbacks are in config.toml\|shell command is in config.toml' crates` (nothing);
      `git grep -n '"font.fallbacks"\|"shell",\|"links.editor"' crates/jetty-config/src/schema/catalogue/tests.rs`
      (no exclusion lines left); `git grep -n 'no entry for `editor`' docs/user` (nothing).
- [ ] Write "## Ledger of rulings" into this file and commit it (`docs(plans): the settings small editors' ledger of rulings`).
- [ ] Land: `scripts/land.sh` from the worktree. Record the `land: LANDED <sha> on main` line. Confirm #253 closed
      (`gh issue view 253 --json state`); otherwise comment the sha and close it.
- [ ] Retire this plan in the same session, on the same branch, per `docs/rules/process/specs-and-plans.md`
      "Retiring". Walk it section by section:
  - What shipped is already in its homes: standards §4, `docs/user/settings.md`, and the module docs of
    `catalogue.rs`, `command.rs`, `field_text.rs`, `list_op.rs` and `editors.rs`. Grep each one for a distinctive
    run of text to confirm.
  - Each ledger ruling that narrowed a decision goes into the matching user doc or module doc.
  - "For plans 4 and 5": if either of those plans' files does not exist yet
    (`ls docs/superpowers/plans/ | grep -i 'shortcut\|profile'`), file one issue naming these interfaces and the
    `&'static str` key constraint. Otherwise nothing, because the code and the spec carry it.
  - Bring the owner, once, the boundaries this plan set without a ruling: the two-line message cut, and the font
    picker's exclusions.
  - De-link: `git grep -n 2026-12-13-settings-small-editors`. Delete this file. Commit
    `docs(plans): retire the settings small editors plan`, naming the file and the sha that holds its last version.
    Land again (docs only).
  - **The spec retires only once all five of its plans have landed.** Retire it here only if this is the last of
    them (check each plan's landing in `git log --oneline main -- docs/superpowers/plans/`). Otherwise leave it.
- [ ] Remove the worktree and the branch (`git worktree remove ../jetty-settings-small-editors`,
      `git branch -d plan/settings-small-editors`). Re-read `git status` in the primary clone.

## Ledger of rulings

Each: what was decided, why, and what it costs if wrong.

- Task 3 dropped the `("shell", "shell = [\"zsh\"]\n")` row from the renamed refusal test: a top-level string array is
  now one setting. `special_characters_in_a_list_round_trip` writes through `to_toml`, because `edit_text` runs the
  loader, which refuses `""`. Cost: none.
- Task 4's new Shell row collided with two jetty-ui tests (the Profiles page lists a built-in profile named "Shell";
  Shell's "new terminals" pill came before Scrollback's). The tests were narrowed, not weakened, and the fix was folded
  into the catalogue commit so every commit passes the gate. Cost: none.
- `text_field` and `list_rows` take `id_salt: impl Hash + Debug`, not `impl Hash`: egui 0.38's `id_salt` and
  `push_id` need `Debug`. Plans 4 and 5 pass a `Debug` salt. Cost: none.
- Added beyond the interfaces: `FieldTexts::problem(e)` (a row reads the problem without cloning the value),
  `prompt::error_colour(dark)` beside the now `pub(super)` banner colours, `MESSAGE_LINES: u8`, and `drop_down` made
  generic over what it returns so `pick_name` returns a `String`. Cost: small internal API surface.
- The final review's fix wave also took six small findings rather than filing them: `apply` refuses a top-level array
  only when it holds an inline table, so a malformed `shell = ["zsh", 1]` can be repaired from the dialog; the
  placeholder names `EditorTemplate` explicitly and the text-field kinds are listed once (`has_field_text`); Cancel and
  Escape ask "Discard changes?" while a field holds an invalid text, even with a clean draft; ↑ ↓ × carry the hover
  text "Move up", "Move down", "Remove"; and tests for the over-long name filter and the message cut. Cost: none.
- Not fixed here: inserting a new key into an inline table writes `{ style = "wrap" , position = "bottom" }`. It
  predates this plan (the insert path in `apply` is unchanged, and a plain scalar key shows it too); filed as an issue.
- Task 8's done-when greps were scoped: the notes grep to non-test files (tests assert the notes are not drawn), and
  the exclusions grep to the `excluded` array (new tests name the keys). Cost: none.
- The two boundaries this plan set without an owner ruling (the two-line message cut; the font picker's exclusions)
  were brought to the owner in the closing report, and the plan retired in the same session. Cost: a later small
  change to `MESSAGE_LINES` or the picker filter.
