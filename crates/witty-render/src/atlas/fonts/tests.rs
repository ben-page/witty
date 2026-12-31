//! Tests of the font state: family choice, the fallback list, the emoji font and `set_font`.

use super::super::*;
use witty_config::FontSettings;

/// Whether `names` is in strictly increasing case-insensitive order (exact order breaking
/// ties), so sorted and without duplicates.
fn sorted_unique(names: &[String]) -> bool {
    names.windows(2).all(|w| {
        let key = |s: &String| (s.to_lowercase(), s.clone());
        key(&w[0]) < key(&w[1])
    })
}

#[test]
fn font_families_are_sorted_unique_and_monospace_is_a_subset() {
    let faces = [
        ("Noto Sans", false),
        ("DejaVu Sans Mono", true),
        ("noto sans", false),
        ("DejaVu Sans Mono", true),
        ("Noto Sans", false),
        (".Hidden", true),
        ("Fira Code", true),
        ("Fira Code", false),
    ];
    let f = FontFamilies::from_faces(faces);
    assert_eq!(
        f.all,
        ["DejaVu Sans Mono", "Fira Code", "Noto Sans", "noto sans"]
    );
    assert_eq!(f.monospace, ["DejaVu Sans Mono", "Fira Code"]);

    // A real database with the bundled face loaded twice lists its family once.
    let mut db = test_font_db();
    db.load_font_data(TEST_FONT_DATA.to_vec());
    assert_eq!(db.len(), 2);
    let atlas = Atlas::with_font_db(db, &FontSettings::default(), "Noto Color Emoji", 1.0);
    let f = atlas.font_families();
    assert_eq!(f.all, [TEST_FAMILY]);
    assert!(sorted_unique(&f.all), "{:?}", f.all);
    assert!(sorted_unique(&f.monospace), "{:?}", f.monospace);
    assert!(f.monospace.iter().all(|m| f.all.contains(m)));
}

/// An atlas on [`test_font_db`] for `family` that asks `system_monospace` for the system's
/// monospace family, as [`Atlas::new`] does. The tests that use it check the database's
/// monospace family, not `primary`: the database holds one family, so `primary` resolves
/// to it whatever is asked for.
fn atlas_asking(family: Option<&str>, system_monospace: impl FnOnce() -> Vec<String>) -> Atlas {
    let mut font = FontSettings::default();
    font.family = family.map(str::to_owned);
    Atlas::with_locale_and_db(
        FONT_DB_LOCALE.to_owned(),
        test_font_db(),
        &font,
        "Noto Color Emoji",
        1.0,
        system_monospace,
    )
}

#[test]
fn with_no_system_answer_an_unset_family_asks_for_the_documented_font() {
    // Last resort for a database without bundled faces.
    let atlas = atlas_asking(None, Vec::new);
    assert_eq!(
        atlas.fonts.db().family_name(&Family::Monospace),
        "Noto Sans Mono"
    );
    assert_eq!(DEFAULT_MONOSPACE_FAMILY, "Noto Sans Mono");
}

#[test]
fn an_unset_family_asks_for_the_system_monospace_family() {
    let atlas = atlas_asking(None, || vec![TEST_FAMILY.to_owned()]);
    assert_eq!(
        atlas.fonts.db().family_name(&Family::Monospace),
        TEST_FAMILY
    );
}

#[test]
fn a_family_cleared_after_a_set_start_asks_for_the_system_monospace_family() {
    let mut asked = 0;
    let mut atlas = atlas_asking(Some(TEST_FAMILY), || {
        asked += 1;
        vec![TEST_FAMILY.to_owned()]
    });
    assert_eq!(asked, 1, "asked once, at start, with the family set");
    // A live clear (the settings dialog's preview) does not ask again: it reuses the answer.
    atlas.set_font(&FontSettings::default(), 1.0);
    assert_eq!(
        atlas.fonts.db().family_name(&Family::Monospace),
        TEST_FAMILY
    );
}

#[test]
fn a_system_family_that_is_not_installed_is_no_answer() {
    let atlas = atlas_asking(None, || vec!["No Such Family 7f3a".to_owned()]);
    assert_eq!(
        atlas.fonts.db().family_name(&Family::Monospace),
        DEFAULT_MONOSPACE_FAMILY
    );
}

#[test]
fn a_system_family_that_is_not_installed_falls_through_to_the_next() {
    // The desktop's family with its style word, not installed, then without it, installed.
    let styled = format!("{TEST_FAMILY} Bold");
    let atlas = atlas_asking(None, || {
        vec![
            styled,
            TEST_FAMILY.to_owned(),
            "No Such Family 7f3a".to_owned(),
        ]
    });
    assert_eq!(
        atlas.fonts.db().family_name(&Family::Monospace),
        TEST_FAMILY
    );
}

