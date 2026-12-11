# Paste Safety and Paste Raw Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement two features.
- **Paste safety (#67).** The window asks before a paste that could run lines as commands or is very large, and it drops the final line break of a copied single line.
- **Paste Raw (#374).** A deliberate paste that keeps control characters, still bracketed, and asks first.

**Architecture:**
- **The window decides.** A pure check in `jetty-ui` trims the text and lists the reasons to ask. It uses the target terminal's `bracketed_paste` mode from its `TermView` and the new `[paste]` settings.
- **Every paste path calls one `ClientApp` function.** The paths are the Paste action and commands, middle-click, Paste Raw and the Overview preview. That function sends the paste or opens `Dialog::Paste`.
- **Paste Raw is a new wire message,** `ClientMsg::PasteRaw`, with a protocol bump. The server encodes it with a new `jetty-vt` encoder, `encode_paste_raw`. That encoder keeps every byte except the bracket markers.

**Tech Stack:** Rust, egui (jetty-ui), postcard wire (jetty-protocol), toml/serde (jetty-config).

**Spec:** `docs/superpowers/specs/2026-12-11-paste-safety-design.md`. Read it first: it is the authority for copy, defaults and edge cases. This plan does not restate it.

## Global Constraints

- **The defaults:**
  - `paste.confirm_line_breaks = true`;
  - `paste.confirm_over_kib = 64`, range 0 to 10240, where 0 turns the check off;
  - `paste.trim_final_line_break = true`.
- **Line breaks.** A line break is `\n` or `\r`, and `\r\n` counts as one.
- **The trim** applies to ordinary paste only, when the text ends in exactly one line break and holds no other. A text over `MAX_PASTE` is refused before any check, with `Not pasted: …` as today.
- **Controls for Paste Raw** are C0 except tab, `\r` and `\n`, plus DEL, plus C1 (U+0080 to U+009F).
- **Control names** are `NUL`, `Ctrl+A`–`Ctrl+Z`, `ESC`, `Ctrl+\`, `Ctrl+]`, `Ctrl+^`, `Ctrl+_`, `DEL` and `U+0080`–`U+009F`. They are listed distinct, in first-appearance order, at most five, then `…`. The count is the total, not the distinct number.
- **The dialog.**
  - It is armed at once, has no Enter default, gives its first Tab to Cancel, and cancels on Escape. The buttons are **Paste** (or **Paste Raw**) and **Cancel**.
  - The preview is built once when the dialog opens. It is cut at 200 lines or 16 KiB, then shows `… N more lines`, or `… N more KiB` when the cut falls mid-line.
  - When another dialog is open: send nothing and show `Not pasted: another dialog is open.`
- **The protocol bump.** `PROTO_VERSION` becomes main's current value + 1, which is 25 at the time of writing. When the branch is rebased past another bump, take the next free number and fix every pin.
- **Dependencies.** None are new. In particular there is no proptest.
- **Repo rules** (`CLAUDE.md`, `docs/rules/core.md`, `docs/engineering/standards.md`):
  - TDD, and show each new test failing once.
  - `scripts/check.sh` passes before each commit.
  - Conventional Commits, scoped by crate.
  - Stage by path.
  - Commit as `Ben Page <744035+ben-page@users.noreply.github.com>`.
  - Wire dispatch modules deny `clippy::wildcard_enum_match_arm`, so match `ClientMsg` exhaustively.

## Review Focus

1. **Middle-click PRIMARY** with a multi-line selection into a shell without bracketed paste. Expect the dialog, never a direct send. Pinned in Task 5.
2. **A paste into a terminal the window holds no view for,** for example just attached. Expect the mode to count as off, so the window asks. Pinned in Tasks 4 and 5.
3. **The Paste Raw encoder over marker fragments** that a removal could join, such as `ESC[20` + `ESC[201~` + `0~`. Expect no marker in the body, ever. Pinned in Task 2's exhaustive test.
4. **Dialog keyboard.** Paste with Ctrl+Shift+V, the dialog opens, and Enter is pressed at once. Expect nothing sent. Pinned in Task 5.
5. **A paste of only `\n`,** with the trim on. Expect an empty paste sent, with no dialog. Pinned in Task 4.

---

### Task 1: `[paste]` settings

**Files:**
- Create: `crates/jetty-config/src/schema/paste.rs`. Model it on `schema/selection.rs`.
- Modify: `crates/jetty-config/src/schema.rs` (`pub use`), `crates/jetty-config/src/lib.rs` (re-export), `crates/jetty-config/src/schema/settings.rs` (the `pub paste: PasteSettings` field and any problem check), `crates/jetty-config/src/schema/catalogue.rs` (three `Entry`s in the `// Terminal` group, after `selection.word_chars`), `docs/user/settings.md` (a `## [paste]` section after `[selection]`).
- Test: `crates/jetty-config/src/schema/paste.rs` (`mod tests`). The catalogue's own tests cover the entries against the loader and the doc.

**Interfaces:**
- Produces:
  - `jetty_config::PasteSettings { pub confirm_line_breaks: bool, pub confirm_over_kib: u32, pub trim_final_line_break: bool }`, with `Default` as in the constraints, `#[serde(default, deny_unknown_fields)]` and `#[non_exhaustive]`.
  - `pub const MAX_CONFIRM_OVER_KIB: u32 = 10240;`.
  - `Settings::paste`.

- [ ] **Step 1: Write the failing tests** in `paste.rs`:
  - `defaults_ask_and_trim`: `Settings::default().paste` equals `{ confirm_line_breaks: true, confirm_over_kib: 64, trim_final_line_break: true }`.
  - `paste_section_parses`: `"[paste]\nconfirm_line_breaks = false\nconfirm_over_kib = 0\ntrim_final_line_break = false\n"` loads to those values.
  - `confirm_over_kib_above_the_cap_is_an_error`: `confirm_over_kib = 10241` gives a `ConfigError` naming `paste.confirm_over_kib`. Follow how other bounded ints report.
  - `unknown_paste_key_is_an_error`.
- [ ] **Step 2: Run** `cargo test -p jetty-config paste`. Expect it to fail to compile (`PasteSettings` missing).
- [ ] **Step 3: Implement** the section, the field and its bound check, following how `scrollback_lines` and `MAX_SCROLLBACK` are bounded.
- [ ] **Step 4: Add the three catalogue entries.**
  - Labels and hints:
    - "Ask before multi-line paste" / "When the program hasn't turned on bracketed paste, lines could run as commands" (`Kind::Switch`);
    - "Ask before large paste" / "Above this size; 0 turns it off" (`Kind::Int { min: 0, max: 10240, step: 16, unit: "KiB" }`);
    - "Trim final line break" / "A copied single line pastes without its line break" (`Kind::Switch`).
  - Every entry has `Applies::Now` and `previews: false`.
  - Write the `[paste]` doc section: a table in the `[selection]` style, plus one paragraph on when the window asks and what Paste Raw adds.
- [ ] **Step 5: Run** `cargo test -p jetty-config`. Expect everything to pass, catalogue and doc tests included. Report the counts.
- [ ] **Step 6: Commit** `feat(jetty-config): [paste] settings for paste confirmation and trim (#67)`.

### Task 2: Raw paste encoder

**Files:**
- Modify: `crates/jetty-vt/src/input/paste.rs` (`pub(super) fn encode_raw`), `crates/jetty-vt/src/input/mod.rs` (`pub(crate) fn encode_paste_raw`), `crates/jetty-vt/src/terminal.rs` (`pub fn encode_paste_raw(&self, text: &str, out: &mut Vec<u8>)` beside `encode_paste`), `crates/jetty-term/src/input.rs` (the same method, forwarding).
- Test: `crates/jetty-vt/src/input/paste.rs` (`mod tests`).

**Interfaces:**
- Produces: `jetty_term::…::encode_paste_raw(&self, text: &str, out: &mut Vec<u8>)`, on the same type as `encode_paste`.

- [ ] **Step 1: Write the failing tests:**
  - `raw_keeps_controls_and_line_breaks`: with the mode off, `"a\x1b[31mb\x03\n\r\n\u{9b}c"` comes out byte for byte.
  - `raw_is_bracketed_when_on`: with the mode on, `"x\x1b"` gives `ESC[200~ x ESC ESC[201~`. An empty text gives just the two markers.
  - `raw_removes_markers_on_and_off`: `"a\x1b[201~b\x1b[200~c"` gives `"abc"` in both modes, inside the bracket when on.
  - `raw_removal_never_rebuilds_a_marker`: `"\x1b[20\x1b[201~0~"` gives a body with no `ESC[200~` and no `ESC[201~`.
  - `raw_body_never_holds_a_marker_exhaustive`: every string up to length 10 over the alphabet `[0x1b, b'[', b'2', b'0', b'1', b'~', b'a']`, in both modes. The body (the output minus the outer markers when on) contains neither marker. When the input contains neither marker, the body equals the input.
- [ ] **Step 2: Run** `cargo test -p jetty-vt raw_`. Expect it to fail to compile.
- [ ] **Step 3: Implement `encode_raw(modes: &Modes, text: &str, out: &mut Vec<u8>)`.**
  - Bracket as `encode` does.
  - Body: copy the bytes. After each pushed byte, if the body written so far ends with `ESC[200~` or `ESC[201~`, truncate those 6 bytes. A stack-like truncation means a marker rebuilt by a removal is removed in turn, all in one pass.
- [ ] **Step 4: Run** `cargo test -p jetty-vt paste` and `cargo test -p jetty-term`. Expect them to pass. Report the counts.
- [ ] **Step 5: Commit** `feat(jetty-vt): raw paste encoder that keeps controls but never a marker (#374)`.

### Task 3: `ClientMsg::PasteRaw` on the wire and in the server

**Files:**
- Modify:
  - `crates/jetty-protocol/src/messages/client.rs`: append `PasteRaw { term: TerminalId, text: WireText<MAX_PASTE> }` as the last variant, so existing pins don't move.
  - `crates/jetty-protocol/src/lib.rs`: `PROTO_VERSION` and a changelog line, `- 25: ClientMsg::PasteRaw, a paste that keeps control characters.`
  - `crates/jetty-protocol/src/caps/client.rs`: the cap check, beside `Paste`.
  - `crates/jetty-protocol/tests/samples/mod.rs`: a sample, its pin and its name arm.
  - `crates/jetty-protocol/tests/golden.rs`: rename `proto_version_is_24`, fix the Hello bytes, and pin `PasteRaw`'s bytes.
  - The server's `Paste` arms: `crates/jetty-server/src/router/{commands,panics,observers,overview_actions}.rs` and `crates/jetty-server/src/client.rs`. `PasteRaw` goes in each arm `Paste` is in. `commands.rs` dispatches it to a new `Router::paste_raw`.
  - `crates/jetty-server/src/router/input.rs`: `pub(super) fn paste_raw(&mut self, w, term, text: &str)`, the same as `paste` but calling `encode_paste_raw` and logging `"paste raw"`.
  - `docs/engineering/jetty-vt.md`, if it lists the input encoders.
- Test: `crates/jetty-protocol/tests/{roundtrip,golden}.rs` and `crates/jetty-server/tests/input.rs`.

**Interfaces:**
- Consumes: Task 2's `encode_paste_raw`.
- Produces: `ClientMsg::PasteRaw { term: TerminalId, text: WireText<MAX_PASTE> }`.

- [ ] **Step 1: Write the failing tests:**
  - Golden: `proto_version_is_25`.
  - Golden: a `PasteRaw` pin.
  - The roundtrip sample.
  - Server, `paste_raw_keeps_controls_inside_the_bracket`. Modelled on `paste_is_bracketed_by_the_engine`: turn bracketed paste on and run `cat -v`. Send `PasteRaw` with `"a\x01b"`. The terminal shows `^[[200~a^Ab^[[201~`.
  - Server, `paste_raw_over_the_cap_is_refused`. Model it on the existing `Paste` cap test, if there is one (grep `MAX_PASTE` in `crates/jetty-server/tests`). If there is none, a protocol-level cap test in `caps/tests.rs` is enough.
- [ ] **Step 2: Run** `cargo test -p jetty-protocol` and `cargo test -p jetty-server --test input paste_raw`. Expect them to fail.
- [ ] **Step 3: Implement** the variant, the bump, the cap, the samples and the server dispatch.
- [ ] **Step 4: Run** `cargo test -p jetty-protocol -p jetty-server`. Expect everything to pass. Report the counts.
- [ ] **Step 5: Commit** `feat(jetty-protocol): ClientMsg::PasteRaw, protocol 25 (#374)`.

### Task 4: The pure paste check

**Files:**
- Create: `crates/jetty-ui/src/paste_check.rs`, declared `pub mod paste_check;` in `lib.rs`, with `#[cfg(test)] mod tests;` in `crates/jetty-ui/src/paste_check/tests.rs`.
- Modify: `crates/jetty-ui/src/app/dialogs.rs`. Move `visible_controls` into `paste_check` as `pub(crate)`, or call it from there, so the re-run dialog's output stays unchanged and its tests stay green.

**Interfaces:**
- Consumes: `jetty_config::PasteSettings` (Task 1) and `crate::input::{check_paste, PasteError}`.
- Produces:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteKind { Plain, Raw }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasteReason {
    /// Line count of the (trimmed) text; the program has bracketed paste off.
    Lines(usize),
    /// Size in bytes.
    Large(usize),
    /// Total control count and up to five distinct names, first appearance order.
    Controls { count: usize, names: Vec<&'static str>, more: bool },
}

#[derive(Debug, PartialEq)]
pub enum PasteCheck {
    /// Send at once.
    Send(WireText<MAX_PASTE>),
    /// Ask first.
    Ask { text: WireText<MAX_PASTE>, reasons: Vec<PasteReason> },
}

/// Trims (Plain only), refuses over MAX_PASTE, and decides.
pub fn check(text: &str, kind: PasteKind, bracketed: bool, s: &PasteSettings) -> Result<PasteCheck, PasteError>;

/// One line per reason, the spec's copy.
pub fn reason_line(r: &PasteReason) -> String;

/// The dialog's preview: line breaks as breaks, tab kept, C0/DEL caret, C1 `<U+009B>`, cut at 200 lines or 16 KiB.
pub fn preview(text: &str) -> String;
```

- [ ] **Step 1: Write the failing tests** in `paste_check/tests.rs`. Each test asserts exactly the spec's values.
  - `single_line_with_final_newline_is_trimmed_and_sent`: `"ls -la\n"`, Plain, bracketed off, defaults → `Send("ls -la")`. The same for `"\r\n"` and `"\r"` endings.
  - `only_a_line_break_trims_to_empty_and_sends`: `"\n"` → `Send("")`.
  - `trim_off_keeps_the_break_and_asks`: with `trim_final_line_break: false`, `"ls\n"`, bracketed off → `Ask` with `[Lines(2)]`. Count lines as breaks + 1, so `"ls\n"` is 2 lines: `ls` and an empty one. Write that rule in the doc comment.
  - `two_lines_bracketed_off_asks`: `"a\nb"` → `Ask` with `[Lines(2)]`.
  - `two_lines_bracketed_on_sends`: `"a\nb"`, bracketed on → `Send`.
  - `crlf_counts_as_one_break`: `"a\r\nb"` → `Lines(2)`.
  - `confirm_line_breaks_off_sends`.
  - `large_asks_even_when_bracketed`: 64 KiB + 1 bytes of `x`, bracketed on → `[Large(65537)]`. Exactly 64 KiB → `Send`. `confirm_over_kib: 0` → `Send`.
  - `raw_with_controls_always_asks`: `"a\x1b[1m\x03\x1b"`, Raw, bracketed on, every check off → `[Controls { count: 3, names: ["ESC", "Ctrl+C"], more: false }]`.
  - `raw_is_not_trimmed`: `"ls\n"`, Raw, bracketed on → `Send("ls\n")`.
  - `raw_names_at_most_five_then_more`: six distinct controls → five names, `more: true`.
  - `control_names`: 0x00 is `NUL`, 0x01 is `Ctrl+A`, 0x1A is `Ctrl+Z`, 0x1B is `ESC`, 0x1C–0x1F are `Ctrl+\`, `Ctrl+]`, `Ctrl+^`, `Ctrl+_`, 0x7F is `DEL`, U+009B is `U+009B`. Tab, `\r` and `\n` are not counted.
  - `reasons_combine_in_order`: a Raw text that is multi-line, large and holds controls, bracketed off → `[Lines(_), Large(_), Controls{..}]`.
  - `over_max_paste_is_refused`: `MAX_PASTE + 1` bytes → `Err(PasteError::TooLarge { .. })`.
  - `reason_lines`:
    - `Lines(12)` gives `"12 lines, and the program has not turned on bracketed paste: each line may run as a command."`;
    - `Large(240*1024)` gives `"240 KiB."`, and `Large(1025)` gives `"2 KiB."`, rounded up;
    - `Controls{3, ["ESC","Ctrl+C"], false}` gives `"3 control characters (ESC, Ctrl+C), sent as typed."`;
    - with `more`, the names end in `, …`;
    - a count of 1 gives `"1 control character (ESC), sent as typed."`.
  - `preview_shows_controls`: `"a\x1b[1mb\r\nc\td\u{9b}"` gives `"a^[[1mb\nc\td<U+009B>"`.
  - `preview_cuts_at_200_lines`: 250 short lines give 200 lines, then `"… 50 more lines"`.
  - `preview_cuts_at_16_kib_mid_line`: one 40 KiB line gives 16 KiB of text, then `"… 24 more KiB"`.
  - `rerun_visible_controls_unchanged`: the existing re-run dialog tests still pass.
- [ ] **Step 2: Run** `cargo test -p jetty-ui paste_check`. Expect it to fail.
- [ ] **Step 3: Implement.** `bracketed` is the caller's: `false` when the window holds no view (Task 5 passes it).
- [ ] **Step 4: Run** `cargo test -p jetty-ui paste_check` and `cargo test -p jetty-ui dialogs`. Expect them to pass. Report the counts.
- [ ] **Step 5: Commit** `feat(jetty-ui): paste check: trim, reasons and preview (#67, #374)`.

### Task 5: The paste dialog, and every window paste path through it

**Files:**
- Modify:
  - `crates/jetty-ui/src/app.rs`: `Dialog::Paste { term: TerminalId, kind: PasteKind, text: WireText<MAX_PASTE>, question: String, preview: String }`.
  - `crates/jetty-ui/src/app/dialogs.rs`: show it with the re-run dialog's frame and scroll box. The buttons are Paste or Paste Raw, and Cancel, with Cancel as the safe button for the first Tab. Follow `dialog_slot.rs`'s rules.
  - `crates/jetty-ui/src/app/keys.rs`: `paste_to` gains a kind and goes through `paste_check::check`.
  - `crates/jetty-ui/src/app/pointer.rs` (`middle_paste`): no change if it keeps calling `paste_to`; check that it does.
- Test: `crates/jetty-ui/src/app/dialogs.rs` tests, or a new `crates/jetty-ui/src/app/paste_tests.rs`, using `app/test_support.rs`.

**Interfaces:**
- Consumes: Task 4's `check`, `reason_line`, `preview`, `PasteKind`, `PasteCheck`; Task 3's `ClientMsg::PasteRaw`; `self.settings.paste`.
- Produces: `pub(super) fn paste_to(&mut self, term: TerminalId, text: &str, kind: PasteKind)`. It is the one entry point Tasks 6 and 7 call. `bracketed` is `self.terms.get(&term).is_some_and(|v| v.modes.bracketed_paste)`, unless the caller passes the mode (Task 7). If so, split the function into `paste_to` and `paste_with_mode(term, text, kind, bracketed: bool)`.

**Design notes:**
- **The question** is a first line, `Paste this text?` (or `Paste this text with its control characters?` for Raw), then one `reason_line` per reason.
- **On Paste,** `scroll_to_live(term)` runs, then `ClientMsg::Paste` or `PasteRaw` is sent with the held text, and the dialog is closed as answered.
- **When the dialog cannot open,** because `open_dialog` refuses, the notice `Not pasted: another dialog is open.` shows.

- [ ] **Step 1: Write the failing tests** (test_support's app, a terminal view with `modes.bracketed_paste` set as needed):
  - `multi_line_paste_into_unbracketed_terminal_opens_the_dialog`: `paste_to(t, "a\nb", Plain)` sends nothing and opens `Dialog::Paste`.
  - `confirming_sends_the_held_text`: pressing Paste sends `ClientMsg::Paste { term: t, text: "a\nb" }`.
  - `cancel_and_escape_send_nothing`.
  - `enter_does_not_confirm`: Enter right after opening sends nothing, and the dialog stays open.
  - `first_tab_focuses_cancel`.
  - `bracketed_terminal_pastes_lines_at_once`.
  - `unknown_terminal_counts_as_unbracketed`: a term with no view → dialog.
  - `single_copied_line_is_trimmed`: `"ls\n"` sends `"ls"` at once.
  - `paste_while_a_dialog_is_open_is_not_sent`: with a `Dialog::Confirm` open → nothing sent, and the notice `Not pasted: another dialog is open.`
  - `middle_click_multi_line_asks`: drive `middle_paste` (or the pointer path test_support offers) with `"a\nb"` → dialog.
  - `raw_paste_sends_paste_raw_after_confirm`: `paste_to(t, "\x1b", Raw)` → dialog with Paste Raw → `ClientMsg::PasteRaw`.
- [ ] **Step 2: Run** `cargo test -p jetty-ui paste`. Expect it to fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p jetty-ui`. Expect everything to pass. Report the counts.
- [ ] **Step 5: Run the app sandboxed** (`docs/rules`, gui-checks: sandboxed XDG dirs, X11). Paste two lines into `bash --norc` with `bind 'set enable-bracketed-paste off'`, and check that the dialog shows the reason and the preview. Screenshot it for the review.
- [ ] **Step 6: Commit** `feat(jetty-ui): ask before a paste that could run lines or is large (#67)`.

### Task 6: The Paste Raw command

**Files:**
- Modify:
  - `crates/jetty-config/src/schema/keys.rs`: `PasteRaw => "paste_raw", "Paste the clipboard with its control characters kept.";` after `Paste`. It has no default chord.
  - `crates/jetty-ui/src/command.rs`: `Command::PasteRaw(TerminalId)`.
  - `crates/jetty-ui/src/command/specs.rs`: `PasteRaw: "Paste Raw", Some(Action::PasteRaw), |f| keys(f).map(Command::PasteRaw);`.
  - `crates/jetty-ui/src/menus/layout.rs`: `EDIT`, after `Paste`.
  - `crates/jetty-ui/src/menus/context.rs`: `PANE_MENU` and `SCRATCH_MENU`, after `Paste`.
  - `crates/jetty-ui/src/app.rs` and `app/commands.rs`: `pending_paste: Option<(TerminalId, PasteKind)>`. `Command::PasteRaw` requests the clipboard as `Command::Paste` does.
  - `crates/jetty-ui/src/app/keys.rs`: `paste_text` passes the pending kind.
  - `crates/jetty-ui/src/app/search.rs`: `pending_paste_after` takes the tuple.
  - `crates/jetty-ui/src/app/select_mode.rs` and `session.rs`: the type follows.
  - `docs/user/keyboard.md`: a `paste_raw` row in the action table, unbound, written the way other unbound actions are. If none exist, use "none".
- Test: `crates/jetty-ui/src/menus/tests.rs`, `crates/jetty-ui/src/command/tests.rs`, `crates/jetty-ui/src/palette.rs` tests and `crates/jetty-config/src/schema/keys.rs` tests.

**Interfaces:**
- Consumes: Task 5's `paste_to(term, text, kind)`.
- Produces: `Action::PasteRaw` and `Command::PasteRaw(TerminalId)`.

- [ ] **Step 1: Write the failing tests** (extend the existing tables, which list each menu's rows):
  - the Edit menu, pane menu and scratch menu rows include `("Paste Raw", Command::PasteRaw(t))` right after Paste;
  - `paste_raw` has no default binding and parses as a bindable action;
  - the palette lists Paste Raw;
  - `paste_raw_command_requests_the_clipboard_and_pastes_raw`: run `Command::PasteRaw(t)`, feed `Event::Paste("\x1b")`, and the paste dialog opens with kind Raw.
  - Search mode: Paste Raw while search is open puts the text in the query, as Paste does.
- [ ] **Step 2: Run** `cargo test -p jetty-ui -p jetty-config`. Expect the new tests to fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same command. Expect everything to pass. Report the counts.
- [ ] **Step 5: Commit** `feat(jetty-ui): Paste Raw command in the Edit menu, pane menus and palette (#374)`.

### Task 7: The Overview preview's paste

**Files:**
- Modify:
  - `crates/jetty-ui/src/overview/overlay.rs`: `Effect::Paste { term: TerminalId, text: String }`.
  - `crates/jetty-ui/src/overview/keys.rs`: `preview_routed`'s `Routed::Paste` arm pushes `Effect::Paste` instead of `check_paste` plus `Send`. It still pins via `paste_for` and still sets `typed`.
  - `crates/jetty-ui/src/app/overview.rs` (`overview_effects`): `Effect::Paste` calls `paste_with_mode(term, &text, PasteKind::Plain, bracketed)`. The mode `bracketed` comes from the previewed screen, the window's own view when `in_workspace(term)` and else `ov.preview_view`, as `OverviewState::screen` chooses. With neither, it is `false`.
- Test: `crates/jetty-ui/src/overview/overlay_tests.rs`, whose existing paste tests change to expect `Effect::Paste`, and `crates/jetty-ui/src/app/overview_tests.rs`.

**Interfaces:**
- Consumes: Task 5's `paste_with_mode`.

- [ ] **Step 1: Write the failing tests:**
  - Overlay: the preview's paste of `"rm -rf ~\n"` emits `Effect::Paste { term, text: "rm -rf ~\n" }`. Update the test at `overlay_tests.rs:~1048`.
  - App, `overview_preview_multi_line_paste_asks_when_unbracketed`: the streamed `preview_view` has bracketed off, so `"a\nb"` opens `Dialog::Paste`.
  - App, `overview_preview_paste_sends_when_bracketed`: `preview_view` has bracketed on, so `ClientMsg::Paste` is sent at once.
  - Overlay: Paste Raw's chord is not taken in the preview. Its chord is unbound by default, so bind it in the test and check that it does nothing there.
- [ ] **Step 2: Run** `cargo test -p jetty-ui overview`. Expect it to fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p jetty-ui`. Expect everything to pass. Report the counts.
- [ ] **Step 5: Commit** `feat(jetty-ui): the Overview preview's paste asks like the window's (#67)`.

### Task 8: Close

- [ ] **Step 1:** Run `scripts/check.sh`. Report every count.
- [ ] **Step 2:** Run a sandboxed GUI check of Paste Raw. Bind `paste_raw` in a sandbox config, copy `printf`-made text with an ESC in it, and Paste Raw into `cat -v`. Check that the dialog names ESC and that `^[` arrives. Screenshot it.
- [ ] **Step 3:** Run the whole-branch review (the sub-skill's final reviewer) against the spec, then fix what it finds.
- [ ] **Step 4:** Land with `scripts/land.sh` from the worktree. Then remove the worktree and the branch (`git -C /home/ben-page/Solutions/jetty worktree remove ~/Solutions/jetty-paste-safety`, `git -C /home/ben-page/Solutions/jetty branch -d plan/paste-safety`).
- [ ] **Step 5:** Comment on #67 and #374 with the landed sha and the protocol bump. The owner pushes; the issues close then.
