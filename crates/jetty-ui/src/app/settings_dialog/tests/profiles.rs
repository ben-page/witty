//! The Profiles page: the list in the draft's order with each profile's icon,
//! name, command and shortcut, its ↑ ↓ `Duplicate` × and `+ Add profile`, a
//! profile's page and the ways back to the list, the read-only state while
//! `[keys]`, `[[profiles]]` or `[menus]` has an error (the Default profile
//! row's too), a reload under the page, the search's link, and a Save of the
//! built-ins. A profile's page: its fields, each checked as the loader checks
//! it, Save held back while one has an error, and a Save that edits the profile
//! in place.

use egui::{Event, Key, Modifiers};
use jetty_config::{Action, Profile, ProfileCwd, ProfileSplit, ShortcutOwner};

use super::editors::{TO_END, button_on_row, drawn, replace_with, scroll, wheel_at};
use super::*;
use crate::settings_dialog::locked::LockedBy;
use crate::settings_dialog::shortcuts::owner_name;
use crate::test_events::{press, press_with, release};

/// The line above the list while `[[profiles]]` has an error.
const PROFILES_ERROR: &str =
    "[[profiles]] has an error in config.toml. Fix it there; this page is read-only until then.";
/// The line above the list while `[keys]` has an error.
const KEYS_ERROR: &str =
    "[keys] has an error in config.toml. Fix it there; this page is read-only until then.";
/// The line above the list while both have errors.
const BOTH_ERROR: &str = "[keys] and [[profiles]] have errors in config.toml. Fix them there; this page is read-only until then.";
/// The line above the list while `[menus]` has an error.
const MENUS_ERROR: &str =
    "[menus] has an error in config.toml. Fix it there; this page is read-only until then.";
/// A locked row's hint.
const LOCKED_HINT: &str = "Not editable while [keys], [[profiles]] or [menus] has an error";
/// The heading of a profile's page, back to the list.
const BACK: &str = "‹ Profiles";
/// The add control under the list.
const ADD: &str = "+ Add profile";

/// A profile named `name`, every other key at its default.
fn named(name: &str) -> Profile {
    let mut p = Profile::default();
    p.name = name.to_owned();
    p
}

/// `Shell` (no command), `Notes` (`nvim notes.md` on its own
/// `ctrl+shift+k`) and `Box` (`ssh "my box"`).
fn base_profiles() -> Vec<Profile> {
    let mut notes = named("Notes");
    notes.command = Some(vec!["nvim".into(), "notes.md".into()]);
    notes.shortcut = Some("ctrl+shift+k".into());
    let mut b = named("Box");
    b.command = Some(vec!["ssh".into(), "my box".into()]);
    vec![named("Shell"), notes, b]
}

/// The default settings with [`base_profiles`].
fn base() -> Settings {
    let mut s = Settings::default();
    s.profiles = base_profiles();
    s
}

/// An app showing `settings`, with the dialog open over them on the
/// Profiles page.
fn profiles_app(settings: Settings) -> ClientApp {
    let mut app = ClientApp::for_test();
    app.settings_path = PathBuf::from("/x/config.toml");
    app.on_settings_loaded(settings.clone(), &[]);
    assert!(app.open_dialog(dialog_with(settings, |d| d.category = Category::Profiles)));
    app
}

/// The draft's profile names, in order.
fn names(app: &mut ClientApp) -> Vec<String> {
    the_dialog(app)
        .draft
        .profiles()
        .list()
        .iter()
        .map(|p| p.name.clone())
        .collect()
}

/// A frame of the dialog as it settles.
fn frame(app: &mut ClientApp) -> egui::FullOutput {
    app.show_dialog(big(), 4, Vec::new())
}

/// Clicks `glyph` on `name`'s row.
fn click_on_row(app: &mut ClientApp, name: &str, glyph: &str) {
    let out = frame(app);
    let at = button_on_row(&out, name, glyph).center();
    click(app, big(), at);
}

/// Clicks the text `label`.
fn click_text(app: &mut ClientApp, label: &str) {
    let out = frame(app);
    let at = text(&out, label).1.center();
    click(app, big(), at);
}

/// Whether `t` is drawn on `name`'s line, right of the name's start.
fn on_line(out: &egui::FullOutput, name: &str, t: &str) -> bool {
    let (_, row) = text(out, name);
    texts(out).into_iter().any(|(s, r)| {
        s == t && r.left() >= row.left() && r.center().y > row.top() && r.center().y < row.bottom()
    })
}

/// Whether a changed dot is drawn on `label`'s line, within `reach` points
/// left of it.
fn dotted(out: &egui::FullOutput, label: &str, reach: f32) -> bool {
    let (_, l) = text(out, label);
    shapes(out).into_iter().any(|s| match s {
        Shape::Circle(c) => {
            c.center.x < l.left()
                && c.center.x > l.left() - reach
                && c.center.y > l.top()
                && c.center.y < l.bottom()
        }
        _ => false,
    })
}

/// How far left of a list row's name its dot is: the dot column, the row's
/// margin and the icon.
const ROW_DOT_REACH: f32 = 90.0;

/// Whether `label` is drawn in the right pane.
fn in_pane(app: &ClientApp, out: &egui::FullOutput, label: &str) -> bool {
    let left = pane_left(app);
    texts(out)
        .iter()
        .any(|(t, r)| t == label && r.left() >= left)
}

/// The tops of `names`' texts, in that order.
fn tops(out: &egui::FullOutput, names: &[&str]) -> Vec<f32> {
    names.iter().map(|n| text(out, n).1.top()).collect()
}

fn ascending(v: &[f32]) -> bool {
    v.windows(2).all(|w| w[0] < w[1])
}

