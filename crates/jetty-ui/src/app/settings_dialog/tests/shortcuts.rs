//! The Shortcuts page: every action under its menu with its chord, the
//! profiles' shortcuts read-only, the filter, the read-only state while
//! `[keys]`, `[[profiles]]` or `[menus]` has an error, the search's link to the
//! page, and recording a chord: each key a press could also act on, the clash
//! question, ↺, Save and a reload under the dialog.

use jetty_config::{Action, ShortcutOwner};

use super::*;
use crate::settings_dialog::shortcuts::{action_groups, owner_name};

/// The line above the rows while `[keys]` has an error.
const KEYS_ERROR: &str =
    "[keys] has an error in config.toml. Fix it there; this page is read-only until then.";
/// The line above the rows while `[[profiles]]` has an error.
const PROFILES_ERROR: &str =
    "[[profiles]] has an error in config.toml. Fix it there; this page is read-only until then.";
/// The line above the rows while both have errors.
const BOTH_ERROR: &str = "[keys] and [[profiles]] have errors in config.toml. Fix them there; this page is read-only until then.";
/// The line above the rows while `[menus]` has an error.
const MENUS_ERROR: &str =
    "[menus] has an error in config.toml. Fix it there; this page is read-only until then.";

/// What a row recording a key that types without Ctrl or Alt says under it.
const TYPES: &str =
    "a key that types needs ctrl or alt, or it would take the typing from the terminal";
/// What a row recording a bare Ctrl+letter says under it.
const RESERVED: &str = "bare ctrl+letter is reserved for the terminal program";

/// The profiles `Shell` (no shortcut) and `Notes` (`ctrl+shift+k`).
const PROFILES: &str = r#"[[profiles]]
name = "Shell"

[[profiles]]
name = "Notes"
shortcut = "ctrl+shift+k"
"#;

/// What `text` loads to; it must load clean.
fn loaded(text: &str) -> Settings {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    std::fs::write(&path, text).expect("write the fixture");
    let l = jetty_config::load(&path, &Settings::default());
    assert!(l.errors.is_empty(), "{text}\n{:?}", l.errors);
    l.settings
}

/// An app with the dialog open on the Shortcuts page over `settings`, the
/// page's filter holding `filter`.
fn shortcuts_app(settings: Settings, filter: &str) -> ClientApp {
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(settings, |d| {
        d.category = Category::Shortcuts;
        filter.clone_into(&mut d.shortcut_filter);
    })));
    app
}

/// The palette name of `a`, as the page shows it.
fn name(a: Action) -> String {
    owner_name(ShortcutOwner::Action(a), &Settings::default())
}

/// The text shape of `label` drawn in the right pane in `out`, with its
/// rect on screen: the lowest if more than one (a row's name under the
/// filter field's text).
fn shape_in_pane<'a>(
    app: &ClientApp,
    out: &'a egui::FullOutput,
    label: &str,
) -> (&'a egui::epaint::TextShape, Rect) {
    let left = pane_left(app);
    let d = dialog_rect(app);
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) if t.galley.text() == label => {
                Some((t, t.galley.rect.translate(t.pos.to_vec2())))
            }
            _ => None,
        })
        .filter(|(_, r)| r.left() >= left && d.contains_rect(*r))
        .max_by(|a, b| a.1.top().total_cmp(&b.1.top()))
        .unwrap_or_else(|| panic!("{label:?} is drawn in the pane"))
}

/// The rect of `label` drawn in the right pane in `out` (the lowest).
fn in_pane(app: &ClientApp, out: &egui::FullOutput, label: &str) -> Rect {
    shape_in_pane(app, out, label).1
}

/// The colour `label`'s text is drawn in, in the pane (the lowest).
fn colour_of(app: &ClientApp, out: &egui::FullOutput, label: &str) -> egui::Color32 {
    shape_in_pane(app, out, label).0.galley.job.sections[0]
        .format
        .color
}

/// The opacity `label`'s glyphs are drawn with, in the pane (the lowest):
/// below 1 in a disabled `Ui`, which fades the glyphs' colours.
fn opacity_of(app: &ClientApp, out: &egui::FullOutput, label: &str) -> f32 {
    let galley = &shape_in_pane(app, out, label).0.galley;
    let alpha = galley
        .rows
        .iter()
        .flat_map(|r| &r.row.visuals.mesh.vertices)
        .map(|v| v.color.a())
        .max()
        .unwrap_or_else(|| panic!("{label:?} has glyphs"));
    f32::from(alpha) / 255.0
}

#[test]
fn the_page_lists_every_action_under_its_menu() {
    let mut app = shortcuts_app(Settings::default(), "");
    let seen = pane_texts(&mut app, big());
    for g in action_groups() {
        assert!(seen.iter().any(|t| t == g.title), "{} in {seen:?}", g.title);
        for a in g.actions {
            let n = name(a);
            assert!(seen.contains(&n), "{a:?}: {n:?} in {seen:?}");
        }
    }
    // New Tab's default, and Paste Raw's (none).
    for chord in ["Ctrl+Shift+T", "None"] {
        assert!(seen.iter().any(|t| t == chord), "{chord} in {seen:?}");
    }
    for line in [KEYS_ERROR, PROFILES_ERROR, BOTH_ERROR, MENUS_ERROR] {
        assert!(!seen.iter().any(|t| t == line), "no error: {line}");
    }
    // From the top.
    let mut app = shortcuts_app(Settings::default(), "");
    let out = app.show_dialog(big(), 4, Vec::new());
    let file = in_pane(&app, &out, "File");
    let new_window = in_pane(&app, &out, &name(Action::NewWindow));
    let edit = in_pane(&app, &out, "Edit");
    assert!(file.bottom() <= new_window.top(), "{file:?} {new_window:?}");
    assert!(new_window.bottom() <= edit.top(), "{new_window:?} {edit:?}");
    // The filter field is drawn, with its hint; the rows are enabled.
    in_pane(&app, &out, "Filter shortcuts");
    assert!(opacity_of(&app, &out, &name(Action::NewWindow)) >= 1.0);
    assert!(!the_dialog(&mut app).draft.is_dirty());
}

#[test]
fn profiles_are_listed_greyed_and_not_editable() {
    let fixture = loaded(PROFILES);
    let mut app = shortcuts_app(fixture.clone(), "");
    let seen = pane_texts(&mut app, big());
    for t in [
        "Profiles",
        "Shell",
        "Notes",
        "Ctrl+Shift+K",
        "Automatic (Ctrl+Shift+1)",
        "set on the Profiles page",
    ] {
        assert!(seen.iter().any(|s| s == t), "{t} in {seen:?}");
    }
    // Clicking along each profile's row changes nothing.
    for (profile, chord) in [
        ("Notes", "Ctrl+Shift+K"),
        ("Shell", "Automatic (Ctrl+Shift+1)"),
    ] {
        let mut app = shortcuts_app(fixture.clone(), profile);
        let out = app.show_dialog(big(), 4, Vec::new());
        let at = in_pane(&app, &out, profile).center();
        let shortcut = in_pane(&app, &out, chord);
        assert!(shortcut.left() > at.x, "{chord} right of {profile}");
        // Greyed: dim, where an action's name is strong.
        assert_eq!(colour_of(&app, &out, profile), app.chrome.dim, "{profile}");
        assert_eq!(colour_of(&app, &out, chord), app.chrome.dim, "{chord}");
        let right = dialog_rect(&app).right() - PAD - 20.0;
        for x in [at.x, f32::midpoint(at.x, right), shortcut.center().x, right] {
            click(&mut app, big(), Pos2::new(x, at.y));
        }
        assert!(!the_dialog(&mut app).draft.is_dirty(), "{profile}");
    }
    // An action's name is not greyed.
    let mut app = shortcuts_app(fixture, "");
    let out = app.show_dialog(big(), 4, Vec::new());
    assert_eq!(
        colour_of(&app, &out, &name(Action::NewWindow)),
        app.chrome.strong
    );
}