#[test]
fn no_installed_system_family_asks_for_the_documented_font() {
    let atlas = atlas_asking(None, || {
        vec![
            "No Such Family 7f3a".to_owned(),
            "No Such Family 9c1e".to_owned(),
        ]
    });
    assert_eq!(
        atlas.fonts.db().family_name(&Family::Monospace),
        DEFAULT_MONOSPACE_FAMILY
    );
}

#[test]
fn changing_the_emoji_font_drops_cached_glyphs() {
    // The emoji font is not in the test database; the cache and the epoch are what is tested.
    let mut atlas = test_atlas(TEST_FAMILY);
    atlas.glyph("😀", false, false);
    assert!(atlas.cache_len() > 0, "the emoji glyph was cached");
    let before = atlas.epoch();
    atlas.set_emoji_font("Other");
    assert_eq!(atlas.cache_len(), 0);
    assert_eq!(atlas.epoch(), before + 1);
}

#[test]
fn same_emoji_font_changes_nothing() {
    let mut atlas = test_atlas(TEST_FAMILY);
    atlas.glyph("😀", false, false);
    let (len, before) = (atlas.cache_len(), atlas.epoch());
    atlas.set_emoji_font("Noto Color Emoji");
    assert_eq!(atlas.cache_len(), len);
    assert_eq!(atlas.epoch(), before);
}

/// An atlas on the system's fonts with primary `DejaVu Sans Mono` and `fallbacks`; fails the
/// test, naming the family, when it or a family in `needs` is not installed. Only tests
/// marked `#[ignore = "needs <family>"]` use it: the gate reads no system font.
fn atlas_with(fallbacks: &[&str], needs: &[&str]) -> Atlas {
    let dejavu = "DejaVu Sans Mono";
    let needs: Vec<&str> = std::iter::once(dejavu)
        .chain(needs.iter().copied())
        .collect();
    atlas_for(dejavu, fallbacks, &needs)
}

/// An atlas on the system's fonts with primary `primary` and `fallbacks`; fails the test,
/// naming the family, when a family in `needs` is not installed (`#[ignore]`d tests only).
fn atlas_for(primary: &str, fallbacks: &[&str], needs: &[&str]) -> Atlas {
    let mut font = FontSettings::default();
    font.family = Some(primary.to_owned());
    font.fallbacks = fallbacks.iter().map(|&f| f.to_owned()).collect();
    let atlas = Atlas::new(&font, "Noto Color Emoji", 1.0, Vec::new);
    for family in needs {
        assert!(
            fallback::is_installed(atlas.fonts.db(), family),
            "font family {family:?} is not installed"
        );
    }
    atlas
}

#[test]
#[ignore = "needs JetBrains Mono"]
fn jetbrains_mono_joins_arrows() {
    let jb = "JetBrains Mono";
    let mut atlas = atlas_for(jb, &[], &[jb]);
    for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
        assert!(
            atlas.joins("->", bold, italic),
            "bold {bold} italic {italic}"
        );
    }
    assert!(atlas.joins("=>", false, false));
    assert!(atlas.joins("!=", false, false));
    assert!(!atlas.joins("+-", false, false));
    assert!(!atlas.joins(",.", false, false));
    // The joined run rasterizes as one glyph about two cells wide.
    let g = atlas.glyph("->", false, false).expect("a glyph");
    assert!(g.src.w as f32 > atlas.metrics.w, "{g:?}");
    assert!(g.src.w as f32 <= 2.0 * atlas.metrics.w + 2.0, "{g:?}");
    // A 16-char run shapes on one line (the scratch buffer must not wrap it).
    let long = "=".repeat(crate::ligature::MAX_LIGATURE_RUN);
    let g = atlas.glyph(&long, false, false).expect("a glyph");
    assert!(g.src.h as f32 <= atlas.metrics.h, "one line: {g:?}");
}

#[test]
#[ignore = "needs Noto Sans Mono CJK SC"]
fn missing_primary_resolves_to_the_face_that_draws_latin() {
    let (missing, cjk) = ("No Such Family 7f3a", "Noto Sans Mono CJK SC");
    let mut atlas = atlas_for(missing, &[cjk], &[cjk]);
    assert_eq!(
        atlas.family_used("a"),
        None,
        "Latin stays with the face cosmic-text chose for the missing primary"
    );
    assert_eq!(atlas.family_used("中").as_deref(), Some(cjk));
}