#[test]
fn the_list_shows_each_profile_in_order() {
    let mut app = profiles_app(base());
    let out = frame(&mut app);
    let order = tops(&out, &["Shell", "Notes", "Box"]);
    assert!(ascending(&order), "{order:?}");
    for (name, command, shortcut) in [
        ("Shell", "Your shell", "Automatic (Ctrl+Shift+1)"),
        ("Notes", "nvim notes.md", "Ctrl+Shift+K"),
        ("Box", "ssh 'my box'", "Automatic (Ctrl+Shift+3)"),
    ] {
        assert!(on_line(&out, name, command), "{name}: {command}");
        assert!(on_line(&out, name, shortcut), "{name}: {shortcut}");
        for glyph in ["↑", "↓", "Duplicate", "×"] {
            button_on_row(&out, name, glyph);
        }
        assert!(!dotted(&out, name, ROW_DOT_REACH), "{name}: no dot");
    }
    let (_, add) = text(&out, ADD);
    assert!(add.top() > order[2], "under the list");
    let seen = pane_texts(&mut app, big());
    assert!(
        !seen
            .iter()
            .any(|t| t == "Profiles are edited in config.toml."),
        "{seen:?}"
    );
    assert!(!the_dialog(&mut app).draft.is_dirty());
}

#[test]
fn moving_a_profile_moves_its_automatic_shortcut() {
    let mut app = profiles_app(base());
    let before = app.settings.get().profiles.clone();
    click_on_row(&mut app, "Shell", "↓");
    assert_eq!(names(&mut app), ["Notes", "Shell", "Box"]);
    let out = frame(&mut app);
    let order = tops(&out, &["Notes", "Shell", "Box"]);
    assert!(ascending(&order), "{order:?}");
    assert!(on_line(&out, "Shell", "Automatic (Ctrl+Shift+2)"));
    assert!(dotted(&out, "Notes", ROW_DOT_REACH), "Notes moved");
    assert!(dotted(&out, "Shell", ROW_DOT_REACH), "Shell moved");
    assert!(!dotted(&out, "Box", ROW_DOT_REACH), "Box stayed");
    // ↑ on the first row and ↓ on the last are disabled, still drawn.
    click_on_row(&mut app, "Notes", "↑");
    click_on_row(&mut app, "Box", "↓");
    assert_eq!(names(&mut app), ["Notes", "Shell", "Box"]);
    // Nothing previews.
    assert_eq!(app.settings.get().profiles, before);
}

#[test]
fn delete_and_duplicate() {
    let mut app = profiles_app(base());
    click_on_row(&mut app, "Box", "×");
    assert_eq!(names(&mut app), ["Shell", "Notes"]);
    click_on_row(&mut app, "Notes", "Duplicate");
    assert_eq!(names(&mut app), ["Shell", "Notes", "Notes copy"]);
    let out = frame(&mut app);
    let order = tops(&out, &["Notes", "Notes copy"]);
    assert!(ascending(&order), "{order:?}");
    assert!(!in_pane(&app, &out, BACK), "a duplicate stays on the list");
    // One profile: its × is disabled.
    let mut one = base();
    one.profiles.truncate(1);
    let mut app = profiles_app(one);
    click_on_row(&mut app, "Shell", "×");
    assert_eq!(names(&mut app), ["Shell"]);
    assert!(!the_dialog(&mut app).draft.is_dirty());
}

/// What hovering `at` draws, once the hover text shows.
fn hover(app: &mut ClientApp, at: egui::Pos2) -> egui::FullOutput {
    app.show_dialog(big(), 1, vec![Event::PointerMoved(at)]);
    app.show_dialog(big(), 2, Vec::new())
}

/// The opacity of the `glyph` button's text on `name`'s row: below 1 for a
/// disabled button, whose text colour is faded.
fn glyph_opacity(out: &egui::FullOutput, name: &str, glyph: &str) -> f32 {
    let at = button_on_row(out, name, glyph);
    shapes(out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.rect.translate(t.pos.to_vec2()) == at => {
                Some(t.opacity_factor * f32::from(t.fallback_color.a()) / 255.0)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{glyph:?} on {name:?}'s row"))
}

#[test]
fn the_row_buttons_say_what_they_do_and_fade_while_disabled() {
    let mut app = profiles_app(base());
    for (glyph, says) in [("↑", "Move up"), ("↓", "Move down"), ("×", "Delete")] {
        let out = frame(&mut app);
        let at = button_on_row(&out, "Notes", glyph).center();
        assert!(!drawn(&out, says), "{says:?} only on hover");
        let hovered = hover(&mut app, at);
        assert!(drawn(&hovered, says), "{glyph} says {says:?}");
        assert_eq!(button_on_row(&hovered, "Notes", glyph).center(), at);
    }
    // Enabled buttons are drawn whole; ↑ on the first row faded.
    let out = frame(&mut app);
    for glyph in ["↑", "↓", "Duplicate", "×"] {
        assert!(glyph_opacity(&out, "Notes", glyph) >= 1.0, "{glyph}");
    }
    assert!(glyph_opacity(&out, "Shell", "↑") < 1.0, "first row's ↑");
    // The last profile's × says why it is disabled.
    let mut one = base();
    one.profiles.truncate(1);
    let mut app = profiles_app(one);
    let out = frame(&mut app);
    assert!(glyph_opacity(&out, "Shell", "×") < 1.0, "the last ×");
    let at = button_on_row(&out, "Shell", "×").center();
    let hovered = hover(&mut app, at);
    assert!(drawn(&hovered, "A list needs at least one profile"));
    // Locked: every row button is drawn, faded.
    let mut app = profiles_app(base());
    let feed = app.feed_settings();
    let error = load_error(3, "profiles", "profiles is broken");
    feed.send(FileRead::Reload(Loaded::new(base(), vec![error])));
    app.reload_settings();
    let out = frame(&mut app);
    for glyph in ["↑", "↓", "Duplicate", "×"] {
        let faded = glyph_opacity(&out, "Notes", glyph);
        assert!(faded < 1.0, "{glyph} drawn at opacity {faded}");
    }
}

#[test]
fn deleting_the_default_profile_clears_the_default_profile_row() {
    let mut settings = base();
    settings.default_profile = Some("Notes".into());
    let mut app = profiles_app(settings);
    click_on_row(&mut app, "Notes", "×");
    assert_eq!(names(&mut app), ["Shell", "Box"]);
    the_dialog(&mut app).category = Category::Terminal;
    let out = frame(&mut app);
    let (_, row) = text(&out, "Default profile");
    let (_, shown) = text(&out, "First profile");
    assert!(
        shown.center().y > row.top() && shown.center().y < row.bottom() + 8.0,
        "{shown:?} on {row:?}"
    );
    assert!(dotted(&out, "Default profile", 16.0), "the row's dot");
}

#[test]
fn add_opens_the_new_profile_s_page() {
    let mut app = profiles_app(base());
    click_text(&mut app, ADD);
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, BACK), "the profile's page");
    assert!(in_pane(&app, &out, "New profile"), "its name");
    assert!(!in_pane(&app, &out, ADD), "not the list");
    click_text(&mut app, BACK);
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, ADD), "the list again");
    let order = tops(&out, &["Box", "New profile"]);
    assert!(ascending(&order), "last: {order:?}");
    // The Terminal page's Default profile drop-down offers it.
    the_dialog(&mut app).category = Category::Terminal;
    let out = frame(&mut app);
    assert!(!texts(&out).iter().any(|(t, _)| t == "New profile"));
    let at = control(&out, "Default profile").center();
    click(&mut app, big(), at);
    let out = frame(&mut app);
    text(&out, "New profile");
}

