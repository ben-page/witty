//! Tests of [`readable`] and of the shapes it leaves alone.

use super::*;

/// Colours over the whole cube, greys included: 6 levels per channel.
fn cube() -> Vec<Rgb> {
    let level = |i: usize| (i * 51) as u8;
    (0..216)
        .map(|i| Rgb(level(i / 36), level(i / 6 % 6), level(i % 6)))
        .collect()
}

#[test]
fn text_reaches_the_ratio_whenever_white_or_black_does() {
    let (white, black) = (Rgb(255, 255, 255), Rgb(0, 0, 0));
    let mut lifted = 0;
    for min in [3.0_f32, 4.5, 7.0, 21.0] {
        let want = f64::from(min);
        for bg in cube() {
            let best = contrast_ratio(white, bg).max(contrast_ratio(black, bg));
            for fg in cube() {
                let got = readable(fg, bg, min);
                let ratio = contrast_ratio(got, bg);
                if contrast_ratio(fg, bg) >= want {
                    assert_eq!(got, fg, "{fg} on {bg} at {min} already reads");
                } else if best >= want {
                    assert!(ratio >= want, "{fg} on {bg} at {min}: {got} has {ratio}");
                    lifted += 1;
                } else {
                    assert_eq!(ratio, best, "{fg} on {bg} at {min}: the stronger end");
                }
            }
        }
    }
    assert!(lifted > 10_000, "lifted {lifted}");
}

#[test]
fn text_moves_no_further_than_it_must_and_away_from_its_background() {
    let bg = Rgb(0x1b, 0x1c, 0x1f);
    let fg = Rgb(0x33, 0x35, 0x3a);
    let got = readable(fg, bg, 4.5);
    let ratio = contrast_ratio(got, bg);
    assert!((4.5..4.6).contains(&ratio), "{got}: {ratio}");
    // Red text keeps its hue.
    let red = readable(Rgb(0x90, 0, 0), bg, 4.5);
    assert!(red.0 > red.1 && red.1 == red.2, "{red}");
    // Dark text on a light background darkens.
    let ink = readable(Rgb(0xc4, 0xc3, 0xbd), Rgb(0xee, 0xee, 0xeb), 4.5);
    assert!(relative_luminance(ink) < relative_luminance(Rgb(0xc4, 0xc3, 0xbd)));
    // Text darker than a dark background has no room below it.
    let up = readable(Rgb(0, 0, 0), bg, 4.5);
    assert!(contrast_ratio(up, bg) >= 4.5 && relative_luminance(up) > relative_luminance(bg));
}

#[test]
fn text_in_its_backgrounds_own_colour_shows() {
    let s = witty_config::scheme("solarized-dark").expect("a bundled scheme");
    assert_eq!(s.palette[8], s.background, "bright black is the background");
    let got = readable(s.palette[8], s.background, 4.5);
    assert!(contrast_ratio(got, s.background) >= 4.5);
}

#[test]
fn shapes_that_meet_their_neighbours_keep_their_colour() {
    let mut s = ColorScheme::default();
    s.minimum_contrast = 7.0;
    let p = Palette::new(&s);
    let faint = Rgb(0x33, 0x35, 0x3a);
    for shape in [
        "\u{2500}",
        "\u{2588}",
        "\u{259f}",
        "\u{e0b0}",
        "\u{e0b4}",
        "\u{1fb00}",
    ] {
        assert_eq!(p.text_color(shape, faint, s.background), faint, "{shape:?}");
    }
    for text in ["a", "\u{24ff}", "\u{25a0}", "\u{e0a0}", "\u{f09b}"] {
        assert_ne!(p.text_color(text, faint, s.background), faint, "{text:?}");
    }
    s.minimum_contrast = 1.0;
    assert_eq!(Palette::new(&s).text_color("a", faint, s.background), faint);
}
