use std::path::Path;

use super::test_support::{
    done, edit, font_size, loaded, panel_open, panel_width, refused, scroll, tab_position,
    tray_enabled,
};
use super::*;
use crate::schema::keys::{
    Action, bindings, key_edit, parse_chord, save_rule_cases, set_action_chord,
};
use crate::schema::settings::{PanelSide, TabPosition, TabStyle};
use crate::schema::{Profile, ProfileWrite};

/// `edit` applied to `text`; the edit must be accepted.
fn changed(text: &str, edit: &SettingEdit) -> String {
    done(text, std::slice::from_ref(edit))
}

/// The text of the first error `text` has.
fn first_error(text: &str) -> String {
    let l = parse(Path::new("config.toml"), text, &Settings::default());
    l.errors[0].to_string()
}

#[test]
fn an_edit_is_accepted_beside_an_error_elsewhere() {
    let text =
        "# mine\n[keys]\n# keep me\nnew_tab = \"ctrl+\"  # broken\n\n[font]\nsize_px = 14.0 # px\n";
    let out = done(
        text,
        &[edit("font.size_px", Some(SettingValue::Float(16.0)))],
    );
    assert_eq!(
        out,
        "# mine\n[keys]\n# keep me\nnew_tab = \"ctrl+\"  # broken\n\n[font]\nsize_px = 16.0 # px\n"
    );
    // A key the file does not have yet, in a new table, below the bad one.
    let out = done(
        text,
        &[edit("tabs.style", Some(SettingValue::Str("scroll".into())))],
    );
    assert!(
        out.starts_with("# mine\n[keys]\n# keep me\nnew_tab = \"ctrl+\"  # broken\n\n[font]"),
        "{out}"
    );
    // A top-level key beside a bad table.
    let out = done(
        text,
        &[edit("scrollback_lines", Some(SettingValue::Int(500)))],
    );
    assert!(out.contains("new_tab = \"ctrl+\"  # broken\n"), "{out}");
    assert!(out.contains("scrollback_lines = 500"), "{out}");
}

#[test]
fn an_edit_that_repairs_its_own_table_is_accepted() {
    let text = "[font]\nsize_px = 999 # too big\nfamily = \"Fira Code\"\n";
    // A set of the bad key.
    let out = done(
        text,
        &[edit("font.size_px", Some(SettingValue::Float(16.0)))],
    );
    assert_eq!(
        out,
        "[font]\nsize_px = 16.0 # too big\nfamily = \"Fira Code\"\n"
    );
    loaded(&out);
    // A remove of the bad key.
    let out = done(text, &[edit("font.size_px", None)]);
    assert_eq!(out, "[font]\nfamily = \"Fira Code\"\n");
    loaded(&out);
}

#[test]
fn an_edit_into_a_still_broken_table_is_refused() {
    // A second bad key: the edit repairs one, the table stays broken, and
    // the error has its place in the new text.
    let text = "[font]\nsize_px = 999\nligatures = 3\n";
    let err = refused(
        text,
        &[edit("font.size_px", Some(SettingValue::Float(16.0)))],
    );
    assert_eq!(err.key(), Some("font"), "{err:?}");
    assert_eq!(
        err.to_string(),
        first_error("[font]\nsize_px = 16.0\nligatures = 3\n")
    );
    assert!(err.to_string().starts_with("config.toml:3:"), "{err}");
    // A remove of the bad key leaves the other.
    let err = refused(text, &[edit("font.size_px", None)]);
    assert_eq!(err.key(), Some("font"), "{err:?}");
    assert!(err.to_string().starts_with("config.toml:2:"), "{err}");
    // An edit that makes a good table bad, beside a bad one.
    let text = "[keys]\nnew_tab = \"ctrl+\"\n[font]\nsize_px = 14.0\n";
    let err = refused(
        text,
        &[edit("font.size_px", Some(SettingValue::Float(999.0)))],
    );
    assert_eq!(err.key(), Some("font"), "{err:?}");
    assert!(err.to_string().contains("font.size_px"), "{err}");
}