#[test]
fn a_sidebar_pick_leaves_the_profile_s_page() {
    let mut app = profiles_app(base());
    click_text(&mut app, "Box");
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, BACK), "Box's page");
    assert!(the_dialog(&mut app).profile_page.is_some());
    click_text(&mut app, "Terminal");
    assert_eq!(the_dialog(&mut app).category, Category::Terminal);
    assert_eq!(the_dialog(&mut app).profile_page, None);
    click_text(&mut app, "Profiles");
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, ADD), "the list");
    // So does a search.
    click_text(&mut app, "Notes");
    assert!(the_dialog(&mut app).profile_page.is_some());
    the_dialog(&mut app).query = "font".into();
    frame(&mut app);
    the_dialog(&mut app).query.clear();
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, ADD), "the list after a search");
}

#[test]
fn a_profiles_error_makes_the_list_read_only() {
    for (keys, line) in [
        (&["profiles"][..], PROFILES_ERROR),
        (&["keys"][..], KEYS_ERROR),
        (&["keys", "profiles"][..], BOTH_ERROR),
        (&["menus"][..], MENUS_ERROR),
    ] {
        let mut app = profiles_app(base());
        let feed = app.feed_settings();
        let errors = keys
            .iter()
            .enumerate()
            .map(|(i, k)| load_error(i + 3, k, &format!("{k} is broken")))
            .collect();
        feed.send(FileRead::Reload(Loaded::new(base(), errors)));
        app.reload_settings();
        let out = frame(&mut app);
        assert!(in_pane(&app, &out, line), "{keys:?}: the line");
        for (name, glyph) in [("Box", "×"), ("Shell", "↓"), ("Notes", "Duplicate")] {
            click_on_row(&mut app, name, glyph);
        }
        click_text(&mut app, ADD);
        let d = the_dialog(&mut app);
        assert!(!d.draft.is_dirty(), "{keys:?}: no change");
        assert_eq!(d.profile_page, None, "{keys:?}: + Add profile did nothing");
        // The page's Open config.toml does what the footer's does.
        app.take_sent();
        let out = frame(&mut app);
        let open = texts(&out)
            .into_iter()
            .filter(|(t, r)| t == "Open config.toml" && r.left() >= pane_left(&app))
            .map(|(_, r)| r)
            .next()
            .unwrap_or_else(|| panic!("{keys:?}: the page's Open config.toml"));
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
        // A row still opens its page, read-only.
        click_text(&mut app, "Box");
        let out = frame(&mut app);
        assert!(in_pane(&app, &out, BACK), "{keys:?}: Box's page");
        assert!(in_pane(&app, &out, line), "{keys:?}: the line on its page");
    }
}

#[test]
fn the_default_profile_row_is_read_only_while_profiles_are_locked() {
    for key in ["keys", "profiles", "menus"] {
        let mut app = profiles_app(base());
        let error = load_error(3, key, &format!("{key} is broken"));
        app.settings
            .set_errors(vec![SettingsFileError::from(&error)]);
        assert!(LockedBy::of(app.settings.errors()).is_some());
        the_dialog(&mut app).category = Category::Terminal;
        let out = frame(&mut app);
        assert!(in_pane(&app, &out, LOCKED_HINT), "{key}: the hint");
        let at = control(&out, "Default profile").center();
        click(&mut app, big(), at);
        let out = frame(&mut app);
        assert!(
            !texts(&out).iter().any(|(t, _)| t == "Notes"),
            "{key}: the drop-down stays shut"
        );
        // Editable again.
        app.settings.set_errors(Vec::new());
        let out = frame(&mut app);
        assert!(!in_pane(&app, &out, LOCKED_HINT), "{key}: the usual hint");
        let at = control(&out, "Default profile").center();
        click(&mut app, big(), at);
        let out = frame(&mut app);
        text(&out, "Notes");
    }
}

