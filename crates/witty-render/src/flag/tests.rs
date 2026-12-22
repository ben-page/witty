use super::*;
use crate::atlas::{Atlas, TEST_FAMILY, test_atlas};
use crate::color::Palette;
use crate::grid::{
    FG_SLOTS_PER_CELL, GridView, Instance, RowCtx, RowLayers, RowLink, RowSearch, build_row,
};
use crate::ligature::LigaturePlanner;
use witty_config::ColorScheme;
use witty_protocol::Color;

/// One cell per char: `G`, `B`, `F`, `R` as regional indicators, anything else itself.
fn cells(text: &str) -> Vec<DecodedCell> {
    text.chars()
        .map(|c| {
            let c = match c {
                'A'..='Z' => char::from_u32(0x1F1E6 + u32::from(c) - u32::from('A')).unwrap(),
                c => c,
            };
            DecodedCell {
                text: c.to_string(),
                ..DecodedCell::default()
            }
        })
        .collect()
}

/// The columns where a pair starts.
fn pairs(cells: &[DecodedCell], lead: FlagLead) -> Vec<usize> {
    let mut pairs = FlagPairs::new(lead);
    (0..cells.len())
        .filter(|&c| pairs.at(cells, c).is_some())
        .collect()
}

#[test]
fn indicators_pair_from_the_start_of_their_run() {
    for (text, want) in [
        ("GB", vec![0]),
        ("G", vec![]),
        ("xG B", vec![]),
        ("GBFR", vec![0, 2]),
        ("GBF", vec![0]),
        ("xGBxFR", vec![1, 4]),
        ("GxBFR", vec![2]),
    ] {
        assert_eq!(pairs(&cells(text), FlagLead::First), want, "{text}");
    }
    assert_eq!(
        FlagPairs::new(FlagLead::First).at(&cells("GB"), 0),
        Some(('\u{1F1EC}', '\u{1F1E7}'))
    );
}

#[test]
fn a_run_begun_before_the_row_keeps_its_pairs() {
    // `🇬` ended the row above: `🇧` is its other half, and the next flag is `🇫🇷`.
    assert_eq!(pairs(&cells("BFR"), FlagLead::Second), [1]);
    assert_eq!(pairs(&cells("BFRG"), FlagLead::Second), [1]);
    // Unknown: letters up to the end of the run, then flags again.
    assert_eq!(pairs(&cells("BFR GB"), FlagLead::Unknown), [4]);
    // The lead says nothing about a row that starts with other text.
    assert_eq!(pairs(&cells("xGB"), FlagLead::Second), [1]);
    assert_eq!(pairs(&cells("xGB"), FlagLead::Unknown), [1]);
}

#[test]
fn a_cluster_or_a_marked_indicator_is_not_half_a_pair() {
    let mut marked = cells("GBFR");
    marked[1].text.push('\u{301}');
    assert_eq!(pairs(&marked, FlagLead::First), [2]);

    // A mode 2027 flag is one wide cell; the pair after it is its own.
    let mut cluster = cells("GxFR");
    cluster[0].text.push('\u{1F1E7}');
    cluster[0].style.flags = flags::WIDE;
    cluster[1].text.clear();
    cluster[1].wide_spacer = true;
    assert_eq!(pairs(&cluster, FlagLead::First), [2]);

    let mut wide = cells("GB");
    wide[0].style.flags = flags::WIDE;
    assert_eq!(pairs(&wide, FlagLead::First), [] as [usize; 0]);
}

/// A grid of `rows`, all the same width, each continuing the one above when `wrapped`.
fn grid(rows: &[&str], wrapped: bool) -> GridView {
    let cols = rows[0].chars().count();
    let mut g = GridView::new(cols as u16, rows.len() as u16);
    for (r, text) in rows.iter().enumerate() {
        g.row_mut(r as u16).clone_from_slice(&cells(text));
    }
    g.mark_clean();
    g.set_flag_leads(|r| wrapped && r > 0);
    g
}

