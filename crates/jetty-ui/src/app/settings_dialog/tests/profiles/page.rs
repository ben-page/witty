//! A profile's page: its fields, their checks, the agent and split choices, and a Save that edits it in place.

use super::*;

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
