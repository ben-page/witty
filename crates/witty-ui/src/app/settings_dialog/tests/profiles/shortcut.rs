//! Recording a profile's shortcut.

use std::sync::Arc;

use super::*;
use crate::system_fonts::SystemFonts;
use crate::test_frame::{FOREIGN, HasForeign};

#[test]
fn recording_a_free_chord_sets_the_shortcut() {
    let mut app = page_app(base(), "Notes");
    record(&mut app, "Ctrl+Shift+K");
    let out = frame(&mut app);
    assert!(drawn(&out, PRESS_A_KEY), "the button says so");
    press_chord(&mut app, Key::N, held(true, true, false));
    assert_eq!(profile(&mut app, 1).shortcut.as_deref(), Some("ctrl+alt+n"));
    assert!(!the_dialog(&mut app).is_recording());
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, "Ctrl+Alt+N"), "the field");
    assert!(dotted(&out, "Shortcut", 16.0), "the field's dot");
    click_text(&mut app, BACK);
    let out = frame(&mut app);
    assert!(on_line(&out, "Notes", "Ctrl+Alt+N"), "the list");
}

#[test]
fn backspace_sets_automatic() {
    let mut app = page_app(base(), "Notes");
    record(&mut app, "Ctrl+Shift+K");
    press_chord(&mut app, Key::Backspace, Modifiers::NONE);
    assert_eq!(profile(&mut app, 1).shortcut, None);
    assert!(!the_dialog(&mut app).is_recording());
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, "Automatic (Ctrl+Shift+2)"), "the field");
    // Escape ends a recording only: no change, the dialog stays.
    record(&mut app, "Automatic (Ctrl+Shift+2)");
    press_chord(&mut app, Key::Escape, Modifiers::NONE);
    assert!(app.dialog.is_open());
    let d = the_dialog(&mut app);
    assert!(!d.is_recording() && !d.confirm_discard);
    assert_eq!(profile(&mut app, 1).shortcut, None);
}

#[test]
fn an_action_s_chord_asks_and_replace_frees_it() {
    let q = "Ctrl+Shift+T already does New Tab. Use it here instead?";
    // Cancel: nothing changes.
    let mut app = page_app(base(), "Notes");
    record(&mut app, "Ctrl+Shift+K");
    let out = press_chord(&mut app, Key::T, held(true, false, true));
    assert!(drawn(&out, q), "{q}");
    assert!(!the_dialog(&mut app).is_recording());
    answer(&mut app, q, "Cancel");
    let out = frame(&mut app);
    assert!(!drawn(&out, q), "answered");
    assert!(!the_dialog(&mut app).draft.is_dirty(), "Cancel: nothing");
    // Replace: one change gives Notes the chord and New Tab none.
    record(&mut app, "Ctrl+Shift+K");
    press_chord(&mut app, Key::T, held(true, false, true));
    let before = the_dialog(&mut app).draft.revision();
    answer(&mut app, q, "Replace");
    let d = the_dialog(&mut app);
    assert_eq!(d.draft.revision(), before + 1, "one draft change");
    assert_eq!(
        d.draft.shortcuts().chord(d.draft.base(), Action::NewTab),
        None
    );
    assert_eq!(
        profile(&mut app, 1).shortcut.as_deref(),
        Some("ctrl+shift+t")
    );
    // Saved, the file loads clean.
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), Some(TWO));
    app.on_settings_loaded(read_back(&path), &[]);
    the_dialog(&mut app).category = Category::Profiles;
    open_page(&mut app, "Notes");
    record(&mut app, "Ctrl+Shift+K");
    press_chord(&mut app, Key::T, held(true, false, true));
    answer(&mut app, q, "Replace");
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    let written = std::fs::read_to_string(&path).expect("the file");
    assert!(written.contains("new_tab = \"none\""), "{written}");
    let back = read_back(&path);
    assert_eq!(back.profiles[1].shortcut.as_deref(), Some("ctrl+shift+t"));
}

#[test]
fn another_profile_s_chord_makes_it_automatic() {
    let q = "Ctrl+Shift+K already does New Tab: Notes. Use it here instead?";
    let mut app = page_app(base(), "Box");
    record(&mut app, "Automatic (Ctrl+Shift+3)");
    let out = press_chord(&mut app, Key::K, held(true, false, true));
    assert!(drawn(&out, q), "{q}");
    let before = the_dialog(&mut app).draft.revision();
    answer(&mut app, q, "Replace");
    assert_eq!(
        the_dialog(&mut app).draft.revision(),
        before + 1,
        "one draft change"
    );
    assert_eq!(profile(&mut app, 1).shortcut, None, "Notes is Automatic");
    assert_eq!(
        profile(&mut app, 2).shortcut.as_deref(),
        Some("ctrl+shift+k")
    );
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, "Ctrl+Shift+K"), "Box's field");
}

#[test]
fn a_menu_chord_is_refused_and_keeps_recording() {
    let why = "alt+t opens the Tab menu (a menu chord); bind another chord, or take alt out of [menus] chord_modifiers";
    let mut app = page_app(base(), "Notes");
    record(&mut app, "Ctrl+Shift+K");
    let out = press_chord(&mut app, Key::T, held(false, true, false));
    assert!(drawn(&out, why), "the loader's message");
    assert!(!in_pane(&app, &out, "Replace"), "no question");
    assert!(drawn(&out, PRESS_A_KEY), "still recording");
    assert!(the_dialog(&mut app).is_recording());
    assert!(!the_dialog(&mut app).draft.is_dirty());
    assert!(app.mode.menu().is_none(), "no menu opened");
}

