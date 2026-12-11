# Paste safety and Paste Raw: design

Issues: #67 (paste safety), #374 (Paste Raw). Status: approved by the owner on 2026-12-11 (the approach and the
defaults below).

## Intent

A paste reaches the program today with no question asked. The server cleans it (`crates/jetty-vt/src/input/paste.rs`):
the bracket markers are removed, line breaks become CR, and every other control becomes a space. That stops pasted text
from typing a control. It does not stop pasted lines from running as commands when the program has not turned on
bracketed paste. It also does not stop a huge clipboard from being pasted by accident. And a paste can never deliver a
literal control character, even when the user wants one.

This work adds three things:

- one confirmation for a paste that could run commands or is very large;
- a fix for the common case of a copied single line that carries its line break;
- Paste Raw, a deliberate paste that keeps control characters and says which ones it keeps.

## Goals

- A paste with a line break, into a terminal whose program has not turned on bracketed paste, asks first.
- A paste larger than a threshold (64 KiB by default) asks first.
- A single copied line that ends in one line break is pasted without that line break, so it neither runs nor asks.
- Paste Raw delivers every control character as typed. It still keeps the clipboard from ending a bracket early. It
  asks first when the text holds controls, naming them.
- Each check has a setting, shown in the settings dialog.

## Non-goals

- Asking about line breaks when bracketed paste is on: the program then receives the text as a paste, not as typed
  lines.
- A "don't ask again" box in the dialog: the settings dialog turns a check off.
- Changing what an ordinary paste does with control characters: it keeps replacing them with spaces, silently.
- Bypassing bracketing for a program that asked for it.
- Closing the race between the window's view of the paste mode and the server's. The window decides from the mode in
  its last `TermUpdate`; a program that turns bracketed paste off in the same instant gets the paste unasked. The server
  still cleans an ordinary paste either way.

## Anti-goals

- A dialog on every multi-line paste into an agent CLI or an editor that brackets: that would train the reflex OK.
- A confirmation the habit "Tab, Enter" or a held Enter can accept.
- A paste that runs a command without the user having seen the dialog, when a check applies.

## Approaches

| Approach | Trade-off | Chosen |
|---|---|---|
| Ask on line breaks only when bracketed paste is off (Ghostty) | Asks exactly when lines would run as commands. Needs the window to know the target's paste mode, which `TermView` already carries. | yes |
| Ask on every multi-line paste (Windows Terminal) | Simple. But it nags on every paste into an agent CLI or editor, where the paste is safe. | no |
| Ask on control characters in an ordinary paste (kitty) | Ordinary paste already makes them harmless (spaces), so this asks about something that cannot happen. | no; Paste Raw asks instead |
| Large-paste threshold 5 KiB (Windows Terminal) or 16 KB (kitty) | Agent CLIs take pasted logs of that size routinely. 64 KiB still catches a wrong clipboard. | 64 KiB |
| Paste Raw as a flag on `Paste` | One message. But ADR-0029 adds new variants from 1.0 rather than flags. Before 1.0 a variant costs the same one version bump. | no: new `ClientMsg::PasteRaw` |

## Design

### Settings (`[paste]`, client only)

| Key | Type | Default | Meaning |
|---|---|---|---|
| `paste.confirm_line_breaks` | bool | `true` | Ask before a paste that holds a line break when the program has not turned on bracketed paste. |
| `paste.confirm_over_kib` | integer, 0 to 10240 | `64` | Ask before a paste larger than this many KiB. 0 turns the check off. 10240 KiB is `MAX_PASTE`. |
| `paste.trim_final_line_break` | bool | `true` | Drop one final line break from a paste that is otherwise a single line. |

- **Where they live.** A new `PasteSettings` section in `jetty-config` with `deny_unknown_fields`. It has one
  catalogue entry per key, in `Category::Terminal`, applying `Now`, with no preview. `docs/user/settings.md` gets a
  `[paste]` section. The catalogue tests check the entries against the loader and that doc.
- **What reads them.** Only the window reads these settings. The server never does.

### What counts

