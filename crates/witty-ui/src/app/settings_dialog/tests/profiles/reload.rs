//! The Profiles page's read-only state while a table has an error, and a reload under the list or an open page.

use super::*;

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
            [(want, witty_protocol::LaunchPlace::NewTab)],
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
    let loaded = witty_config::load(&path, &last);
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

/// Reloads `base()` with an error in `[keys]`, which locks the profile table.
fn reload_locked(app: &mut ClientApp) {
    app.feed_settings().send(FileRead::Reload(Loaded::new(
        base(),
        vec![load_error(3, "keys", "keys is broken")],
    )));
    app.reload_settings();
}

#[test]
fn a_locked_reload_keeps_the_open_profile_s_page() {
    let mut app = page_app(base(), "Notes");
    let d = the_dialog(&mut app);
    let notes = d.profile_page.expect("Notes's page");
    d.draft.add_profile();
    reload_locked(&mut app);
    let d = the_dialog(&mut app);
    assert_ne!(d.profile_page, Some(notes), "the rows have new ids");
    let page = d.profile_page.expect("the page stays open");
    assert_eq!(
        d.draft.profiles().was(page).map(|p| p.name.as_str()),
        Some("Notes")
    );
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, BACK), "Notes's page");
    assert!(in_pane(&app, &out, KEYS_ERROR), "read-only");
    text(&out, "Notes");
    // The page's name is the file's: a rename made before the reload is gone.
    let mut app = page_app(base(), "Notes");
    let d = the_dialog(&mut app);
    let id = d.profile_page.expect("Notes's page");
    let mut renamed = d.draft.profiles().list()[1].clone();
    renamed.name = "Work".into();
    assert!(d.draft.set_profile(id, renamed));
    reload_locked(&mut app);
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, BACK), "still a page");
    text(&out, "Notes");
    assert_eq!(names(&mut app), ["Shell", "Notes", "Box"]);
    // A page of a profile added in the dialog has no file name: the list.
    let mut app = profiles_app(base());
    let d = the_dialog(&mut app);
    d.profile_page = Some(d.draft.add_profile());
    reload_locked(&mut app);
    assert_eq!(the_dialog(&mut app).profile_page, None);
    let out = frame(&mut app);
    assert!(in_pane(&app, &out, KEYS_ERROR), "the list's line");
    assert!(!in_pane(&app, &out, BACK), "not a page");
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
