//! The settings dialog's search: the sidebar while it has text, clearing
//! it, and its cached result. Rows as they show their values: a percentage,
//! and the emoji font's empty choice, which names the font it stands for
//! (only a font drop-down leaves that name out of its list). The font list
//! reaching an open dialog.

use egui::{Color32, FullOutput, Key, Modifiers, Rect, Shape};
use witty_render::FontFamilies;

use crate::test_events::{press, press_with};

use super::*;
use crate::app::test_support::text;

/// The default emoji font, which an empty `emoji_font` stands for.
const NOTO_EMOJI: &str = "Noto Color Emoji";

/// The colour the text drawn at `at` was drawn in.
fn color_at(out: &FullOutput, at: Rect) -> Color32 {
    shapes(out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.rect.translate(t.pos.to_vec2()) == at => {
                let own = t.galley.job.sections[0].format.color;
                Some(if own == Color32::PLACEHOLDER {
                    t.fallback_color
                } else {
                    own
                })
            }
            _ => None,
        })
        .expect("a text is drawn there")
}

/// Each category's pill label in the sidebar (left of the pane) in `out`.
fn pill_labels(app: &ClientApp, out: &FullOutput) -> Vec<(Category, Rect)> {
    let left = pane_left(app);
    Category::ALL
        .iter()
        .map(|&c| {
            let at = texts(out)
                .into_iter()
                .find(|(t, r)| t == c.label() && r.right() < left)
                .unwrap_or_else(|| panic!("{c:?}'s pill"))
                .1;
            (c, at)
        })
        .collect()
}

/// Whether a rect filled in `fill` is drawn around `at`.
fn filled_around(out: &FullOutput, fill: Color32, at: Rect) -> bool {
    shapes(out)
        .into_iter()
        .any(|s| matches!(s, Shape::Rect(r) if r.fill == fill && r.rect.contains_rect(at)))
}

#[test]
fn the_sidebar_dims_categories_without_a_match() {
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| d.query = "tab".into())));
    let out = app.show_dialog(big(), 4, Vec::new());
    let found = search("tab");
    let c = app.chrome;
    let mut dimmed = 0;
    for (cat, at) in pill_labels(&app, &out) {
        let want = if found.iter().any(|(m, _)| *m == cat) {
            c.text
        } else {
            dimmed += 1;
            c.dim.gamma_multiply(0.55)
        };
        assert_eq!(color_at(&out, at), want, "{cat:?}");
        assert!(!filled_around(&out, c.button, at), "{cat:?} is not filled");
    }
    assert!(dimmed > 0, "a category without a match");
}

#[test]
fn clearing_the_search_returns_to_the_selected_category() {
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
        d.category = Category::Terminal;
        d.query = "font".into();
    })));
    let out = app.show_dialog(big(), 4, Vec::new());
    let seen = pane_texts(&mut app, big());
    assert!(!seen.iter().any(|t| t == "Scrollback"), "{seen:?}");
    click(&mut app, big(), text(&out, "font").1.center());
    let clear = vec![
        press_with(Key::A, Modifiers::COMMAND),
        press(Key::Backspace),
    ];
    app.show_dialog(big(), 1, clear);
    assert_eq!(the_dialog(&mut app).query, "", "cleared");
    let out = app.show_dialog(big(), 2, Vec::new());
    let terminal = pill_labels(&app, &out)
        .into_iter()
        .find(|(c, _)| *c == Category::Terminal)
        .expect("the Terminal pill")
        .1;
    assert!(filled_around(&out, app.chrome.button, terminal), "selected");
    let seen = pane_texts(&mut app, big());
    assert!(seen.iter().any(|t| t == "Scrollback"), "{seen:?}");
    assert!(!seen.iter().any(|t| t == "Font size"), "{seen:?}");
}