fn leads(g: &GridView) -> Vec<FlagLead> {
    (0..g.rows()).map(|r| g.flag_lead(r)).collect()
}

#[test]
fn a_wrapped_run_carries_its_pairing_down_the_rows() {
    use FlagLead::{First, Second};
    let g = grid(&["GBF", "RGB", "FRG", "Bxx"], true);
    assert_eq!(leads(&g), [First, Second, First, Second]);
    assert_eq!(
        g.dirty_rows(),
        [1, 3],
        "a row whose lead changed is redrawn"
    );
    // Rows of their own lines each start afresh.
    let g = grid(&["GBF", "FRG", "GBx"], false);
    assert_eq!(leads(&g), [First; 3]);
    assert_eq!(g.dirty_rows(), [] as [u16; 0]);
    // Other text at the start of a row needs no lead.
    assert_eq!(leads(&grid(&["xxG", "xGB"], true)), [First; 2]);
}

#[test]
fn overwriting_the_end_of_a_row_pairs_the_next_one_again() {
    let mut g = grid(&["xxG", "BFR"], true);
    assert_eq!(leads(&g), [FlagLead::First, FlagLead::Second]);
    g.mark_clean();
    g.row_mut(0)[2].text = "x".into();
    g.set_flag_leads(|r| r > 0);
    assert_eq!(leads(&g), [FlagLead::First; 2]);
    assert_eq!(g.dirty_rows(), [0, 1]);
    g.mark_clean();
    g.set_flag_leads(|r| r > 0);
    assert_eq!(
        g.dirty_rows(),
        [] as [u16; 0],
        "unchanged leads mark nothing"
    );
}

#[test]
fn a_run_begun_above_the_viewport_has_an_unknown_lead() {
    let mut g = grid(&["BFR", "GBx"], false);
    g.set_flag_leads(|_| true);
    assert_eq!(leads(&g), [FlagLead::Unknown; 2]);
    g.resize(3, 2);
    assert_eq!(leads(&g), [FlagLead::First; 2], "a resize forgets them");
}

#[test]
fn a_lead_can_be_read_in_the_middle_of_a_row() {
    use FlagLead::{First, Second, Unknown};
    let g = grid(&["xGBFx"], false);
    let at: Vec<_> = (0..=5).map(|c| g.flag_lead_at(0, c)).collect();
    assert_eq!(at, [First, First, Second, First, Second, First]);
    let mut g = grid(&["BFRx"], false);
    g.set_flag_leads(|_| true);
    assert_eq!(g.flag_lead_at(0, 2), Unknown);
    assert_eq!(g.flag_lead_at(0, 4), First);
    assert_eq!(g.flag_lead_at(9, 2), First, "no such row");
}

/// `cells` as row 0, drawn by `atlas`: each cell's background and foreground slots.
fn draw(atlas: &mut Atlas, cells: &[DecodedCell], ligatures: bool) -> RowLayers {
    let palette = Palette::new(&ColorScheme::default());
    let mut planner = LigaturePlanner::new();
    let mut out = RowLayers::default();
    build_row(
        &mut RowCtx {
            atlas,
            palette: &palette,
            ligatures: ligatures.then_some(&mut planner),
        },
        cells,
        0,
        FlagLead::First,
        None,
        RowSearch::default(),
        RowLink::default(),
        &mut out,
    );
    out
}

fn glyph_of(out: &RowLayers, col: usize) -> Instance {
    out.fg[col * FG_SLOTS_PER_CELL]
}

/// The test font has no flags; this one counts `🇬🇧` as one, drawn with the font's two boxes.
fn atlas_with_a_flag() -> Atlas {
    let mut atlas = test_atlas(TEST_FAMILY);
    atlas.pretend_flag('\u{1F1EC}', '\u{1F1E7}');
    atlas
}

