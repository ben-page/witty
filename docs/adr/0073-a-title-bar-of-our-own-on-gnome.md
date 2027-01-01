# 0073. winit draws a title bar that Witty fills in where the compositor draws none

- Status: Accepted
- Date: 2027-01-01
- Deciders: owner, Claude session
- Related: ADR-0038 (the winit fork), ADR-0041 (fonts of the chrome), ADR-0062 (licences of the download)

## Context
GNOME's compositor draws no title bars on Wayland: each window draws its own. Without one of its
`wayland-csd-adwaita` features, winit falls back to a plain frame with fixed colours, no title and no double click
(#574).

Those features draw the bar with `sctk-adwaita`. Its constructor runs `dbus-send`, and its title and buttons run
`gsettings`, `fc-match` and `dbus-send`, all on the window's thread, which waits for each. With `gsettings` made to
take 15 s, the first frame came after 15.4 s; with the title bar decided here it came after 0.4 s. Every
release up to 0.12.0 does this, and none has an option against it. The bar also follows the desktop's colour scheme, so
a dark Witty got a light one.

## Decision
- **The pinned winit fork draws the title bar itself.** It is used only where winit would have drawn its plain frame.
  It starts no process, opens no file and needs no font library. Where the compositor or the window manager draws the
  bar, as on KDE Plasma and X11, nothing changes.
- **Witty supplies the colours and a picture of the title** (`Window::set_title_bar`, `crates/witty-ui/src/title_bar.rs`).
  The title is laid out with the chrome's fonts, so a character that Inter lacks comes from the system's fonts as
  elsewhere.
- **The bar always has minimize, maximize and close, on the right.** GNOME's `button-layout` setting is not read.
- **`deny.toml` refuses `sctk-adwaita`,** so that no other crate can turn the feature on.

## Alternatives considered
- **winit's `wayland-csd-adwaita`:** the owner's first choice (2026-12-15), unless its helpers could hang a window. They
  can. It also adds 8 crates and about 490 KB to the stripped client; the bar decided here adds no crate and about
  21 KB.
- **A patched `sctk-adwaita`:** a second fork to maintain. Its text renderer has no fallback for characters the font
  lacks.
- **Witty draws the whole frame:** resize edges, shadow, tiling and the compositor's gestures would be Witty's to get
  right, and it still needs a change in winit.

## Consequences
- `witty-ui` depends on winit directly, at the version eframe locks, and uses two functions that only the fork has.
  Witty no longer builds with a stock winit. #564 can drop the fork only once upstream has something in their place.
- A title too long for the bar fades out at its end.
- With winit 0.31 the frame moves to the `winit-wayland` crate and a newer `smithay-client-toolkit`.
