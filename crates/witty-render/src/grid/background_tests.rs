//! Which cell backgrounds a row draws itself, and which it leaves to the window.

use super::mixed_row::styled;
use super::*;
use crate::atlas::{TEST_FAMILY, test_atlas};
use witty_config::ColorScheme;
use witty_protocol::Color;

/// The background layer of `cells` as one row (row 1, so a cell's rect has a non-zero `y`),
/// with the given selection, and the atlas's metrics.
fn bg_layer(
    palette: &Palette,
    cells: &[DecodedCell],
    selected: Option<(u16, u16)>,
) -> (Vec<Instance>, CellMetrics) {
    let mut atlas = test_atlas(TEST_FAMILY);
    let m = atlas.metrics;
    let mut layers = RowLayers::default();
    let mut ctx = RowCtx {
        atlas: &mut atlas,
        palette,
        ligatures: None,
    };
    build_row(
        &mut ctx,
        cells,
        1,
        crate::flag::FlagLead::First,
        selected,
        RowSearch::default(),
        RowLink::default(),
        &mut layers,
    );
    (layers.bg, m)
}

fn scheme() -> ColorScheme {
    let mut sc = ColorScheme::default();
    sc.foreground = Rgb(200, 210, 220);
    sc.background = Rgb(10, 20, 30);
    sc.selection = Rgb(90, 40, 120);
    sc
}

#[test]
fn only_a_default_background_is_left_to_the_window() {
    let palette = Palette::new(&scheme());
    let d = Color::Default;
    let cells = [
        styled("a", d, d, 0),
        styled("b", d, Color::Rgb(10, 20, 30), 0),
        styled("c", d, d, flags::INVERSE),
        styled("d", d, d, 0),
    ];
    let (bg, m) = bg_layer(&palette, &cells, Some((3, 4)));
    let at = |i: usize| fill(i as f32 * m.w, m.h, m.w, m.h, [0; 4]);
    let want = |i: usize, c: Rgb| Instance {
        color: premul(c, 1.0),
        ..at(i)
    };
    assert_eq!(bg[0], Instance::default(), "a default cell");
    assert_eq!(
        bg[1],
        want(1, palette.background),
        "an explicit colour equal to the default"
    );
    assert_eq!(bg[1].color[3], 255);
    assert_eq!(
        bg[2],
        want(2, palette.foreground),
        "an inverse default cell"
    );
    let tint = mix(palette.background, palette.selection, SEL_NUM, SEL_DEN);
    assert_eq!(bg[3], want(3, tint), "a selected default cell");
}

#[test]
fn a_scheme_whose_ansi_colour_is_its_background_still_fills() {
    for (name, i) in [
        ("gruvbox-dark", 0u8),
        ("solarized-dark", 8),
        ("solarized-light", 15),
    ] {
        let sc = witty_config::scheme(name).expect("a built-in scheme");
        let palette = Palette::new(&sc);
        assert_eq!(
            palette.color(Color::Indexed(i), false),
            palette.background,
            "{name}: colour {i} is the background"
        );
        let cells = [styled("x", Color::Default, Color::Indexed(i), 0)];
        let (bg, _) = bg_layer(&palette, &cells, None);
        assert_eq!(bg[0].kind, KIND_FILL, "{name}");
        assert_eq!(bg[0].color, premul(palette.background, 1.0), "{name}");
        assert_ne!(bg[0], Instance::default(), "{name}");
    }
}

#[test]
fn a_wide_cell_fills_both_columns_and_its_spacer_nothing() {
    let palette = Palette::new(&scheme());
    let d = Color::Default;
    let mut spacer = styled("", d, d, 0);
    spacer.wide_spacer = true;
    let cells = [styled("W", d, Color::Rgb(10, 20, 30), flags::WIDE), spacer];
    let (bg, m) = bg_layer(&palette, &cells, None);
    assert_eq!(bg[0].kind, KIND_FILL);
    assert_eq!(bg[0].size, [2.0 * m.w, m.h]);
    assert_eq!(bg[0].color, premul(palette.background, 1.0));
    assert_eq!(bg[1], Instance::default());
}

#[test]
fn a_tint_that_changes_nothing_leaves_the_cell_to_the_window() {
    let mut sc = scheme();
    sc.selection = sc.background;
    let palette = Palette::new(&sc);
    let cells = [styled("a", Color::Default, Color::Default, 0)];
    let (bg, _) = bg_layer(&palette, &cells, Some((0, 1)));
    assert_eq!(bg[0], Instance::default());
}