#[test]
fn an_edit_that_breaks_another_key_is_refused() {
    // A profile's shortcut on Ctrl+Shift+K, which no action ships on.
    let logs = "[[profiles]]\nname = \"Logs\"\nshortcut = \"ctrl+shift+k\"\n";
    let take_k = || {
        edit(
            "keys.new_tab",
            Some(SettingValue::Str("ctrl+shift+k".into())),
        )
    };
    // `[keys]` takes the profile's chord: the edit's own key is fine, the
    // clash lands on `profiles`, which had no error.
    let text = format!("[keys]\nnew_tab = \"ctrl+shift+t\"\n\n{logs}");
    loaded(&text);
    let err = refused(&text, &[take_k()]);
    assert_eq!(err.key(), Some("profiles"), "{err:?}");
    assert!(err.to_string().contains("clashes"), "{err}");
    // The clash drops the file's profiles, so the profile `default_profile`
    // names is gone too: the first broken key in file order is returned.
    let text =
        format!("default_profile = \"Logs\"\n\n[keys]\nnew_tab = \"ctrl+shift+t\"\n\n{logs}");
    loaded(&text);
    let err = refused(&text, &[take_k()]);
    assert_eq!(err.key(), Some("default_profile"), "{err:?}");
    assert!(err.to_string().starts_with("config.toml:1:"), "{err}");
    // `profiles` already had an error (two profiles of one name): the
    // edit is accepted, as an edit beside an error elsewhere is.
    let text = format!("[keys]\nnew_tab = \"ctrl+shift+t\"\n\n{logs}{logs}");
    let before = parse(Path::new("config.toml"), &text, &Settings::default());
    assert!(
        before.errors.iter().all(|e| e.key() == Some("profiles")) && !before.errors.is_empty(),
        "{:?}",
        before.errors
    );
    let out = done(&text, &[take_k()]);
    assert!(out.contains("new_tab = \"ctrl+shift+k\""), "{out}");
    // An edit that repairs the pair: `[keys]` gives the chord back.
    let text = format!("[keys]\nnew_tab = \"ctrl+shift+k\"\n\n{logs}");
    let before = parse(Path::new("config.toml"), &text, &Settings::default());
    assert_eq!(
        before.errors[0].key(),
        Some("profiles"),
        "{:?}",
        before.errors
    );
    let out = done(
        &text,
        &[edit(
            "keys.new_tab",
            Some(SettingValue::Str("ctrl+shift+t".into())),
        )],
    );
    loaded(&out);
}

#[test]
fn the_first_error_in_file_order_is_the_one_returned() {
    // Both touched keys fail afterwards; the batch lists the later one
    // first, so the order is the file's, not the batch's.
    let text = "scrollback_lines = 10\n[font]\nsize_px = 14.0\n";
    let err = refused(
        text,
        &[
            edit("font.size_px", Some(SettingValue::Float(999.0))),
            edit("scrollback_lines", Some(SettingValue::Int(2_000_000))),
        ],
    );
    assert_eq!(err.key(), Some("scrollback_lines"), "{err:?}");
    assert!(err.to_string().starts_with("config.toml:1:"), "{err}");
}

#[test]
fn an_edit_into_a_table_with_an_unknown_key_is_refused() {
    let err = refused(
        "[font]\nbogus = 1\n",
        &[edit("font.family", Some(SettingValue::Str("X".into())))],
    );
    assert_eq!(err.key(), Some("font"), "{err:?}");
    assert!(err.to_string().contains("bogus"), "{err}");
}

#[test]
fn a_top_level_edit_checks_its_own_key_only() {
    let text = "scrollback_lines = 500\nemoji_font = 3\n";
    let err = refused(text, &[edit("emoji_font", Some(SettingValue::Int(4)))]);
    assert_eq!(err.key(), Some("emoji_font"), "{err:?}");
    let out = done(
        text,
        &[edit("scrollback_lines", Some(SettingValue::Int(600)))],
    );
    assert_eq!(out, "scrollback_lines = 600\nemoji_font = 3\n");
}