#[test]
fn the_filter_matches_names_and_chord_text() {
    let new_tab = name(Action::NewTab);
    let heading = action_groups()
        .into_iter()
        .find(|g| g.actions.contains(&Action::NewTab))
        .expect("New Tab has a group")
        .title;
    let mut app = shortcuts_app(Settings::default(), "ctrl+shift+t");
    let seen = pane_texts(&mut app, big());
    assert!(seen.contains(&new_tab), "{seen:?}");
    assert!(seen.iter().any(|t| t == heading), "{heading} in {seen:?}");
    // Not Previous Tab's Ctrl+Shift+Tab, nor any other action.
    for &a in Action::ALL.iter().filter(|a| **a != Action::NewTab) {
        assert!(!seen.contains(&name(a)), "{a:?} in {seen:?}");
    }
    assert!(!seen.iter().any(|t| t == "Profiles"), "{seen:?}");

    let mut app = shortcuts_app(Settings::default(), "SPLIT");
    let seen = pane_texts(&mut app, big());
    for a in [Action::SplitRight, Action::SplitDown] {
        assert!(seen.contains(&name(a)), "{a:?} in {seen:?}");
    }
    assert!(!seen.contains(&new_tab), "{seen:?}");

    // Typed partly, and as config.toml spells it.
    for (filter, want, not) in [
        ("ctrl+shift+ta", Action::PrevTab, Action::NewTab),
        ("ctrl+sh", Action::PrevTab, Action::SplitRight),
        ("shift+pageup", Action::ScrollPageUp, Action::ScrollPageDown),
        ("shift+pgup", Action::ScrollPageUp, Action::ScrollPageDown),
    ] {
        let mut app = shortcuts_app(Settings::default(), filter);
        let seen = pane_texts(&mut app, big());
        assert!(seen.contains(&name(want)), "{filter}: {want:?} in {seen:?}");
        assert!(!seen.contains(&name(not)), "{filter}: {not:?} in {seen:?}");
    }

    let mut app = shortcuts_app(Settings::default(), "zzz");
    let seen = pane_texts(&mut app, big());
    assert!(seen.iter().any(|t| t == "No shortcuts match."), "{seen:?}");
    assert!(!seen.contains(&new_tab), "{seen:?}");
}

#[test]
fn a_keys_or_profiles_error_makes_the_page_read_only() {
    for (keys, line) in [
        (&["keys"][..], KEYS_ERROR),
        (&["profiles"][..], PROFILES_ERROR),
        (&["keys", "profiles"][..], BOTH_ERROR),
        (&["menus"][..], MENUS_ERROR),
    ] {
        let mut app = ClientApp::for_test();
        app.settings_path = PathBuf::from("/x/config.toml");
        let feed = app.feed_settings();
        let errors = keys
            .iter()
            .enumerate()
            .map(|(i, k)| load_error(i + 3, k, &format!("{k} is broken")))
            .collect();
        let same = app.settings.get().clone();
        feed.send(FileRead::Reload(Loaded::new(same.clone(), errors)));
        app.reload_settings();
        assert!(app.open_dialog(dialog_with(same, |d| d.category = Category::Shortcuts)));
        let out = app.show_dialog(big(), 4, Vec::new());
        let at = in_pane(&app, &out, line);
        // The rows are disabled: drawn faded.
        let row = name(Action::NewWindow);
        let faded = opacity_of(&app, &out, &row);
        assert!(faded < 1.0, "{keys:?}: {row} drawn at opacity {faded}");
        // Its Open config.toml, beside the line (the footer's is left of
        // the pane) and inside the pane, does what the footer's does.
        let open = in_pane(&app, &out, "Open config.toml");
        let frame = shapes(&out)
            .into_iter()
            .filter_map(|s| match s {
                Shape::Rect(r) if r.rect.contains_rect(open) => Some(r.rect),
                _ => None,
            })
            .min_by(|a, b| a.area().total_cmp(&b.area()))
            .unwrap_or_else(|| panic!("{keys:?}: the page's button is framed"));
        assert!(
            open.left() >= at.right() && open.top() < at.bottom() && open.bottom() > at.top(),
            "{keys:?}: beside the line: {open:?} {at:?}"
        );
        assert!(
            frame.right() <= dialog_rect(&app).right() - PAD + 0.5,
            "{keys:?}: inside the pane: {frame:?}"
        );
        app.take_sent();
        click(&mut app, big(), open.center());
        let launches: Vec<_> = app
            .take_sent()
            .into_iter()
            .filter_map(|m| match m {
                ClientMsg::Launch { spec, place } => Some((spec, place)),
                _ => None,
            })
            .collect();
        let want =
            crate::settings_dialog::open_config::open_config_launch(Path::new("/x/config.toml"))
                .expect("within the caps");
        assert_eq!(
            launches,
            [(want, jetty_protocol::LaunchPlace::NewTab)],
            "{keys:?}"
        );
        assert!(
            matches!(app.dialog.as_ref(), Some(Dialog::Settings(_))),
            "{keys:?}: stays open"
        );
        // The rows are still listed.
        let out = app.show_dialog(big(), 2, Vec::new());
        in_pane(&app, &out, &name(Action::NewWindow));
    }
}

#[test]
fn the_search_finds_the_shortcuts_page() {
    for q in ["shortcut", "key", "binding", "Bindings"] {
        let mut app = ClientApp::for_test();
        assert!(app.open_dialog(dialog_with(Settings::default(), |d| d.query = q.into())));
        let seen = pane_texts(&mut app, big());
        for t in ["Shortcuts", "Open the Shortcuts page"] {
            assert!(seen.iter().any(|s| s == t), "{q}: {t} in {seen:?}");
        }
    }
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
        d.query = "shortcut".into();
    })));
    let out = app.show_dialog(big(), 4, Vec::new());
    let link = in_pane(&app, &out, "Open the Shortcuts page");
    click(&mut app, big(), link.center());
    let d = the_dialog(&mut app);
    assert_eq!(d.category, Category::Shortcuts);
    assert_eq!(d.query, "");
    let out = app.show_dialog(big(), 2, Vec::new());
    in_pane(&app, &out, "Filter shortcuts");
}

#[test]
fn a_profile_with_no_free_shortcut_is_found_by_what_it_shows() {
    // Find takes Shell's Ctrl+Shift+1.
    let fixture = loaded(&format!("[keys]\nfind = \"ctrl+shift+1\"\n\n{PROFILES}"));
    let mut app = shortcuts_app(fixture, "none");
    let seen = pane_texts(&mut app, big());
    for t in ["Shell", "Automatic (none free)"] {
        assert!(seen.iter().any(|s| s == t), "{t} in {seen:?}");
    }
    assert!(!seen.iter().any(|s| s == "Notes"), "{seen:?}");
}

// Recording a chord, the clash question and reset.

/// What a recording row's chord button says.
const PRESS_A_KEY: &str = "Press a key…";
/// The reset button's text.
const RESET: &str = "↺";

/// `ctrl`, `alt` and `shift` held, as egui reports them on Linux (Ctrl is
/// also `command`).
fn held(ctrl: bool, alt: bool, shift: bool) -> Modifiers {
    Modifiers {
        ctrl,
        alt,
        shift,
        command: ctrl,
        mac_cmd: false,
    }
}

/// Shows the page, clicks the chord `chord` drawn in it, and draws a frame
/// after the click (the recorder locks the focus from its second frame).
fn record(app: &mut ClientApp, chord: &str) {
    let out = app.show_dialog(big(), 4, Vec::new());
    let at = in_pane(app, &out, chord).center();
    click(app, big(), at);
    assert!(
        the_dialog(app).is_recording(),
        "recording after a click on {chord}"
    );
}

/// A frame with a press and release of `key` with `m` held; its output.
/// (egui reads a second press of a key it holds down as a repeat.)
fn press_key(app: &mut ClientApp, key: egui::Key, m: Modifiers) -> egui::FullOutput {
    let events = vec![
        crate::test_events::press_with(key, m),
        crate::test_events::release(key, m),
    ];
    app.show_dialog(big(), 1, events)
}

