//! The roles land where the approved mockups put them.

use super::*;

/// The approved mockups' ΔL from the terminal background (the calibration
/// ADR-0058 describes): `(role, colour, dark, light)`. On white the tab fills step down from
/// white, so the picker stays the lightest fill on the bar with its hover
/// at white.
type Calibration = (&'static str, fn(&ChromeColors) -> Color32, f32, f32);

const CALIBRATION: [Calibration; 20] = [
    ("menu bar", |c| c.menu_bar, 0.080, -0.030),
    ("tab bar", |c| c.well, 0.045, -0.100),
    // On white the tab ramp's fills sit a step apart under white.
    ("tab at rest", |c| c.tab, 0.070, -0.080),
    ("tab edge", |c| c.tab_edge, 0.090, -0.150),
    // The active tab a 0.075 step past a hovered one (+0.135 off the bar);
    // on white two steps under white. Its edge is quiet against it.
    ("active tab", |c| c.tab_active, 0.180, -0.040),
    ("active tab edge", |c| c.tab_active_edge, 0.200, -0.220),
    // Past the active tab; on white a step under white.
    ("workspace picker", |c| c.picker, 0.200, -0.020),
    ("workspace picker edge", |c| c.picker_edge, 0.290, -0.220),
    ("× hover", |c| c.close_hover, 0.224, -0.124),
    ("dialog fill", |c| c.popup, 0.080, -0.039),
    ("settings pane", |c| c.well, 0.045, -0.100),
    ("Overview sheet", |c| c.well, 0.045, -0.100),
    // Raised a step on the bar shade (cards stay raised on the Overview
    // sheet, ADR-0058), still under the selection.
    ("Overview card", |c| c.card, 0.065, 0.000),
    ("card header", |c| c.card_header, 0.085, -0.020),
    ("field", |c| c.field, 0.000, 0.000),
    ("field edge", |c| c.field_edge, 0.165, -0.186),
    ("framed button", |c| c.button, 0.094, 0.000),
    ("button edge", |c| c.button_edge, 0.187, -0.195),
    // Past the bar shade toward the text on a light scheme (it keeps its gap there).
    ("scroll track", |c| c.scroll_track, 0.069, -0.120),
    ("scroll thumb", |c| c.scroll_thumb, 0.255, -0.265),
];

/// How far a role may land from its mockup value.
const CALIBRATION_TOLERANCE: f32 = 0.025;

#[test]
fn calibration_matches_the_mockups() {
    let mut night = scheme("crisp-dark").unwrap();
    night.background = Rgb(0x1d, 0x1f, 0x21);
    night.foreground = Rgb(0xc5, 0xc8, 0xc6);
    let mut day = scheme("crisp-light").unwrap();
    day.background = Rgb(0xff, 0xff, 0xff);
    day.foreground = Rgb(0x4d, 0x4d, 0x4c);
    let mut misses = Vec::new();
    for (s, dark) in [(night, true), (day, false)] {
        let c = chrome_colors(&s);
        assert_eq!(c.dark, dark);
        let lb = lightness(s.background);
        for (what, role, d, li) in CALIBRATION {
            let want = if dark { d } else { li };
            let got = l(role(&c)) - lb;
            if (got - want).abs() > CALIBRATION_TOLERANCE {
                misses.push(format!("{what} ({dark}): {got:+.3}, want {want:+.3}"));
            }
        }
    }
    assert!(misses.is_empty(), "{misses:#?}");
}
