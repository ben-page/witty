//! Tests of the glyph cache: glyphs, the cache, the box limits and the test font itself.

use super::*;
use witty_config::FontSettings;

#[test]
fn zerowidth_flood_is_truncated() {
    let flood = format!("a{}", "\u{301}".repeat(1000));
    let t = truncate_cell_text(&flood);
    assert_eq!(t.chars().count(), 1 + MAX_ZEROWIDTH_PER_CELL);
    assert!(t.starts_with('a'));
    assert_eq!(truncate_cell_text("e\u{301}"), "e\u{301}");
    assert_eq!(truncate_cell_text(""), "");
}

#[test]
fn oversized_glyph_box_is_rejected_before_alloc() {
    assert!(glyph_box_ok(136, 128, 9.0, 18.0), "color emoji bitmap fits");
    assert!(
        !glyph_box_ok(4095, 10, 9.0, 18.0),
        "wider than sheet minus gutter"
    );
    assert!(!glyph_box_ok(10, 100_000, 9.0, 18.0));
    assert!(!glyph_box_ok(
        i64::from(i32::MAX),
        i64::from(i32::MAX),
        9.0,
        18.0
    ));
    assert!(!glyph_box_ok(0, 5, 9.0, 18.0));
    assert!(max_glyph_edge(1000.0, 2000.0) <= MAX_SIZE - 2);
}

#[test]
fn the_test_atlas_holds_only_the_bundled_family() {
    let atlas = test_atlas(TEST_FAMILY);
    let f = atlas.font_families();
    assert_eq!(f.all, [TEST_FAMILY], "no system font was read");
    assert_eq!(f.monospace, [TEST_FAMILY]);
}

#[test]
#[should_panic(expected = "\"No Such Family 7f3a\" is not in the test font database")]
fn a_missing_family_fails_the_test() {
    let _ = test_atlas("No Such Family 7f3a");
}

#[test]
fn a_right_to_left_glyph_sits_in_its_cell() {
    // The test font draws Hebrew; it lacks Arabic, whose letter draws the font's missing-glyph
    // box, still laid out right to left.
    let mut atlas = test_atlas(TEST_FAMILY);
    let cell = atlas.metrics.w;
    for (text, bold, italic) in [
        ("\u{5d0}", false, false),
        ("\u{5d0}\u{5b8}", false, false),
        ("\u{627}", false, false),
        ("\u{5d0}", true, false),
        ("\u{5d0}", false, true),
        ("\u{627}", true, true),
        ("a", false, false),
        ("M", false, false),
    ] {
        let g = atlas
            .glyph(text, bold, italic)
            .unwrap_or_else(|| panic!("no font draws {text:?}"));
        let (left, right) = (g.offset[0], g.offset[0] + g.src.w as f32);
        // The one regular face's synthetic italic leans a pixel past the right edge; the bug
        // put the glyph about 7 em to the right.
        let lean = if italic { 1.0 } else { 0.0 };
        assert!(
            left >= 0.0 && right <= cell + lean,
            "{text:?} bold={bold} italic={italic}: [{left}, {right}] outside cell width {cell}"
        );
    }
    // Left-to-right offsets are as they were before the fix.
    assert_eq!(
        atlas.glyph("a", false, false).map(|g| g.offset),
        Some([0.0, 6.0])
    );
    assert_eq!(
        atlas.glyph("M", false, false).map(|g| g.offset),
        Some([0.0, 4.0])
    );
}

#[test]
fn bold_and_italic_draw_from_the_one_regular_face() {
    // The test font has no bold or italic face: every style still draws, in its cell, and
    // italic is the regular face leaned (cosmic-text's synthetic italic).
    let mut atlas = test_atlas(TEST_FAMILY);
    let cell = atlas.metrics.w;
    for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
        let g = atlas
            .glyph("d", bold, italic)
            .unwrap_or_else(|| panic!("bold={bold} italic={italic}: no glyph"));
        let (left, right) = (g.offset[0], g.offset[0] + g.src.w as f32);
        assert!(
            left >= 0.0 && right <= cell + 2.0,
            "bold={bold} italic={italic}: [{left}, {right}] in a {cell} px cell"
        );
    }
    assert_eq!(atlas.cache_len(), 1, "one entry, four styles");
    assert_eq!(atlas.take_rasterized(), 4);
    let pixels = |atlas: &mut Atlas, italic: bool| {
        let g = atlas.glyph("d", false, italic).expect("a glyph");
        let rows = (g.src.y..g.src.y + g.src.h).map(|y| {
            (g.src.x..g.src.x + g.src.w)
                .map(|x| atlas.sheet.pixel(x, y)[3])
                .collect::<Vec<_>>()
        });
        (g.offset, rows.collect::<Vec<_>>())
    };
    assert_ne!(
        pixels(&mut atlas, false),
        pixels(&mut atlas, true),
        "italic leans"
    );
}