/// The button `label` on the question line whose text is `question`
/// (not the footer's).
fn question_button(out: &egui::FullOutput, question: &str, label: &str) -> Rect {
    let (_, q) = text(out, question);
    texts(out)
        .into_iter()
        .find(|(t, r)| t == label && r.top() < q.bottom() && r.bottom() > q.top() - 8.0)
        .unwrap_or_else(|| panic!("{label:?} beside {question:?}"))
        .1
}

/// Whether a text drawn in the pane contains `part`.
fn pane_has(app: &ClientApp, out: &egui::FullOutput, part: &str) -> bool {
    let left = pane_left(app);
    texts(out)
        .iter()
        .any(|(t, r)| r.left() >= left && t.contains(part))
}

/// The chord shown on the row named `name`: the right-most text on its
/// line but ↺, right of the name.
fn row_chord(app: &ClientApp, out: &egui::FullOutput, name: &str) -> String {
    let n = in_pane(app, out, name);
    texts(out)
        .into_iter()
        .filter(|(t, r)| {
            t != RESET
                && r.left() > n.right()
                && r.center().y > n.top()
                && r.center().y < n.bottom()
        })
        .max_by(|a, b| a.1.left().total_cmp(&b.1.left()))
        .map_or_else(|| panic!("{name:?} has a chord"), |(t, _)| t)
}

/// Whether the row named `name` shows ↺.
fn has_reset(app: &ClientApp, out: &egui::FullOutput, name: &str) -> bool {
    let n = in_pane(app, out, name);
    texts(out)
        .iter()
        .any(|(t, r)| t == RESET && r.center().y > n.top() && r.center().y < n.bottom())
}

/// Whether the row named `name` shows the changed dot.
fn has_dot(app: &ClientApp, out: &egui::FullOutput, name: &str) -> bool {
    let n = in_pane(app, out, name);
    shapes(out).into_iter().any(|s| match s {
        Shape::Circle(c) => {
            c.center.x < n.left()
                && c.center.x > n.left() - 16.0
                && c.center.y > n.top()
                && c.center.y < n.bottom()
        }
        _ => false,
    })
}

/// The value the draft's file edit of `key` (`keys.new_tab`) writes, if
/// it has one that writes a line.
fn key_edit_of(app: &mut ClientApp, key: &str) -> Option<SettingValue> {
    the_dialog(app)
        .draft
        .edits()
        .into_iter()
        .find(|e| e.key == key)
        .and_then(|e| e.value)
}

/// The value `v` as a `[keys]` line holds it.
fn line(v: &str) -> SettingValue {
    SettingValue::Str(v.into())
}

#[test]
fn a_recorded_chord_goes_into_the_draft() {
    let mut app = shortcuts_app(Settings::default(), "new tab");
    let new_tab = name(Action::NewTab);
    record(&mut app, "Ctrl+Shift+T");
    let out = app.show_dialog(big(), 1, Vec::new());
    assert_eq!(row_chord(&app, &out, &new_tab), PRESS_A_KEY);
    app.take_sent();
    press_key(&mut app, egui::Key::T, held(true, true, false));
    let out = app.show_dialog(big(), 1, Vec::new());
    assert_eq!(row_chord(&app, &out, &new_tab), "Ctrl+Alt+T");
    assert!(has_dot(&app, &out, &new_tab));
    assert!(!the_dialog(&mut app).is_recording());
    assert_eq!(
        key_edit_of(&mut app, "keys.new_tab"),
        Some(line("ctrl+alt+t"))
    );
    app.settle();
    let sent: Vec<_> = app
        .take_sent()
        .into_iter()
        .filter(|m| {
            matches!(
                m,
                ClientMsg::Key { .. } | ClientMsg::Text { .. } | ClientMsg::Launch { .. }
            )
        })
        .collect();
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn escape_cancels_recording_and_keeps_the_dialog() {
    let mut app = shortcuts_app(Settings::default(), "new tab");
    record(&mut app, "Ctrl+Shift+T");
    let out = press_key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert!(app.dialog.is_open());
    let d = the_dialog(&mut app);
    assert!(!d.confirm_discard && !d.is_recording() && !d.draft.is_dirty());
    assert_eq!(row_chord(&app, &out, &name(Action::NewTab)), "Ctrl+Shift+T");
    // As `escape_without_changes_closes`.
    app.show_dialog(big(), 1, vec![crate::test_events::press(egui::Key::Escape)]);
    assert!(!app.dialog.is_open());
}

#[test]
fn backspace_sets_none() {
    let mut app = shortcuts_app(Settings::default(), "find");
    let find = name(Action::Find);
    record(&mut app, "Ctrl+Shift+F");
    press_key(&mut app, egui::Key::Backspace, Modifiers::NONE);
    let out = app.show_dialog(big(), 1, Vec::new());
    assert_eq!(row_chord(&app, &out, &find), "None");
    assert!(!the_dialog(&mut app).is_recording());
    assert_eq!(key_edit_of(&mut app, "keys.find"), Some(line("none")));
}

#[test]
fn tab_records_and_never_moves_focus() {
    let mut app = shortcuts_app(Settings::default(), "find");
    record(&mut app, "Ctrl+Shift+F");
    let focused = app.ctx.memory(egui::Memory::focused);
    assert!(focused.is_some(), "the recorder holds the focus");
    let out = press_key(&mut app, egui::Key::Tab, Modifiers::NONE);
    // Only the reason: the row names the action and the chord already.
    in_pane(&app, &out, TYPES);
    assert!(!pane_has(&app, &out, "key binding:"), "no loader prefix");
    assert!(the_dialog(&mut app).is_recording());
    assert_eq!(
        app.ctx.memory(egui::Memory::focused),
        focused,
        "Tab moved no focus"
    );
    app.show_dialog(big(), 1, Vec::new());
    assert_eq!(
        app.ctx.memory(egui::Memory::focused),
        focused,
        "Tab moved no focus"
    );
    // The press is read before the page draws: its frame shows the question.
    let out = press_key(&mut app, egui::Key::Tab, held(true, false, false));
    let q = "Ctrl+Tab already does Next Tab. Use it here instead?";
    assert!(pane_has(&app, &out, q), "{q}");
    assert!(!the_dialog(&mut app).draft.is_dirty(), "asked, not changed");
    assert_eq!(app.ctx.memory(egui::Memory::focused), focused);
}

#[test]
fn enter_while_recording_saves_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), None);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    let d = the_dialog(&mut app);
    d.category = Category::Shortcuts;
    d.shortcut_filter = "find".into();
    record(&mut app, "Ctrl+Shift+F");
    let out = press_key(&mut app, egui::Key::Enter, Modifiers::NONE);
    in_pane(&app, &out, TYPES);
    settle(&app);
    assert!(app.dialog.is_open());
    assert!(!app.settings.is_saving(), "no batch queued");
    assert!(the_dialog(&mut app).is_recording());
    assert!(!path.exists(), "nothing written");
}

#[test]
fn ctrl_v_while_recording_asks_for_no_paste() {
    let mut app = shortcuts_app(Settings::default(), "find");
    record(&mut app, "Ctrl+Shift+F");
    let out = press_key(&mut app, egui::Key::V, held(true, false, false));
    let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(
        !commands.contains(&egui::ViewportCommand::RequestPaste),
        "no paste was requested: {commands:?}"
    );
    in_pane(&app, &out, RESERVED);
    assert!(the_dialog(&mut app).is_recording());
}

#[test]
fn alt_letter_while_recording_opens_no_menu() {
    let mut app = shortcuts_app(Settings::default(), "find");
    record(&mut app, "Ctrl+Shift+F");
    let out = press_key(&mut app, egui::Key::T, held(false, true, false));
    in_pane(
        &app,
        &out,
        "alt+t opens the Tab menu (a menu chord); bind another chord, or take alt out of [menus] chord_modifiers",
    );
    assert!(!pane_has(&app, &out, "Replace"), "no question");
    assert!(app.mode.menu().is_none(), "no menu opened");
    let out = app.show_dialog(big(), 1, Vec::new());
    assert!(!pane_has(&app, &out, "Replace"), "no question");
    assert!(app.mode.menu().is_none(), "no menu opened");
}