#[test]
fn a_menus_error_undoes_profile_edits_so_save_still_writes() {
    // A's Alt+F is free while the menu chords are Ctrl's alone; a broken
    // [menus] reads as the defaults (Ctrl and Alt), where Alt+F opens File.
    let good = "[menus]\nchord_modifiers = [\"ctrl\"]\n\n[[profiles]]\nname = \"A\"\nshortcut = \"alt+f\"\n\n[[profiles]]\nname = \"B\"\n";
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), Some(good));
    let last = read_back(&path);
    app.on_settings_loaded(last.clone(), &[]);
    let d = the_dialog(&mut app);
    d.category = Category::Profiles;
    let id = d.draft.profiles().id_at(1).expect("B's row");
    let mut b = d.draft.profiles().list()[1].clone();
    b.name = "C".into();
    assert!(d.draft.set_profile(id, b), "an unrelated rename");
    d.draft.set(
        entry("tabs.style").expect("entry"),
        SettingValue::Str("scroll".into()),
    );
    let broken = good.replace("[\"ctrl\"]", "[\"ctrl\", \"ctrl\"]");
    std::fs::write(&path, &broken).expect("write the file");
    // As the watcher reads it: over the last good read, so [menus] keeps
    // Ctrl alone and A's Alt+F is no error.
    let loaded = jetty_config::load(&path, &last);
    let keys: Vec<_> = loaded.errors.iter().filter_map(|e| e.key()).collect();
    assert_eq!(keys, ["menus"], "only [menus] has the error");
    app.feed_settings().send(FileRead::Reload(loaded));
    app.reload_settings();
    assert_eq!(names(&mut app), ["A", "B"], "the rename undone");
    assert_eq!(
        the_dialog(&mut app).draft.profiles().notes(),
        ["config.toml now has an error in [menus]; your changes to \"B\" were undone."]
    );
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, MENUS_ERROR), "the list is read-only");
    the_dialog(&mut app).category = Category::Shortcuts;
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, MENUS_ERROR), "so is the Shortcuts page");
    // Save writes the rest beside the error.
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "Save closes the dialog");
    let written = std::fs::read_to_string(&path).expect("the file");
    assert!(written.contains("style = \"scroll\""), "{written}");
    assert!(written.contains("name = \"B\""), "{written}");
}

#[test]
fn a_reload_that_removes_the_open_profile_returns_to_the_list() {
    let mut without_box = base();
    without_box.profiles.truncate(2);
    let mut app = profiles_app(base());
    click_text(&mut app, "Box");
    assert!(the_dialog(&mut app).profile_page.is_some());
    app.on_settings_loaded(without_box.clone(), &[]);
    let d = the_dialog(&mut app);
    assert_eq!(d.profile_page, None);
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, ADD), "the list");
    assert_eq!(names(&mut app), ["Shell", "Notes"]);
    // An edited Box stays, and so does its page.
    let mut app = profiles_app(base());
    click_text(&mut app, "Box");
    let d = the_dialog(&mut app);
    let id = d.profile_page.expect("Box's page");
    let mut edited = d.draft.profiles().list()[2].clone();
    edited.icon = Some("B".into());
    assert!(d.draft.set_profile(id, edited));
    app.on_settings_loaded(without_box, &[]);
    assert_eq!(the_dialog(&mut app).profile_page, Some(id));
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, BACK), "Box's page");
    assert_eq!(names(&mut app), ["Shell", "Notes", "Box"]);
}

#[test]
fn a_reload_clash_shows_its_note() {
    let note = "config.toml changed \"Box\"; your changes to it were undone.";
    let mut app = profiles_app(base());
    let d = the_dialog(&mut app);
    let id = d.draft.profiles().id_at(2).expect("Box's row");
    let mut edited = d.draft.profiles().list()[2].clone();
    edited.shortcut = Some("ctrl+shift+j".into());
    assert!(d.draft.set_profile(id, edited));
    let mut new = base();
    new.profiles[1].shortcut = Some("ctrl+shift+j".into());
    app.on_settings_loaded(new, &[]);
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, note), "the note");
    let (_, at) = text(&out, note);
    assert!(at.bottom() <= text(&out, "Shell").1.top(), "above the list");
}

#[test]
fn a_reload_that_undoes_the_open_profile_s_edit_says_so_on_its_page() {
    let note = "config.toml changed \"Box\"; your changes to it were undone.";
    let mut app = page_app(base(), "Box");
    let d = the_dialog(&mut app);
    let id = d.profile_page.expect("Box's page");
    let mut edited = d.draft.profiles().list()[2].clone();
    edited.shortcut = Some("ctrl+shift+j".into());
    assert!(d.draft.set_profile(id, edited));
    let mut new = base();
    new.profiles[1].shortcut = Some("ctrl+shift+j".into());
    app.on_settings_loaded(new, &[]);
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, BACK), "still Box's page");
    assert!(in_pane(&app, &out, note), "the note on the page");
    let (_, at) = text(&out, note);
    assert!(at.top() >= text(&out, BACK).1.bottom(), "under the heading");
    assert!(
        at.bottom() <= text(&out, "Name").1.top(),
        "above the fields"
    );
    // A key press moves nothing: the note stays until the list changes.
    let icon = text(&out, "Icon").1.top();
    let out = type_into(&mut app, "Name", vec![Event::Text("x".into())]);
    assert_eq!(names(&mut app), ["Shell", "Notes", "Boxx"]);
    assert!(in_pane(&app, &out, note), "the note stays");
    assert_eq!(text(&out, "Icon").1.top(), icon, "the fields stay");
    // Another profile's page shows only its own notes; the list all.
    open_page(&mut app, "Shell");
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, BACK), "Shell's page");
    assert!(!in_pane(&app, &out, note), "not Box's note");
    the_dialog(&mut app).profile_page = None;
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, note), "the list's");
}

