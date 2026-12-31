//! Tests of the minimum contrast as rows draw it.

use super::mixed_row::styled;
use super::*;
use crate::atlas::{TEST_FAMILY, test_atlas};
use crate::color::contrast_ratio;
use witty_protocol::Color;

const MIN: f32 = 4.5;
/// Close to the default scheme's background.
const FAINT: Color = Color::Rgb(0x33, 0x35, 0x3a);

fn palette(min: f32) -> Palette {
    let mut s = witty_config::ColorScheme::default();
    s.minimum_contrast = min;
    Palette::new(&s)
}

fn build(
    p: &Palette,
    cells: &[DecodedCell],
    sel: Option<(u16, u16)>,
    link: RowLink<'_>,
) -> RowLayers {
    let mut atlas = test_atlas(TEST_FAMILY);
    let mut out = RowLayers::default();
    let mut ctx = RowCtx {
        atlas: &mut atlas,
        palette: p,
        ligatures: None,
    };
    let search = RowSearch::default();
    build_row(
        &mut ctx,
        cells,
        1,
        FlagLead::First,
        sel,
        search,
        link,
        &mut out,
    );
    out
}

/// The colour slot `slot` of cell `col` draws in.
fn ink(out: &RowLayers, col: usize, slot: usize) -> Rgb {
    let [r, g, b, a] = out.fg[col * FG_SLOTS_PER_CELL + slot].color;
    assert_eq!(a, 255, "cell {col} slot {slot} is drawn");
    Rgb(r, g, b)
}

#[test]
fn text_is_lifted_against_the_background_drawn_under_it() {
    let p = palette(MIN);
    let d = Color::Default;
    let cells = [
        styled("a", FAINT, d, 0),
        styled("b", d, d, flags::DIM),
        styled("c", Color::Rgb(0x60, 0x70, 0x80), d, 0),
        styled("d", FAINT, Color::Rgb(0x40, 0x40, 0x40), 0),
        styled("e", FAINT, d, flags::STRIKE | flags::UNDERLINE),
    ];
    let out = build(&p, &cells, Some((2, 3)), RowLink::default());
    let tint = mix(p.background, p.selection, SEL_NUM, SEL_DEN);
    let under = [
        p.background,
        p.background,
        tint,
        Rgb(0x40, 0x40, 0x40),
        p.background,
    ];
    for (c, bg) in under.into_iter().enumerate() {
        let ratio = contrast_ratio(ink(&out, c, 0), bg);
        assert!(ratio >= f64::from(MIN), "cell {c}: {ratio}");
    }
    let text = ink(&out, 4, 0);
    assert_eq!(
        ink(&out, 4, UNDERLINE_SLOT),
        text,
        "the lines follow the text"
    );
    assert_eq!(ink(&out, 4, STRIKE_OVERLINE_SLOT), text);
}

#[test]
fn an_armed_link_is_lifted_and_a_shape_and_a_hidden_cell_are_not() {
    let mut p = palette(MIN);
    p.link_armed = Rgb(0x30, 0x30, 0x60);
    let d = Color::Default;
    let cells = [
        styled("a", d, d, 0),
        styled("\u{2500}", FAINT, d, 0),
        styled("x", FAINT, d, flags::HIDDEN),
    ];
    let link = RowLink {
        cols: &[(0, 1)],
        look: LinkLook::Armed,
    };
    let out = build(&p, &cells, None, link);
    assert!(contrast_ratio(ink(&out, 0, 0), p.background) >= f64::from(MIN));
    assert_eq!(ink(&out, 1, 0), Rgb(0x33, 0x35, 0x3a), "a box line");
    let hidden = &out.fg[2 * FG_SLOTS_PER_CELL..];
    assert!(hidden.iter().all(|i| *i == Instance::default()));
}

#[test]
fn off_draws_the_colours_as_they_are() {
    let cells = [styled("a", FAINT, Color::Default, 0)];
    let out = build(&palette(1.0), &cells, None, RowLink::default());
    assert_eq!(ink(&out, 0, 0), Rgb(0x33, 0x35, 0x3a));
}

#[test]
fn the_colours_under_the_cursor_are_the_lifted_ones() {
    let p = palette(MIN);
    let mut g = GridView::new(3, 2);
    g.cursor.visible = true;
    g.cursor.row = 1;
    g.cursor.col = 0;
    g.row_mut(1)[0] = styled("a", FAINT, Color::Default, 0);
    let out = build(&p, g.row(1), None, RowLink::default());
    assert_eq!(colours_under_cursor(&g, &p).fg, ink(&out, 0, 0));
    assert_ne!(ink(&out, 0, 0), Rgb(0x33, 0x35, 0x3a));
}