#[test]
fn replace_takes_the_chord_from_the_other_action() {
    let (new_tab, close) = (name(Action::NewTab), name(Action::ClosePane));
    for replace in [true, false] {
        let mut app = shortcuts_app(Settings::default(), "new tab");
        record(&mut app, "Ctrl+Shift+T");
        press_key(&mut app, egui::Key::W, held(true, false, true));
        let out = app.show_dialog(big(), 1, Vec::new());
        let q = format!("Ctrl+Shift+W already does {close}. Use it here instead?");
        assert!(pane_has(&app, &out, &q), "{q}");
        assert!(!the_dialog(&mut app).is_recording());
        let answer = if replace { "Replace" } else { "Cancel" };
        let before = the_dialog(&mut app).draft.revision();
        // The question's own button: the lowest of that label in the pane.
        let at = question_button(&out, &q, answer).center();
        click(&mut app, big(), at);
        let changes = the_dialog(&mut app).draft.revision() - before;
        assert_eq!(changes, u64::from(replace), "one draft change, or none");
        let out = app.show_dialog(big(), 1, Vec::new());
        assert!(!pane_has(&app, &out, &q), "answered");
        if !replace {
            assert!(!the_dialog(&mut app).draft.is_dirty(), "Cancel: nothing");
            assert!(app.dialog.is_open());
            continue;
        }
        assert_eq!(row_chord(&app, &out, &new_tab), "Ctrl+Shift+W");
        assert!(has_dot(&app, &out, &new_tab));
        the_dialog(&mut app).shortcut_filter = "close pane".into();
        let out = app.show_dialog(big(), 2, Vec::new());
        assert_eq!(row_chord(&app, &out, &close), "None");
        assert!(has_dot(&app, &out, &close));
        assert_eq!(
            key_edit_of(&mut app, "keys.new_tab"),
            Some(line("ctrl+shift+w"))
        );
        assert_eq!(key_edit_of(&mut app, "keys.close_pane"), Some(line("none")));
    }
}

#[test]
fn replace_makes_a_profile_automatic() {
    let mut app = shortcuts_app(loaded(PROFILES), "find");
    record(&mut app, "Ctrl+Shift+F");
    press_key(&mut app, egui::Key::K, held(true, false, true));
    let out = app.show_dialog(big(), 1, Vec::new());
    let q = "Ctrl+Shift+K already does New Tab: Notes. Use it here instead?";
    assert!(pane_has(&app, &out, q), "{q}");
    let before = the_dialog(&mut app).draft.revision();
    let at = question_button(&out, q, "Replace").center();
    click(&mut app, big(), at);
    assert_eq!(
        the_dialog(&mut app).draft.revision(),
        before + 1,
        "one draft change"
    );
    the_dialog(&mut app).shortcut_filter = "notes".into();
    let out = app.show_dialog(big(), 2, Vec::new());
    assert_eq!(row_chord(&app, &out, "Notes"), "Automatic (Ctrl+Shift+2)");
    let draft = &the_dialog(&mut app).draft;
    let notes = draft.profiles().list().iter().find(|p| p.name == "Notes");
    assert_eq!(notes.map(|p| p.shortcut.as_deref()), Some(None));
    let edits = draft.edits();
    assert_eq!(
        edits.iter().filter(|e| e.key == "profiles").count(),
        1,
        "{edits:?}"
    );
    assert_eq!(
        key_edit_of(&mut app, "keys.find"),
        Some(line("ctrl+shift+k"))
    );
}

#[test]
fn reset_shows_off_default_and_restores_it() {
    let new_tab = name(Action::NewTab);
    let mut app = shortcuts_app(Settings::default(), "new tab");
    let out = app.show_dialog(big(), 4, Vec::new());
    assert!(!has_reset(&app, &out, &new_tab), "no ↺ on a default row");
    record(&mut app, "Ctrl+Shift+T");
    press_key(&mut app, egui::Key::T, held(true, true, false));
    let out = app.show_dialog(big(), 1, Vec::new());
    assert!(has_reset(&app, &out, &new_tab), "↺ off the default");
    let n = in_pane(&app, &out, &new_tab);
    let reset = texts(&out)
        .into_iter()
        .find(|(t, r)| t == RESET && r.center().y > n.top() && r.center().y < n.bottom())
        .expect("↺ drawn")
        .1;
    click(&mut app, big(), reset.center());
    let out = app.show_dialog(big(), 1, Vec::new());
    assert_eq!(row_chord(&app, &out, &new_tab), "Ctrl+Shift+T");
    assert!(!has_dot(&app, &out, &new_tab), "the dot goes");
    assert!(!has_reset(&app, &out, &new_tab));
    assert!(!the_dialog(&mut app).draft.is_dirty());

    // New Tab's default moved to Find first: ↺ asks.
    let chord = |s: &str| jetty_config::parse_chord(s).ok();
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
        d.category = Category::Shortcuts;
        d.shortcut_filter = "new tab".into();
        let base = d.draft.base().clone();
        let s = d.draft.shortcuts_mut();
        s.set(&base, Action::NewTab, chord("ctrl+alt+t"));
        s.set(&base, Action::Find, chord("ctrl+shift+t"));
    })));
    let out = app.show_dialog(big(), 4, Vec::new());
    let n = in_pane(&app, &out, &new_tab);
    let reset = texts(&out)
        .into_iter()
        .find(|(t, r)| t == RESET && r.center().y > n.top() && r.center().y < n.bottom())
        .expect("↺ drawn")
        .1;
    click(&mut app, big(), reset.center());
    let out = app.show_dialog(big(), 1, Vec::new());
    let q = format!(
        "Ctrl+Shift+T already does {}. Use it here instead?",
        name(Action::Find)
    );
    assert!(pane_has(&app, &out, &q), "{q}");
    assert_eq!(row_chord(&app, &out, &new_tab), "Ctrl+Alt+T", "asked first");
}

#[test]
fn reset_says_what_it_does_on_hover() {
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
        d.category = Category::Shortcuts;
        d.shortcut_filter = "new tab".into();
        let base = d.draft.base().clone();
        let chord = jetty_config::parse_chord("ctrl+alt+t").ok();
        d.draft.shortcuts_mut().set(&base, Action::NewTab, chord);
    })));
    let out = app.show_dialog(big(), 4, Vec::new());
    assert!(
        !pane_has(&app, &out, "Reset to default"),
        "not before hover"
    );
    let n = in_pane(&app, &out, &name(Action::NewTab));
    let reset = texts(&out)
        .into_iter()
        .find(|(t, r)| t == RESET && r.center().y > n.top() && r.center().y < n.bottom())
        .expect("↺ drawn")
        .1;
    app.show_dialog(big(), 1, vec![Event::PointerMoved(reset.center())]);
    let hovered = app.show_dialog(big(), 2, Vec::new());
    assert!(
        texts(&hovered).iter().any(|(t, _)| t == "Reset to default"),
        "↺ says Reset to default"
    );
}

#[test]
fn nothing_records_while_the_page_is_read_only() {
    let mut app = ClientApp::for_test();
    let feed = app.feed_settings();
    let same = app.settings.get().clone();
    let errors = vec![load_error(3, "keys", "keys is broken")];
    feed.send(FileRead::Reload(Loaded::new(same.clone(), errors)));
    app.reload_settings();
    assert!(app.open_dialog(dialog_with(same, |d| {
        d.category = Category::Shortcuts;
        d.shortcut_filter = "new tab".into();
    })));
    let out = app.show_dialog(big(), 4, Vec::new());
    let at = in_pane(&app, &out, "Ctrl+Shift+T").center();
    click(&mut app, big(), at);
    let out = app.show_dialog(big(), 1, Vec::new());
    assert!(!pane_has(&app, &out, PRESS_A_KEY));
    assert!(!the_dialog(&mut app).is_recording());
}

