//! Pure color resolution: protocol [`Color`]s and [`Style`] flags to concrete RGB.
//!
//! Choices (documented per the task):
//! - `Default` fg/bg map to the scheme foreground/background; `Indexed(0..16)` to the scheme
//!   palette; 16..232 to the xterm 6x6x6 cube (component levels 0, 95, 135, 175, 215, 255);
//!   232..256 to the grayscale ramp `8 + 10 * n`.
//! - `INVERSE` swaps the resolved fg and bg.
//! - `DIM` moves fg toward bg: `fg' = bg + (fg - bg) * 2/3` ([`DIM_NUM`]/[`DIM_DEN`]).
//! - `BOLD` does **not** brighten indexed colors 0-7; bold is a font weight only (as in
//!   Alacritty's default). Applications that want bright colors send 90-97 / indexed 8-15.

use std::sync::LazyLock;
use witty_config::{ColorScheme, Rgb};
use witty_protocol::{Color, Style, flags};

/// Dim keeps this fraction (numerator over [`DIM_DEN`]) of the fg-to-bg distance.
pub(crate) const DIM_NUM: u32 = 2;
/// Denominator of the dim fraction.
pub(crate) const DIM_DEN: u32 = 3;

/// A [`ColorScheme`] snapshot used to resolve cell colors.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Palette {
    /// Default foreground.
    pub foreground: Rgb,
    /// Default background.
    pub background: Rgb,
    /// Cursor color.
    pub cursor: Rgb,
    /// Selection tint color.
    pub selection: Rgb,
    /// The underline of the link under the pointer (a quiet colour; the window sets the chrome's).
    pub link_hover: Rgb,
    /// The text and underline of an armed link (an accent; the window sets the chrome's).
    pub link_armed: Rgb,
    /// The least contrast text keeps against the background drawn under it; 1.0 or less is off.
    pub minimum_contrast: f32,
    indexed: [Rgb; 256],
}

