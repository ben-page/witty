//! The chrome's colours: [`ChromeColors`] derived from a colour scheme, the
//! contrast guard that keeps text readable on its fills, and the link colours.
//! Pure functions of the scheme; the egui styles built from them are in the
//! parent.

use egui::{Color32, Visuals};
use jetty_config::{ColorScheme, Rgb};

/// Minimum WCAG contrast ratio of chrome text against the chrome fills.
pub(crate) const MIN_CONTRAST: f32 = 4.5;

/// The contrast the text extreme reaches on the chrome's fills once
/// [`lift_fills`] has moved them, a little above [`MIN_CONTRAST`] so the text
/// guard has room.
const FILL_HEADROOM: f32 = 5.0;

/// The chrome's colours, derived from a colour scheme by [`chrome_colors`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChromeColors {
    /// The menu bar and tab bar background: the terminal's, a shade toward its text.
    pub bg: Color32,
    /// A hovered widget's fill.
    pub hover: Color32,
    /// A pressed or active widget's fill.
    pub active: Color32,
    /// Pop-ups and windows.
    pub popup: Color32,
    /// A hovered row in a drop-down menu: as far from `popup` as `hover`
    /// is from `bg`, so the row under the pointer shows.
    pub popup_hover: Color32,
    /// Drop-downs and context menus: the terminal's background moved about
    /// 8% away from the text extreme, darker than the bar on a dark chrome.
    pub menu: Color32,
    /// A hovered row in a menu: as far from `menu` as `popup_hover` is from `popup`.
    pub menu_hover: Color32,
    /// A faint badge's 1 px outline (no text): `bg` toward `text`.
    pub hint_edge: Color32,
    /// A lit badge's fill: `bg` a little toward the selection accent. Its letter is `strong`.
    pub hint_lit: Color32,
    /// A lit badge's 1 px border: `bg` well toward the selection accent.
    pub hint_lit_edge: Color32,
    /// The pill's fill when on: a shade off `bg` toward the accent. Its text is `text`;
    /// off, the pill has no fill, a `hint_edge` outline and `dim` text.
    pub pill_on: Color32,
    /// A framed button at rest (dialogs, toasts, the Overview's rows): a
    /// step past `popup`, so it shows on a dialog as well as on the bar.
    pub button: Color32,
    /// A hovered framed button: a step past `button`.
    pub button_hover: Color32,
    /// An unselected tab at rest: a quiet pill on the bar.
    pub tab: Color32,
    /// A hovered unselected tab: a step brighter than `tab`.
    pub tab_hover: Color32,
    /// The selected tab: a clearly brighter pill.
    pub tab_active: Color32,
    /// An Overview card's body.
    pub card: Color32,
    /// An Overview card's header strip.
    pub card_header: Color32,
    /// Title and branch text of an unselected tab; readable on `tab` and
    /// `tab_hover`.
    pub tab_text: Color32,
    /// Emphasised text; readable on `bg`, `hover`, `active`, `popup_hover`,
    /// `button`, `button_hover`, `tab_active`, `card` and `card_header`, and
    /// never weaker than `text` on `bg`, `popup` and `menu`.
    pub strong: Color32,
    /// Ordinary chrome text; readable on `bg`, `hover`, `popup`, `active`,
    /// `popup_hover`, `button`, `tab_active`, `card` and `card_header`.
    pub text: Color32,
    /// De-emphasised text: the scheme's bright black, or `text` toward the
    /// background where bright black reads stronger than `text`; never reads
    /// stronger than `text`. Guarded only against `bg`, `popup` and `menu`:
    /// draw it on unfilled chrome, in pop-ups and in menus, never on a `hover`
    /// or `active` fill (use `text` there, or `card_dim` in an Overview card).
    pub dim: Color32,
    /// De-emphasised text inside an Overview card, from the same source as
    /// `dim`; readable on `card`, `card_header`, `tab_hover` and `tab_active`
    /// (a card's rows at rest, selected and hovered). `text` sits at the
    /// contrast floor on `tab_active`, so this reads level with `text` there.
    pub card_dim: Color32,
    /// The chrome is dark: white contrasts more with `bg` than black does.
    /// Text is guarded toward white on a dark chrome, toward black on a
    /// light one, and egui's dark or light visuals are the base.
    pub dark: bool,
}