- **A line break** is `\n` or `\r`, the bytes the encoder treats as line breaks. A pair `\r\n` is one line break.
- **The trim.** When `trim_final_line_break` is on, the text ends in exactly one line break (`\n`, `\r` or `\r\n`),
  and no other line break precedes it, that final line break is dropped. Trimming happens before the other checks.
  So a copied `ls -la⏎` is pasted as `ls -la` and asks nothing.
  - The trim applies to ordinary paste only. Paste Raw is literal.
  - A text that is only a line break becomes empty. An empty paste is still sent: with bracketed paste on, the
    program sees an empty bracket, as today.
- **The paste mode.** The paste mode is the target terminal's `TermView::modes.bracketed_paste`. When the window holds
  no view for the target, it counts as off, so the window asks.
- **Large.** The text, after the trim, is larger than `confirm_over_kib × 1024` bytes. A text over `MAX_PASTE` is
  refused as today ("Not pasted: …"), before any dialog.
- **Controls, for Paste Raw.** Every C0 control except tab, `\r` and `\n`, plus DEL, plus C1 (U+0080 to U+009F).
  Tab and line breaks are not counted: line breaks have their own check.

### When the window asks

- **Ordinary paste** asks when either is true:
  - `confirm_line_breaks` is on, the text holds a line break, and the paste mode is off;
  - the large check fires.
- **Paste Raw** asks when the text holds a control, whatever the settings. It also asks when either ordinary check
  fires.
- **One dialog per paste.** It lists every reason that applies.

### The dialog (`Dialog::Paste`)

The dialog looks like the re-run dialog and uses its frame: the question, a scroll box with the text, and two
buttons.

- **The question names the reasons**, one line each:
  - `12 lines, and the program has not turned on bracketed paste: each line may run as a command.`
  - `240 KiB.`
  - Paste Raw: `3 control characters (ESC, Ctrl+C), sent as typed.`

  Line counts follow the trimmed text. Sizes are in KiB, rounded up.
