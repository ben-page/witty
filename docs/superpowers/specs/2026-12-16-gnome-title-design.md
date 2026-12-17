# A title on Wayland without waiting for desktop helpers

Issue #574 stays open. The feature stays off until the frame can open, change theme and redraw without
starting a process. This is a proposal for review. It gives no approval to publish a fork or change a pin.

## What the user sees

When the compositor asks the window to draw its own title bar, show the title Witty already sends.
A named workspace shows `<name> | Witty`. An empty window or a blank name shows `Witty`. A rename or
workspace switch changes the title. Switching tabs in the same workspace keeps it. This follows
`ClientApp::sync_title` and `WindowTitle`. It corrects the earlier assumption that the tab names the window.

Match the light or dark chrome of the window. Keep the compositor's own frame where it supplies one.
Leave X11 alone. Keep resize, move, maximize, close, fullscreen and decoration preferences working.
Add no setting, server query or protocol field.

## Why the stock feature cannot ship

At Witty revision c711c4a4 the patched winit 0.30.13 (59f34f67) calls the Wayland window's
`configure` under the window state lock on the event thread. For client decorations it creates a frame
before returning. Server decorations skip that constructor. With `wayland-csd-adwaita`, the path through
sctk-adwaita 0.10.1 includes all these calls.

| Where | What waits |
|---|---|
| Automatic frame theme, also when resetting an existing frame to automatic | dbus-send for color scheme |
| Title renderer creation | gsettings for title font, then fc-match for a font file |
| Button creation | dbus-send for button placement |

Each call waits for child output. A 100 ms D-Bus reply deadline cannot bound the life of a stalled process.
Even an explicit theme leaves the font and button calls. Sending a theme after the first frame is too late
to protect creation. A timeout on the event thread would still delay input and redraw.

## Proposed implementation

1. Give the frame library a construction path that needs only values already in memory. Use its bundled
   Cantarell face with the default size and its built-in button layout. Skip system font discovery, font
   file mapping and layout queries entirely. Use a deterministic light fallback for an unspecified theme,
   including the first configure and a later reset. Explicit light and dark still apply. Every frame
   recreation, including a return from server decorations, takes the same path.
2. Prefer an upstream release with this behavior available by configuration. If that needs time, a small
   reviewed patch to sctk-adwaita can make these defaults unconditional for Witty's build. That route costs
   a second maintained pin. Keep winit's existing #564 fix. Check the resolved sources and features with
   `cargo tree` before enabling anything. A feature that another dependency can silently turn back on
   cannot enforce the rule. Require a review of the pin, source, license and exit condition first.
3. In witty-ui use the existing chrome darkness decision (`ChromeColors::dark`). For a Wayland window,
   send an explicit egui `ViewportCommand::SetTheme` on first use and on changes, including a return to
   the previous scheme. Keep the last value per window. Use the actual window backend, since an X11
   window can run inside a Wayland session. Avoid a new OS probe on the render path. egui-winit 0.38
   forwards this command to winit. The Wayland backend remembers the choice even without a client frame.
   Verify that the first redraw applies the choice, including the title text color. If the initial light
   frame flashes on dark startup, supply the choice before first configure or keep the feature off.
4. Keep the existing title command and change detection. No second copy of the workspace name is needed.
   Reuse the same frame policy for secondary windows. Test any window that can appear before settings load.
5. Declare any direct dependency at the workspace root and opt in from the client composition root.
   Put the dependency rationale, size and maintenance evidence in the implementation commit and on #574.
   Replace a temporary patch only after the same tests pass against its replacement.

The trade is desktop customization. The default buttons can be on the wrong side for a user who moved
them. The bundled font can lack characters in a workspace name. Test that before accepting the trade.
If coverage is inadequate, use a prepared font supplied from memory or defer the feature. Do not put
font discovery back in the frame. Asynchronous desktop preferences would need per-window updates,
cancellation and a way through winit to replace the font and layout. They are outside this proposal.
A Witty-drawn bar would also take on hit testing, accessibility and compositor gestures.

## Evidence needed before enabling

- Start from the existing title command tests in `crates/witty-ui/src/app/chrome.rs`. Use the same
  window across a rename, workspace switch, tab switch and detachment. Check the commands and what
  is painted. Exercise light, dark, light again, repeated unchanged frames and two separate windows.
- In an isolated test environment put stand-ins for the three helpers first on PATH. Each records its
  name and waits on a test-controlled pipe. Use a parent deadline, release the pipe on every exit and
  reap the test processes. Confine the stand-ins to the client under test. First show the stock build
  reaches the stand-ins, allowing each one through in turn. For the candidate require zero invocations
  and a responsive window through startup, theme reset, title change and frame recreation.
- Run `scripts/gui-check-raise.sh --mutter` with separate XDG directories. Capture the first frame and
  later light and dark frames, focused and unfocused. Check accented, non-Latin and long names, scaling,
  narrow widths and the window controls. Compare with the unmodified build on KWin with server
  decorations and on X11. Save screenshots with the test results. A real GNOME session remains the
  owner's check on #574. A source inspection cannot establish visual behavior.
- Run `scripts/check.sh`, including cargo deny. Repeat the release size and dependency comparison on
  the actual candidate. Keep #574 open if these checks or the dependency decision are outstanding.

## Trial measurements

On c711c4a4 the stock feature added ab_glyph 0.2.33, ab_glyph_rasterizer 0.1.10, arrayref 0.3.9,
owned_ttf_parser 0.25.3, sctk-adwaita 0.10.1, strict-num 0.1.1, tiny-skia 0.11.4 and tiny-skia-path
0.11.4. The locked cargo deny check passed advisories, bans, licenses and sources.

| Release client in bytes | Current | Stock feature | Increase |
|---|---:|---:|---:|
| With release debug information | 252,454,048 | 255,199,824 | 2,745,776 |
| After strip | 26,026,464 | 26,517,600 | 491,136 |

The blocking calls were identified in source. The trial stopped before windowed testing.