#[test]
#[ignore = "needs DejaVu Sans Mono and Noto Sans Mono CJK SC"]
fn fallback_family_draws_a_char_the_primary_lacks() {
    let cjk = "Noto Sans Mono CJK SC";
    let mut atlas = atlas_with(&[cjk], &[cjk]);
    assert_eq!(atlas.family_used("中").as_deref(), Some(cjk));
    assert!(atlas.glyph("中", false, false).is_some());
    assert_eq!(atlas.family_used("a"), None, "the primary draws Latin");

    let before = atlas.epoch();
    atlas.set_fallbacks(&[cjk.to_owned()]);
    assert_eq!(atlas.epoch(), before, "the same list changes nothing");
    assert!(atlas.cache_len() > 0);
    atlas.set_fallbacks(&[]);
    assert_eq!(atlas.epoch(), before + 1, "a new list bumps the epoch");
    assert_eq!(atlas.cache_len(), 0, "and drops cached glyphs");
    assert_eq!(atlas.family_used("中"), None);
}

#[test]
#[ignore = "needs DejaVu Sans Mono, Noto Sans CJK JP and Noto Sans Mono CJK SC"]
fn fallbacks_are_tried_in_order_and_missing_ones_skipped() {
    let (jp, sc) = ("Noto Sans CJK JP", "Noto Sans Mono CJK SC");
    let mut atlas = atlas_with(&["No Such Family 7f3a", jp, sc], &[jp, sc]);
    assert_eq!(atlas.family_used("中").as_deref(), Some(jp));
    atlas.set_fallbacks(&[sc.to_owned(), jp.to_owned()]);
    assert_eq!(atlas.family_used("中").as_deref(), Some(sc));
}

#[test]
#[ignore = "needs DejaVu Sans Mono and Noto Sans Mono CJK SC"]
fn bold_and_italic_primary_faces_do_not_fall_back() {
    let cjk = "Noto Sans Mono CJK SC";
    let mut atlas = atlas_with(&[cjk], &[cjk]);
    for (bold, italic) in [(true, false), (false, true), (true, true)] {
        assert_eq!(
            atlas.family_used_styled("a", bold, italic),
            None,
            "bold {bold} italic {italic} Latin comes from DejaVu Sans Mono's own faces"
        );
    }
    assert_eq!(
        atlas.family_used_styled("中", true, false).as_deref(),
        Some(cjk)
    );
}

#[test]
#[ignore = "needs DejaVu Sans Mono and Noto Sans Mono CJK SC"]
fn cache_hits_never_reach_the_fallback_logic() {
    let cjk = "Noto Sans Mono CJK SC";
    let mut atlas = atlas_with(&[cjk], &[cjk]);
    atlas.glyph("中", false, false);
    let trials = atlas.fallback_trials;
    assert!(trials > 0, "the miss consulted the fallbacks");
    for _ in 0..10 {
        atlas.glyph("中", false, false);
    }
    assert_eq!(atlas.fallback_trials, trials, "hits never shape again");
}

#[test]
#[ignore = "needs DejaVu Sans Mono and Noto Sans Mono CJK SC"]
fn emoji_keep_the_emoji_font() {
    let cjk = "Noto Sans Mono CJK SC";
    let mut atlas = atlas_with(&[cjk], &[cjk]);
    assert_eq!(atlas.family_used("😀"), None);
    assert_eq!(atlas.fallback_trials, 0, "emoji never try the fallbacks");
}

#[test]
#[ignore = "needs DejaVu Sans Mono and Noto Sans Mono CJK SC"]
fn set_font_applies_the_fallback_list() {
    let cjk = "Noto Sans Mono CJK SC";
    let mut atlas = atlas_with(&[], &[cjk]);
    assert_eq!(atlas.family_used("中"), None);
    let mut font = FontSettings::default();
    font.family = Some("DejaVu Sans Mono".to_owned());
    font.fallbacks = vec![cjk.to_owned()];
    atlas.set_font(&font, 1.0);
    assert_eq!(atlas.family_used("中").as_deref(), Some(cjk));
}

#[test]
fn terminal_default_has_four_faces_and_six_icons_and_survives_a_live_reset() {
    let mut a = Atlas::window_with_db(
        FONT_DB_LOCALE.to_owned(),
        test_font_db(),
        &FontSettings::default(),
        "Noto Color Emoji",
        1.0,
        || panic!("no desktop lookup with bundled fonts"),
    );
    let name = "Monaspace Neon NF";
    assert_eq!(a.primary.as_deref(), Some(name));
    assert!(a.font_families().monospace.iter().any(|n| n == name));
    let mut faces = std::collections::HashSet::new();
    for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
        a.shape_cell("M", bold, italic);
        let g = &a.scratch.layout_runs().next().unwrap().glyphs[0];
        assert!(fallback::all_from(a.fonts.db(), &a.scratch, name));
        faces.insert(g.font_id);
    }
    assert_eq!(faces.len(), 4);
    // Only the opt-in ligature planner shapes these as whole runs.
    for run in ["->", "=>", "!=", "===", "<=", ">=", "::"] {
        assert!(a.joins(run, false, false), "{run}");
    }
    for icon in [
        "\u{e0a0}", "\u{e0b0}", "\u{f09b}", "\u{e73c}", "\u{e7a8}", "\u{f179}",
    ] {
        a.shape_cell(icon, false, false);
        assert!(
            fallback::all_from(a.fonts.db(), &a.scratch, name),
            "{icon:?}"
        );
        assert_ne!(
            a.scratch.layout_runs().next().unwrap().glyphs[0].glyph_id,
            0
        );
    }
    let mut custom = FontSettings::default();
    custom.family = Some(TEST_FAMILY.into());
    a.set_font(&custom, 1.0);
    assert_eq!(a.primary, custom.family);
    a.set_font(&FontSettings::default(), 1.0);
    assert_eq!(a.primary.as_deref(), Some(name));
}