#[test]
fn an_edit_is_refused_when_the_text_is_not_toml() {
    let text = "[font\nsize_px = \n";
    let err = refused(text, &[scroll()]);
    assert!(matches!(err, ConfigError::Parse { .. }), "{err:?}");
    assert_eq!(err.key(), None);
}

#[test]
fn an_edit_that_cannot_be_applied_is_refused_beside_an_error() {
    let text = "[keys]\nnew_tab = \"ctrl+\"\n[font]\nsize_px = 14.0\n";
    let err = refused(text, &[edit("a.b.c", None)]);
    assert!(matches!(err, ConfigError::Edit { .. }), "{err:?}");
}

#[test]
fn a_batch_refused_in_one_edit_gives_nothing() {
    let text = "[font]\nsize_px = 14.0\n";
    let err = refused(
        text,
        &[
            edit("font.size_px", Some(SettingValue::Float(16.0))),
            edit("default_profile", Some(SettingValue::Str("nope".into()))),
        ],
    );
    assert_eq!(err.key(), Some("default_profile"), "{err:?}");
}

#[test]
fn write_preserves_comments_and_layout() {
    let orig = "# my config\n\n[font]\nfamily = \"Fira Code\"  # the good one\n\n[colors]\nscheme = \"gruvbox-dark\"\n";
    let want = "# my config\n\n[font]\nfamily = \"Fira Code\"  # the good one\nsize_px = 16.0\n\n[colors]\nscheme = \"gruvbox-dark\"\n";
    assert_eq!(changed(orig, &font_size(16.0)), want);
}

#[test]
fn write_keeps_the_trailing_comment_of_a_replaced_value() {
    assert_eq!(
        changed("[font]\nsize_px = 14.0  # mine\n", &font_size(16.0)),
        "[font]\nsize_px = 16.0  # mine\n"
    );
}

#[test]
fn write_creates_a_missing_table_as_a_header() {
    assert_eq!(
        changed("scrollback_lines = 500\n", &font_size(16.0)),
        "scrollback_lines = 500\n\n[font]\nsize_px = 16.0\n"
    );
}

#[test]
fn write_updates_inline_and_dotted_forms() {
    assert_eq!(
        changed("tabs = { style = \"wrap\" }\n", &scroll()),
        "tabs = { style = \"scroll\" }\n"
    );
    assert_eq!(
        changed("tabs.style = \"wrap\"\n", &scroll()),
        "tabs.style = \"scroll\"\n"
    );
}

#[test]
fn a_key_added_to_an_inline_table_keeps_its_spacing() {
    let pos = tab_position("bottom");
    assert_eq!(
        changed("tabs = { style = \"wrap\" }\n", &pos),
        "tabs = { style = \"wrap\", position = \"bottom\" }\n"
    );
    assert_eq!(
        changed(
            "font = { size_px = 15.0 }\n",
            &edit("font.fallbacks", Some(list(&["A"])))
        ),
        "font = { size_px = 15.0, fallbacks = [\"A\"] }\n"
    );
    assert_eq!(
        changed("tabs = {}\n", &pos),
        "tabs = { position = \"bottom\" }\n"
    );
    assert_eq!(
        changed(
            "tabs = { style = \"wrap\", position = \"bottom\" }\n",
            &edit("tabs.position", None)
        ),
        "tabs = { style = \"wrap\" }\n"
    );
}

#[test]
fn write_setting_sets_activity_panel_width() {
    let out = changed("[activity_panel]\nside = \"left\"\n", &panel_width(420.5));
    let s = loaded(&out);
    assert!((s.activity_panel.width_px - 420.5).abs() < f32::EPSILON);
    assert_eq!(s.activity_panel.side, PanelSide::Left);
}

#[test]
fn write_setting_sets_whether_the_panel_opens_for_agents() {
    let out = changed("[activity_panel]\nside = \"left\"\n", &panel_open(true));
    let s = loaded(&out);
    assert!(s.activity_panel.open_for_agents);
    assert_eq!(s.activity_panel.side, PanelSide::Left);
    let e = panel_open(false);
    assert_eq!(
        (e.key, e.value),
        (
            "activity_panel.open_for_agents",
            Some(SettingValue::Bool(false))
        )
    );
}

