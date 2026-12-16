# 0058. The chrome's colours are perceptual roles

- Status: Accepted; revised 2026-12-13 (#582); revised 2026-12-15 (#567, #568, #569, #570, #593)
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
  per scheme change by the role engine over OKLab (`chrome/oklab.rs`, Björn Ottosson's published matrices; no
  dependency). The engine is `chrome/roles.rs`, with the steps in `roles/table.rs`, the gaps in `settle.rs`, the room
  for text in `headroom.rs` and the accent in `accent.rs`; the WCAG helpers are `chrome/contrast.rs`, which imports
  nothing else of the chrome. Painters read roles; they never mix colours.
- **A role is a signed lightness step from its parent surface**, with the background's hue kept at reduced chroma (0.5
  for surfaces, 0.35 for edges): raised is lighter, recessed darker. A role whose look differs by polarity takes its
  own step on a light scheme, opposite in sign where it must be (the bar shade). Edges and scroll bars step toward the
  text side; on a light scheme they take the dark step × 1.15, except the tab and picker edges, which set their own.
- **Fold:** a step with no room (raised past lightness 0.97 on a near-white surface, recessed on near-black) goes the
  other way, smaller. Near-white schemes (crisp-light, solarized-light) fold like white: the menu bar and dialogs sit
  slightly darker than the terminal.
- **Minimum gaps:** each surface keeps an OKLab ΔL of at least 0.015 (`MIN_SURFACE_GAP`) from its parent and from the
  surfaces it must stand apart from, and each edge at least 0.06 (`MIN_EDGE_GAP`) from the fill inside it and the
  surface outside it. A tab's edges are quiet: 0.02 (`QUIET_EDGE_GAP`) from their own fill and from the edge of the
  state before, and `MIN_EDGE_GAP` from the bar shade, which is what outlines the tab. A role keeps each gap one of
  two ways: past the other role its own way (`apart`, and `quiet` for the tab edges), or on either side of it
  (`beside`). Gaps are judged on the colour as stored, since rounding to whole bytes can close one.
- **Pointer states** keep the gap from their rest fill, stepping toward the text, or away from it where the text would
  not read there. The hovered or open workspace picker instead steps lighter on both polarities, clear of every tab fill
  and the bar shade on either side. A hovered row in an Overview card keeps apart, on either side, from the card
  header a selected row takes.
- **One bar shade** (`well`) for the tab bar, the settings pane and the Overview sheet, following the polarity: lighter
  than the terminal on a dark scheme, clearly darker on a light one. The menu bar and dialogs are raised from the
  terminal: clear of the bar shade on a dark scheme, lighter than the terminal on a mid-light one, and slightly darker
  where they fold on a near-white one. Overview cards stay raised from the shade. The activity pill and the Overview's
  selection keep the earlier tab fills, stepped from an unpainted recess (`sunk`), so the bar shade does not move them.
  The Overview's scrim is derived per scheme so the sheet keeps the gap from every surface it dims.
