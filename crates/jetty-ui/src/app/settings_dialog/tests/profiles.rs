//! The Profiles page: the list in the draft's order with each profile's
//! icon, name, command and shortcut, its ↑ ↓ `Duplicate` × and `+ Add
//! profile`, a profile's page and the ways back to the list, the read-only
//! state while `[keys]` or `[[profiles]]` has an error (the Default profile
//! row's too), a reload under the page, the search's link, and a Save of
//! the built-ins.

use jetty_config::Profile;

use super::editors::button_on_row;
use super::*;
use crate::settings_dialog::shortcuts::LockedBy;

/// The line above the list while `[[profiles]]` has an error.
const PROFILES_ERROR: &str =
    "[[profiles]] has an error in config.toml. Fix it there; this page is read-only until then.";
/// The line above the list while `[keys]` has an error.
const KEYS_ERROR: &str =
    "[keys] has an error in config.toml. Fix it there; this page is read-only until then.";
/// The line above the list while both have errors.
const BOTH_ERROR: &str = "[keys] and [[profiles]] have errors in config.toml. Fix them there; this page is read-only until then.";
/// A locked row's hint.
const LOCKED_HINT: &str = "Not editable while [keys] or [[profiles]] has an error";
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
    for key in ["keys", "profiles"] {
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