#[test]
fn activity_panel_width_out_of_range_is_refused() {
    let err = refused("[activity_panel]\nside = \"left\"\n", &[panel_width(100.0)]);
    assert!(matches!(err, ConfigError::Invalid { .. }), "{err:?}");
}

#[test]
fn write_setting_sets_tab_position() {
    let s = loaded(&changed(
        "[tabs]\nstyle = \"scroll\"\n",
        &tab_position("bottom"),
    ));
    assert_eq!(s.tabs.position, TabPosition::Bottom);
    assert_eq!(s.tabs.style, TabStyle::Scroll);
}

#[test]
fn written_file_loads_back() {
    let out = changed("", &scroll());
    let out = changed(&out, &font_size(18.5));
    let s = loaded(&out);
    assert_eq!(s.tabs.style, TabStyle::Scroll);
    assert!((s.font.size_px - 18.5).abs() < f32::EPSILON);
}

#[test]
fn write_tray_enabled_keeps_the_rest_of_the_file() {
    assert_eq!(
        changed(
            "# mine\n[tray]\nenabled = true  # on\n\n[font]\nsize_px = 15.0\n",
            &tray_enabled(false)
        ),
        "# mine\n[tray]\nenabled = false  # on\n\n[font]\nsize_px = 15.0\n"
    );
    let out = changed("# c\nscrollback_lines = 500\n", &tray_enabled(false));
    assert_eq!(
        out,
        "# c\nscrollback_lines = 500\n\n[tray]\nenabled = false\n"
    );
    assert!(!loaded(&out).tray.enabled);
}

#[test]
fn a_batch_applies_every_edit_in_one_write() {
    let out = done(
        COMMENTED,
        &[
            edit("font.size_px", Some(SettingValue::Float(16.0))),
            edit("tabs.style", Some(SettingValue::Str("scroll".into()))),
            edit("scrollback_lines", Some(SettingValue::Int(20000))),
        ],
    );
    assert_eq!(
        out,
        "# mine\nscrollback_lines = 20000 # lines\n\n[font]\nfamily = \"Fira Code\" # good\nsize_px = 16.0\n\n[tabs]\nstyle = \"scroll\"\n"
    );
}

#[test]
fn a_top_level_key_lands_before_the_first_table() {
    let out = done(
        "[font]\nsize_px = 14.0\n",
        &[edit(
            "emoji_font",
            Some(SettingValue::Str("Twemoji".into())),
        )],
    );
    let key = out.find("emoji_font").unwrap();
    assert!(key < out.find("[font]").unwrap(), "{out}");
    assert_eq!(loaded(&out).emoji_font, "Twemoji");
}

#[test]
fn removing_a_key_keeps_the_rest() {
    let out = done(COMMENTED, &[edit("font.family", None)]);
    assert_eq!(out, "# mine\nscrollback_lines = 5000 # lines\n\n[font]\n");
    loaded(&out);
}

#[test]
fn removing_a_missing_key_changes_nothing() {
    let out = done(
        COMMENTED,
        &[
            edit("font.size_px", None),
            edit("nothing.here", None),
            edit("emoji_font", None),
        ],
    );
    assert_eq!(out, COMMENTED);
}

#[test]
fn removing_from_an_inline_table_keeps_it_inline() {
    assert_eq!(
        done(
            "font = { family = \"X\", size_px = 15.0 }\n",
            &[edit("font.family", None)]
        ),
        "font = { size_px = 15.0 }\n"
    );
}

#[test]
fn floats_are_written_in_shortest_form() {
    let out = done(
        "",
        &[
            edit("font.size_px", Some(SettingValue::Float(14.1))),
            edit("window.opacity", Some(SettingValue::Float(0.85))),
        ],
    );
    assert!(out.contains("size_px = 14.1\n"), "{out}");
    assert!(out.contains("opacity = 0.85\n"), "{out}");
}

#[test]
fn a_bad_key_is_an_error_not_a_panic() {
    for key in ["", "a.b.c", ".x", "x."] {
        let err = refused(COMMENTED, &[edit(key, None)]);
        assert!(matches!(err, ConfigError::Edit { .. }), "{err:?}");
    }
}