/// Per channel `round(a + (b - a) * t)`: `a` moved the fraction `t` toward `b`.
#[must_use]
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let ch = |x: u8, y: u8| {
        let v = f32::from(x) + (f32::from(y) - f32::from(x)) * t;
        // Clamped to a byte, so the cast cannot truncate.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let b = v.round().clamp(0.0, 255.0) as u8;
        b
    };
    Rgb(ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

pub(super) fn linear(v: u8) -> f32 {
    let s = f32::from(v) / 255.0;
    if s <= 0.03928 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance.
fn luminance(c: Rgb) -> f32 {
    0.2126 * linear(c.0) + 0.7152 * linear(c.1) + 0.0722 * linear(c.2)
}

/// WCAG contrast ratio, 1.0 to 21.0.
pub(crate) fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `color`, moved toward white (`dark` chrome) or black (light chrome) in 1%
/// steps until its contrast against every fill is at least `min`; unchanged
/// when it already is.
///
/// A scheme's own colours do not always read on its chrome: solarized-dark's
/// bright black is its background, so the dim text would vanish. The guard
/// keeps the scheme's hue and moves as little as it can.
fn ensure_contrast(color: Rgb, fills: &[Rgb], min: f32, dark: bool) -> Rgb {
    toward_extreme(color, dark, |c| {
        fills.iter().all(|&f| contrast(c, f) >= min)
    })
}

/// `color`, moved toward white (`dark` chrome) or black (light chrome) in 1%
/// steps until it reads at least as strongly as `than` on every fill;
/// unchanged when it already does.
pub(super) fn outread(color: Rgb, than: Rgb, fills: &[Rgb], dark: bool) -> Rgb {
    toward_extreme(color, dark, |c| {
        fills.iter().all(|&f| contrast(c, f) >= contrast(than, f))
    })
}

/// `color` if `ok` holds for it, else the first 1% step from it toward white
/// (`dark` chrome) or black (light chrome) for which `ok` holds; the extreme
/// itself when none does.
fn toward_extreme(color: Rgb, dark: bool, ok: impl Fn(Rgb) -> bool) -> Rgb {
    if ok(color) {
        return color;
    }
    let target = if dark {
        Rgb(255, 255, 255)
    } else {
        Rgb(0, 0, 0)
    };
    (1u8..=100)
        .map(|k| mix(color, target, f32::from(k) / 100.0))
        .find(|&c| ok(c))
        .unwrap_or(target)
}

/// De-emphasised text on `fills`: the scheme's bright black, guarded to
/// [`MIN_CONTRAST`], when it reads weaker than `text` on `bar`. Where it reads
/// stronger (solarized-light's bright black is its darkest colour), `text`
/// moved toward `bg` in 1% steps as far as [`MIN_CONTRAST`] on every fill
/// allows: the faintest readable colour on that line, so the step down from
/// `text` is as large as the floor permits.
fn dim_text(bright_black: Rgb, text: Rgb, (bar, bg): (Rgb, Rgb), fills: &[Rgb], dark: bool) -> Rgb {
    if contrast(bright_black, bar) <= contrast(text, bar) {
        return ensure_contrast(bright_black, fills, MIN_CONTRAST, dark);
    }
    let ok = |c: Rgb| fills.iter().all(|&f| contrast(c, f) >= MIN_CONTRAST);
    (1u8..=100)
        .map(|k| mix(text, bg, f32::from(k) / 100.0))
        .take_while(|&c| ok(c))
        .last()
        .unwrap_or(text)
}

/// The fills moved away from the text extreme (toward black on a dark chrome,
/// toward white on a light one) when that extreme does not reach
/// [`MIN_CONTRAST`] on the one nearest it, in 1% steps until it reaches
/// [`FILL_HEADROOM`]. Every fill moves by the same fraction, so their order
/// holds. On a mid grey the fills would otherwise sit where neither white
/// nor black text reads on all of them, and the text guard could not succeed;
/// this only acts there, so a scheme whose fills already read is untouched.
fn lift_fills<const N: usize>(fills: [Rgb; N], dark: bool) -> [Rgb; N] {
    let (extreme, away) = if dark {
        (Rgb(255, 255, 255), Rgb(0, 0, 0))
    } else {
        (Rgb(0, 0, 0), Rgb(255, 255, 255))
    };
    let worst = |f: &[Rgb; N]| {
        f.iter()
            .map(|&c| contrast(extreme, c))
            .fold(f32::INFINITY, f32::min)
    };
    if worst(&fills) >= MIN_CONTRAST {
        return fills;
    }
    (1u8..=100)
        .map(|k| fills.map(|c| mix(c, away, f32::from(k) / 100.0)))
        .find(|f| worst(f) >= FILL_HEADROOM)
        .unwrap_or_else(|| fills.map(|_| away))
}

/// A scheme colour as egui's.
pub(crate) fn color32(c: Rgb) -> Color32 {
    Color32::from_rgb(c.0, c.1, c.2)
}

/// [`contrast`] of two egui colours (alpha ignored).
pub(crate) fn contrast32(a: Color32, b: Color32) -> f32 {
    contrast(Rgb(a.r(), a.g(), a.b()), Rgb(b.r(), b.g(), b.b()))
}

/// The hint badges' and pill's fills on `bar`: `(hint_edge, hint_lit, hint_lit_edge, pill_on)`.
/// The lit border steps from `bar` toward the accent egui's visuals give selected text, as
/// [`link_colors`] does; the lit and pill fills toward the saturated blue egui fills a selection
/// with, after a step toward the text so the fill reads lit, not dark: the pale accent would mostly lighten.
fn hint_fills(bar: Rgb, fg: Rgb, dark: bool) -> (Rgb, Rgb, Rgb, Rgb) {
    let sel = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    }
    .selection;
    let rgb = |c: Color32| Rgb(c.r(), c.g(), c.b());
    let (accent, tint) = (rgb(sel.stroke.color), rgb(sel.bg_fill));
    (
        mix(bar, fg, 0.16),
        mix(mix(bar, fg, 0.10), tint, 0.14),
        mix(bar, accent, 0.62),
        mix(mix(bar, fg, 0.08), tint, 0.10),
    )
}

/// The chrome's colours for `scheme`: the background a few percent toward the
/// foreground (hover, active and pop-ups further along), text from the scheme's
/// foreground and bright black, kept readable by [`ensure_contrast`] and in
/// order: `dim` reads no stronger than `text`, and `strong` no weaker, on the
/// bar, pop-ups and menus (see [`dim_text`] and [`outread`]).
#[must_use]
#[allow(clippy::too_many_lines)] // one role per line: the fill and guard lists name every colour
pub fn chrome_colors(scheme: &ColorScheme) -> ChromeColors {
    let (bg, fg) = (scheme.background, scheme.foreground);
    let (bar, hover, active, popup) = (
        mix(bg, fg, 0.03),
        mix(bg, fg, 0.07),
        mix(bg, fg, 0.10),
        mix(bg, fg, 0.06),
    );
    // `popup` plus a little more than the bar-to-hover step: egui draws a
    // drop-down on `popup`, and a row one percent off it would not show.
    let popup_hover = mix(bg, fg, 0.11);
    // Framed buttons rest a step past `popup` (dialogs sit on it) and
    // brighten (or darken) by another step under the pointer.
    let (button, button_hover) = (mix(bg, fg, 0.13), mix(bg, fg, 0.17));
    // Dark or light by the black/white crossover, not luminance 0.5: on a
    // mid grey (#999999, luminance 0.32) black reads far better than white.
    let (white, black) = (Rgb(255, 255, 255), Rgb(0, 0, 0));
    let dark = contrast(bar, white) > contrast(bar, black);
    let (tab, tab_hover, tab_active) = (mix(bg, fg, 0.08), mix(bg, fg, 0.12), mix(bg, fg, 0.22));
    let (card, card_header) = (mix(bg, fg, 0.10), mix(bg, fg, 0.16));
    // Menus sit further from the text than the bar; their hover step is the
    // popup's (`popup_hover` is 0.05 of the way to the text past `popup`).
    let menu = mix(bg, if dark { black } else { white }, 0.08);
    let menu_hover = mix(menu, fg, 0.05);
    let [
        menu,
        menu_hover,
        bar,
        hover,
        active,
        popup,
        popup_hover,
        button,
        button_hover,
        tab,
        tab_hover,
        tab_active,
        card,
        card_header,
    ] = lift_fills(
        [
            menu,
            menu_hover,
            bar,
            hover,
            active,
            popup,
            popup_hover,
            button,
            button_hover,
            tab,
            tab_hover,
            tab_active,
            card,
            card_header,
        ],
        dark,
    );
    let guard = |c: Rgb, fills: &[Rgb]| ensure_contrast(c, fills, MIN_CONTRAST, dark);
    let (hint_edge, hint_lit, hint_lit_edge, pill_on) = hint_fills(bar, fg, dark);
    let strong = guard(
        fg,
        &[
            bar,
            hover,
            active,
            popup_hover,
            button,
            button_hover,
            tab_active,
            card,
            card_header,
            menu,
            menu_hover,
            hint_lit,
        ],
    );
    let text = guard(
        mix(fg, bg, 0.25),
        &[
            bar,
            hover,
            popup,
            active,
            popup_hover,
            button,
            tab_active,
            card,
            card_header,
            menu,
            menu_hover,
            pill_on,
        ],
    );
    ChromeColors {
        menu: color32(menu),
        menu_hover: color32(menu_hover),
        hint_edge: color32(hint_edge),
        hint_lit: color32(hint_lit),
        hint_lit_edge: color32(hint_lit_edge),
        pill_on: color32(pill_on),
        bg: color32(bar),
        hover: color32(hover),
        active: color32(active),
        popup: color32(popup),
        popup_hover: color32(popup_hover),
        button: color32(button),
        button_hover: color32(button_hover),
        tab: color32(tab),
        tab_hover: color32(tab_hover),
        tab_active: color32(tab_active),
        card: color32(card),
        card_header: color32(card_header),
        tab_text: color32(guard(mix(fg, bg, 0.10), &[tab, tab_hover])),
        strong: color32(outread(strong, text, &[bar, popup, menu], dark)),
        text: color32(text),
        dim: color32(dim_text(
            scheme.palette[8],
            text,
            (bar, bg),
            &[bar, popup, menu],
            dark,
        )),
        card_dim: color32(dim_text(
            scheme.palette[8],
            text,
            (bar, bg),
            &[card, card_header, tab_hover, tab_active],
            dark,
        )),
        dark,
    }
}

/// The link colours the grid draws: `(hover, armed)`. A hovered link's underline takes the quiet
/// `dim` text colour; an armed link's text and underline take the accent egui's visuals give selected
/// text (light blue on a dark chrome, dark blue on a light one).
#[must_use]
pub fn link_colors(colors: &ChromeColors) -> (Rgb, Rgb) {
    let accent = if colors.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    }
    .selection
    .stroke
    .color;
    let rgb = |c: Color32| Rgb(c.r(), c.g(), c.b());
    (rgb(colors.dim), rgb(accent))
}