#[test]
fn switching_page_ends_recording() {
    let mut app = shortcuts_app(Settings::default(), "new tab");
    // A click elsewhere (on the row's name) ends it too.
    record(&mut app, "Ctrl+Shift+T");
    let out = app.show_dialog(big(), 1, Vec::new());
    let at = in_pane(&app, &out, &name(Action::NewTab)).center();
    click(&mut app, big(), at);
    assert!(!the_dialog(&mut app).is_recording(), "a click elsewhere");
    record(&mut app, "Ctrl+Shift+T");
    let out = app.show_dialog(big(), 1, Vec::new());
    let (_, pill) = text(&out, "Appearance");
    click(&mut app, big(), pill.center());
    assert_eq!(the_dialog(&mut app).category, Category::Appearance);
    assert!(!the_dialog(&mut app).is_recording());
    the_dialog(&mut app).category = Category::Shortcuts;
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(!pane_has(&app, &out, PRESS_A_KEY));
    // A press now records nothing.
    press_key(&mut app, egui::Key::T, held(true, true, false));
    assert!(!the_dialog(&mut app).draft.is_dirty());
}

#[test]
fn a_saved_shortcut_loads_and_the_window_uses_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), Some(PROFILES));
    // The window reads the file first (as editors.rs's Save tests do).
    app.on_settings_loaded(read_back(&path), &[]);
    let d = the_dialog(&mut app);
    assert_eq!(d.draft.base().profiles.len(), 2, "the fixture is loaded");
    d.category = Category::Shortcuts;
    d.shortcut_filter = "find".into();
    record(&mut app, "Ctrl+Shift+F");
    press_key(&mut app, egui::Key::K, held(true, false, true));
    let out = app.show_dialog(big(), 1, Vec::new());
    let q = "Ctrl+Shift+K already does New Tab: Notes. Use it here instead?";
    let at = question_button(&out, q, "Replace").center();
    click(&mut app, big(), at);
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    let back = read_back(&path);
    assert_eq!(
        back.keys.0.get("find").map(String::as_str),
        Some("ctrl+shift+k")
    );
    let notes = back
        .profiles
        .iter()
        .find(|p| p.name == "Notes")
        .expect("Notes");
    assert_eq!(notes.shortcut, None);
    let k = jetty_config::parse_chord("ctrl+shift+k").expect("chord");
    assert!(
        app.bindings.contains(&(k, Action::Find)),
        "{:?}",
        app.bindings
    );
}

#[test]
fn a_reload_that_takes_an_edited_chord_undoes_it_on_its_row() {
    let mut app = shortcuts_app(loaded(PROFILES), "find");
    let find = name(Action::Find);
    record(&mut app, "Ctrl+Shift+F");
    press_key(&mut app, egui::Key::J, held(true, false, true));
    let out = app.show_dialog(big(), 1, Vec::new());
    assert_eq!(row_chord(&app, &out, &find), "Ctrl+Shift+J");
    let feed = app.feed_settings();
    let file = loaded(&PROFILES.replace("ctrl+shift+k", "ctrl+shift+j"));
    feed.send(FileRead::Reload(Loaded::new(file, Vec::new())));
    app.reload_settings();
    let out = app.show_dialog(big(), 2, Vec::new());
    let note = "config.toml now gives Ctrl+Shift+J to New Tab: Notes; your change was undone.";
    assert!(pane_has(&app, &out, note), "{note}");
    assert_eq!(row_chord(&app, &out, &find), "Ctrl+Shift+F");
    assert!(!the_dialog(&mut app).draft.is_dirty());
}

/// Frames in a `big()` window: `events` in one, a tenth of a second on.
fn big_frame(app: &mut ClientApp, events: Vec<egui::Event>) -> egui::FullOutput {
    app.frame(FrameIn::new(events).after(0.1).screen(big()))
}

/// An agent's activity panel open with a command's output expanded and
/// part of it selected, in a `big()` window, no dialog open.
fn selected_activity_output() -> ClientApp {
    let agent = jetty_protocol::TerminalId::from(1);
    let mut app = crate::app::activity_tests::agent_beside_a_shell(1);
    app.open_panel(agent);
    big_frame(&mut app, Vec::new());
    let out = big_frame(&mut app, Vec::new());
    let row = text(&out, "cargo test 1").1.center();
    big_frame(
        &mut app,
        vec![
            Event::PointerMoved(row),
            crate::test_events::primary(row, true),
        ],
    );
    big_frame(&mut app, vec![crate::test_events::primary(row, false)]);
    app.deliver(jetty_protocol::ServerMsg::ActivityOutput {
        term: agent,
        entry: 1,
        text: jetty_protocol::WireText::cut("ok: 3 passed"),
        truncated: false,
    });
    big_frame(&mut app, Vec::new());
    let out = big_frame(&mut app, Vec::new());
    let shown = text(&out, "ok: 3 passed").1;
    let (from, to) = (shown.left_center() + egui::vec2(1.0, 0.0), shown.center());
    big_frame(
        &mut app,
        vec![
            Event::PointerMoved(from),
            crate::test_events::primary(from, true),
        ],
    );
    big_frame(&mut app, vec![Event::PointerMoved(to)]);
    big_frame(&mut app, vec![crate::test_events::primary(to, false)]);
    big_frame(&mut app, Vec::new());
    assert!(app.activity_outputs.has_selection(), "a selection to keep");
    app
}

#[test]
fn escape_in_a_dialog_leaves_an_activity_selection() {
    for recording in [true, false] {
        let mut app = selected_activity_output();
        assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
            d.category = Category::Shortcuts;
            d.shortcut_filter = "new tab".into();
            if recording {
                d.recorder.start(ShortcutOwner::Action(Action::NewTab));
            }
        })));
        app.show_dialog(big(), 2, Vec::new());
        assert_eq!(the_dialog(&mut app).is_recording(), recording);
        assert!(app.activity_outputs.has_selection(), "{recording}");
        press_key(&mut app, egui::Key::Escape, Modifiers::NONE);
        assert!(
            app.activity_outputs.has_selection(),
            "recording {recording}: the dialog's Escape is not the selection's"
        );
        if recording {
            assert!(
                !the_dialog(&mut app).is_recording(),
                "Escape ended recording"
            );
        } else {
            assert!(!app.dialog.is_open(), "Escape closed the dialog");
        }
    }
}

/// A frame with Ctrl+C pressed, as the platform sends it (the key and
/// [`Event::Copy`]); whether it copied any text.
fn copies(app: &mut ClientApp) -> bool {
    let ctrl = held(true, false, false);
    let out = big_frame(
        app,
        vec![
            crate::test_events::press_with(egui::Key::C, ctrl),
            Event::Copy,
            crate::test_events::release(egui::Key::C, ctrl),
        ],
    );
    out.platform_output
        .commands
        .iter()
        .any(|c| matches!(c, egui::OutputCommand::CopyText(_)))
}

#[test]
fn copy_in_a_dialog_leaves_an_activity_selection_uncopied() {
    let mut app = selected_activity_output();
    assert!(
        copies(&mut app),
        "with no dialog, copy copies the selection"
    );
    for recording in [true, false] {
        let mut app = selected_activity_output();
        assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
            d.category = Category::Shortcuts;
            d.shortcut_filter = "new tab".into();
            if recording {
                d.recorder.start(ShortcutOwner::Action(Action::NewTab));
            }
        })));
        app.show_dialog(big(), 2, Vec::new());
        assert_eq!(the_dialog(&mut app).is_recording(), recording);
        assert!(
            !copies(&mut app),
            "recording {recording}: the dialog's copy is not the selection's"
        );
        assert!(app.activity_outputs.has_selection(), "{recording}");
    }
}

#[test]
fn reset_appearing_never_moves_the_chord_at_a_large_font() {
    let mut app = shortcuts_app(Settings::default(), "new tab");
    app.ctx.all_styles_mut(|s| {
        for font in s.text_styles.values_mut() {
            font.size *= 2.5;
        }
    });
    let out = app.show_dialog(big(), 4, Vec::new());
    let before = button(&out, "Ctrl+Shift+T");
    let at = before.center();
    click(&mut app, big(), at);
    press_key(&mut app, egui::Key::T, held(true, true, false));
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(has_reset(&app, &out, &name(Action::NewTab)), "↺ shows");
    let after = button(&out, "Ctrl+Alt+T");
    assert!(
        (after.right() - before.right()).abs() < 0.5,
        "the chord's right edge stays: {before:?} → {after:?}"
    );
}