- **Naming controls.** Distinct controls are listed in order of first appearance, at most five, then `…`. The
  names are:
  - `NUL` for 0x00;
  - `Ctrl+A` to `Ctrl+Z` for 0x01 to 0x1A;
  - `ESC` for 0x1B;
  - `Ctrl+\`, `Ctrl+]`, `Ctrl+^` and `Ctrl+_` for 0x1C to 0x1F;
  - `DEL` for 0x7F;
  - `U+0080` to `U+009F` for C1.

  The count is the total number of control characters, not distinct ones.
- **The preview.** The text, built once when the dialog opens, never per frame:
  - Line breaks (`\n`, `\r`, `\r\n`) show as breaks, and tab shows as is.
  - C0 and DEL show in caret notation (`^[`).
  - C1 shows as `<U+009B>`.
  - The preview is cut to its first 200 lines or 16 KiB, whichever comes first, followed by a line
    `… N more lines` (`… 1 more line` for one, or `… N more KiB` when the cut falls mid-line). When all that is left
    is a final line break, there is no such line.

  The re-run dialog's `visible_controls` is extended or a sibling is added. Its existing callers keep their current
  output.
- **The buttons.**
  - The buttons are **Paste** (or **Paste Raw**) and **Cancel**.
  - The user opened this dialog, so it is armed at once.
  - As in every dialog that asks before doing something, Enter has no default. The first Tab focuses Cancel. Escape
    cancels.
- **On Paste,** the held text is sent as `ClientMsg::Paste` or `ClientMsg::PasteRaw` to the terminal that was the
  target when the paste was asked for, and that terminal returns to its live screen. If the terminal has closed
  meanwhile, the server's existing handling of an unknown terminal applies.
- **On Paste, the check runs again** on the held text (not trimmed again), with the terminal's paste mode and the
  `[paste]` settings as they are now, the mode looked up where the paste came from (the window or the Overview's
  preview); a reason the question did not show rebuilds the question in place, keeps the dialog open and sends
  nothing, so a program that turned bracketed paste off meanwhile cannot run the lines unwarned.
- **On Cancel,** nothing is sent.
- **When another dialog is open,** the new one cannot open (`open_dialog` refuses). The paste is then not sent, and the
  notice `Not pasted: another dialog is open.` shows.

### Paste paths

- **Every paste path goes through one function,** which trims, checks, and either sends the paste or opens the
  dialog. The paths are:
  - the Paste action and command (keyboard, Edit menu, context menu, palette);
  - middle-click PRIMARY paste;
  - Paste Raw.
- **The Overview's preview** has its own paste path (`overview/keys.rs`, `preview_routed`), which pins the
  terminal and today sends `ClientMsg::Paste` itself. It hands the text to the window instead (a new
  `Effect::Paste { term, text }`), and the window runs the same function. The paste mode comes from the previewed
  terminal's screen (`OverviewState::screen`: the window's own view for a terminal in its workspace, else the streamed
  `preview_view`); with neither, it counts as off. The dialog is the window's paste dialog, as the Overview's other
  dialogs become window dialogs (`app/overview.rs`). Paste Raw is not offered in the preview, whose routing passes only
  Paste and the Overview's chord (my call: the preview is for quick replies, and Paste Raw stays one click away in the
  terminal's own window).
- **Search and select mode** keep taking a paste into their own field as today; the checks apply only to a paste bound
  for a terminal.
- **Paste Raw is routed like Paste.** It asks the clipboard the same way, and the window remembers which kind is
  pending, so `pending_paste` holds the terminal and the kind. When a mode takes the clipboard text into its own field,
  it takes Paste Raw's text the same way.

### Paste Raw command

- **`Action::PasteRaw`** has the config name `paste_raw` and the description "Paste the clipboard with its control
  characters kept." It has no default binding.
- **`Command::PasteRaw(TerminalId)`** and its `CommandId` are added.
- **Where it appears.**
  - The Edit menu and the terminal's context menu show it right after Paste, under the label **Paste Raw**.
  - The palette lists it.
  - It is enabled wherever Paste is.

### Wire

- **The message.** `ClientMsg::PasteRaw { term: TerminalId, text: WireText<MAX_PASTE> }`. It is capped and refused
  over the cap exactly like `Paste`, in the same frame cap.
- **The version.** `PROTO_VERSION` becomes main's current version + 1, with a changelog line in `lib.rs`. At the time
  of writing that is 24 → 25.
- **The tests.** The new variant is added to the round-trip samples and the golden tests, as the wire-boundary rules
  require.
- **Dispatch.** The server dispatches `PasteRaw` wherever it dispatches `Paste`, with the same reach and the same
  observer, panic and Overview handling. The exhaustive matches will name each place.

### Encoding (server, `jetty-vt`)

- **The encoder.** `encode_paste_raw(modes, text, out)` sits beside `encode`, in `input/paste.rs`. `jetty-term`
  exposes it as `Terminal::encode_paste_raw`.
- **Bracketing.** With bracketed paste on, the body is wrapped in `ESC [200~` … `ESC [201~`, even when it is empty,
  as `encode` does.
- **The body.** The body is the text's bytes unchanged, with one exception: every occurrence of four markers is
  removed, with bracketed paste on or off. The markers are `ESC [200~`, `ESC [201~` and their C1 forms
  `U+009B 200~`, `U+009B 201~` (U+009B is UTF-8 `c2 9b`), exactly these byte forms. A parameter variant such as
  `ESC [0201~` is not recognised; it still needs an ESC or a U+009B, which the dialog names first.
- **The invariant.** The body never contains a marker, including one that a removal rebuilds, for example
  `ESC [20` + `ESC [201~` + `0~`. Removal repeats until none is left. This is the paste-jacking guard: the clipboard
  cannot end the bracket.
- **What stays literal.** Line breaks are kept as they are, not turned into CR. C1 stays as its UTF-8 bytes.
- **Tests.** An exhaustive test over the 7-bit alphabet (`ESC`, `[`, `2`, `0`, `1`, `~`, `a`), every string up to
  length 8, checks the invariant, and checks that the body equals the input when the input holds no marker. A seeded
  test of 200 000 strings of length 12 to 40, built from marker fragments of both forms, checks the body against an
  oracle that removes markers until none is left. There is no proptest dependency in the workspace, and none is added.

## Left to the builder

- The exact module layout of the paste check: a pure function in `jetty-ui`, for example `paste_check.rs`, taking the
  text, the kind, the paste mode and the settings, and returning send-or-ask with the reasons. It is unit-tested
  without egui.
- The dialog's exact copy beyond the lines above, and how it lays out the reasons.
- How `pending_paste` carries the kind.