#[test]
fn the_search_finds_the_profiles_page() {
    for query in ["profile", "launch"] {
        let mut app = ClientApp::for_test();
        assert!(app.open_dialog(dialog_with(base(), |d| query.clone_into(&mut d.query))));
        let seen = pane_texts(&mut app, big());
        for t in ["Profiles", "Open the Profiles page"] {
            assert!(seen.iter().any(|s| s == t), "{query}: {t} in {seen:?}");
        }
        let default = seen.iter().any(|s| s == "Default profile");
        assert_eq!(default, query == "profile", "{query}: {seen:?}");
        click_text(&mut app, "Open the Profiles page");
        let d = the_dialog(&mut app);
        assert_eq!(d.category, Category::Profiles);
        assert_eq!(d.query, "");
        let out = frame(&mut app);
        assert!(in_pane(&app, &out, ADD), "{query}: the list");
    }
}

#[test]
fn built_ins_show_and_one_edit_writes_them_all() {
    let dir = tempfile::tempdir().expect("tempdir");
    let font = "[font]\nsize_px = 15.0\n";
    let (mut app, path) = saving_app(dir.path(), Some(font));
    app.on_settings_loaded(read_back(&path), &[]);
    the_dialog(&mut app).category = Category::Profiles;
    let out = frame(&mut app);
    text(&out, "Shell");
    text(&out, "Claude Code here");
    click_on_row(&mut app, "Shell", "↓");
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    let written = std::fs::read_to_string(&path).expect("the file");
    assert!(written.starts_with(font), "{written}");
    let back: Vec<String> = read_back(&path)
        .profiles
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(back, ["Claude Code here", "Shell"]);
}

/// Notes' page's state: [`base`], with Notes' `icon = "N"`, `cwd =
/// "~/notes"` and `env = { EDITOR = "nvim", "A B" = "x y" }`.
fn notes_settings() -> Settings {
    let mut s = base();
    let notes = &mut s.profiles[1];
    notes.icon = Some("N".into());
    notes.cwd = ProfileCwd::Fixed("~/notes".into());
    notes.env.insert("EDITOR".into(), "nvim".into());
    notes.env.insert("A B".into(), "x y".into());
    s
}

/// An app with the dialog open on the page of `settings`' profile `name`.
fn page_app(settings: Settings, name: &str) -> ClientApp {
    let mut app = profiles_app(settings);
    open_page(&mut app, name);
    app
}

/// Opens the page of the draft's profile `name`.
fn open_page(app: &mut ClientApp, name: &str) {
    let d = the_dialog(app);
    let profiles = d.draft.profiles();
    let i = profiles.list().iter().position(|p| p.name == name);
    d.profile_page = i.and_then(|i| profiles.id_at(i));
    assert!(d.profile_page.is_some(), "{name}'s row");
}

/// The draft's profile at `i`.
fn profile(app: &mut ClientApp, i: usize) -> Profile {
    the_dialog(app).draft.profiles().list()[i].clone()
}

/// Clicks at `at`, then gives the frame after it `events`; that frame's
/// output, once settled.
fn type_at(app: &mut ClientApp, at: egui::Pos2, events: Vec<Event>) -> egui::FullOutput {
    click(app, big(), at);
    app.show_dialog(big(), 2, events);
    frame(app)
}

/// Clicks into the field on the row labelled `label`, then gives it
/// `events`.
fn type_into(app: &mut ClientApp, label: &str, events: Vec<Event>) -> egui::FullOutput {
    let out = frame(app);
    let at = control(&out, label).center();
    type_at(app, at, events)
}

/// Clicks into the field showing `shown`, then gives it `events`.
fn type_over(app: &mut ClientApp, shown: &str, events: Vec<Event>) -> egui::FullOutput {
    let out = frame(app);
    let at = text(&out, shown).1.center();
    type_at(app, at, events)
}

/// The path field's placeholder.
const FOLDER_HINT: &str = "~, ~/… or an absolute path";
/// The control under the environment's rows.
const ADD_VARIABLE: &str = "+ Add variable";

/// Whether the smallest rect drawn around `label` is filled in the
/// accent: a selected segment.
fn selected(app: &ClientApp, out: &egui::FullOutput, label: &str) -> bool {
    let at = button(out, label);
    shapes(out).into_iter().any(|s| match s {
        Shape::Rect(r) => r.rect == at && r.fill == app.chrome.accent,
        _ => false,
    })
}

#[test]
fn the_page_shows_every_field() {
    let mut app = page_app(notes_settings(), "Notes");
    let out = frame(&mut app);
    assert!(selected(&app, &out, "A folder"), "A folder is selected");
    assert!(!selected(&app, &out, "This terminal's folder"));
    let seen = pane_texts(&mut app, big());
    for t in [
        BACK,
        "Notes",
        "N",
        "nvim notes.md",
        "A folder",
        "~/notes",
        "A B",
        "x y",
        "EDITOR",
        "nvim",
        ADD_VARIABLE,
        "Ctrl+Shift+K",
        "None",
        "Automatic",
        "Name",
        "Icon",
        "Up to 4 characters, shown in menus",
        "Command",
        "Program and arguments; blank runs your shell",
        "Starts in",
        "Environment",
        "Set for this profile's terminals",
        "Shortcut",
        "Backspace sets Automatic",
        "Agent",
        "A split starts",
        "Automatic: the same profile when it runs your shell, else the default profile",
    ] {
        assert!(seen.iter().any(|s| s == t), "{t:?} in {seen:?}");
    }
    // The file's variables in the order the rows show them.
    let at = |t: &str| seen.iter().position(|s| s == t);
    assert!(at("A B") < at("EDITOR"), "{seen:?}");
    assert!(!the_dialog(&mut app).draft.is_dirty());
}

#[test]
fn typing_a_name_renames_the_profile_and_the_heading() {
    let mut settings = notes_settings();
    settings.default_profile = Some("Notes".into());
    let mut app = page_app(settings, "Notes");
    let out = type_into(&mut app, "Name", replace_with("Work"));
    assert_eq!(names(&mut app), ["Shell", "Work", "Box"]);
    assert!(on_line(&out, BACK, "Work"), "the heading");
    let default = entry("default_profile").expect("entry");
    assert_eq!(
        the_dialog(&mut app).draft.value(default),
        SettingValue::Str("Work".into())
    );
    click_text(&mut app, BACK);
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, "Work"), "the list");
}