/// The question New Tab asks after a recorded Ctrl+Shift+W (Close Pane's).
fn close_pane_question() -> String {
    format!(
        "Ctrl+Shift+W already does {}. Use it here instead?",
        name(Action::ClosePane)
    )
}

/// Records Ctrl+Shift+W on New Tab (shown as `Ctrl+Shift+T`), which asks.
fn ask_on_new_tab(app: &mut ClientApp) {
    record(app, "Ctrl+Shift+T");
    let out = press_key(app, egui::Key::W, held(true, false, true));
    assert!(pane_has(app, &out, &close_pane_question()), "asked");
}

/// Whether the dialog draws the question now.
fn asks(app: &mut ClientApp) -> bool {
    let out = app.show_dialog(big(), 1, Vec::new());
    pane_has(app, &out, &close_pane_question())
}

#[test]
fn a_question_closes_when_its_basis_goes() {
    // A reload.
    let mut app = shortcuts_app(Settings::default(), "new");
    ask_on_new_tab(&mut app);
    let mut file = Settings::default();
    file.tabs.style = TabStyle::Scroll;
    app.on_settings_loaded(file, &[]);
    assert!(!asks(&mut app), "a reload closes it");
    // A catalogue edit.
    ask_on_new_tab(&mut app);
    set(&mut app, "tabs.style", SettingValue::Str("wrap".into()));
    assert!(!asks(&mut app), "a catalogue edit closes it");
    // A page switch, there and back.
    ask_on_new_tab(&mut app);
    let out = app.show_dialog(big(), 1, Vec::new());
    let (_, pill) = text(&out, "Appearance");
    click(&mut app, big(), pill.center());
    the_dialog(&mut app).category = Category::Shortcuts;
    assert!(!asks(&mut app), "a page switch closes it");
    // The page turning read-only (no reload: the window's errors alone).
    ask_on_new_tab(&mut app);
    let error = load_error(3, "keys", "keys is broken");
    app.settings
        .set_errors(vec![SettingsFileError::from(&error)]);
    assert!(!asks(&mut app), "a read-only page closes it");
    app.settings.set_errors(Vec::new());
    assert!(!asks(&mut app), "and it stays closed");
}

/// The space between the texts of the buttons `left` and `right` on the
/// question line `question`, and between the footer's Cancel and Save.
fn button_gaps(out: &egui::FullOutput, question: &str, left: &str, right: &str) -> (f32, f32) {
    let asked =
        question_button(out, question, right).left() - question_button(out, question, left).right();
    let footer = |label: &str| {
        texts(out)
            .into_iter()
            .filter(|(t, _)| t == label)
            .max_by(|a, b| a.1.top().total_cmp(&b.1.top()))
            .unwrap_or_else(|| panic!("the footer's {label}"))
            .1
    };
    (asked, footer("Save").left() - footer("Cancel").right())
}

#[test]
fn the_question_buttons_are_spaced_as_the_footer_s() {
    let mut app = shortcuts_app(Settings::default(), "new");
    ask_on_new_tab(&mut app);
    let out = app.show_dialog(big(), 1, Vec::new());
    let padding = 2.0 * app.ctx.global_style().spacing.button_padding.x;
    let (asked, footer) = button_gaps(&out, &close_pane_question(), "Cancel", "Replace");
    assert!(asked > padding + 0.5, "Cancel and Replace touch: {asked}");
    assert!(
        (asked - footer).abs() < 0.5,
        "{asked} as the footer's {footer}"
    );

    let mut app = keyboard_app(loaded(&alt_holders()));
    tick(&mut app, "Alt");
    let out = app.show_dialog(big(), 1, Vec::new());
    let (asked, footer) = button_gaps(&out, CLEAR_ALT, "Cancel", "Clear");
    assert!(
        (asked - footer).abs() < 0.5,
        "{asked} as the footer's {footer}"
    );
}

#[test]
fn escape_closes_the_replace_question_and_keeps_the_dialog() {
    let mut app = shortcuts_app(Settings::default(), "new");
    ask_on_new_tab(&mut app);
    press_key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert!(app.dialog.is_open(), "Escape closed the question only");
    assert!(!asks(&mut app), "the question is closed");
    assert!(
        !the_dialog(&mut app).draft.is_dirty(),
        "like Cancel: nothing"
    );
    press_key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert!(!app.dialog.is_open(), "a second Escape cancels the dialog");
}

#[test]
fn escape_closes_the_menu_keys_question_and_keeps_the_dialog() {
    let mut app = keyboard_app(loaded(&alt_holders()));
    tick(&mut app, "Alt");
    let out = app.show_dialog(big(), 1, Vec::new());
    assert!(pane_has(&app, &out, CLEAR_ALT), "asked");
    press_key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert!(app.dialog.is_open(), "Escape closed the question only");
    let out = app.show_dialog(big(), 1, Vec::new());
    assert!(!pane_has(&app, &out, CLEAR_ALT), "the question is closed");
    assert!(
        !the_dialog(&mut app).draft.is_dirty(),
        "like Cancel: nothing"
    );
    assert_eq!(modifiers_of(&mut app), flags(&["ctrl"]), "Alt unticked");
    press_key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert!(!app.dialog.is_open(), "a second Escape cancels the dialog");
}

#[test]
fn starting_another_recording_or_reset_closes_the_question() {
    let mut app = shortcuts_app(Settings::default(), "new");
    ask_on_new_tab(&mut app);
    record(&mut app, "Ctrl+Shift+N");
    assert!(!asks(&mut app), "another recording closes it");
    // ↺ on New Window, off its default.
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
        d.category = Category::Shortcuts;
        d.shortcut_filter = "new".into();
        let base = d.draft.base().clone();
        let chord = jetty_config::parse_chord("ctrl+alt+n").ok();
        d.draft.shortcuts_mut().set(&base, Action::NewWindow, chord);
    })));
    ask_on_new_tab(&mut app);
    let out = app.show_dialog(big(), 1, Vec::new());
    let n = in_pane(&app, &out, &name(Action::NewWindow));
    let reset = texts(&out)
        .into_iter()
        .find(|(t, r)| t == RESET && r.center().y > n.top() && r.center().y < n.bottom())
        .expect("↺ on New Window")
        .1;
    click(&mut app, big(), reset.center());
    assert!(!asks(&mut app), "↺ closes it");
    let out = app.show_dialog(big(), 1, Vec::new());
    assert_eq!(
        row_chord(&app, &out, &name(Action::NewWindow)),
        "Ctrl+Shift+N"
    );
}

#[test]
fn the_search_box_taking_text_ends_recording() {
    let mut app = shortcuts_app(Settings::default(), "new tab");
    record(&mut app, "Ctrl+Shift+T");
    let out = app.show_dialog(big(), 1, Vec::new());
    let (_, search) = text(&out, "Search settings");
    click(&mut app, big(), search.center());
    app.show_dialog(big(), 1, vec![crate::test_events::text("font")]);
    let d = the_dialog(&mut app);
    assert_eq!(d.query, "font", "the search box took the text");
    assert!(!d.is_recording() && !d.draft.is_dirty());
    d.query.clear();
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(!pane_has(&app, &out, PRESS_A_KEY));
}

#[test]
fn reset_is_hidden_while_the_page_is_read_only() {
    let mut app = ClientApp::for_test();
    let error = load_error(3, "keys", "keys is broken");
    app.settings
        .set_errors(vec![SettingsFileError::from(&error)]);
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
        d.category = Category::Shortcuts;
        d.shortcut_filter = "new tab".into();
        let base = d.draft.base().clone();
        let chord = jetty_config::parse_chord("ctrl+alt+t").ok();
        d.draft.shortcuts_mut().set(&base, Action::NewTab, chord);
    })));
    let out = app.show_dialog(big(), 4, Vec::new());
    assert_eq!(row_chord(&app, &out, &name(Action::NewTab)), "Ctrl+Alt+T");
    assert!(
        !has_reset(&app, &out, &name(Action::NewTab)),
        "no ↺ while read-only"
    );
    // Editable again: it shows.
    app.settings.set_errors(Vec::new());
    let out = app.show_dialog(big(), 1, Vec::new());
    assert!(has_reset(&app, &out, &name(Action::NewTab)));
}