#[test]
fn recording_moves_nothing() {
    // The widest question an action can bring: the action whose name is
    // widest as drawn, on the chord with the longest text.
    let app = ClientApp::for_test();
    let name_of = |a: Action| owner_name(ShortcutOwner::Action(a), &Settings::default());
    let widest = *Action::ALL
        .iter()
        .max_by(|&&a, &&b| body_width(&app, &name_of(a)).total_cmp(&body_width(&app, &name_of(b))))
        .expect("actions");
    let chord = witty_config::parse_chord("ctrl+alt+shift+backspace").expect("a chord");
    let mut settings = base();
    witty_config::set_action_chord(&mut settings.keys, widest, Some(&chord));
    let q = format!(
        "Ctrl+Alt+Shift+Backspace already does {}. Use it here instead?",
        name_of(widest)
    );
    agent_stays(
        settings,
        big(),
        (Key::Backspace, held(true, true, true)),
        &q,
        2,
    );
    // A profile whose name has fewer characters than any action's longest,
    // but wider ones, asks a question a line taller.
    let longest = Action::ALL
        .iter()
        .map(|&a| name_of(a).chars().count())
        .max()
        .expect("actions");
    let wide = "W".repeat(longest - "New Tab: ".len() - 1);
    let mut settings = base();
    let mut p = named(&wide);
    p.shortcut = Some("ctrl+alt+shift+w".into());
    settings.profiles.push(p);
    let q = format!("Ctrl+Alt+Shift+W already does New Tab: {wide}. Use it here instead?");
    // In a narrower window, where it wraps further than the action's.
    let narrow = window(700.0, 1000.0);
    agent_stays(settings, narrow, (Key::W, held(true, true, true)), &q, 3);
}

#[test]
fn escape_closes_the_profile_s_question_and_keeps_the_dialog() {
    let q = "Ctrl+Shift+T already does New Tab. Use it here instead?";
    let mut app = page_app(base(), "Notes");
    record(&mut app, "Ctrl+Shift+K");
    let out = press_chord(&mut app, Key::T, held(true, false, true));
    assert!(drawn(&out, q), "asked");
    press_chord(&mut app, Key::Escape, Modifiers::NONE);
    assert!(app.dialog.is_open(), "Escape closed the question only");
    let out = frame(&mut app);
    assert!(!drawn(&out, q), "the question is closed");
    assert!(!the_dialog(&mut app).draft.is_dirty(), "like Cancel");
    press_chord(&mut app, Key::Escape, Modifiers::NONE);
    assert!(!app.dialog.is_open(), "a second Escape cancels the dialog");
}

#[test]
fn the_shortcut_is_read_only_while_keys_has_an_error() {
    for (key, line) in [
        ("keys", KEYS_ERROR),
        ("profiles", PROFILES_ERROR),
        ("menus", MENUS_ERROR),
    ] {
        let mut app = profiles_app(base());
        let feed = app.feed_settings();
        let error = load_error(3, key, &format!("{key} is broken"));
        feed.send(FileRead::Reload(Loaded::new(base(), vec![error])));
        app.reload_settings();
        open_page(&mut app, "Notes");
        scroll(&mut app, TO_END);
        click_text(&mut app, "Ctrl+Shift+K");
        let out = frame(&mut app);
        assert!(!drawn(&out, PRESS_A_KEY), "{key}: nothing records");
        assert!(!the_dialog(&mut app).is_recording(), "{key}");
        assert!(in_pane(&app, &out, line), "{key}: the read-only line");
        // The whole page is read-only: Name too.
        scroll(&mut app, -TO_END);
        type_into(&mut app, "Name", replace_with("Work"));
        assert_eq!(names(&mut app), ["Shell", "Notes", "Box"], "{key}");
        assert!(!the_dialog(&mut app).draft.is_dirty(), "{key}");
    }
}

/// The question that names another profile can wrap to more lines once the system's fonts draw
/// its name: the space under the row is that tall from the frame they arrive in.
#[test]
fn new_fonts_measure_the_space_again() {
    let provider = || SystemFonts::ready_with(Arc::new(HasForeign { scale: 2.0 }));
    let window = |fonts| {
        let mut settings = base();
        settings.profiles.push(named(&[FOREIGN; 20].join(" ")));
        let mut app = page_app(settings, "Notes");
        app.system_fonts = fonts;
        frame(&mut app);
        app
    };
    // Where the next row, Agent, shows its value: under the space.
    let below = |out: &egui::FullOutput| text(out, "None").1.top();
    let drawn = |app: &mut ClientApp| below(&app.show_dialog(big(), 1, Vec::new()));
    let mut app = window(SystemFonts::none());
    let before = drawn(&mut app);
    app.system_fonts = provider();
    let arrived = drawn(&mut app);
    let settled = below(&frame(&mut app));
    let want = drawn(&mut window(provider()));
    assert!(want > before + 10.0, "a line taller: {before} then {want}");
    assert_eq!(settled, want, "settled");
    assert_eq!(arrived, want, "the frame the fonts arrived in");
}