#[test]
fn a_duplicate_name_is_refused_and_moves_nothing() {
    let mut app = page_app(notes_settings(), "Shell");
    let out = frame(&mut app);
    let icon = text(&out, "Icon").1;
    let out = type_into(&mut app, "Name", replace_with("Notes"));
    assert!(
        drawn(&out, "duplicate profile name \"Notes\""),
        "the message"
    );
    assert_eq!(text(&out, "Icon").1, icon, "the rows below stay");
    assert!(!the_dialog(&mut app).draft.is_dirty());
    // Save is disabled, and says why.
    let at = button(&out, "Save").center();
    app.show_dialog(big(), 1, vec![Event::PointerMoved(at)]);
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(
        drawn(&out, "Profile \"Shell\" has an error: fix it to save"),
        "the disabled Save says why"
    );
    click_button(&mut app, "Save");
    assert!(app.dialog.is_open(), "Save is disabled");
    app.save_settings();
    assert!(!app.settings.is_saving(), "save_settings sends nothing");
    // Closing asks first: the text would be lost.
    app.show_dialog(big(), 4, vec![press(Key::Escape)]);
    let out = frame(&mut app);
    assert!(drawn(&out, "Discard changes?"), "Escape asks first");
    click(&mut app, big(), button(&out, "Keep editing").center());
    // Cleared, then typed again.
    type_into(&mut app, "Name", replace_with(""));
    app.show_dialog(big(), 2, vec![Event::Text("Sh".into())]);
    let out = frame(&mut app);
    assert_eq!(names(&mut app), ["Sh", "Notes", "Box"]);
    let field = control(&out, "Name");
    let left = pane_left(&app);
    let between = texts(&out)
        .into_iter()
        .filter(|(_, r)| r.left() >= left && r.top() >= field.bottom() && r.bottom() <= icon.top())
        .collect::<Vec<_>>();
    assert!(between.is_empty(), "no message: {between:?}");
    assert_eq!(text(&out, "Icon").1, icon, "the rows below stay");
}

#[test]
fn the_field_checks_reach_the_page() {
    for (label, typed, message) in [
        ("Icon", "abcde", "longer than 4 characters"),
        ("Command", "''", "command must name a program"),
    ] {
        let mut app = page_app(notes_settings(), "Notes");
        let out = type_into(&mut app, label, replace_with(typed));
        assert!(drawn(&out, message), "{label}: {message}");
        assert!(!the_dialog(&mut app).draft.is_dirty(), "{label}");
    }
    let mut app = page_app(notes_settings(), "Notes");
    let out = type_over(&mut app, "~/notes", replace_with("relative"));
    assert!(drawn(&out, "invalid cwd"), "the folder's message");
    assert!(!the_dialog(&mut app).draft.is_dirty(), "folder");
    let mut app = page_app(notes_settings(), "Notes");
    type_into(&mut app, "Command", replace_with("ssh 'my box'"));
    assert_eq!(
        profile(&mut app, 1).command,
        Some(vec!["ssh".into(), "my box".into()])
    );
}

#[test]
fn starts_in_switches_and_keeps_the_path_row() {
    let mut app = page_app(notes_settings(), "Notes");
    let out = frame(&mut app);
    let path = button(&out, "~/notes");
    click_text(&mut app, "This terminal's folder");
    assert_eq!(profile(&mut app, 1).cwd, ProfileCwd::Current);
    let out = frame(&mut app);
    assert!(selected(&app, &out, "This terminal's folder"));
    assert_eq!(button(&out, FOLDER_HINT), path, "the path field stays");
    // Disabled: typing into it does nothing.
    let out = type_at(&mut app, path.center(), vec![Event::Text("/srv".into())]);
    assert!(!drawn(&out, "/srv"), "nothing typed");
    assert_eq!(profile(&mut app, 1).cwd, ProfileCwd::Current);
    click_text(&mut app, "A folder");
    assert_eq!(profile(&mut app, 1).cwd, ProfileCwd::Fixed("~".into()));
    let out = frame(&mut app);
    assert_eq!(button(&out, "~"), path, "the path field shows ~");
}

#[test]
fn environment_rows_on_the_page() {
    let mut app = page_app(notes_settings(), "Notes");
    scroll(&mut app, TO_END);
    click_text(&mut app, ADD_VARIABLE);
    // The new row has no name: Save waits (with no edit, it would close).
    click_button(&mut app, "Save");
    assert!(app.dialog.is_open(), "Save is disabled");
    type_over(&mut app, "NAME", vec![Event::Text("FOO".into())]);
    let out = type_over(&mut app, "value", vec![Event::Text("1".into())]);
    let order = tops(&out, &["A B", "EDITOR", "FOO"]);
    assert!(ascending(&order), "{order:?}");
    let env = profile(&mut app, 1).env;
    assert_eq!(env.len(), 3, "{env:?}");
    assert_eq!(env.get("FOO").map(String::as_str), Some("1"));
    let at = button_on_row(&out, "A B", "×").center();
    click(&mut app, big(), at);
    let env = profile(&mut app, 1).env;
    assert_eq!(
        env.keys().map(String::as_str).collect::<Vec<_>>(),
        ["EDITOR", "FOO"]
    );
    let out = frame(&mut app);
    assert!(!texts(&out).iter().any(|(t, _)| t == "A B"), "A B is gone");
}

