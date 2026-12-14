//! The Shortcuts page: every action under its menu with its chord, the
//! profiles' shortcuts read-only, the filter, the read-only state while
//! `[keys]` or `[[profiles]]` has an error, and the search's link to the
//! page.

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
    for line in [KEYS_ERROR, PROFILES_ERROR, BOTH_ERROR] {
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