#[test]
fn ui_fonts_match_by_family_and_reuse_a_single_face() {
    let atlas = Atlas::with_font_db(
        test_font_db(),
        &FontSettings::default(),
        "Noto Color Emoji",
        1.0,
    );
    assert!(atlas.ui_font("No such font").is_none());
    let [regular, medium] = atlas.ui_font(TEST_FAMILY).unwrap().load().unwrap();
    assert_eq!(regular.bytes(), TEST_FONT_DATA);
    assert!(std::sync::Arc::ptr_eq(&regular.font, &medium.font));
}

/// An atlas on the bundled terminal faces and the test font, for `family` with `features`.
fn featured(family: Option<&str>, fallbacks: &[&str], features: &[&str]) -> Atlas {
    let mut font = FontSettings::default();
    font.family = family.map(str::to_owned);
    font.fallbacks = fallbacks.iter().map(|f| (*f).to_owned()).collect();
    font.features = features.iter().map(|f| (*f).to_owned()).collect();
    let locale = FONT_DB_LOCALE.to_owned();
    Atlas::window_with_db(
        locale,
        test_font_db(),
        &font,
        "Noto Color Emoji",
        1.0,
        || panic!("no desktop lookup with bundled fonts"),
    )
}

/// The glyph ids `text` shapes to.
fn ids(a: &mut Atlas, text: &str) -> Vec<u16> {
    a.shape_cell(text, false, false);
    let runs = a.scratch.layout_runs();
    runs.flat_map(|r| r.glyphs.iter().map(|g| g.glyph_id))
        .collect()
}

#[test]
fn a_feature_picks_an_alternate_of_the_characters_it_covers() {
    let mut plain = featured(None, &[], &[]);
    let zeros: Vec<_> = ["cv01=1", "cv01=2", "cv01=3", "cv01=4"]
        .iter()
        .map(|f| ids(&mut featured(None, &[], &[f]), "0"))
        .chain([ids(&mut plain, "0")])
        .collect();
    let distinct: std::collections::HashSet<_> = zeros.iter().collect();
    assert_eq!(distinct.len(), 5, "{zeros:?}");
    let mut slashed = featured(None, &[], &["cv01=2"]);
    assert_eq!(ids(&mut slashed, "a"), ids(&mut plain, "a"));
    let mut unknown = featured(None, &[], &["zz99", "-zz98"]);
    assert_eq!(ids(&mut unknown, "0"), ids(&mut plain, "0"));
    // A later entry wins, and a live change applies.
    let mut both = featured(None, &[], &["cv01=2", "-cv01"]);
    assert_eq!(ids(&mut both, "0"), ids(&mut plain, "0"));
    let before = plain.epoch();
    let mut font = FontSettings::default();
    font.features = vec!["cv01=2".to_owned()];
    plain.set_font(&font, 1.0);
    assert!(plain.epoch() > before, "cached glyphs are dropped");
    assert_eq!(ids(&mut plain, "0"), ids(&mut slashed, "0"));
}

#[test]
fn a_feature_turns_off_one_of_the_ligature_sets() {
    let mut all = featured(None, &[], &[]);
    let mut no_arrows = featured(None, &[], &["-ss03"]);
    assert!(all.joins("->", false, false) && all.joins("!=", false, false));
    assert!(!no_arrows.joins("->", false, false), "ss03 is the arrows");
    assert!(no_arrows.joins("!=", false, false), "the others stay on");
}

#[test]
fn a_fallback_family_gets_no_features() {
    // The test font lacks this asterisk; Monaspace has it, and `cv31` changes it.
    let star = "\u{2731}";
    let bundled = FontSettings::DEFAULT_FAMILY;
    let mut primary = featured(None, &[], &["cv31"]);
    let mut plain = featured(None, &[], &[]);
    assert_ne!(ids(&mut primary, star), ids(&mut plain, star));
    let mut a = featured(Some(super::super::TEST_FAMILY), &[bundled], &["cv31"]);
    assert_eq!(a.family_used(star).as_deref(), Some(bundled));
    assert_eq!(ids(&mut a, star), ids(&mut plain, star));
}
