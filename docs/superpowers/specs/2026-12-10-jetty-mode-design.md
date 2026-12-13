# Jetty mode: menu chords on Ctrl and Alt: design

Status: approved by the owner on 2026-12-11, after brainstorming on 2026-12-10 and 11; the approach (stages, after
review plans 16 and 17) and the looks are the owner's picks. Decisions marked **(owner)** are the owner's; those marked
**(call)** were proposed in the conversation and not objected to, or made while writing this; the owner approved the
document with them listed.

## Intent

Keyboard users want quick chords, typed as Ctrl+key then a second key. Mouse users want every command in the menus.
The two become one system: **the menus are the chord map.** Ctrl+T opens the Tab menu and N runs New Tab, so the
letters a mouse user sees in Tab › New Tab are the chord a keyboard user types.

A terminal cannot take Ctrl+letter or Alt+letter for itself without taking them from the program inside (bash's
Ctrl+W deletes a word; fish's Alt+E edits the command line). Zellij takes Ctrl+letter and offers a "locked" mode that
gives the keys back. Jetty does the same, but the switch reads the other way, like Num Lock: **Jetty mode on** means
Jetty's keys work; **off** means every key goes to the program.

## Vocabulary

- **Jetty mode**: on or off, for the whole app (every window). Never "lock" in the UI: "locked" means the opposite in
  Zellij, the web's Keyboard Lock API and VM keyboard capture. **(owner)**
- **Menu letter**: the letter shown on a top menu or an entry. Since stage 1 every built-in letter is set explicitly
  where its entry is built (`menus/tree.rs`). The top menus are File, Edit, Pane, Tab, Workspace and Help (f, e, p, t,
  w, h); there is no Window menu since `6b385262`.
- **Menu chord**: a chord modifier plus a top menu's letter, then entry letters: Ctrl+T, N.
- **Chord modifier**: Ctrl or Alt, the keys that start a menu chord.
- **Direct shortcut**: a one-press binding in `[keys]` (Ctrl+Shift+T, Ctrl+Comma, F12, ...).

## Behaviour

### Jetty mode on

- **Ctrl+letter and Alt+letter, where the letter is a top menu's, open that menu** exactly as menu mode opens it
  today (`MenuBarMode::Open([top])`, letters shown, breadcrumb). **(owner)**
- **The next key picks an entry by its plain letter**, as in menu mode and Zellij; a submenu takes a further letter.
  Ctrl+T then N runs New Tab: you let go of Ctrl first. **(owner)** Shift is ignored on these keys. **(call)**
- **A Ctrl or Alt key in a menu opened by a chord closes the menu and goes on to the program.** **(owner)** So
  Ctrl+T then Ctrl+C sends Ctrl+C, and a bash user's Ctrl+P Ctrl+P loses only the first press to the Pane menu. No
  letter has to be banned inside menus for this.
- From then on it is menu mode: arrows, Enter, Esc backing out one level, a wrong key ignored, key repeats ignored, all
  as today (`docs/user/keyboard.md`, Menu mode).
- **Ctrl+letter or Alt+letter that is no top menu's letter goes to the program**, as today. Ctrl+C, Ctrl+D and
  Ctrl+Z can never be top menu letters (see Configuration), so they always reach the program. **(call)**
- **Ctrl+Alt+letter is never a menu chord**: Windows reports AltGr as Ctrl+Alt, and AltGr types characters (€, @) on
  many layouts. Ctrl+Shift+letter and Alt+Shift+letter are not menu chords either. **(call)**
- **No Ctrl+Shift fallback.** **(owner)** Ctrl+Shift+letter stays the home of the direct shortcuts.
- **Direct shortcuts keep working** alongside the menu chords. **(owner)**
- **The Alt tap** (enter menu mode with a lone Alt press) stays, for browsing with the arrows. **(call)**
- Jetty's shortcuts are matched before the kitty keyboard protocol or modifyOtherKeys encode a key, as today, so a
  program that asked for precise keys still does not see Ctrl+T.
- While an input method shows a preedit, keys go to the input method (today's rule, unchanged).

### Jetty mode off

- **Every key that would reach a terminal goes to the program**: menu chords, the Alt tap and every direct shortcut
  (copy and paste, F12, Ctrl+Tab, font size, Shift+PageUp included) are off. **(owner: "the lock disables our
  commands")**
- **The one exception is the Jetty mode toggle itself**, which works in both states.
- **The mouse still does everything**: the menus, the right-click menus, the pill, tabs, selection, middle-click
  paste. **(owner)**
- Surfaces that own the keyboard while open keep their keys: dialogs (the palette and Settings included), the search
  bar, select mode, resize mode and the Overview's list and search box (its preview is a terminal: Ctrl+F there opens
  File, as over a pane). Jetty mode decides only what a key does when it would otherwise reach a terminal. **(call)**
  Since the shortcuts that open those surfaces are off, they are reached with the mouse.

### Toggling

- **The `toggle_jetty_mode` action**, default **Ctrl+Shift+L**, bindable like any action. **(call: Ctrl+G, Zellij's
  key, is taken by Claude Code (prompt in an editor) and is Emacs's cancel)**
- **Clicking the pill** toggles it. **(owner: visible on the top bar)**
- A check entry, **Jetty Mode**, in the Edit menu. **(call)**
- **App-wide**: one state for every window, and a change shows in every window at once. **(owner)**
- **Remembered across restarts.** **(call)**

### The pill

- The pill shows the state in words, never a bare padlock, which reads both ways. **(call)**
- **Look (owner, from mockups, 2026-12-11):** the text `Jetty mode` in a pill at the right of the menu bar, left of
  the Overview button, with about twice today's spacing between them (about 22 px). On: a muted fill only a shade
  off the bar's and soft text (mockup: fill `#2a3138`, text `#b7cbdd` on a `#212225` bar). Off: no fill, a faint
  outline and dim text (mockup: outline `#313236`, text `#6f717a`). Real colours are derived from the colour scheme
  like the rest of the chrome. Mockup: `.superpowers/brainstorm/4143355-1796998689/content/jetty-mode-pill-v2.html`
  (option A1).

### Hints

Settled from mockups with the owner on 2026-12-11 (`.superpowers/brainstorm/4143355-1796998689/content/`, in the main
checkout, not in git: `jetty-mode-hints-v2.html` for the states, `jetty-mode-hints-v3.html` option A for the lit look
and the popup). The goal is that **nothing moves or pops when Ctrl or Alt is pressed**. **(owner)**

- **Letters always show, faint**: a small boxed badge before every top menu title, and before every entry in a menu
  opened with the mouse, while Jetty mode is on. **(owner)** (Mockup: 1 px outline `#3d3e43`, letter `#7b7d86`.)
- **Holding Ctrl or Alt lights the bar's letters in place**: only their colours change, to a stronger look (mockup:
  fill `#2c3742`, 1 px border `#7d9bb8`, letter `#e6f1fc`); they return to faint on release. **(owner)** They light
  after about 150 ms of holding the modifier alone, so typing Ctrl+C does not flicker them. **(call)**
- **A menu opened by a chord** (or the Alt tap) shows its entries' letters lit; the title's letter stays lit while it
  is open. A disabled entry's letter stays faint. **(owner)**
- **Menus are darker** than today, about the terminal's shade, with a deeper shadow, so the lit letters read on them
  as they do on the bar (mockup: menu `#19191c`, highlight `#26272b`, shadow `0 8px 22px rgba(0,0,0,.7)` and a 4 %
  white edge, on a `#1b1c1f` terminal). **(owner)** Every drop-down and context menu takes the same look, so the
  menus stay one style. **(call)**
- **Jetty mode off**: the badges are hidden but keep their space, so the titles do not shift when Jetty mode
  toggles. **(owner: no movement; the kept space is a call)**
- **Setting `[menus] hints`**: `"always"` (the default, as above) or `"never"` (no faint letters in the bar or in a
  menu opened with the mouse; a menu opened by a chord still shows its letters lit, since you need them there).
  **(owner: always/never)**
- Every colour above is a mockup value on the default dark scheme; real colours derive from the colour scheme like
  the rest of the chrome, and must keep the chrome's minimum text contrast.

### Configuration

- **Every shortcut is configurable, the menu letters included**: each top menu's letter and each entry's letter.
  **(owner)** An app that needs Ctrl+W is answered by moving the Workspace menu's letter, not only by turning Jetty
  mode off.
- **`[menus] chord_modifiers`**: `["ctrl", "alt"]` (the default), `["ctrl"]`, `["alt"]` or `[]`. A fish user can give
  Alt back to the shell and keep chords on Ctrl. It replaces `[menus] alt_letters`, which is removed. **(call)**
- **Refused as top menu letters: `c`, `d`, `z`.** Reported like any other `[keys]` error. **(call)**
- **A `[keys]` chord that equals a chord modifier plus a top menu letter is a clash**, reported like the existing
  clashes (for example `alt+t` while Tab's letter is `t` and Alt is a chord modifier). **(call)**
- **`menu_mode` loses its default chord (Ctrl+Shift+Space)**; the action stays bindable. Ctrl+Shift+Space is also
  taken by fcitx5 and IBus. **(call)**
- **Letters are a promise.** They were derived from labels until stage 1; as chords they are muscle memory. The
  built-in letters are chosen on purpose and set explicitly (plan 16's `CommandSpec` letter) and stay pinned by the
  existing snapshot test (`built_in_letters_are_pinned`). A letter never moves because of window state (already the
  rule: an entry that cannot run is greyed, not removed). **(call)**

### Settings and Help

- **The shortcuts move into Settings** as an editable Keyboard page: every command with its menu path, its letters
  and its direct shortcut, editable, with clashes shown where they are. **(owner)**
- **Help › Keyboard Shortcuts opens that page** instead of its own dialog. **(owner)**

### First run

- **Jetty mode starts on.** **(owner)**
- **The first run shows a choice**: Jetty keys on (the default) or a classic terminal (Jetty mode off). It explains
  what Jetty mode takes from the program (Ctrl+F, Ctrl+E, Ctrl+P, Ctrl+T, Ctrl+W, Ctrl+H and the Alt letters with the
  default letters), the toggle and the pill, and that any key can be rebound, menu letters included. **(owner)**
- Closing it without choosing keeps Jetty mode on. **(call)**
- This replaces issue #83 (a keyboard-first or mouse-first preset). **(call)**

## Goals

- Every menu command is reachable by a menu chord, and every menu chord is visible in the menus.
- One switch, visible on the top bar and clickable, gives every key to the program.
- Every key Jetty takes can be moved.

## Non-goals

- **Capture mode** (switch Jetty mode off by itself for programs that want every key). Future work: #405, with the
  detection notes below.
- macOS. The chord modifier there is probably Cmd; decide it with #22.
- A separate which-key popup: the menus are the popup.
- VS Code style sequences on arbitrary keys (Ctrl+K Ctrl+S). Chords are menu paths; direct shortcuts are one press.
- Per-window or per-terminal Jetty mode. **(owner: whole app)**

## Anti-goals

- Ctrl+C, Ctrl+D or Ctrl+Z not reaching the program while Jetty mode is on.
- A new user losing keys without being told: the first run says what Jetty mode takes and how to give it back.
- A chord that does different things depending on the focused terminal or the window's state.
- A rebinding that silently breaks when a label is renamed: configured letters attach to stable command names, never
  to labels.

## Constraints

- **One client process per window** (ADR-0014): an app-wide, live state cannot live in one window's memory. **(call)**
  The server holds Jetty mode and tells every window when it changes; it is remembered across restarts. Where it is
  stored (the server's own state or `ClientState`) is the builder's choice. v1 is a private release candidate, so the
  protocol takes the new messages without compatibility machinery.
- `jetty-core` stays pure; key routing stays in `jetty-ui`, which already runs every event through menu mode before
  the shortcuts and the terminal (`app/menu_mode.rs`).
- Configured letters need stable command names. Entries today are built by hand in `menus/entries.rs` and known only
  by label. Plan 16's `CommandId` provides the names, which is why configurable letters wait for it.

## Approaches

1. **The single list of commands (#215) first, then everything on top.** The correct end state, but the largest
   single step, and nothing of the new behaviour can be tried until it lands.
2. **Layer Jetty mode onto today's menus; #215 later.** The cheapest, but configured letters would be keyed by label
   (a rename breaks a config) and the Settings page would be a ninth copy of command data. Works against #215.
3. **Stages (picked by the owner).** Behaviour first with fixed letters, then the configurable parts, with the single
   list of commands in between or before. Ends where 1 ends, and the behaviour can be tried before the configurable
   parts exist.

**Order (owner, 2026-12-10): after review plans 16 and 17.** Plan 16 (`2026-12-10-review-16-ui-commands.md`) is #215:
it adds `CommandId`, `CommandSpec` and `WindowFacts`, and moves menu mode to `menus/mode.rs`. Plan 17
(`2026-12-10-review-17-ui-app-split.md`) rewrites key routing (`KeyMode`, `InputOwner`). Both rework the files Jetty
mode changes, so Jetty mode is built on what they leave, and both run as written (plan 16 keeps its "menu letters not
changed" rule; Jetty mode changes letters afterwards). The stage that was "#215" is plan 16, so Jetty mode has two
plans of its own.

## Stages

### Before: review plans 16 and 17, as written

### Stage 1: the behaviour, with built-in letters

Built on plan 16's `CommandSpec` (its `key` field holds the explicit letters) and `WindowFacts`, and on plan 17's
input routing, where Jetty mode decides what a key does when it would otherwise reach a terminal.

- Jetty mode: state held by the server and broadcast, remembered, `toggle_jetty_mode` (Ctrl+Shift+L), the Edit menu
  entry, the pill (look settled, above).
- Jetty mode off turns off every key Jetty takes from a terminal, except the toggle.
- Menu chords on Ctrl and Alt; `[menus] chord_modifiers` replaces `alt_letters`; the AltGr and Shift rules; plain
  letters after the chord, a Ctrl or Alt key closing the menu and going to the program.
- The hints as settled above: faint letters always, lit while Ctrl or Alt is held, darker menus, `[menus] hints`.
- The built-in letters reviewed and set explicitly (no `c`, `d`, `z` at the top), pinned.
- `[keys]` clashes with menu chords reported; `menu_mode` loses its default chord.
- Jetty mode starts on. The first-run screen waits for stage 2.
- `docs/user/keyboard.md` and `docs/user/settings.md` rewritten for Jetty mode (the Window menu goes from the guide).

### Stage 2: the configurable parts

- Stable, config-facing command names, from plan 16's `CommandId`.
- Configurable menu letters, keyed by those names, with the `c`/`d`/`z` refusal and clash reporting.
- The Keyboard page in Settings (replaces the line "Shortcuts are in config.toml under [keys]."); Help › Keyboard
  Shortcuts opens it.
- The first-run screen; close #83.
- The looks of the Keyboard page and the first-run screen are both settled from mockups with the owner before stage
  2's plan is written.

## Left to the builder

- Where Jetty mode is stored, and the protocol messages' shape.
- The config format for menu letters (stage 2), within: stable names, every problem reported at its line, clashes
  checked within a menu level and against `[keys]`.
- Which built-in letters change in stage 1, within the rules above; the change goes to the owner in the stage 1 plan.
- The lighting delay's exact value (about 150 ms).
- How "first run" is detected.

## Future: capture mode

Notes for the issue. Signals that a program wants every key, best first:

1. It turns on the kitty keyboard protocol (Neovim, Helix, Kakoune, Claude Code) or modifyOtherKeys (Vim, Emacs).
   Works over SSH, since the request comes through the connection.
2. Its name, from the foreground process group that Jetty already reads from `/proc` for agents (emacs, nvim, tmux,
   zellij, screen). Fails over SSH.
3. It switches to the alternate screen. Weak alone: `less` does too.
4. The user turns Jetty mode off every time a given program starts; Jetty offers a rule once.

None says which keys a program uses, so detection proposes per-program rules for the user to confirm; it cannot
decide which chords to give up.

## Related issues

#215 (the single list of commands: review plan 16), #405 (capture mode), #83 (replaced by the first run), #87, #130,
#213, #218 (menus and input precedence), #22 (macOS).