#[test]
fn a_root_key_that_is_a_table_is_not_removed_or_replaced() {
    for value in [None, Some(SettingValue::Str("x".into()))] {
        let err = refused(COMMENTED, &[edit("font", value)]);
        assert!(matches!(err, ConfigError::Edit { .. }), "{err:?}");
    }
}

#[test]
fn a_root_table_or_array_of_tables_is_not_removed_or_replaced() {
    // `profiles` takes one value, the whole list (`SettingValue::Profiles`);
    // a table takes none.
    let b = Profile {
        name: "b".into(),
        ..Profile::default()
    };
    let profiles = SettingValue::Profiles(vec![ProfileWrite::new(None, b.clone())]);
    for (key, text) in [
        ("font", "font = { size_px = 15.0 }\n"),
        ("profiles", "profiles = [{ name = \"a\" }]\n"),
        ("profiles", "[[profiles]]\nname = \"a\"\n"),
    ] {
        let list_of_profiles = (key != "profiles").then(|| profiles.clone());
        for value in [
            None,
            Some(SettingValue::Str("x".into())),
            Some(SettingValue::List(vec!["x".into()])),
            list_of_profiles,
        ] {
            let err = refused(text, &[edit(key, value.clone())]);
            assert!(
                matches!(err, ConfigError::Edit { .. }),
                "{key} {value:?}: {err:?}"
            );
        }
        if key == "profiles" {
            let out = done(text, &[edit(key, Some(profiles.clone()))]);
            assert_eq!(loaded(&out).profiles, std::slice::from_ref(&b), "{out}");
        }
    }
}

fn list(items: &[&str]) -> SettingValue {
    SettingValue::List(items.iter().map(|s| (*s).to_owned()).collect())
}

#[test]
fn a_list_is_written_as_an_array() {
    let out = changed(
        "",
        &edit(
            "font.fallbacks",
            Some(list(&["Noto Sans CJK JP", "Symbols Nerd Font Mono"])),
        ),
    );
    assert_eq!(
        out,
        "[font]\nfallbacks = [\"Noto Sans CJK JP\", \"Symbols Nerd Font Mono\"]\n"
    );
    assert_eq!(
        loaded(&out).font.fallbacks,
        ["Noto Sans CJK JP", "Symbols Nerd Font Mono"]
    );
}