#[test]
fn a_flag_is_one_glyph_over_both_cells_and_each_cell_keeps_the_rest() {
    let mut atlas = atlas_with_a_flag();
    let mut row = cells("xGBFR");
    row[1].style.bg = Color::Rgb(200, 0, 0);
    row[2].style.bg = Color::Rgb(0, 0, 200);
    row[2].style.flags = flags::UNDERLINE | flags::STRIKE;
    let flag = atlas.glyph("\u{1F1EC}\u{1F1E7}", false, false).unwrap();
    let w = atlas.metrics.w;
    for ligatures in [false, true] {
        let out = draw(&mut atlas, &row, ligatures);
        let drawn = glyph_of(&out, 1);
        assert_eq!(drawn.uv[..2], [flag.src.x as f32, flag.src.y as f32]);
        assert!((drawn.pos[0] - (w + flag.offset[0])).abs() < f32::EPSILON);
        assert_eq!(glyph_of(&out, 2), Instance::default(), "covered");
        assert_eq!((out.bg[1].pos[0], out.bg[1].size[0]), (w, w));
        assert_eq!((out.bg[2].pos[0], out.bg[2].size[0]), (2.0 * w, w));
        let slots = &out.fg[2 * FG_SLOTS_PER_CELL..3 * FG_SLOTS_PER_CELL];
        assert_ne!(slots[4], Instance::default(), "the underline stays");
        assert_ne!(slots[5], Instance::default(), "the strike stays");
        // The font has no `🇫🇷`: two letters.
        assert_ne!(glyph_of(&out, 3), Instance::default());
        assert_ne!(glyph_of(&out, 4), Instance::default());
    }
}

#[test]
fn a_hidden_half_shows_no_flag() {
    let mut atlas = atlas_with_a_flag();
    let mut row = cells("GB");
    row[1].style.flags = flags::HIDDEN;
    let out = draw(&mut atlas, &row, false);
    let alone = draw(&mut atlas, &cells("G"), false);
    assert_eq!(glyph_of(&out, 0), glyph_of(&alone, 0), "its letter alone");
    assert_eq!(glyph_of(&out, 1), Instance::default());

    row[0].style.flags = flags::HIDDEN;
    row[1].style.flags = 0;
    let out = draw(&mut atlas, &row, false);
    assert_eq!(glyph_of(&out, 0), Instance::default());
    assert_ne!(glyph_of(&out, 1), Instance::default(), "not covered");
}

#[test]
fn a_font_without_flags_draws_the_letters_as_before() {
    let mut atlas = test_atlas(TEST_FAMILY);
    let out = draw(&mut atlas, &cells("GB"), false);
    for col in [0, 1] {
        let own = glyph_of(&out, col);
        assert_ne!(own, Instance::default());
        let left = col as f32 * atlas.metrics.w;
        assert!(own.pos[0] >= left - atlas.metrics.w && own.pos[0] <= left + atlas.metrics.w);
    }
}

#[test]
#[ignore = "needs Noto Color Emoji"]
fn the_emoji_font_decides_which_pairs_are_flags() {
    let font = witty_config::FontSettings::default();
    let mut atlas = Atlas::new(&font, "Noto Color Emoji", 1.0, Vec::new);
    let ri = |c: char| char::from_u32(0x1F1E6 + u32::from(c) - u32::from('A')).unwrap();
    let flag = atlas.flag(ri('G'), ri('B')).expect("the UK flag");
    assert!(flag.color);
    assert!(atlas.flag(ri('F'), ri('R')).is_some());
    assert!(atlas.flag(ri('X'), ri('Q')).is_none(), "no such flag");
    let out = draw(&mut atlas, &cells("GBXQ"), false);
    let (g, w) = (glyph_of(&out, 0), atlas.metrics.w);
    assert!(g.size[0] > w && g.size[0] <= 2.0 * w, "over both cells");
    assert!(g.pos[0] >= 0.0 && g.pos[0] + g.size[0] <= 2.0 * w);
    assert_eq!(glyph_of(&out, 1), Instance::default());
    assert_ne!(glyph_of(&out, 2), Instance::default());
    assert_ne!(glyph_of(&out, 3), Instance::default());
}