- **Mid tones:** where neither white nor black text would read on every fill, all roles shift away from the text by one
  lightness step (`lift_fills`) and then settle their gaps again, a surface by the shorter way. That keeps the tabs,
  cards and dialogs above the bar shade, but not each surface on its side of the terminal: of the 985 backgrounds the
  tests try, the bar shade lies under the terminal on 208 of the 371 dark ones (most dark greys from #414141 up) and
  above it on 22 of the 614 light ones. No bundled scheme takes the shift.
- **One line colour between areas** (`divider`, an edge): split separators, the activity panel's edge, the scratch
  terminal's bottom edge without the keyboard, and every separator egui draws. The panel keeps its edge because it is
  the handle that drags its width (owner); its header has no line.
- **The selected tab is the brightest tab** (`tab_active`): a step of 0.075 past the hovered tab on the same ramp
  (about 0.135 above the bar shade), lighter on dark and light schemes alike. On a dark scheme it is a step toward
  the text, cut back where its text would not read, and folded below the bar where even the least gap leaves its text
  no room (synthetic dark greys from about #545454 to #757575 and a saturated blue; no bundled scheme, #594); on a
  light one it steps away from the text. Its branch
  label and × are `tab_active_text`: `text`, moved only where `text` would not read on the brighter fill, so the
  chrome's other text stays as it is.
- **The workspace picker is the strongest neutral fill on the bar** (`picker`): the least surface gap past the
  selected tab, and hovered or open a step past that, on dark and light schemes alike; it folds below the bar with the
  selected tab on the mid tones where that folds. On a light scheme each fill of the tab ramp keeps room under white
  for the fills past it (`under_white`, 0.02 a fill): near white the ramp folds down from white, the resting tab, the
  hovered tab, the selected tab, the picker and its hover a step apart, the hovered picker at white, instead of the
  picker meeting the selected tab at white.
- **Text keeps WCAG 4.5** on every fill it is drawn on, egui's weak text (`dim`) included: the guards
  (`ensure_contrast`, `outread`, `dim_text`) run on the roles. Two kinds are not held to it: text drawn faded (disabled
  controls and rows, a settings category with no match, a dragged tab's floating copy), and selected text in a field
  that has an error. The server banner, the upgrade veil and the Overview button's count have colours of their own that
  read. A pressed menu row takes the hovered fill, because its weak shortcut would not read on `active`.
- **Hues:** a role never invents a hue. The colours that have one are a closed list, made lighter or darker only where
  they must be:
  - the accent (primary buttons, a switch that is on, the selected segment in the settings dialog and the Overview's
    Group by): the scheme's blue, moved until its text reads and it stands off its surface;
  - fixed colours, worked out in `chrome/colors/inks.rs`: the settings scope pill's amber fill and the hint badges' and
    pill's blue tints, mixed into their surface in sRGB; the amber on the scope pill, status words, warnings, errors,
    links in dialogs and an armed link in the terminal (its text and underline), moved until they read (status and repo
    marks are shapes and keep their own colours). The armed link is held to the terminal's background, not to a colour a
    program gave the cells under it;
  - the highlight (a highlighted row, selected text, and the keyboard's outlines): egui's selection pair, unchanged on
    every bundled scheme, its fill moved where it would come within the surface gap of a pop-up, a menu, a field or the
    menu bar (not of the bar shade, from which crisp-light's is 0.0143).
- The accent goes only on non-destructive primary actions (the settings dialog's Save, the name dialog's confirm); a
  destructive confirm stays neutral (owner).

## Alternatives considered

- **Keep sRGB mixes with separate dark and light tables and fixed-fraction borders:** about a day cheaper; leaves the
  hue problem and drifts on tinted and mid-tone schemes.
- **Search each fill for a target WCAG contrast ratio:** reuses the luminance code, but WCAG's flare term compresses
  dark differences, so dark schemes would still get steps that are too small.

## Consequences

- Steps read the same on every bundled scheme and on synthetic extremes. Property tests pin the gaps, the order of the
  bar shade and what is raised on it, and the text guards over every bundled scheme, the extremes (pure black, white,
  #808080, #999999, saturated red and blue), 256 greys and a 9×9×9 RGB grid. One scan of all 16,777,216 backgrounds,
  not kept as a test, found every gap of the role table kept, and that order too, except on pure black, where dialogs
  lie under the shade. A snapshot pins every chrome colour of the bundled schemes.
- A calibration test holds the mockups' two schemes (Tomorrow Night and Tomorrow) within 0.025 of the approved mockups:
  the contrast pass's, and the tab bar feedback's for the bar shade, the menu bar, the resting tabs, the workspace
  picker and the dialog fill. On a dark scheme the selected tab and its edge, and the picker past it, are held to their
  step past the hovered tab instead, and on white the resting tab, the selected tab and the picker to where the ramp
  folds down under white.
- A new chrome surface adds a role (parent, step, `apart` list) and its pairs to the tests; it never mixes colours in a
  painter.
- egui's style knobs are global: the scroll thumb is `widgets.*.bg_fill` and the track `extreme_bg_color`, so widgets
  that read those (a check box's box, text fields) are scoped explicitly (`chrome::check_box_style_to`,
  `chrome::text_field`). `chrome::apply_style_to` also sets what egui would colour itself (separators, weak text,
  warnings, errors, links and selections), so a widget added later takes the chrome's colours.
- The terminal's scrollbar draws the same thumb and track as every other scroll bar, its track half opaque.

## Revisions

- 2026-12-13 (#582): the bar shade follows the polarity, the selected tab stays the brightest tab a step past the
  hovered one, the workspace picker is the strongest fill on the bar (on a light scheme the tab ramp folds down under
  white for it), and the tab edges are quiet. Replaced, in Decision, the second bullet:

  > - **A role is a signed lightness step from its parent surface**, with the background's hue kept at reduced chroma (0.5
  >   for surfaces, 0.35 for edges): raised is lighter, recessed darker, on dark and light schemes alike. Light schemes
  >   scale edges and scroll bars by 1.15.

  the fourth bullet:

  > - **Minimum gaps:** each role keeps an OKLab ΔL of at least 0.015 (`MIN_SURFACE_GAP`) from the surfaces it must stand
  >   apart from (its `apart` list), and each edge at least 0.06 (`MIN_EDGE_GAP`) from the fill inside it and the surface
  >   outside it; edges step toward the text side. Pointer states keep the gap from their rest fill, folding away from the
  >   text where there is no room toward it.

  and the fifth bullet:

  > - **One recessed depth** for the tab bar, the settings pane and the Overview sheet (owner: about −0.018 ΔL on dark
  >   schemes). The Overview's scrim is derived per scheme so the sheet keeps the gap from every surface it dims.

  Why: the owner's feedback on the contrast pass: the tab bar was too dark on dark schemes and too close to the tabs on
  light ones, and the resting borders were too strong. The selected tab is a step past the hovered tab on the ramp, so
  it stays the brightest tab on the lighter bar (owner: "the active tab should be brighter. like how it was"). On a
  white terminal the picker had stopped at white, the selected tab's colour, and its hover stepped darker below the
  resting tab; the tab ramp steps down instead (owner: "tab ramp needs to darken, then").
- 2026-12-15 (#567, #568, #569, #570, #593): gaps are judged on the stored colour, a surface takes the shorter way after
  the mid-tone shift, the lines between areas and the terminal's scrollbar take roles, and the chrome's weak and
  coloured text is guarded. Replaced, in Decision, from the first bullet:

  > computed once per scheme change by the role engine (`chrome/roles.rs`, `roles/headroom.rs`, `roles/accent.rs`) over
  > OKLab (`chrome/oklab.rs`, Björn Ottosson's published matrices; no dependency).

  the text and hue bullets:

  > - **Text keeps WCAG 4.5** on every fill it is drawn on: the guards (`ensure_contrast`, `outread`, `dim_text`) run on the
  >   roles; mid-grey schemes get one lightness shift (`lift_fills`) where neither extreme text would read.
  > - **Hues:** a role never invents a hue, with two exceptions: the accent (primary buttons, a switch that is on, the
  >   selected segment), the scheme's blue moved in lightness until its text reads and it stands off its surface; and the
  >   settings scope pill, which keeps the chrome's existing status amber, mixed toward the scheme in sRGB.

  and, in Consequences, from the first bullet:

  > Steps read the same on every bundled scheme and on synthetic extremes (a few saturated and near-black backgrounds
  > miss a gap by a hair, #568); property tests pin the gaps and the text guards over every bundled scheme, the extremes
  > (pure black, white, #808080, #999999, saturated red and blue) and 256 greys, and a calibration test holds the
  > mockups' two schemes

  and the last three bullets:

  > - The terminal pane's own scrollbar track takes the chrome's scroll track colour as a side effect; its fade is
  >   unchanged.
  > - Not yet roles: the activity panel's edge and header lines, the terminal scrollbar's thumb and the Overview's Group by
  >   toggle (#569); some text still drawn in egui's own colours is unguarded (#570).
  > - `ChromeColors` is built in `chrome/colors.rs`, which still shares the WCAG helpers with the role engine both ways
  >   (#567).

  Why: the follow-ups of the contrast pass. On some mid tones the bar shade had come out above the tabs and cards raised
  on it; the shorter way puts it under the terminal instead, on 208 of the dark backgrounds tried where it was 175. The
  owner approved the longer list of hues, the panel's edge and the shorter way.