#[test]
fn special_characters_in_a_list_round_trip() {
    // Written through `to_toml` directly: `edit_text` refuses the empty
    // name, as the loader does.
    let items = ["a\"b", r"c\d", "日本", ""];
    let mut doc = DocumentMut::new();
    doc["fallbacks"] = Item::Value(list(&items).to_toml());
    let out = doc.to_string();
    let doc: DocumentMut = out.parse().unwrap();
    let back: Vec<&str> = doc["fallbacks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(back, items);
}

#[test]
fn a_root_string_array_is_one_setting() {
    let text = "shell = [\"zsh\"] # mine\n\n[font]\nsize_px = 15.0\n";
    assert_eq!(
        changed(text, &edit("shell", Some(list(&["fish", "-l"])))),
        "shell = [\"fish\", \"-l\"] # mine\n\n[font]\nsize_px = 15.0\n"
    );
    let out = changed(text, &edit("shell", None));
    assert!(!out.contains("shell"), "{out}");
    assert!(out.ends_with("[font]\nsize_px = 15.0\n"), "{out}");
    assert_eq!(
        changed("shell = []\n", &edit("shell", Some(list(&["fish"])))),
        "shell = [\"fish\"]\n"
    );
}

#[test]
fn a_root_array_with_a_non_string_item_can_be_repaired() {
    // `shell = ["zsh", 1]` is a loader error; the dialog must be able to
    // replace or remove it.
    let text = "shell = [\"zsh\", 1]\n";
    assert_eq!(
        changed(text, &edit("shell", Some(list(&["fish"])))),
        "shell = [\"fish\"]\n"
    );
    assert_eq!(changed(text, &edit("shell", None)), "");
}

#[test]
fn a_list_edits_inline_and_dotted_forms() {
    let e = edit("font.fallbacks", Some(list(&["B"])));
    assert_eq!(
        changed("font = { size_px = 15.0, fallbacks = [\"A\"] }\n", &e),
        "font = { size_px = 15.0, fallbacks = [\"B\"] }\n"
    );
    assert_eq!(
        changed("font.size_px = 15.0\nfont.fallbacks = [\"A\"]\n", &e),
        "font.size_px = 15.0\nfont.fallbacks = [\"B\"]\n"
    );
}

#[test]
fn a_multi_line_list_is_replaced_whole() {
    let text = "[font]\nfallbacks = [\n  \"A\", # first\n  \"B\",\n] # mine\n";
    assert_eq!(
        changed(text, &edit("font.fallbacks", Some(list(&["B", "A"])))),
        "[font]\nfallbacks = [\"B\", \"A\"] # mine\n"
    );
}

#[test]
fn an_empty_emoji_font_is_accepted() {
    // What the dialog writes when the field is cleared: it removes the key.
    let cleared = crate::entry("emoji_font")
        .unwrap()
        .edit(&SettingValue::Str(String::new()));
    assert_eq!(cleared.value, None);
    // An edit to "" is accepted, and the file it makes loads with no error.
    let out = done(
        "emoji_font = \"Twemoji\"\n",
        &[edit("emoji_font", Some(SettingValue::Str(String::new())))],
    );
    assert_eq!(out, "emoji_font = \"\"\n");
    assert_eq!(
        loaded(&out).emoji_font,
        crate::schema::settings::DEFAULT_EMOJI_FONT
    );
}

#[test]
fn key_edits_load_as_set_action_chord_says() {
    for (action, chord, _) in save_rule_cases() {
        let out = done("", &[key_edit(action, chord.as_ref())]);
        let mut want = Settings::default();
        set_action_chord(&mut want.keys, action, chord.as_ref());
        assert_eq!(loaded(&out), want, "{}: {out}", action.name());
    }
}

#[test]
fn a_keys_edit_keeps_the_table_s_comments() {
    let text = "[keys]\n# mine\nfind = \"ctrl+shift+k\" # k\n";
    let out = done(text, &[key_edit(Action::Copy, None)]);
    assert_eq!(
        out,
        "[keys]\n# mine\nfind = \"ctrl+shift+k\" # k\ncopy = \"none\"\n"
    );
    loaded(&out);
}

#[test]
fn a_keys_edit_into_inline_or_dotted_keys() {
    for (text, want) in [
        (
            "keys = { find = \"f5\" }\n",
            "keys = { find = \"f5\", copy = \"none\" }\n",
        ),
        (
            "keys.find = \"f5\"\n",
            "keys.find = \"f5\"\nkeys.copy = \"none\"\n",
        ),
    ] {
        let out = done(text, &[key_edit(Action::Copy, None)]);
        assert_eq!(out, want);
        let b = bindings(&loaded(&out).keys).unwrap();
        let chord = |action| b.iter().find(|(_, a)| *a == action).map(|(c, _)| c);
        assert_eq!(chord(Action::Find), Some(&parse_chord("f5").unwrap()));
        assert_eq!(chord(Action::Copy), None, "{out}");
    }
}

/// Two hand-written profiles, each with a shortcut and comments.
const TWO_PROFILES: &str = "# profiles\n[[profiles]]\nname = \"Logs\" # logs\nshortcut = \"ctrl+shift+j\" # mine\n\n# notes\n[[profiles]]\nname = \"Notes\"\nshortcut = \"ctrl+shift+k\" # also mine\nicon = \"N\" # n\n";

fn notes_shortcut(value: Option<SettingValue>) -> SettingEdit {
    SettingEdit::in_profile("Notes", "profiles.shortcut", value)
}

fn str_value(s: &str) -> SettingValue {
    SettingValue::Str(s.into())
}

#[test]
fn a_profile_edit_changes_only_that_profile() {
    loaded(TWO_PROFILES);
    let out = done(TWO_PROFILES, &[notes_shortcut(None)]);
    assert_eq!(
        out,
        TWO_PROFILES.replace("shortcut = \"ctrl+shift+k\" # also mine\n", "")
    );
    loaded(&out);
    let out = done(TWO_PROFILES, &[notes_shortcut(Some(str_value("alt+f2")))]);
    assert_eq!(
        out,
        TWO_PROFILES.replace("\"ctrl+shift+k\" # also", "\"alt+f2\" # also")
    );
    loaded(&out);
    // A profile with no shortcut takes one at its table's end.
    let text = "[[profiles]]\nname = \"Logs\"\n\n[[profiles]]\nname = \"Notes\" # n\n";
    assert_eq!(
        done(text, &[notes_shortcut(Some(str_value("alt+f2")))]),
        "[[profiles]]\nname = \"Logs\"\n\n[[profiles]]\nname = \"Notes\" # n\nshortcut = \"alt+f2\"\n"
    );
    // The inline form, `profiles = [{ … }]`.
    let text = "profiles = [{ name = \"Logs\" }, { name = \"Notes\", shortcut = \"ctrl+shift+k\" }] # mine\n";
    assert_eq!(
        done(text, &[notes_shortcut(None)]),
        "profiles = [{ name = \"Logs\" }, { name = \"Notes\" }] # mine\n"
    );
    assert_eq!(
        done(
            text,
            &[SettingEdit::in_profile(
                "Logs",
                "profiles.shortcut",
                Some(str_value("alt+f2"))
            )]
        ),
        "profiles = [{ name = \"Logs\", shortcut = \"alt+f2\" }, { name = \"Notes\", shortcut = \"ctrl+shift+k\" }] # mine\n"
    );
}

#[test]
fn a_shortcut_added_to_a_middle_profile_stays_in_its_table() {
    // The blank line and `# notes` belong to the next table's header.
    let text = "[[profiles]]\nname = \"Logs\" # logs\n\n# notes\n[[profiles]]\nname = \"Notes\"\n";
    let out = done(
        text,
        &[SettingEdit::in_profile(
            "Logs",
            "profiles.shortcut",
            Some(str_value("alt+f2")),
        )],
    );
    assert_eq!(
        out,
        "[[profiles]]\nname = \"Logs\" # logs\nshortcut = \"alt+f2\"\n\n# notes\n[[profiles]]\nname = \"Notes\"\n"
    );
    let profiles = loaded(&out).profiles;
    assert_eq!(profiles[0].shortcut.as_deref(), Some("alt+f2"));
    assert_eq!(profiles[1].shortcut, None);
}

#[test]
fn a_profile_edit_for_a_missing_profile_is_refused() {
    for text in [TWO_PROFILES, COMMENTED, ""] {
        for value in [None, Some(str_value("alt+f2"))] {
            let err = refused(
                text,
                &[SettingEdit::in_profile("Nope", "profiles.shortcut", value)],
            );
            assert!(matches!(err, ConfigError::Edit { .. }), "{err:?}");
            assert!(err.to_string().contains("\"Nope\""), "{err}");
        }
    }
}

#[test]
fn a_profile_edit_outside_profiles_is_refused() {
    for key in ["font.size_px", "profiles", "profiles.a.b", "shortcut"] {
        let err = refused(TWO_PROFILES, &[SettingEdit::in_profile("Notes", key, None)]);
        assert!(matches!(err, ConfigError::Edit { .. }), "{key}: {err:?}");
    }
}

#[test]
fn freeing_a_profile_s_chord_and_taking_it_is_one_save() {
    let k = parse_chord("ctrl+shift+k").unwrap();
    let take = key_edit(Action::Find, Some(&k));
    let out = done(TWO_PROFILES, &[take.clone(), notes_shortcut(None)]);
    let b = bindings(&loaded(&out).keys).unwrap();
    assert!(b.contains(&(k, Action::Find)), "{out}");
    // Taking it alone breaks `[[profiles]]`, which had no error.
    let err = refused(TWO_PROFILES, &[take]);
    assert_eq!(err.key(), Some("profiles"), "{err:?}");
}
