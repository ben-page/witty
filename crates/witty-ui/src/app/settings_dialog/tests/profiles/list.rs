//! The Profiles page's list: its rows in order, their buttons, the search's link and the built-ins.

use super::*;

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

fn claude_installed() -> witty_protocol::ServerMsg {
    use witty_protocol::{InstalledAgent, ServerMsg, WireName, WireText, WireVec};
    ServerMsg::Installed {
        agents: WireVec::cut(vec![InstalledAgent {
            id: WireText::cut("claude-code"),
            name: WireName::cut("Claude Code"),
            command: WireVec::cut(vec![WireText::cut("claude")]),
        }]),
        shells: WireVec::default(),
    }
}

#[test]
fn discovered_does_not_announce_additions_over_a_profiles_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let broken = "[[profiles]]\nname = ''\n";
    let (mut app, path) = saving_app(dir.path(), Some(broken));
    app.handle(claude_installed());
    settle(&app);
    app.reload_settings();
    assert!(has_error_in(app.settings.errors(), "profiles"));
    assert!(
        app.notice
            .as_ref()
            .unwrap()
            .0
            .starts_with("The settings file has")
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), broken);
    assert!(!dir.path().join("discovered-profiles.json").exists());
}

#[test]
fn built_ins_show_and_one_edit_writes_them_all() {
    let dir = tempfile::tempdir().expect("tempdir");
    let font = "[font]\nsize_px = 15.0\n";
    let (mut app, path) = saving_app(dir.path(), Some(font));
    app.handle(claude_installed());
    settle(&app);
    the_dialog(&mut app).category = Category::Profiles;
    let out = frame(&mut app);
    text(&out, "Shell");
    text(&out, "Claude Code here");
    assert!(app.notice.is_none(), "built-ins are silent");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), font);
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

#[test]
fn discovered_rescans_once_each_time_the_profiles_page_opens() {
    let scans = |app: &ClientApp| {
        app.take_sent()
            .iter()
            .filter(|m| matches!(m, ClientMsg::RescanInstalled))
            .count()
    };
    let mut app = ClientApp::for_test();
    open(&mut app);
    frame(&mut app);
    assert_eq!(scans(&app), 0);
    click_text(&mut app, "Profiles");
    frame(&mut app);
    assert_eq!(scans(&app), 1);
    click_text(&mut app, "Terminal");
    the_dialog(&mut app).query = "launch".into();
    frame(&mut app);
    assert_eq!(scans(&app), 0);
    click_text(&mut app, "Open the Profiles page");
    frame(&mut app);
    assert_eq!(scans(&app), 1);
}

#[test]
fn discovered_profiles_reach_the_file_and_the_open_dialog_with_one_notice() {
    use witty_protocol::{
        InstalledAgent, InstalledShell, ServerMsg, WireName, WirePath, WireText, WireVec,
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), Some("[[profiles]]\nname = 'Shell'\n"));
    click_text(&mut app, "Profiles");
    let installed = ServerMsg::Installed {
        agents: WireVec::cut(vec![InstalledAgent {
            id: WireText::cut("codex"),
            name: WireName::cut("Codex"),
            command: WireVec::cut(vec![
                WireText::cut("codex"),
                WireText::cut("--no-alt-screen"),
            ]),
        }]),
        shells: WireVec::cut(vec![InstalledShell {
            name: WireName::cut("zsh"),
            display: WireName::cut("Zsh"),
            path: WirePath::new("/usr/bin/zsh").expect("short path"),
        }]),
    };
    app.handle(installed.clone());
    settle(&app);
    frame(&mut app);
    assert_eq!(names(&mut app), ["Shell", "Codex here", "Zsh"]);
    let profiles = read_back(&path).profiles;
    assert_eq!(profiles, app.settings.get().profiles);
    assert_eq!(profiles[1].agent.as_deref(), Some("codex"));
    assert_eq!(
        profiles[1].command.as_ref().unwrap(),
        &["codex", "--no-alt-screen"]
    );
    assert_eq!(profiles[2].command.as_ref().unwrap(), &["/usr/bin/zsh"]);
    assert_eq!(
        app.notice.take().unwrap().0,
        "Added profiles: Codex here, Zsh"
    );
    app.handle(installed);
    settle(&app);
    frame(&mut app);
    assert!(app.notice.is_none(), "a repeat scan adds nothing");
}