#[test]
fn a_character_the_font_lacks_draws_the_missing_glyph_box() {
    // Neither the test font nor a fallback draws these: each gets the font's missing-glyph
    // box, inside its cell, and a cache entry of its own.
    let mut atlas = test_atlas(TEST_FAMILY);
    let cell = atlas.metrics;
    let boxes: Vec<GlyphInfo> = ["中", "\u{627}", "\u{10ffff}"]
        .iter()
        .map(|t| {
            atlas
                .glyph(t, false, false)
                .unwrap_or_else(|| panic!("{t:?}: no glyph"))
        })
        .collect();
    for g in &boxes {
        assert_eq!(
            (g.src.w, g.src.h),
            (boxes[0].src.w, boxes[0].src.h),
            "{g:?}"
        );
        assert_eq!(g.offset, boxes[0].offset, "{g:?}");
        assert!(
            g.offset[0] >= 0.0 && g.offset[0] + g.src.w as f32 <= cell.w,
            "{g:?}"
        );
        assert!(
            g.offset[1] >= 0.0 && g.offset[1] + g.src.h as f32 <= cell.h,
            "{g:?}"
        );
    }
    assert_eq!(atlas.cache_len(), 3);
}

#[test]
fn a_font_without_ligatures_joins_nothing() {
    let mut atlas = test_atlas(TEST_FAMILY);
    for run in ["->", "=>", "!=", "===", "<=", "::", "+-"] {
        assert!(!atlas.joins(run, false, false), "{run}");
    }
    let long = "=".repeat(crate::ligature::MAX_LIGATURE_RUN);
    assert!(!atlas.joins(&long, false, false));
    let g = atlas.glyph(&long, false, false).expect("a glyph");
    assert!(
        g.src.h as f32 <= atlas.metrics.h,
        "one line, not wrapped: {g:?}"
    );
}

#[test]
fn glyph_cache_is_bounded() {
    let mut atlas = test_atlas(TEST_FAMILY);
    let epoch = atlas.epoch();
    // Distinct all-blank keys (NUL / space mixes) cost no rasterization.
    for i in 0..(MAX_CACHE_ENTRIES + 100) {
        let key: String = (0..18)
            .map(|b| if i >> b & 1 == 1 { ' ' } else { '\0' })
            .collect();
        assert!(atlas.glyph(&key, false, false).is_none());
        assert!(atlas.cache_len() <= MAX_CACHE_ENTRIES);
    }
    assert!(
        atlas.epoch() > epoch,
        "overflow cleared the cache through the epoch"
    );
}

#[test]
fn drawing_leaves_no_glyph_image_that_clear_keeps() {
    // 10,000 distinct draws: 100 glyphs the test font has, at 100 sizes. Each size change
    // clears the atlas, so any image left in cosmic-text's own cache outlives it.
    let chars: Vec<char> = ('!'..='~').chain('À'..='Å').collect();
    assert_eq!(chars.len(), 100);
    let mut atlas = test_atlas(TEST_FAMILY);
    let mut font = FontSettings::default();
    font.family = Some(TEST_FAMILY.to_owned());
    let mut drawn = 0;
    for size in 0..100u8 {
        atlas.set_font(&font, 1.0 + f32::from(size) / 20.0);
        for c in &chars {
            assert!(atlas.glyph(&c.to_string(), false, false).is_some(), "{c:?}");
            drawn += 1;
        }
    }
    assert_eq!(drawn, 10_000);
    let kept = atlas.swash.image_cache.len() + atlas.swash.outline_command_cache.len();
    assert_eq!(
        kept, 0,
        "glyph images cached where Atlas::clear never reaches"
    );
}

#[test]
fn cache_holds_a_large_screen_of_distinct_glyphs() {
    // The test font lacks these, so each draws its missing-glyph box: one cache entry and
    // one sheet allocation per char all the same.
    let mut atlas = test_atlas(TEST_FAMILY);
    let epoch = atlas.epoch();
    for i in 0..20_000u32 {
        let c = char::from_u32(0x4E00 + i).unwrap();
        atlas.glyph(&c.to_string(), false, false);
    }
    assert_eq!(atlas.cache_len(), 20_000);
    assert_eq!(atlas.epoch(), epoch, "no eviction below the sheet limit");
}
