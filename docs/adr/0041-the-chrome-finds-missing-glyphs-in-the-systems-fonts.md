# 0041. The chrome finds missing glyphs in the system's fonts, through egui's provider, guarded

- Status: Accepted (2026-12-12)
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
The window's chrome draws its text with egui, whose fonts are Inter (bundled) and egui's defaults (Ubuntu Light,
Hack, Noto Emoji, emoji-icon-font). None of them has Chinese, Japanese or Korean glyphs, nor Arabic, Devanagari, Thai
and other scripts, so such text showed as boxes: terminal titles in the tab bar and the Overview, the search bar's and
the Overview's search box's queries (which an input method types since #161), dialogs. The grid is not affected: it
draws with its own font chain. Issue #471.

egui 0.38 asks a `FontProvider` for a font when no installed font has a character, once per character, and appends
the font it returns to the family's fallback chain. `egui_system_font_provider` (egui's own crate, which eframe's
`system_fonts` feature installs) answers from the system's font fallback by script and locale (fontconfig loaded at
run time, DirectWrite, CoreText, through `fontique`) and maps the font file instead of copying it. It scans the
system's fonts on its own thread when made; a lookup before the scan ends waits for it. That scan's result is taken
with an `expect`, so a scan thread that panicked would panic the UI thread at the next missing character. Measured
on the owner's machine: the scan takes about 190 ms of CPU; the first frame that needs CJK takes about 47 ms (the
fonts found and mapped), later ones 60 µs; about 2 MB of private memory for the scan's list, and the font's pages
shared through the page cache.

## Decision
- **egui's system font provider** finds the fonts for what the chrome's fonts lack. `jetty-ui` depends on
  `egui_system_font_provider` directly; eframe's `system_font_fallback` is off, so eframe installs no unguarded one.
- **It reaches egui only once its scan is done.** `SystemFonts` (`crates/jetty-ui/src/system_fonts.rs`) makes it on
  a background thread, asks it once there (which waits for the scan), and the window gives it to egui
  (`add_font_provider`) at the first frame after; the window checks without blocking. Until then a missing character
  draws as a box, and the frame after the provider arrives draws it again (egui rebuilds its fonts, and the layout
  caches see the atlas reset).
- **A panic in it never reaches the window.** `Guarded` answers no font (a box) for a lookup that panics, logs a
  warning, and asks the provider nothing after that. A provider that panics while it is made or warmed, or whose
  thread cannot start, is never given to egui.

## Alternatives considered
- **eframe's `system_fonts` feature as is.** The same provider, unguarded: a CJK character in the first frames waits
  for the scan on the UI thread (about 190 ms), and a panicked scan thread closes the window.
- **Jetty's own provider asking `fc-match` per missing script.** No new crates, but Linux only (Windows and macOS each
  need their own), a subprocess on the UI thread at the first lookup (about 50 ms), and either a copy of the font in
  every window's memory (17 MB for the font fontconfig picks on the owner's machine; one process per window,
  ADR-0014) or new `unsafe` mapping code and a direct `memmap2` dependency.
- **Bundling a CJK font.** 10 to 20 MB in the binary, one regional glyph style for every locale, and no other script.

## Consequences
- Six crates join the lock: `egui_system_font_provider`, `fontique`, `parlance`, `poll-promise`,
  `yeslogic-fontconfig-sys` and `objc2-core-text` (macOS only). `cargo deny` passes.
- Every window scans the system's fonts once, on a background thread, at start.
- The first lookup for a new script still runs on the UI thread (the provider interface is synchronous): a one-time
  pause of tens of milliseconds.
- A mapped font file truncated in place while the window runs could end the process, as for the grid's fonts, which
  cosmic-text maps the same way. Package managers replace font files rather than truncating them.
- A provider that panicked stays off until the window restarts: the characters it would have found draw as boxes.
