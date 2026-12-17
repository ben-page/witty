//! `OKLab` conversion: the perceptual space the chrome's colour roles are built
//! in, so a lightness step looks the same on every hue.
//!
//! Uses Björn Ottosson's published linear-sRGB to `OKLab` matrices.

use witty_config::Rgb;

use super::contrast::linear;

/// A colour in `OKLab`: perceptual lightness `l` (0 black, 1 white) and the
/// green-red `a` and blue-yellow `b` axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Oklab {
    pub l: f32,
    pub a: f32,
    pub b: f32,
}

/// The sRGB colour `c` in `OKLab`.
#[expect(
    clippy::many_single_char_names,
    reason = "the published matrices name their terms l, m, s, r, g, b"
)]
pub(crate) fn to_oklab(c: Rgb) -> Oklab {
    let (r, g, b) = (linear(c.0), linear(c.1), linear(c.2));
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    Oklab {
        l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        a: 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        b: 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    }
}

/// The sRGB colour nearest `c`; channels outside the gamut are clamped.
pub(crate) fn from_oklab(c: Oklab) -> Rgb {
    let (r, g, b) = linear_rgb(c);
    Rgb(encode(r), encode(g), encode(b))
}

/// Whether `c` is an sRGB colour: every linear channel within 0..=1 (a hair
/// of float error allowed), so [`from_oklab`] clamps nothing.
pub(crate) fn in_gamut(c: Oklab) -> bool {
    const EPS: f32 = 1e-4;
    let (r, g, b) = linear_rgb(c);
    [r, g, b].iter().all(|v| (-EPS..=1.0 + EPS).contains(v))
}

/// `c`'s linear-light sRGB channels, unclamped.
#[expect(
    clippy::many_single_char_names,
    reason = "the published matrices name their terms l, m, s, r, g, b"
)]
fn linear_rgb(c: Oklab) -> (f32, f32, f32) {
    let l = (c.l + 0.396_337_78 * c.a + 0.215_803_76 * c.b).powi(3);
    let m = (c.l - 0.105_561_346 * c.a - 0.063_854_17 * c.b).powi(3);
    let s = (c.l - 0.089_484_18 * c.a - 1.291_485_5 * c.b).powi(3);
    let r = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s;
    let g = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s;
    let b = -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s;
    (r, g, b)
}

/// The `OKLab` lightness of `c`.
pub(crate) fn lightness(c: Rgb) -> f32 {
    to_oklab(c).l
}

/// Linear light to an sRGB byte, clamped; NaN becomes 0.
fn encode(v: f32) -> u8 {
    let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    // The value is within 0..=255 after rounding, so the cast cannot truncate.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let byte = (s * 255.0).round() as u8;
    byte
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_values() {
        let near = |x: f32, y: f32| (x - y).abs() < 0.001;
        assert!(near(lightness(Rgb(255, 255, 255)), 1.0));
        assert!(near(lightness(Rgb(0, 0, 0)), 0.0));
        assert!(near(lightness(Rgb(0x80, 0x80, 0x80)), 0.5999));
        let red = to_oklab(Rgb(255, 0, 0));
        assert!(near(red.l, 0.6280) && near(red.a, 0.2249) && near(red.b, 0.1258));
        let blue = to_oklab(Rgb(0, 0, 255));
        assert!(near(blue.l, 0.4520) && near(blue.a, -0.0325) && near(blue.b, -0.3115));
    }

    #[test]
    fn every_scheme_colour_round_trips() {
        let mut checked = 0;
        for name in witty_config::SCHEME_NAMES {
            let scheme = witty_config::scheme(name).expect("every listed scheme exists");
            let colours = [scheme.background, scheme.foreground]
                .into_iter()
                .chain(scheme.palette.iter().copied());
            for c in colours {
                let back = from_oklab(to_oklab(c));
                let close = |x: u8, y: u8| x.abs_diff(y) <= 1;
                assert!(
                    close(c.0, back.0) && close(c.1, back.1) && close(c.2, back.2),
                    "{name}: {c:?} came back as {back:?}"
                );
                checked += 1;
            }
        }
        assert!(checked >= 18, "checked {checked} colours");
    }

    #[test]
    fn gamut_holds_srgb_and_rejects_what_it_clamps() {
        for c in [
            Rgb(0, 0, 0),
            Rgb(255, 255, 255),
            Rgb(255, 0, 0),
            Rgb(0, 0, 255),
        ] {
            assert!(in_gamut(to_oklab(c)), "{c:?}");
        }
        let blue = to_oklab(Rgb(0, 0, 255));
        assert!(!in_gamut(Oklab { l: 0.9, ..blue }));
    }

    #[test]
    fn out_of_range_input_is_clamped_not_nan() {
        // Valid Rgb is by type; the point is that these do not panic or wrap.
        let hi = from_oklab(Oklab {
            l: 1.5,
            a: 0.4,
            b: -0.4,
        });
        let lo = from_oklab(Oklab {
            l: -0.2,
            a: 0.4,
            b: -0.4,
        });
        let nan = from_oklab(Oklab {
            l: f32::NAN,
            a: 0.0,
            b: 0.0,
        });
        assert_eq!(nan, Rgb(0, 0, 0));
        assert!(hi.0 > 0 && lo.0 < 255);
        let grey = |l: f32| from_oklab(Oklab { l, a: 0.0, b: 0.0 });
        assert_eq!(grey(1.2), Rgb(255, 255, 255));
        assert_eq!(grey(-0.2), Rgb(0, 0, 0));
        let grey = from_oklab(Oklab {
            a: 0.0,
            b: 0.0,
            ..to_oklab(Rgb(255, 0, 0))
        });
        assert!(grey.0.abs_diff(grey.1) <= 1 && grey.1.abs_diff(grey.2) <= 1);
    }
}
