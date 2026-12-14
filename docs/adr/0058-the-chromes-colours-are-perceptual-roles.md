# 0058. The chrome's colours are perceptual roles

- Status: Accepted; revised 2026-12-13
- Date: 2026-12-13
- Deciders: owner, Claude session

## Context

Jetty's chrome (menu bar, tab bar, tabs, buttons, fields, dialogs, the activity panel, the Overview) takes its colours
from the terminal's colour scheme. They used to be the background mixed a fixed fraction toward the foreground in sRGB.
Equal sRGB fractions are not equal perceived steps: the same 8 % is a large step on a light scheme and almost nothing
on a dark one, and a hue changes it again, so controls barely separated from their bars on dark schemes. Only text was
guarded (WCAG 4.5); fills and edges were not. The owner asked for more contrast everywhere, borders on controls, and
colours that look equally strong on dark and light schemes and across hues (product spec §7.10).

## Decision

- **Every chrome fill and edge is a role** in `ChromeColors` (`crates/jetty-ui/src/chrome/colors.rs`), computed once
  per scheme change by the role engine (`chrome/roles.rs`, `roles/headroom.rs`, `roles/accent.rs`) over OKLab
  (`chrome/oklab.rs`, Björn Ottosson's published matrices; no dependency). Painters read roles; they never mix colours.
- **A role is a signed lightness step from its parent surface**, with the background's hue kept at reduced chroma (0.5
  for surfaces, 0.35 for edges): raised is lighter, recessed darker, on dark and light schemes alike. Light schemes
  scale edges and scroll bars by 1.15.
- **Fold:** a step with no room (raised past lightness 0.97 on a near-white surface, recessed on near-black) goes the
  other way, smaller. Near-white schemes (crisp-light, solarized-light) fold like white: the menu bar and dialogs sit
  slightly darker than the terminal.
- **Minimum gaps:** each role keeps an OKLab ΔL of at least 0.015 (`MIN_SURFACE_GAP`) from the surfaces it must stand
  apart from (its `apart` list), and each edge at least 0.06 (`MIN_EDGE_GAP`) from the fill inside it and the surface
  outside it; edges step toward the text side. Pointer states keep the gap from their rest fill, folding away from the
  text where there is no room toward it.
- **One recessed depth** for the tab bar, the settings pane and the Overview sheet (owner: about −0.018 ΔL on dark
  schemes). The Overview's scrim is derived per scheme so the sheet keeps the gap from every surface it dims.
- **Text keeps WCAG 4.5** on every fill it is drawn on: the guards (`ensure_contrast`, `outread`, `dim_text`) run on the
  roles; mid-grey schemes get one lightness shift (`lift_fills`) where neither extreme text would read.
- **Hues:** a role never invents a hue, with two exceptions: the accent (primary buttons, a switch that is on, the
  selected segment), the scheme's blue moved in lightness until its text reads and it stands off its surface; and the
  settings scope pill, which keeps the chrome's existing status amber, mixed toward the scheme in sRGB.
- The accent goes only on non-destructive primary actions (the settings dialog's Save, the name dialog's confirm); a
  destructive confirm stays neutral (owner).

## Alternatives considered

- **Keep sRGB mixes with separate dark and light tables and fixed-fraction borders:** about a day cheaper; leaves the
  hue problem and drifts on tinted and mid-tone schemes.
- **Search each fill for a target WCAG contrast ratio:** reuses the luminance code, but WCAG's flare term compresses
  dark differences, so dark schemes would still get steps that are too small.

## Consequences

- Steps read the same on every bundled scheme and on synthetic extremes (a few saturated and near-black backgrounds
  miss a gap by a hair, #568); property tests pin the gaps and the text guards over every bundled scheme, the extremes
  (pure black, white, #808080, #999999, saturated red and blue) and 256 greys, and a calibration test holds the two
  mockup schemes within 0.025 of the approved mockups.
- A new chrome surface adds a role (parent, step, `apart` list) and its pairs to the tests; it never mixes colours in a
  painter.
- egui's style knobs are global: the scroll thumb is `widgets.*.bg_fill` and the track `extreme_bg_color`, so widgets
  that read those (a check box's box, text fields) are scoped explicitly (`chrome::check_box_style_to`,
  `chrome::text_field`).
- The terminal pane's own scrollbar track takes the chrome's scroll track colour as a side effect; its fade is
  unchanged.
- Not yet roles: the activity panel's edge and header lines, the terminal scrollbar's thumb and the Overview's Group by
  toggle (#569); some text still drawn in egui's own colours is unguarded (#570).
- `ChromeColors` is built in `chrome/colors.rs`, which still shares the WCAG helpers with the role engine both ways
  (#567).

## Revisions

### 2026-12-13: the bar shade follows the polarity

Replaced, in Decision:

> - **One recessed depth** for the tab bar, the settings pane and the Overview sheet (owner: about −0.018 ΔL on dark
>   schemes). The Overview's scrim is derived per scheme so the sheet keeps the gap from every surface it dims.

The tab bar, the settings pane and the Overview sheet now share one bar shade (`well`) that follows the polarity:
lighter than the terminal on a dark scheme and clearly darker on a light one, with the menu bar and dialogs a step off
the terminal the same way. The recessed fill barely separated the tab bar from the terminal on dark schemes, and the
selected tab is now the terminal's own colour (`tab_active`), with a workspace picker role set (`picker`,
`picker_hover`, `picker_edge`) and the old tab chain kept for the activity pill and Overview selection (`pill`,
`pill_hover`, `selection`) on an unpainted `sunk` role. The scrim is still derived per scheme so the sheet keeps the gap
from every surface it dims.