// The Menu shortcut keys row on the Keyboard page.

/// The menu chord modifiers' key.
const MODIFIERS: &str = "menus.chord_modifiers";
/// The row's label.
const MENU_KEYS: &str = "Menu shortcut keys";
/// The row's hint while `[keys]`, `[[profiles]]` or `[menus]` has an error.
const MENU_KEYS_LOCKED: &str = "Not editable while [keys], [[profiles]] or [menus] has an error";
/// What ticking Alt over [`ALT_HOLDERS`] asks.
const CLEAR_ALT: &str = "Alt+F, Alt+W are used by Find, New Tab: Notes. Clear them?";

/// Ctrl alone opens menus; Find is Alt+F and Notes' shortcut Alt+W.
fn alt_holders() -> String {
    format!(
        "[menus]\nchord_modifiers = [\"ctrl\"]\n\n[keys]\nfind = \"alt+f\"\n\n{}",
        PROFILES.replace("ctrl+shift+k", "alt+w")
    )
}

/// An app with the dialog open on the Keyboard page over `settings`.
fn keyboard_app(settings: Settings) -> ClientApp {
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(settings, |d| {
        d.category = Category::Keyboard;
    })));
    app
}

/// The draft's menu chord modifiers.
fn modifiers_of(app: &mut ClientApp) -> SettingValue {
    let e = entry(MODIFIERS).expect("the Menu shortcut keys entry");
    the_dialog(app).draft.value(e)
}

/// The modifiers `words` as the draft holds them.
fn flags(words: &[&str]) -> SettingValue {
    SettingValue::List(words.iter().map(|w| (*w).to_owned()).collect())
}

/// Clicks the Menu shortcut keys row's box named `flag` (`Ctrl`, `Alt`).
fn tick(app: &mut ClientApp, flag: &str) {
    let out = app.show_dialog(big(), 4, Vec::new());
    let at = in_pane(app, &out, flag).center();
    click(app, big(), at);
}

#[test]
fn ticking_alt_over_an_alt_letter_binding_asks_first() {
    for clear in [false, true] {
        let mut app = keyboard_app(loaded(&alt_holders()));
        let out = app.show_dialog(big(), 4, Vec::new());
        let label = in_pane(&app, &out, MENU_KEYS);
        assert!(!pane_has(&app, &out, CLEAR_ALT));
        tick(&mut app, "Alt");
        let out = app.show_dialog(big(), 1, Vec::new());
        assert!(pane_has(&app, &out, CLEAR_ALT), "asked");
        assert!(!the_dialog(&mut app).draft.is_dirty(), "asked, not changed");
        assert_eq!(modifiers_of(&mut app), flags(&["ctrl"]), "Alt unticked");
        // Under the row: nothing above it moves.
        assert_eq!(in_pane(&app, &out, MENU_KEYS), label);
        assert!(text(&out, CLEAR_ALT).1.top() > label.bottom());
        let answer = if clear { "Clear" } else { "Cancel" };
        let at = question_button(&out, CLEAR_ALT, answer).center();
        click(&mut app, big(), at);
        let out = app.show_dialog(big(), 1, Vec::new());
        assert!(!pane_has(&app, &out, CLEAR_ALT), "answered");
        if !clear {
            assert!(!the_dialog(&mut app).draft.is_dirty(), "Cancel: nothing");
            assert_eq!(modifiers_of(&mut app), flags(&["ctrl"]));
            continue;
        }
        assert_eq!(modifiers_of(&mut app), flags(&["ctrl", "alt"]));
        let d = the_dialog(&mut app);
        let (sc, base) = (d.draft.shortcuts(), d.draft.base());
        assert_eq!(sc.chord(base, Action::Find), None);
        let notes = d.draft.profiles().list().iter().find(|p| p.name == "Notes");
        assert_eq!(
            notes.map(|p| p.shortcut.as_deref()),
            Some(None),
            "Notes is Automatic"
        );
        let edits = d.draft.edits();
        assert_eq!(
            edits.iter().filter(|e| e.key == "profiles").count(),
            1,
            "{edits:?}"
        );
        assert_eq!(key_edit_of(&mut app, "keys.find"), Some(line("none")));
    }
}

#[test]
fn unticking_never_asks() {
    let mut app = keyboard_app(Settings::default());
    assert_eq!(modifiers_of(&mut app), flags(&["ctrl", "alt"]));
    tick(&mut app, "Ctrl");
    let out = app.show_dialog(big(), 1, Vec::new());
    assert!(the_dialog(&mut app).question.is_none(), "no question");
    assert!(!pane_has(&app, &out, "Clear"));
    assert_eq!(modifiers_of(&mut app), flags(&["alt"]));
    // Unticking Alt too: chords off, written as an empty list.
    tick(&mut app, "Alt");
    assert_eq!(modifiers_of(&mut app), flags(&[]));
    let edit = the_dialog(&mut app)
        .draft
        .edits()
        .into_iter()
        .find(|e| e.key == MODIFIERS)
        .expect("the modifiers edit");
    assert_eq!(edit.value, Some(flags(&[])));
}

#[test]
fn the_row_is_read_only_while_keys_or_profiles_has_an_error() {
    for key in ["keys", "profiles", "menus"] {
        let mut app = keyboard_app(loaded(&alt_holders()));
        let error = load_error(3, key, &format!("{key} is broken"));
        app.settings
            .set_errors(vec![SettingsFileError::from(&error)]);
        let out = app.show_dialog(big(), 4, Vec::new());
        assert!(pane_has(&app, &out, MENU_KEYS_LOCKED), "{key}: the hint");
        let hint = entry(MODIFIERS).and_then(|e| e.hint).expect("a hint");
        assert!(!pane_has(&app, &out, hint), "{key}: not the usual hint");
        for flag in ["Ctrl", "Alt"] {
            tick(&mut app, flag);
        }
        let out = app.show_dialog(big(), 1, Vec::new());
        assert!(!the_dialog(&mut app).draft.is_dirty(), "{key}: no change");
        assert!(!pane_has(&app, &out, CLEAR_ALT), "{key}: no question");
        // Editable again.
        app.settings.set_errors(Vec::new());
        let out = app.show_dialog(big(), 1, Vec::new());
        assert!(pane_has(&app, &out, hint), "{key}: the usual hint again");
        tick(&mut app, "Ctrl");
        assert_eq!(modifiers_of(&mut app), flags(&[]), "{key}");
    }
}

#[test]
fn a_saved_clear_loads() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), Some(&alt_holders()));
    app.on_settings_loaded(read_back(&path), &[]);
    the_dialog(&mut app).category = Category::Keyboard;
    tick(&mut app, "Alt");
    let out = app.show_dialog(big(), 1, Vec::new());
    let at = question_button(&out, CLEAR_ALT, "Clear").center();
    click(&mut app, big(), at);
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    let written = std::fs::read_to_string(&path).expect("the file");
    assert!(
        written.contains("chord_modifiers = [\"ctrl\", \"alt\"]"),
        "{written}"
    );
    let back = read_back(&path);
    assert_eq!(
        back.menus.chord_modifiers,
        [
            jetty_config::ChordModifier::Ctrl,
            jetty_config::ChordModifier::Alt
        ]
    );
    assert_eq!(back.keys.0.get("find").map(String::as_str), Some("none"));
    let notes = back
        .profiles
        .iter()
        .find(|p| p.name == "Notes")
        .expect("Notes");
    assert_eq!(notes.shortcut, None);
}