/// Linear blend `a + (b - a) * num / den` per channel.
#[must_use]
pub(crate) fn mix(a: Rgb, b: Rgb, num: u32, den: u32) -> Rgb {
    let m = |x: u8, y: u8| {
        let (x, y) = (i64::from(x), i64::from(y));
        let v = x + (y - x) * i64::from(num) / i64::from(den);
        u8::try_from(v.clamp(0, 255)).unwrap_or(255)
    };
    Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// The WCAG 2.x relative luminance of `c`, from 0 (black) to 1 (white).
#[must_use]
pub(crate) fn relative_luminance(c: Rgb) -> f64 {
    let lin = |v: u8| LINEAR[usize::from(v)];
    0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
}

/// The linear light of each 8-bit sRGB channel value: a table, since rows ask for it per cell.
static LINEAR: LazyLock<[f64; 256]> = LazyLock::new(|| {
    std::array::from_fn(|v| {
        let v = v as f64 / 255.0;
        if v <= 0.039_28 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    })
});

/// The WCAG contrast ratio of two colours, from 1 (equal) to 21 (black on white).
#[must_use]
pub(crate) fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (relative_luminance(a), relative_luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `fg` as text on `bg` with a contrast of at least `min`: `fg` itself when it has that, else the
/// first of 255 steps from it toward white or black that does.
///
/// It moves away from `bg`: lighter text gets lighter, darker text darker, and text of `bg`'s own
/// lightness goes toward whichever of white and black contrasts more. When that end falls short of
/// `min` the other is used, and when both do, the stronger of the two.
#[must_use]
pub(crate) fn readable(fg: Rgb, bg: Rgb, min: f32) -> Rgb {
    const STEPS: u32 = 255;
    let min = f64::from(min);
    if contrast_ratio(fg, bg) >= min {
        return fg;
    }
    let (white, black) = (Rgb(255, 255, 255), Rgb(0, 0, 0));
    let (on_white, on_black) = (contrast_ratio(white, bg), contrast_ratio(black, bg));
    let (text, under) = (relative_luminance(fg), relative_luminance(bg));
    let stronger_is_white = on_white >= on_black;
    let lighten = if text > under {
        on_white >= min || stronger_is_white
    } else if text < under {
        on_black < min && stronger_is_white
    } else {
        stronger_is_white
    };
    let end = if lighten { white } else { black };
    // Past `bg`'s lightness the contrast only grows, so the steps that do are the last ones.
    let reads = |k: u32| {
        let c = mix(fg, end, k, STEPS);
        let past = (relative_luminance(c) > under) == lighten;
        past && contrast_ratio(c, bg) >= min
    };
    let (mut short, mut enough) = (0, STEPS);
    while enough - short > 1 {
        let k = short.midpoint(enough);
        if reads(k) {
            enough = k;
        } else {
            short = k;
        }
    }
    mix(fg, end, enough, STEPS)
}

/// The least contrast the cursor keeps against the cell under it, measured on the colour as
/// drawn (see [`drawn_over`]).
pub(crate) const CURSOR_MIN_CONTRAST: f64 = 1.5;

/// `c` drawn at opacity `alpha` over `bg`: `bg + (c - bg) * alpha` per channel, on the 8-bit
/// values themselves, not on linear light.
///
/// That is the space the GPU blends in. The terminal pipeline blends with
/// `PREMULTIPLIED_ALPHA_BLENDING` into the target format `eframe` hands it
/// (`wgpu_render_state.target_format`), and egui-wgpu's `preferred_framebuffer_format` picks
/// `Rgba8Unorm` or `Bgra8Unorm` whenever the surface offers one (it warns about, and avoids,
/// sRGB targets). A `Unorm` target does no sRGB encoding on write or decoding on blend, and
/// `shader.wgsl` outputs the premultiplied 8-bit values unchanged ("gamma space"), so the blend
/// runs on gamma-encoded values. Only a surface offering no `Unorm` format would blend in linear
/// light, and egui then shows its own warning.
pub(crate) fn drawn_over(c: Rgb, bg: Rgb, alpha: f32) -> Rgb {
    let m = |c: u8, bg: u8| {
        let (c, bg) = (f32::from(c), f32::from(bg));
        (bg + (c - bg) * alpha).round().clamp(0.0, 255.0) as u8
    };
    Rgb(m(c.0, bg.0), m(c.1, bg.1), m(c.2, bg.2))
}

/// The colour the cursor is drawn in over a cell drawn as `fg` on `bg`, with the cursor itself
/// drawn at opacity `alpha` (1.0 for the beam and underline, the block's overlay opacity for the
/// block): `cursor` while its colour as drawn contrasts with `bg` by at least
/// [`CURSOR_MIN_CONTRAST`], else `fg` if that does as drawn, else black or white, whichever
/// contrasts more as drawn.
#[must_use]
pub(crate) fn cursor_color_over(cursor: Rgb, fg: Rgb, bg: Rgb, alpha: f32) -> Rgb {
    let shown = |c: Rgb| contrast_ratio(drawn_over(c, bg, alpha), bg);
    if shown(cursor) >= CURSOR_MIN_CONTRAST {
        cursor
    } else if shown(fg) >= CURSOR_MIN_CONTRAST {
        fg
    } else {
        let (black, white) = (Rgb(0, 0, 0), Rgb(255, 255, 255));
        if shown(white) >= shown(black) {
            white
        } else {
            black
        }
    }
}

/// Whether `text` is a shape drawn to meet its neighbours, whose colour belongs with theirs: box
/// drawing and block elements, Powerline separators and the legacy computing blocks.
fn tiles(text: &str) -> bool {
    text.chars().next().is_some_and(|c| {
        matches!(c, '\u{2500}'..='\u{259f}' | '\u{e0b0}'..='\u{e0d7}' | '\u{1fb00}'..='\u{1fbff}')
    })
}

/// A cell's background colour and who draws it: the window draws a `Default` background
/// (translucent below opacity 1.0), and the cell draws an `Explicit` one, opaque.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CellBg {
    /// The cell asked for the default background.
    Default(Rgb),
    /// The cell asked for a colour (or `INVERSE`), even one equal to the default.
    Explicit(Rgb),
}

impl CellBg {
    /// The colour, whoever draws it.
    #[must_use]
    pub(crate) fn rgb(self) -> Rgb {
        match self {
            Self::Default(c) | Self::Explicit(c) => c,
        }
    }
}

impl crate::GridView {
    /// Resolve Kitty palette indices and the special roles from this terminal's colors.
    /// Witty uses the underlying cell for selection and cursor text, so use Kitty's
    /// default background fallback for those roles.
    #[must_use]
    pub fn image_palette(&self, scheme: &ColorScheme, hover: Rgb) -> [Rgb; 256] {
        let p = Palette::new(scheme);
        let p = if let Some(colors) = &self.colors {
            p.for_pane(colors)
        } else {
            p
        };
        std::array::from_fn(|index| match index {
            248 | 251 | 253 => p.background,
            249 | 255 => p.foreground,
            250 => p.selection,
            252 => p.cursor,
            254 => hover,
            _ => p.color(Color::Indexed(index as u8), true),
        })
    }
}

impl Palette {
    /// Builds a palette from the configured scheme.
    #[must_use]
    pub(crate) fn new(s: &ColorScheme) -> Self {
        Self {
            foreground: s.foreground,
            background: s.background,
            cursor: s.cursor,
            selection: s.selection,
            link_hover: mix(s.background, s.foreground, 1, 2),
            link_armed: s.palette[12],
            minimum_contrast: s.minimum_contrast,
            indexed: std::array::from_fn(|i| Self::index_color(s, i as u8)),
        }
    }

    /// Resolve a pane's defaults and program overrides against the window palette.
    pub(crate) fn for_pane(&self, colors: &witty_protocol::ScreenColors) -> Self {
        let mut p = self.clone();
        let rgb = |[r, g, b]: [u8; 3]| Rgb(r, g, b);
        p.foreground = colors.foreground.map_or(p.foreground, rgb);
        p.background = colors.background.map_or(p.background, rgb);
        p.cursor = colors.cursor.map_or(p.cursor, rgb);
        p.selection = colors.selection.map_or(p.selection, rgb);
        if let Some(ansi) = colors.ansi {
            p.indexed[..16].copy_from_slice(&ansi.map(rgb));
        }
        for &(i, c) in &colors.indexed {
            p.indexed[usize::from(i)] = rgb(c);
        }
        if colors.reverse {
            if p.cursor == p.foreground {
                p.cursor = p.background;
            }
            std::mem::swap(&mut p.foreground, &mut p.background);
            p.indexed.swap(0, 7);
            p.indexed.swap(8, 15);
        }
        p
    }

    /// The colour a cell's text is drawn in: `fg`, lifted by [`readable`] to the minimum contrast
    /// against `bg`, its background as drawn. Shapes that tile with their neighbours keep `fg`
    /// ([`tiles`]).
    #[must_use]
    pub(crate) fn text_color(&self, text: &str, fg: Rgb, bg: Rgb) -> Rgb {
        if self.minimum_contrast <= 1.0 || tiles(text) {
            fg
        } else {
            readable(fg, bg, self.minimum_contrast)
        }
    }

    /// The search highlights' tint: the scheme's bright yellow (`indexed[11]`).
    #[must_use]
    pub(crate) fn search_tint(&self) -> Rgb {
        self.indexed[11]
    }

    /// Resolves one color; `fg` selects which default `Color::Default` means.
    #[must_use]
    pub(crate) fn color(&self, c: Color, fg: bool) -> Rgb {
        match c {
            Color::Indexed(i) => self.indexed[usize::from(i)],
            Color::Rgb(r, g, b) => Rgb(r, g, b),
            Color::Default if fg => self.foreground,
            Color::Default => self.background,
        }
    }

    fn index_color(s: &ColorScheme, i: u8) -> Rgb {
        match i {
            0..=15 => s.palette[usize::from(i)],
            16..=231 => {
                let n = i - 16;
                let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
                Rgb(level(n / 36), level((n / 6) % 6), level(n % 6))
            }
            232..=255 => {
                let v = 8 + 10 * (i - 232);
                Rgb(v, v, v)
            }
        }
    }

    /// Resolves a style to `(fg, bg)` after `INVERSE` and `DIM`. The background is
    /// [`CellBg::Default`] only when the cell asks for the default background (and not
    /// inverted); the window draws that one, translucent below opacity 1.0, and the cell
    /// draws an [`CellBg::Explicit`] one, opaque, even when its colour equals the default's.
    #[must_use]
    pub(crate) fn resolve(&self, s: &Style) -> (Rgb, CellBg) {
        let mut fg = self.color(s.fg, true);
        let mut bg = self.color(s.bg, false);
        let mut explicit = s.bg != Color::Default;
        if s.flags & flags::INVERSE != 0 {
            std::mem::swap(&mut fg, &mut bg);
            explicit = true;
        }
        if s.flags & flags::DIM != 0 {
            fg = mix(bg, fg, DIM_NUM, DIM_DEN);
        }
        (
            fg,
            if explicit {
                CellBg::Explicit(bg)
            } else {
                CellBg::Default(bg)
            },
        )
    }
}

#[cfg(test)]
mod readable_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_indices_follow_the_panes_live_color_overrides() {
        let mut grid = crate::GridView::new(2, 1);
        let scheme = witty_config::scheme("crisp-dark").unwrap();
        let hover = Rgb(20, 60, 80);
        let mut overrides = witty_protocol::ScreenColors::default();
        overrides.background = Some([2, 3, 4]);
        overrides.foreground = Some([5, 6, 7]);
        overrides.indexed = [(201, [30, 50, 70])].into();
        grid.colors = Some(overrides.clone());
        let table = grid.image_palette(&scheme, hover);
        assert_eq!(table[248], Rgb(2, 3, 4));
        assert_eq!(table[201], Rgb(30, 50, 70));
        overrides.reverse = true;
        grid.colors = Some(overrides);
        assert_eq!(grid.image_palette(&scheme, hover)[248], Rgb(5, 6, 7));
        grid.colors = None;
        assert_eq!(grid.image_palette(&scheme, hover)[248], scheme.background);
    }

    #[test]
    fn image_indices_follow_sgr_and_the_special_color_roles() {
        let grid = crate::GridView::new(2, 2);
        let scheme = witty_config::scheme("crisp-dark").unwrap();
        let hover = Rgb(30, 50, 100);
        let colors = grid.image_palette(&scheme, hover);
        assert_eq!(colors[7], scheme.palette[7]);
        assert_eq!(colors[21], Rgb(0, 0, 255));
        assert_eq!(colors[247], Rgb(158, 158, 158));
        assert_eq!(
            &colors[248..],
            &[
                scheme.background,
                scheme.foreground,
                scheme.selection,
                scheme.background,
                scheme.cursor,
                scheme.background,
                hover,
                scheme.foreground
            ]
        );
    }
    use witty_protocol::flags;
    #[test]
    fn color_resolution_indexed_and_default() {
        let mut sc = ColorScheme::default();
        sc.foreground = Rgb(10, 20, 30);
        sc.background = Rgb(1, 2, 3);
        sc.palette[1] = Rgb(200, 0, 0);
        let p = Palette::new(&sc);
        assert_eq!(p.color(Color::Default, true), Rgb(10, 20, 30));
        assert_eq!(p.color(Color::Default, false), Rgb(1, 2, 3));
        assert_eq!(p.color(Color::Indexed(1), true), Rgb(200, 0, 0));
        assert_eq!(p.color(Color::Indexed(16), true), Rgb(0, 0, 0));
        assert_eq!(p.color(Color::Indexed(21), true), Rgb(0, 0, 255));
        assert_eq!(p.color(Color::Indexed(231), true), Rgb(255, 255, 255));
        assert_eq!(p.color(Color::Indexed(232), true), Rgb(8, 8, 8));
        assert_eq!(p.color(Color::Indexed(255), true), Rgb(238, 238, 238));
        assert_eq!(p.color(Color::Rgb(5, 6, 7), true), Rgb(5, 6, 7));
        let mut st = Style::default();
        st.flags = flags::INVERSE;
        assert_eq!(
            p.resolve(&st),
            (Rgb(1, 2, 3), CellBg::Explicit(Rgb(10, 20, 30)))
        );
    }

    #[test]
    fn a_background_is_default_only_when_the_cell_asks_for_the_default() {
        let mut sc = ColorScheme::default();
        sc.foreground = Rgb(10, 20, 30);
        sc.background = Rgb(1, 2, 3);
        sc.palette[0] = Rgb(1, 2, 3);
        let p = Palette::new(&sc);
        let style = |fg, bg, flags| Style {
            fg,
            bg,
            flags,
            ..Style::default()
        };
        let d = Color::Default;
        let bg_of = |st: Style| p.resolve(&st).1;
        assert_eq!(bg_of(style(d, d, 0)), CellBg::Default(Rgb(1, 2, 3)));
        assert_eq!(
            bg_of(style(d, Color::Rgb(1, 2, 3), 0)),
            CellBg::Explicit(Rgb(1, 2, 3))
        );
        assert_eq!(
            bg_of(style(d, Color::Indexed(0), 0)),
            CellBg::Explicit(Rgb(1, 2, 3))
        );
        assert_eq!(
            bg_of(style(d, d, flags::INVERSE)),
            CellBg::Explicit(Rgb(10, 20, 30))
        );
        assert_eq!(
            bg_of(style(Color::Indexed(0), d, flags::INVERSE)),
            CellBg::Explicit(Rgb(1, 2, 3))
        );
        assert_eq!(
            bg_of(style(d, d, flags::DIM)),
            CellBg::Default(Rgb(1, 2, 3))
        );
    }

    #[test]
    fn luminance_and_contrast_follow_wcag() {
        assert_eq!(relative_luminance(Rgb(0, 0, 0)), 0.0);
        assert!((relative_luminance(Rgb(255, 255, 255)) - 1.0).abs() < 1e-9);
        assert!((relative_luminance(Rgb(255, 0, 0)) - 0.2126).abs() < 1e-9);
        assert!((relative_luminance(Rgb(0, 255, 0)) - 0.7152).abs() < 1e-9);
        assert!((relative_luminance(Rgb(0, 0, 255)) - 0.0722).abs() < 1e-9);
        // Mid grey 119 (0x77) is the well-known 0.184 luminance.
        assert!((relative_luminance(Rgb(119, 119, 119)) - 0.184).abs() < 1e-3);
        let (b, w) = (Rgb(0, 0, 0), Rgb(255, 255, 255));
        assert!((contrast_ratio(b, w) - 21.0).abs() < 1e-9);
        assert_eq!(contrast_ratio(w, b), contrast_ratio(b, w), "symmetric");
        assert_eq!(contrast_ratio(w, w), 1.0);
    }

    #[test]
    fn the_cursor_colour_changes_only_below_one_and_a_half() {
        let (black, white) = (Rgb(0, 0, 0), Rgb(255, 255, 255));
        // Equal to the background: takes the foreground.
        assert_eq!(cursor_color_over(white, black, white, 1.0), black);
        // Contrasts already: kept, whatever the foreground.
        assert_eq!(cursor_color_over(white, white, black, 1.0), white);
        // Foreground fails too: black or white, whichever contrasts more.
        let grey = Rgb(120, 120, 120);
        assert_eq!(cursor_color_over(grey, grey, grey, 1.0), black);
        let dark = Rgb(20, 20, 20);
        assert_eq!(cursor_color_over(dark, dark, dark, 1.0), white);
        // The threshold itself: 1.5 keeps, just under replaces. Grey 100 over black is
        // (0.127 + 0.05) / 0.05 = 3.5; find a pair straddling 1.5 on black.
        let on_black = |v: u8| contrast_ratio(Rgb(v, v, v), black);
        let v = (0..=255u8)
            .find(|&v| on_black(v) >= CURSOR_MIN_CONTRAST)
            .unwrap();
        assert!(on_black(v - 1) < CURSOR_MIN_CONTRAST);
        assert_eq!(
            cursor_color_over(Rgb(v, v, v), white, black, 1.0),
            Rgb(v, v, v)
        );
        assert_eq!(
            cursor_color_over(Rgb(v - 1, v - 1, v - 1), white, black, 1.0),
            white
        );
    }

    #[test]
    fn a_translucent_cursor_is_checked_as_drawn_not_at_full_strength() {
        let (black, white) = (Rgb(0, 0, 0), Rgb(255, 255, 255));
        let grey = |v: u8| Rgb(v, v, v);
        // Blended in gamma space over black at 0.6, grey v shows as round(0.6 * v).
        let drawn = |v: u8| grey((f32::from(v) * 0.6).round() as u8);
        // The smallest grey that passes opaque on black, which fails once drawn at 0.6.
        let v = (0..=255u8)
            .find(|&v| contrast_ratio(grey(v), black) >= CURSOR_MIN_CONTRAST)
            .unwrap();
        assert!(contrast_ratio(drawn(v), black) < CURSOR_MIN_CONTRAST);
        assert_eq!(cursor_color_over(grey(v), white, black, 1.0), grey(v));
        assert_eq!(cursor_color_over(grey(v), white, black, 0.6), white);
        // The smallest grey whose drawn colour passes is kept.
        let k = (0..=255u8)
            .find(|&k| contrast_ratio(drawn(k), black) >= CURSOR_MIN_CONTRAST)
            .unwrap();
        assert!(k > v);
        assert_eq!(cursor_color_over(grey(k), white, black, 0.6), grey(k));
        assert_eq!(cursor_color_over(grey(k - 1), white, black, 0.6), white);
        // The foreground fallback is checked as drawn too: the cursor fails, a dim fg that
        // passes opaque fails drawn, so black/white wins (white on black).
        assert_eq!(cursor_color_over(grey(v), grey(v), black, 0.6), white);
        // Nothing contrasts (cursor, fg and bg are all white): the more contrasting of black and
        // white as drawn is returned; black drawn at 0.6 over white is grey 102.
        assert_eq!(cursor_color_over(white, white, white, 0.6), black);
    }

    #[test]
    fn the_black_or_white_fallback_is_chosen_by_contrast_as_drawn() {
        let (black, white) = (Rgb(0, 0, 0), Rgb(255, 255, 255));
        // Mid grey 116: opaque, white contrasts a little more than black (white wins ties);
        // drawn at 0.6, black shows as grey 46 (2.91) and white as 189 (2.76), so black wins.
        let bg = Rgb(116, 116, 116);
        assert!(
            contrast_ratio(white, bg) >= contrast_ratio(black, bg),
            "opaque picks white"
        );
        assert_eq!(cursor_color_over(bg, bg, bg, 1.0), white);
        assert_eq!(cursor_color_over(bg, bg, bg, 0.6), black);
    }
}