/// Opens the Agent drop-down, at the page's end, and clicks `entry` in it.
fn pick_agent(app: &mut ClientApp, entry: &str) {
    scroll(app, TO_END);
    let out = frame(app);
    click(app, big(), control(&out, "Agent").center());
    let out = frame(app);
    let at = texts(&out)
        .into_iter()
        .filter(|(t, _)| t == entry)
        .map(|(_, r)| r)
        .max_by(|a, b| a.top().total_cmp(&b.top()))
        .unwrap_or_else(|| panic!("{entry:?} in the drop-down"));
    click(app, big(), at.center());
}

#[test]
fn agent_and_split_exclude_each_other() {
    let mut app = page_app(notes_settings(), "Notes");
    pick_agent(&mut app, "Claude Code");
    assert_eq!(profile(&mut app, 1).agent.as_deref(), Some("claude-code"));
    scroll(&mut app, TO_END);
    click_text(&mut app, "The same profile");
    assert_eq!(
        profile(&mut app, 1).split,
        None,
        "not offered with an agent"
    );
    // And the other way.
    let mut settings = notes_settings();
    settings.profiles[1].split = Some(ProfileSplit::Duplicate);
    let mut app = page_app(settings, "Notes");
    pick_agent(&mut app, "Claude Code");
    assert_eq!(profile(&mut app, 1).agent, None, "disabled");
    assert!(!the_dialog(&mut app).draft.is_dirty());
}

#[test]
fn a_split_pick_sets_it_and_the_disabled_choices_say_why() {
    let mut app = page_app(notes_settings(), "Notes");
    scroll(&mut app, TO_END);
    click_text(&mut app, "The default profile");
    assert_eq!(profile(&mut app, 1).split, Some(ProfileSplit::Default));
    click_text(&mut app, "Automatic");
    assert_eq!(profile(&mut app, 1).split, None);
    // With an agent, The same profile says why it is not offered.
    pick_agent(&mut app, "Claude Code");
    scroll(&mut app, TO_END);
    let out = frame(&mut app);
    let at = text(&out, "The same profile").1.center();
    let hovered = hover(&mut app, at);
    assert!(drawn(&hovered, "A split never starts a second agent"));
    // While a split starts the same profile, an agent says why.
    let mut settings = notes_settings();
    settings.profiles[1].split = Some(ProfileSplit::Duplicate);
    let mut app = page_app(settings, "Notes");
    scroll(&mut app, TO_END);
    let out = frame(&mut app);
    click(&mut app, big(), control(&out, "Agent").center());
    let out = frame(&mut app);
    let at = texts(&out)
        .into_iter()
        .filter(|(t, _)| t == "Claude Code")
        .map(|(_, r)| r)
        .max_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("Claude Code in the drop-down");
    let hovered = hover(&mut app, at.center());
    assert!(drawn(
        &hovered,
        "A split starts this profile again, which can't run an agent"
    ));
}

#[test]
fn an_unknown_agent_is_shown_and_kept() {
    let mut settings = notes_settings();
    settings.profiles[1].agent = Some("my-agent".into());
    let mut app = page_app(settings, "Notes");
    scroll(&mut app, TO_END);
    let out = frame(&mut app);
    text(&out, "my-agent");
    assert!(!the_dialog(&mut app).draft.is_dirty());
    pick_agent(&mut app, "None");
    assert_eq!(profile(&mut app, 1).agent, None);
    pick_agent(&mut app, "my-agent");
    assert_eq!(profile(&mut app, 1).agent.as_deref(), Some("my-agent"));
    assert!(!the_dialog(&mut app).draft.is_dirty());
}

/// The profile writer tests' two hand-written profiles (`jetty-config`'s
/// `schema/profiles/write/tests.rs`): `Shell`, then `Notes` with a
/// command, a shortcut and a `[profiles.env]` sub-table; then `[font]`.
const TWO: &str = "# profiles\n[[profiles]]\nname = \"Shell\" # shell\n\n[[profiles]]\nname = \"Notes\"\ncommand = [\"notes\"]\nshortcut = \"ctrl+shift+k\" # k\n\n[profiles.env]\nA = \"1\" # a\n\n[font]\nsize_px = 15.0\n";

#[test]
fn an_unknown_agent_stays_offered_on_a_copy_and_after_a_reload() {
    let mut settings = notes_settings();
    settings.profiles[1].agent = Some("my-agent".into());
    // A copy (no `was`): picking None keeps my-agent in the drop-down.
    let mut app = profiles_app(settings.clone());
    click_on_row(&mut app, "Notes", "Duplicate");
    open_page(&mut app, "Notes copy");
    pick_agent(&mut app, "None");
    assert_eq!(profile(&mut app, 2).agent, None);
    pick_agent(&mut app, "my-agent");
    assert_eq!(profile(&mut app, 2).agent.as_deref(), Some("my-agent"));
    // A reload that gives the profile another agent keeps the one shown.
    let mut app = page_app(settings.clone(), "Notes");
    pick_agent(&mut app, "None");
    let mut other = settings;
    other.profiles[1].agent = Some("their-agent".into());
    app.on_settings_loaded(other, &[]);
    assert_eq!(profile(&mut app, 1).agent, None, "the edit stays");
    pick_agent(&mut app, "my-agent");
    assert_eq!(profile(&mut app, 1).agent.as_deref(), Some("my-agent"));
    pick_agent(&mut app, "their-agent");
    assert_eq!(profile(&mut app, 1).agent.as_deref(), Some("their-agent"));
}

#[test]
fn a_variable_s_remove_button_is_named_for_it() {
    let mut app = page_app(notes_settings(), "Notes");
    app.ctx.enable_accesskit();
    scroll(&mut app, TO_END);
    click_text(&mut app, ADD_VARIABLE);
    let out = frame(&mut app);
    let named: Vec<&str> = out
        .platform_output
        .accesskit_update
        .iter()
        .flat_map(|u| &u.nodes)
        .filter_map(|(_, node)| node.label())
        .collect();
    for name in ["Remove A B", "Remove EDITOR", "Remove variable"] {
        assert!(named.contains(&name), "{name:?} in {named:?}");
    }
    assert!(!named.contains(&"Remove "), "{named:?}");
}