/// A search result's entries by key.
fn keys(
    found: &[(Category, Vec<&'static witty_config::Entry>)],
) -> Vec<(Category, Vec<&'static str>)> {
    found
        .iter()
        .map(|(c, es)| (*c, es.iter().map(|e| e.key).collect()))
        .collect()
}

#[test]
fn the_search_is_recomputed_only_when_the_query_changes() {
    let mut d = SettingsDialog::new(Settings::default(), 14.0);
    d.query = "tab".into();
    let first = d.results().as_ptr();
    let again = d.results().as_ptr();
    assert_eq!(first, again, "the same buffer: not searched again");
    assert_eq!(keys(d.results()), keys(&search("tab")));
    d.query = "font".into();
    let other = d.results().as_ptr();
    assert_ne!(other, first, "a new query: searched again");
    assert_eq!(keys(d.results()), keys(&search("font")));
}

/// Asserts the Background opacity row shows `n` and then "%" (egui draws
/// a number's suffix as its own text).
fn shows_percent(out: &FullOutput, n: &str) {
    let number = choice_on_row(out, "Background opacity", n);
    let percent = choice_on_row(out, "Background opacity", "%");
    let gap = percent.left() - number.right();
    assert!((0.0..4.0).contains(&gap), "{n}%: {number:?} {percent:?}");
}

#[test]
fn a_percent_entry_shows_percent() {
    let opacity = entry("window.opacity").expect("entry");
    let mut app = ClientApp::for_test();
    // The search brings the row into view.
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
        d.query = "opacity".into();
    })));
    let out = app.show_dialog(big(), 4, Vec::new());
    shows_percent(&out, "100");
    the_dialog(&mut app)
        .draft
        .set(opacity, SettingValue::Float(0.9));
    let out = app.show_dialog(big(), 2, Vec::new());
    shows_percent(&out, "90");
}

#[test]
fn font_families_reach_only_an_open_dialog() {
    let fonts = FontFamilies {
        monospace: vec!["Mono A".into()],
        all: vec!["Mono A".into(), "Sans B".into()],
    };
    let mut app = ClientApp::for_test();
    assert!(!app.give_font_families(fonts.clone()), "no dialog open");
    open(&mut app);
    assert!(
        app.give_font_families(fonts.clone()),
        "the dialog took them"
    );
    assert_eq!(the_dialog(&mut app).fonts, fonts);
}

/// Whether the row labelled `label` shows its changed dot in `out`.
fn has_dot(out: &FullOutput, label: &str) -> bool {
    let (_, l) = text(out, label);
    shapes(out).into_iter().any(|s| match s {
        Shape::Circle(c) => {
            c.center.x < l.left()
                && c.center.x > l.left() - 16.0
                && c.center.y > l.top()
                && c.center.y < l.bottom()
        }
        _ => false,
    })
}

/// The texts `t` drawn in `out` at or below `top`.
fn drawn_below(out: &FullOutput, t: &str, top: f32) -> Vec<Rect> {
    texts(out)
        .into_iter()
        .filter(|(s, r)| s == t && r.top() >= top)
        .map(|(_, r)| r)
        .collect()
}

/// The first row of the open drop-down under `button`: the text drawn
/// nearest below it, overlapping it across.
fn first_row(out: &FullOutput, button: Rect) -> (String, Rect) {
    texts(out)
        .into_iter()
        .filter(|(_, r)| r.top() >= button.bottom() && r.left() < button.right())
        .filter(|(_, r)| r.right() > button.left())
        .min_by(|a, b| a.1.top().total_cmp(&b.1.top()))
        .expect("the drop-down has rows")
}