#[test]
fn the_search_finds_the_row_and_its_question() {
    let mut app = keyboard_app(loaded(&alt_holders()));
    the_dialog(&mut app).query = "menu shortcut".into();
    tick(&mut app, "Alt");
    let out = app.show_dialog(big(), 1, Vec::new());
    assert!(pane_has(&app, &out, CLEAR_ALT), "asked in the search too");
    // Another page closes it.
    the_dialog(&mut app).query.clear();
    the_dialog(&mut app).category = Category::Appearance;
    app.show_dialog(big(), 1, Vec::new());
    the_dialog(&mut app).category = Category::Keyboard;
    let out = app.show_dialog(big(), 1, Vec::new());
    assert!(!pane_has(&app, &out, CLEAR_ALT), "a page switch closes it");
}

#[test]
fn a_reload_that_makes_menu_chords_undoes_the_row_with_its_note() {
    let mut app = keyboard_app(loaded(&format!(
        "[menus]\nchord_modifiers = [\"ctrl\"]\n\n{PROFILES}"
    )));
    tick(&mut app, "Alt");
    assert_eq!(modifiers_of(&mut app), flags(&["ctrl", "alt"]));
    let feed = app.feed_settings();
    feed.send(FileRead::Reload(Loaded::new(
        loaded(&alt_holders()),
        Vec::new(),
    )));
    app.reload_settings();
    let out = app.show_dialog(big(), 2, Vec::new());
    let note = "config.toml now has shortcuts that would be menu chords; your change was undone.";
    assert!(pane_has(&app, &out, note), "{note}");
    assert_eq!(modifiers_of(&mut app), flags(&["ctrl"]));
    assert!(!the_dialog(&mut app).draft.is_dirty());
}

/// The note on a row whose change a reload with an error in `[keys]`
/// undid.
const KEYS_UNDONE: &str = "config.toml now has an error in [keys]; your change was undone.";
/// The same, for an error in `[[profiles]]`.
const PROFILES_UNDONE: &str =
    "config.toml now has an error in [[profiles]]; your change was undone.";
/// The same, for errors in both.
const BOTH_UNDONE: &str =
    "[keys] and [[profiles]] have errors in config.toml; your change was undone.";
/// The same, for an error in `[menus]`.
const MENUS_UNDONE: &str = "config.toml now has an error in [menus]; your change was undone.";

/// `PROFILES` with an error in `[keys]`.
fn keys_broken() -> String {
    format!("[keys]\nnew_window = \"tab\"\n\n{PROFILES}")
}

/// `PROFILES` with an error in `[menus]`.
fn menus_broken() -> String {
    format!("[menus]\nchord_modifiers = [\"ctrl\", \"ctrl\"]\n\n{PROFILES}")
}

/// `PROFILES` with an error in `[[profiles]]`.
fn profiles_broken() -> String {
    format!("{PROFILES}\n[[profiles]]\nname = \"Bad\"\nshortcut = \"tab\"\n")
}

/// A saving dialog over `PROFILES` with a shortcut edit of each kind (Find
/// given Ctrl+Shift+J, Notes made Automatic, the menu chord modifiers set
/// to Alt) and a catalogue edit (the tab style), on the Shortcuts page
/// filtered to Find; the file's path.
fn every_kind_of_edit(dir: &Path) -> (ClientApp, PathBuf) {
    let (mut app, path) = saving_app(dir, Some(PROFILES));
    app.on_settings_loaded(read_back(&path), &[]);
    let d = the_dialog(&mut app);
    d.category = Category::Shortcuts;
    d.shortcut_filter = "find".into();
    record(&mut app, "Ctrl+Shift+F");
    press_key(&mut app, egui::Key::J, held(true, false, true));
    set(&mut app, MODIFIERS, flags(&["alt"]));
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    let d = the_dialog(&mut app);
    let id = d.draft.profiles().id_at(1).expect("Notes' row");
    let mut notes = d.draft.profiles().list()[1].clone();
    notes.shortcut = None;
    assert!(d.draft.set_profile(id, notes), "Notes made Automatic");
    let keys: Vec<&str> = d.draft.edits().into_iter().map(|e| e.key).collect();
    assert_eq!(
        keys,
        ["tabs.style", MODIFIERS, "keys.find", "profiles"],
        "an edit of each kind"
    );
    (app, path)
}

/// Writes `text` to the file at `path` and feeds the window its read; the
/// keys of the read's errors.
fn reload_from(app: &mut ClientApp, path: &Path, text: &str) -> Vec<String> {
    std::fs::write(path, text).expect("write the file");
    let loaded = jetty_config::load(path, &Settings::default());
    let keys = error_keys(&loaded);
    app.feed_settings().send(FileRead::Reload(loaded));
    app.reload_settings();
    keys
}

/// The keys of `loaded`'s errors.
fn error_keys(loaded: &Loaded) -> Vec<String> {
    loaded
        .errors
        .iter()
        .filter_map(|e| e.key().map(str::to_owned))
        .collect()
}

#[test]
fn a_file_error_in_keys_or_profiles_undoes_the_shortcut_edits() {
    for (text, tables, note, profile_note) in [
        (
            keys_broken(),
            &["keys"][..],
            KEYS_UNDONE,
            "config.toml now has an error in [keys]; your changes to \"Notes\" were undone.",
        ),
        (
            profiles_broken(),
            &["profiles"][..],
            PROFILES_UNDONE,
            "config.toml now has an error in [[profiles]]; your changes to \"Notes\" were undone.",
        ),
        (
            format!("[keys]\nnew_window = \"tab\"\n\n{}", profiles_broken()),
            &["keys", "profiles"][..],
            BOTH_UNDONE,
            "[keys] and [[profiles]] have errors in config.toml; your changes to \"Notes\" were undone.",
        ),
        (
            menus_broken(),
            &["menus"][..],
            MENUS_UNDONE,
            "config.toml now has an error in [menus]; your changes to \"Notes\" were undone.",
        ),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut app, path) = every_kind_of_edit(dir.path());
        let keys = reload_from(&mut app, &path, &text);
        assert_eq!(keys, tables, "the file's errors");
        // The shortcut edits went, each row noting why; the catalogue's
        // stayed.
        let edits: Vec<&str> = the_dialog(&mut app)
            .draft
            .edits()
            .into_iter()
            .map(|e| e.key)
            .collect();
        assert_eq!(edits, ["tabs.style"], "{tables:?}");
        // The profile list is the file's (with an error in [[profiles]]
        // the loader's defaults, without Notes), Notes' change noted.
        let d = the_dialog(&mut app);
        assert_eq!(
            d.draft.profiles().list(),
            d.draft.base().profiles,
            "{tables:?}"
        );
        assert_eq!(d.draft.profiles().notes(), [profile_note], "{tables:?}");
        let out = app.show_dialog(big(), 2, Vec::new());
        in_pane(&app, &out, note);
        assert_eq!(row_chord(&app, &out, &name(Action::Find)), "Ctrl+Shift+F");
        the_dialog(&mut app).category = Category::Keyboard;
        let out = app.show_dialog(big(), 2, Vec::new());
        in_pane(&app, &out, note);
        assert_eq!(modifiers_of(&mut app), flags(&["ctrl", "alt"]));
        // The catalogue edit saves beside the error.
        click_button(&mut app, "Save");
        assert!(closes(&mut app), "{tables:?}: Save closes the dialog");
        let back = jetty_config::load(&path, &Settings::default());
        assert_eq!(back.settings.tabs.style, TabStyle::Scroll, "{tables:?}");
        assert_eq!(
            error_keys(&back),
            tables,
            "{tables:?}: the error is the file's to fix"
        );
    }
}

#[test]
fn a_reload_with_no_error_keeps_the_shortcut_edits() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = every_kind_of_edit(dir.path());
    let before = the_dialog(&mut app).draft.edits();
    let keys = reload_from(&mut app, &path, &format!("{PROFILES}\n# a comment\n"));
    assert!(keys.is_empty(), "{keys:?}");
    assert_eq!(the_dialog(&mut app).draft.edits(), before);
    let out = app.show_dialog(big(), 2, Vec::new());
    assert_eq!(row_chord(&app, &out, &name(Action::Find)), "Ctrl+Shift+J");
    assert!(!pane_has(&app, &out, "your change was undone"));
}