#[test]
fn save_edits_a_profile_in_place() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), Some(TWO));
    app.on_settings_loaded(read_back(&path), &[]);
    the_dialog(&mut app).category = Category::Profiles;
    open_page(&mut app, "Notes");
    type_into(&mut app, "Icon", vec![Event::Text("M".into())]);
    type_into(&mut app, "Command", replace_with("nvim notes.md"));
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    let written = std::fs::read_to_string(&path).expect("the file");
    let want = TWO
        .replace(
            "command = [\"notes\"]\n",
            "command = [\"nvim\", \"notes.md\"]\n",
        )
        .replace("# k\n", "# k\nicon = \"M\"\n");
    assert_eq!(written, want);
}

#[test]
fn a_profile_s_page_is_read_only_while_profiles_are_locked() {
    for key in ["keys", "profiles", "menus"] {
        let mut app = page_app(notes_settings(), "Notes");
        let error = load_error(3, key, &format!("{key} is broken"));
        app.settings
            .set_errors(vec![SettingsFileError::from(&error)]);
        type_into(&mut app, "Name", replace_with("Work"));
        scroll(&mut app, TO_END);
        click_text(&mut app, ADD_VARIABLE);
        click_text(&mut app, "The default profile");
        let out = frame(&mut app);
        assert!(!drawn(&out, "NAME"), "{key}: no row added");
        assert_eq!(profile(&mut app, 1), notes_settings().profiles[1], "{key}");
        assert!(!the_dialog(&mut app).draft.is_dirty(), "{key}");
    }
}

/// What a recording chord button says.
const PRESS_A_KEY: &str = "Press a key…";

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

/// Scrolls the page to its end, where the Shortcut row is in view, and
/// clicks the chord button showing `shown`; recording after it.
fn record(app: &mut ClientApp, shown: &str) {
    scroll(app, TO_END);
    click_text(app, shown);
    assert!(
        the_dialog(app).is_recording(),
        "recording after a click on {shown}"
    );
}

/// A frame with a press and release of `key` with `m` held; its output.
fn press_chord(app: &mut ClientApp, key: Key, m: Modifiers) -> egui::FullOutput {
    let events = vec![
        crate::test_events::press_with(key, m),
        crate::test_events::release(key, m),
    ];
    app.show_dialog(big(), 1, events)
}

/// Clicks the button `label` on the line of the question `q` (not the
/// footer's).
fn answer(app: &mut ClientApp, q: &str, label: &str) {
    let out = frame(app);
    let (_, line) = text(&out, q);
    let at = texts(&out)
        .into_iter()
        .find(|(t, r)| t == label && r.top() < line.bottom() && r.bottom() > line.top() - 8.0)
        .unwrap_or_else(|| panic!("{label:?} beside {q:?}"))
        .1;
    click(app, big(), at.center());
}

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

/// The width `t` takes in one line of the dialog's body font.
fn body_width(app: &ClientApp, t: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(&app.ctx.global_style());
    app.ctx
        .fonts_mut(|f| f.layout_no_wrap(t.to_owned(), font, egui::Color32::WHITE))
        .size()
        .x
}

/// On Notes' page over `settings`, in a window of `screen`, the `Agent`
/// label's rect stays through recording, a refusal, the question `press`
/// brings (`q`, on at least `rows` lines) and its Cancel.
fn agent_stays(settings: Settings, screen: Rect, (key, m): (Key, Modifiers), q: &str, rows: usize) {
    let mut app = page_app(settings, "Notes");
    let show = |app: &mut ClientApp, events: Vec<Event>| app.show_dialog(screen, 2, events);
    // To the page's end, where Shortcut and Agent are in view.
    show(&mut app, Vec::new());
    let d = dialog_rect(&app);
    let at = Pos2::new(pane_left(&app) + 100.0, d.center().y);
    show(&mut app, wheel_at(at, TO_END));
    let out = show(&mut app, Vec::new());
    let agent = text(&out, "Agent").1;
    click(&mut app, screen, text(&out, "Ctrl+Shift+K").1.center());
    assert!(the_dialog(&mut app).is_recording(), "recording");
    let out = show(&mut app, Vec::new());
    assert!(drawn(&out, PRESS_A_KEY));
    assert_eq!(text(&out, "Agent").1, agent, "recording");
    let alt_t = held(false, true, false);
    let press = |k, m| vec![press_with(k, m), release(k, m)];
    let out = app.show_dialog(screen, 1, press(Key::T, alt_t));
    assert!(drawn(&out, "alt+t opens the Tab menu"), "refused");
    let out = show(&mut app, Vec::new());
    assert_eq!(text(&out, "Agent").1, agent, "a refusal");
    app.show_dialog(screen, 1, press(key, m));
    let out = show(&mut app, Vec::new());
    let (galley, line) = text(&out, q);
    assert!(galley.rows.len() >= rows, "{q:?} on {rows} lines");
    assert_eq!(text(&out, "Agent").1, agent, "the question {q:?}");
    let cancel = texts(&out)
        .into_iter()
        .find(|(t, r)| t == "Cancel" && r.top() < line.bottom() && r.bottom() > line.top() - 8.0)
        .expect("the question's Cancel")
        .1;
    click(&mut app, screen, cancel.center());
    let out = show(&mut app, Vec::new());
    assert!(!drawn(&out, q), "answered");
    assert_eq!(text(&out, "Agent").1, agent, "Cancel");
    assert!(!the_dialog(&mut app).draft.is_dirty());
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
    let chord = jetty_config::parse_chord("ctrl+alt+shift+backspace").expect("a chord");
    let mut settings = base();
    jetty_config::set_action_chord(&mut settings.keys, widest, Some(&chord));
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