#[test]
fn the_emoji_row_names_its_default_and_shows_no_dot() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), None);
    the_dialog(&mut app).fonts = FontFamilies {
        monospace: vec!["DejaVu Sans Mono".into()],
        all: vec!["DejaVu Sans".into(), NOTO_EMOJI.into(), "Twemoji".into()],
    };
    // The row is below the fold of its page.
    the_dialog(&mut app).query = "emoji".into();
    let out = app.show_dialog(big(), 4, Vec::new());
    let button = control(&out, "Emoji font");
    let shown = text(&out, NOTO_EMOJI).1;
    assert!(
        button.contains_rect(shown),
        "the drop-down shows the default"
    );
    click(&mut app, big(), button.center());
    let out = app.show_dialog(big(), 1, Vec::new());
    let other = drawn_below(&out, "System default", button.bottom());
    assert!(
        other.is_empty(),
        "the empty choice is not \"System default\""
    );
    let rows = drawn_below(&out, NOTO_EMOJI, button.bottom());
    assert_eq!(rows.len(), 1, "the list has the name once: {rows:?}");
    let (first, at) = first_row(&out, button);
    assert_eq!(first, NOTO_EMOJI, "the empty choice names the default");
    click(&mut app, big(), at.center());
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(!the_dialog(&mut app).draft.is_dirty(), "no change");
    assert!(!has_dot(&out, "Emoji font"), "no dot");
    // A Save of another edit writes no `emoji_font`.
    let on = Settings::default().font.ligatures;
    set(&mut app, "font.ligatures", SettingValue::Bool(!on));
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    let written = std::fs::read_to_string(&path).expect("written");
    assert!(!written.contains("emoji_font"), "{written}");
}

#[test]
fn a_profile_named_as_the_empty_choice_is_still_listed() {
    let mut settings = Settings::default();
    settings.profiles = ["Shell", "First profile"]
        .into_iter()
        .map(|n| {
            let mut p = witty_config::Profile::default();
            p.name = n.to_owned();
            p
        })
        .collect();
    let mut app = ClientApp::for_test();
    app.on_settings_loaded(settings.clone(), &[]);
    assert!(app.open_dialog(dialog_with(settings, |d| d.category = Category::Terminal)));
    let out = app.show_dialog(big(), 4, Vec::new());
    let button = control(&out, "Default profile");
    click(&mut app, big(), button.center());
    let out = app.show_dialog(big(), 1, Vec::new());
    let rows = drawn_below(&out, "First profile", button.bottom());
    assert_eq!(rows.len(), 2, "the empty choice and the profile: {rows:?}");
    let profile = rows
        .into_iter()
        .max_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("two rows");
    click(&mut app, big(), profile.center());
    let picked = the_dialog(&mut app)
        .draft
        .value(entry("default_profile").expect("entry"));
    assert_eq!(picked, SettingValue::Str("First profile".into()));
}

#[test]
fn ui_font_previews_saves_and_resets_independently() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), None);
    the_dialog(&mut app).fonts.all = vec!["Example".into(), "Inter".into()];
    // The row is below the fold of its page.
    the_dialog(&mut app).query = "ui font".into();
    let out = app.show_dialog(big(), 4, Vec::new());
    let button = control(&out, "UI font");
    assert!(button.contains_rect(text(&out, "Inter").1));
    click(&mut app, big(), button.center());
    let out = app.show_dialog(big(), 1, Vec::new());
    assert_eq!(first_row(&out, button).0, "Inter");
    assert_eq!(drawn_below(&out, "Inter", button.bottom()).len(), 1);
    click(&mut app, big(), text(&out, "Example").1.center());
    app.show_dialog(big(), 2, Vec::new());
    assert_eq!(app.settings.get().ui_font.as_deref(), Some("Example"));
    assert_eq!(app.settings.get().font, Settings::default().font);
    click(&mut app, big(), button.center());
    let out = app.show_dialog(big(), 1, Vec::new());
    click(&mut app, big(), text(&out, "Inter").1.center());
    assert_eq!(app.settings.get().ui_font, None);
    set(&mut app, "ui_font", SettingValue::Str("Example".into()));
    click_button(&mut app, "Save");
    assert!(closes(&mut app));
    let written = std::fs::read_to_string(path).unwrap();
    assert!(written.contains("ui_font = \"Example\""), "{written}");
}
