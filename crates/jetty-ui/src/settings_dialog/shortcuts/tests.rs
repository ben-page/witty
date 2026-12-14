//! The Shortcuts page's model: groups, the draft and its rebase, questions.

use std::path::Path;

use jetty_config::{Action, edit_text, parse_chord};

use super::*;
use crate::settings_dialog::draft::NoteRow;

fn c(s: &str) -> Chord {
    parse_chord(s).unwrap()
}

/// What `text` loads to; it must load clean.
fn loaded(text: &str) -> Settings {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    std::fs::write(&path, text).expect("write the fixture");
    let l = jetty_config::load(&path, &Settings::default());
    assert!(l.errors.is_empty(), "{text}\n{:?}", l.errors);
    l.settings
}

/// `[keys]` overriding `paste_raw` and `find`; the profiles `Shell` (no
/// shortcut) and `Notes` (`ctrl+shift+k`).
const FIXTURE: &str = r#"# My config.
[keys]
paste_raw = "ctrl+alt+v"
find = "ctrl+alt+f" # mine

[[profiles]]
name = "Shell"

[[profiles]]
name = "Notes"
shortcut = "ctrl+shift+k"
"#;

/// The fixture with `[keys]` lines `keys` and Notes' shortcut line `notes`
/// (none: no line), and the `[menus]` chord modifiers `menus`.
fn fixture_with(keys: &str, notes: Option<&str>, menus: &str) -> String {
    let notes = notes.map_or(String::new(), |s| format!("shortcut = {s:?}\n"));
    format!(
        "[menus]\nchord_modifiers = {menus}\n\n[keys]\n{keys}\n\n[[profiles]]\nname = \"Shell\"\n\n[[profiles]]\nname = \"Notes\"\n{notes}"
    )
}

#[test]
fn every_action_is_in_one_group() {
    let groups = action_groups();
    let titles: Vec<&str> = groups.iter().map(|g| g.title).collect();
    assert_eq!(
        titles,
        ["File", "Edit", "Pane", "Tab", "Workspace", "Help", "Other"]
    );
    for a in Action::ALL {
        let n = groups
            .iter()
            .flat_map(|g| &g.actions)
            .filter(|x| *x == a)
            .count();
        assert_eq!(n, 1, "{a:?} is in {n} groups");
    }
    assert_eq!(
        groups.iter().map(|g| g.actions.len()).sum::<usize>(),
        Action::ALL.len()
    );
    assert_eq!(
        groups[0].actions,
        [
            Action::NewWindow,
            Action::CommandPalette,
            Action::OpenSettings,
            Action::CloseWindow,
            Action::QuitAll
        ]
    );
    // The actions no menu places, in `Action::ALL` order; the tab style
    // ones moved here when the Tab menu dropped its Tab Style submenu.
    assert_eq!(
        groups[6].actions,
        [
            Action::FocusLeft,
            Action::FocusRight,
            Action::FocusUp,
            Action::FocusDown,
            Action::NextTab,
            Action::PrevTab,
            Action::ScrollPageUp,
            Action::ScrollPageDown,
            Action::ResizeLeft,
            Action::ResizeRight,
            Action::ResizeUp,
            Action::ResizeDown,
            Action::MenuMode,
            Action::GoToTab1,
            Action::GoToTab2,
            Action::GoToTab3,
            Action::GoToTab4,
            Action::GoToTab5,
            Action::GoToTab6,
            Action::GoToTab7,
            Action::GoToTab8,
            Action::GoToLastTab,
            Action::TabStyleWrap,
            Action::TabStyleScroll,
        ]
    );
}

#[test]
fn setting_the_file_s_chord_removes_the_edit() {
    let base = loaded(FIXTURE);
    let mut d = ShortcutDraft::default();
    assert_eq!(d.chord(&base, Action::Find), Some(c("ctrl+alt+f")));
    d.set(&base, Action::Find, Some(c("ctrl+alt+g")));
    assert!(d.is_changed(Action::Find) && d.is_dirty());
    assert_eq!(d.chord(&base, Action::Find), Some(c("ctrl+alt+g")));
    // The file's own chord, not the default: no edit.
    d.set(&base, Action::Find, Some(c("ctrl+alt+f")));
    assert!(!d.is_changed(Action::Find) && !d.is_dirty());
    assert_eq!(d.edits(&base), []);
    // The default differs from the file: an edit.
    d.set(&base, Action::Find, default_chord(Action::Find));
    assert!(d.is_changed(Action::Find));
    // Unbound is a chord like any other.
    d.set(&base, Action::Copy, None);
    assert!(d.is_changed(Action::Copy));
    assert_eq!(d.chord(&base, Action::Copy), None);
    d.set(&base, Action::Copy, default_chord(Action::Copy));
    assert!(!d.is_changed(Action::Copy));
}

#[test]
fn edits_follow_the_save_rule() {
    let base = loaded(FIXTURE);
    let mut d = ShortcutDraft::default();
    // Set out of order: the edits come in `Action::ALL` order.
    d.set(&base, Action::Find, default_chord(Action::Find));
    d.set(&base, Action::Paste, None);
    d.set(&base, Action::NewTab, Some(c("ctrl+alt+t")));
    let got: Vec<(&str, Option<SettingValue>, Option<String>)> = d
        .edits(&base)
        .into_iter()
        .map(|e| (e.key, e.value, e.profile))
        .collect();
    let s = |v: &str| Some(SettingValue::Str(v.to_owned()));
    assert_eq!(
        got,
        [
            ("keys.new_tab", s("ctrl+alt+t"), None),
            ("keys.paste", s("none"), None),
            // The file overrides it; its default removes the line.
            ("keys.find", None, None),
        ]
    );
}

#[test]
fn make_automatic_is_a_profile_edit() {
    let base = loaded(FIXTURE);
    let mut d = ShortcutDraft::default();
    // Shell has no shortcut of its own: nothing to remove.
    d.make_automatic(&base, 0);
    assert!(!d.is_dirty());
    d.make_automatic(&base, 1);
    assert!(d.is_dirty());
    assert_eq!(
        d.edits(&base),
        [SettingEdit::in_profile("Notes", "profiles.shortcut", None)]
    );
}

#[test]
fn apply_matches_what_the_file_loads() {
    let base = loaded(FIXTURE);
    let mut d = ShortcutDraft::default();
    d.set(&base, Action::NewTab, Some(c("ctrl+alt+t")));
    d.set(&base, Action::Paste, None);
    d.set(&base, Action::PasteRaw, None);
    d.set(&base, Action::Find, default_chord(Action::Find));
    d.set(&base, Action::Copy, Some(c("ctrl+shift+k")));
    d.make_automatic(&base, 1);
    let mut applied = base.clone();
    d.apply(&mut applied);
    let text = edit_text(Path::new("config.toml"), FIXTURE, &d.edits(&base)).expect("the edit");
    assert_eq!(applied, loaded(&text), "{text}");
    assert!(text.starts_with("# My config."), "{text}");
}

/// A draft over `base` with `edit` applied to its shortcuts.
fn draft(base: Settings, edit: impl FnOnce(&Settings, &mut ShortcutDraft)) -> Draft {
    let mut d = Draft::new(base);
    let b = d.base().clone();
    edit(&b, d.shortcuts_mut());
    d
}

#[test]
fn rebase_keeps_changed_rows_and_follows_the_rest() {
    let mut d = draft(loaded(FIXTURE), |b, s| {
        s.set(b, Action::NewTab, Some(c("ctrl+alt+t")));
        s.set(b, Action::SelectAll, Some(c("ctrl+alt+a")));
        s.make_automatic(b, 1);
    });
    // The file now rebinds copy and gives select_all the draft's chord.
    let new = loaded(&fixture_with(
        "copy = \"ctrl+alt+c\"\nselect_all = \"ctrl+alt+a\"",
        Some("ctrl+shift+k"),
        r#"["ctrl", "alt"]"#,
    ));
    d.rebase(new);
    let (sc, base) = (d.shortcuts(), d.base());
    assert_eq!(sc.chord(base, Action::NewTab), Some(c("ctrl+alt+t")));
    assert!(sc.is_changed(Action::NewTab));
    assert_eq!(sc.chord(base, Action::Copy), Some(c("ctrl+alt+c")));
    assert!(!sc.is_changed(Action::Copy));
    // The file holds the draft's chord: the edit goes, quietly.
    assert!(!sc.is_changed(Action::SelectAll));
    assert_eq!(d.note(NoteRow::Action(Action::SelectAll)), None);
    // The file left `find` to its default.
    assert_eq!(sc.chord(base, Action::Find), default_chord(Action::Find));
    assert_eq!(
        sc.edits(base),
        [
            key_edit(Action::NewTab, Some(&c("ctrl+alt+t"))),
            SettingEdit::in_profile("Notes", "profiles.shortcut", None)
        ]
    );
}

#[test]
fn rebase_keeps_a_swap() {
    // Paste took Copy's chord (Copy gave it up), then Copy took Paste's.
    let mut d = draft(loaded(FIXTURE), |b, s| {
        s.set(b, Action::Copy, None);
        s.set(b, Action::Paste, Some(c("ctrl+shift+c")));
        s.set(b, Action::Copy, Some(c("ctrl+shift+v")));
    });
    let new = loaded(&fixture_with(
        "find = \"ctrl+alt+g\"",
        None,
        r#"["ctrl", "alt"]"#,
    ));
    d.rebase(new);
    let (sc, base) = (d.shortcuts(), d.base());
    assert_eq!(sc.chord(base, Action::Copy), Some(c("ctrl+shift+v")));
    assert_eq!(sc.chord(base, Action::Paste), Some(c("ctrl+shift+c")));
    assert_eq!(d.note(NoteRow::Action(Action::Copy)), None);
    assert_eq!(d.note(NoteRow::Action(Action::Paste)), None);
}

#[test]
fn rebase_drops_an_edit_the_new_file_clashes_with() {
    let base = loaded(&fixture_with("", None, r#"["ctrl", "alt"]"#));
    let mut d = draft(base, |b, s| {
        s.set(b, Action::Find, Some(c("ctrl+shift+k")));
        s.set(b, Action::NewTab, Some(c("ctrl+alt+t")));
    });
    let new_text = fixture_with("", Some("ctrl+shift+k"), r#"["ctrl", "alt"]"#);
    let new = loaded(&new_text);
    d.rebase(new.clone());
    assert!(!d.shortcuts().is_changed(Action::Find));
    assert_eq!(
        d.shortcuts().chord(d.base(), Action::Find),
        default_chord(Action::Find)
    );
    assert_eq!(
        d.note(NoteRow::Action(Action::Find)),
        Some("config.toml now gives Ctrl+Shift+K to New Tab: Notes; your change was undone.")
    );
    // The other edit stays, and the candidate loads clean.
    assert!(d.shortcuts().is_changed(Action::NewTab));
    let text = edit_text(Path::new("config.toml"), &new_text, &d.edits()).expect("the edit");
    let _ = loaded(&text);
    // The note stays until the row's next edit.
    d.rebase(new.clone());
    assert!(d.note(NoteRow::Action(Action::Find)).is_some());
    d.shortcuts_mut()
        .set(&new, Action::Find, Some(c("ctrl+alt+g")));
    assert_eq!(d.note(NoteRow::Action(Action::Find)), None);
}

#[test]
fn rebase_drops_an_edit_whose_chord_a_dropped_edit_takes_back() {
    // Copy moved away from Ctrl+Shift+C and Paste took it; the file then
    // gives Copy's new chord to Notes, so Copy goes back to Ctrl+Shift+C and
    // Paste's edit has to go too.
    let base = loaded(&fixture_with("", None, r#"["ctrl", "alt"]"#));
    let mut d = draft(base, |b, s| {
        s.set(b, Action::Copy, Some(c("ctrl+alt+k")));
        s.set(b, Action::Paste, Some(c("ctrl+shift+c")));
    });
    d.rebase(loaded(&fixture_with(
        "",
        Some("ctrl+alt+k"),
        r#"["ctrl", "alt"]"#,
    )));
    assert!(!d.shortcuts().is_dirty());
    assert_eq!(
        d.note(NoteRow::Action(Action::Copy)),
        Some("config.toml now gives Ctrl+Alt+K to New Tab: Notes; your change was undone.")
    );
    assert_eq!(
        d.note(NoteRow::Action(Action::Paste)),
        Some("config.toml now gives Ctrl+Shift+C to Copy; your change was undone.")
    );
}

#[test]
fn rebase_drops_an_edit_the_new_file_makes_a_menu_chord() {
    let mut d = draft(loaded(&fixture_with("", None, r#"["ctrl"]"#)), |b, s| {
        s.set(b, Action::Find, Some(c("alt+f")));
    });
    d.rebase(loaded(&fixture_with("", None, r#"["ctrl", "alt"]"#)));
    assert!(!d.shortcuts().is_changed(Action::Find));
    assert_eq!(
        d.note(NoteRow::Action(Action::Find)),
        Some("config.toml now makes Alt+F a menu chord; your change was undone.")
    );
}

#[test]
fn rebase_drops_automatic_for_a_profile_gone_or_without_a_shortcut() {
    let two = "[[profiles]]\nname = \"Notes\"\nshortcut = \"ctrl+shift+k\"\n\n[[profiles]]\nname = \"Work\"\nshortcut = \"alt+shift+w\"\n";
    let mut d = draft(loaded(two), |b, s| {
        s.make_automatic(b, 0);
        s.make_automatic(b, 1);
    });
    assert_eq!(d.shortcuts().edits(d.base()).len(), 2);
    // Notes is gone; Work keeps its own shortcut, so its edit stays.
    d.rebase(loaded(
        "[[profiles]]\nname = \"Work\"\nshortcut = \"alt+shift+w\"\n",
    ));
    assert_eq!(
        d.shortcuts().edits(d.base()),
        [SettingEdit::in_profile("Work", "profiles.shortcut", None)]
    );
    // Work is Automatic in the file now: nothing left to do.
    d.rebase(loaded("[[profiles]]\nname = \"Work\"\n"));
    assert!(!d.is_dirty());
}

#[test]
fn rebase_drops_a_modifiers_edit_that_would_make_menu_chords() {
    // The draft ticks Alt; the file then binds find to Alt+F.
    let mut alt = loaded(&fixture_with("", None, r#"["ctrl", "alt"]"#)).menus;
    let mut sc = ShortcutDraft::default();
    let clean = loaded(&fixture_with("find = \"alt+shift+f\"", None, r#"["ctrl"]"#));
    assert!(sc.rebase(&clean, Some(&alt)), "no holder: the edit stays");
    let clash = loaded(&fixture_with("find = \"alt+f\"", None, r#"["ctrl"]"#));
    assert!(!sc.rebase(&clash, Some(&alt)), "Find holds Alt+F");
    // A profile's own shortcut holds one too.
    let clash = loaded(&fixture_with("", Some("alt+w"), r#"["ctrl"]"#));
    assert!(!sc.rebase(&clash, Some(&alt)), "Notes holds Alt+W");
    // A draft edit that moves Find off Alt+F keeps the modifiers edit.
    let clash = loaded(&fixture_with("find = \"alt+f\"", None, r#"["ctrl"]"#));
    sc.set(&clash, Action::Find, Some(c("alt+shift+f")));
    assert!(sc.rebase(&clash, Some(&alt)));
    assert!(sc.is_changed(Action::Find));
    alt.chord_modifiers.clear();
    assert!(sc.rebase(&clash, Some(&alt)), "no modifiers: no menu chord");
}

/// The menu chord modifiers `words` as the catalogue holds them.
fn modifiers(words: &[&str]) -> SettingValue {
    SettingValue::List(words.iter().map(|w| (*w).to_owned()).collect())
}

/// The menu chord modifiers' catalogue entry.
fn modifiers_entry() -> &'static jetty_config::Entry {
    jetty_config::entry(MENU_CHORD_MODIFIERS).expect("the Menu shortcut keys entry")
}

#[test]
fn a_reload_keeps_a_ticked_alt_unless_it_would_make_menu_chords() {
    let e = modifiers_entry();
    let both = modifiers(&["ctrl", "alt"]);
    let mut d = Draft::new(loaded(&fixture_with("", None, r#"["ctrl"]"#)));
    d.set(e, both.clone());
    // The file binds Find to Alt+Shift+F: no menu chord, the edit stays.
    d.rebase(loaded(&fixture_with(
        "find = \"alt+shift+f\"",
        None,
        r#"["ctrl"]"#,
    )));
    assert!(d.is_changed(e));
    assert_eq!(d.value(e), both);
    assert_eq!(d.note(NoteRow::Entry(MENU_CHORD_MODIFIERS)), None);
    // Now to Alt+F, which ticking Alt would make the File menu's chord.
    let clash = loaded(&fixture_with("find = \"alt+f\"", None, r#"["ctrl"]"#));
    d.rebase(clash.clone());
    assert!(!d.is_changed(e), "the edit is undone");
    assert_eq!(d.value(e), modifiers(&["ctrl"]));
    assert_eq!(
        d.note(NoteRow::Entry(MENU_CHORD_MODIFIERS)),
        Some(MENU_CHORDS_NOTE)
    );
    // What Save writes loads to the draft's candidate.
    let text = fixture_with("find = \"alt+f\"", None, r#"["ctrl"]"#);
    let written = edit_text(Path::new("config.toml"), &text, &d.edits()).expect("the edit");
    assert_eq!(loaded(&written), d.candidate(), "{written}");
    // The note clears on the row's next edit.
    d.set(e, modifiers(&[]));
    assert_eq!(d.note(NoteRow::Entry(MENU_CHORD_MODIFIERS)), None);
}

#[test]
fn a_file_in_another_order_gives_no_edit_on_an_untick_and_re_tick() {
    let e = modifiers_entry();
    let mut d = Draft::new(loaded(&fixture_with("", None, r#"["alt", "ctrl"]"#)));
    assert_eq!(d.value(e), modifiers(&["ctrl", "alt"]), "the set's order");
    d.set(e, modifiers(&["alt"]));
    assert!(d.is_dirty());
    // The control picks in the set's order.
    d.set(e, modifiers(&["ctrl", "alt"]));
    assert!(!d.is_dirty(), "{:?}", d.edits());
}

#[test]
fn clearing_menu_chords_frees_each_holder_in_one_change() {
    let text = fixture_with("find = \"alt+f\"", Some("alt+w"), r#"["ctrl"]"#);
    let mut d = Draft::new(loaded(&text));
    let both = modifiers(&["ctrl", "alt"]);
    assert!(menu_chord_question(&d, &both).is_some(), "Alt would clash");
    let before = d.revision();
    clear_menu_chords(&mut d, &both);
    assert_eq!(d.revision(), before + 1, "one change");
    assert_eq!(d.value(modifiers_entry()), both);
    let (sc, base) = (d.shortcuts(), d.base());
    assert_eq!(sc.chord(base, Action::Find), None);
    assert_eq!(
        sc.edits(base),
        [
            key_edit(Action::Find, None),
            SettingEdit::in_profile("Notes", "profiles.shortcut", None)
        ]
    );
    assert_eq!(
        menu_chord_question(&d, &both),
        None,
        "nothing left to clear"
    );
    // What Save writes loads clean.
    let written = edit_text(Path::new("config.toml"), &text, &d.edits()).expect("the edit");
    assert_eq!(loaded(&written), d.candidate(), "{written}");
    // With no holder, Clear only sets the modifiers.
    let mut d = Draft::new(loaded(&fixture_with("", None, r#"["ctrl"]"#)));
    clear_menu_chords(&mut d, &both);
    assert_eq!(d.value(modifiers_entry()), both);
    assert!(!d.shortcuts().is_dirty());
}

#[test]
fn question_texts() {
    let s = loaded(FIXTURE);
    let replace = |chord: &str, taken| ShortcutQuestion::Replace {
        owner: ShortcutOwner::Action(Action::Paste),
        chord: c(chord),
        taken,
    };
    assert_eq!(
        question_text(
            &replace("ctrl+shift+c", ShortcutOwner::Action(Action::Copy)),
            &s
        ),
        "Ctrl+Shift+C already does Copy. Use it here instead?"
    );
    assert_eq!(
        question_text(&replace("ctrl+shift+k", ShortcutOwner::Profile(1)), &s),
        "Ctrl+Shift+K already does New Tab: Notes. Use it here instead?"
    );
    let clear = |holders: Vec<(Chord, ShortcutOwner)>| ShortcutQuestion::ClearMenuChords {
        modifiers: SettingValue::List(vec!["ctrl".into(), "alt".into()]),
        holders,
    };
    let find = (c("alt+f"), ShortcutOwner::Action(Action::Find));
    let notes = (c("alt+w"), ShortcutOwner::Profile(1));
    assert_eq!(
        question_text(&clear(vec![find.clone()]), &s),
        "Alt+F is used by Find. Clear it?"
    );
    assert_eq!(
        question_text(&clear(vec![find, notes]), &s),
        "Alt+F, Alt+W are used by Find, New Tab: Notes. Clear them?"
    );
}

#[test]
fn the_clear_question_names_each_holder() {
    let s = loaded(&fixture_with(
        "find = \"alt+f\"",
        Some("alt+w"),
        r#"["ctrl"]"#,
    ));
    let both = loaded(&fixture_with("", None, r#"["ctrl", "alt"]"#)).menus;
    let wanted = SettingValue::List(vec!["ctrl".into(), "alt".into()]);
    assert_eq!(
        clear_question(&s, &both, &wanted),
        Some(ShortcutQuestion::ClearMenuChords {
            modifiers: wanted.clone(),
            holders: vec![
                (c("alt+f"), ShortcutOwner::Action(Action::Find)),
                (c("alt+w"), ShortcutOwner::Profile(1)),
            ],
        })
    );
    // Ticking Ctrl adds no holder: a Ctrl menu chord is a bare Ctrl+letter,
    // which no shortcut can be.
    assert_eq!(clear_question(&s, &s.menus, &wanted), None);
}

#[test]
fn chords_are_each_action_s_chord() {
    let base = loaded(FIXTURE);
    let mut d = ShortcutDraft::default();
    d.set(&base, Action::NewTab, Some(c("ctrl+alt+t")));
    d.set(&base, Action::Find, None);
    let all = d.chords(&base);
    assert_eq!(all.len(), Action::ALL.len());
    for (a, chord) in Action::ALL.iter().zip(&all) {
        assert_eq!(*chord, d.chord(&base, *a), "{a:?}");
    }
    assert_eq!(
        all[position(Action::NewTab).unwrap()],
        Some(c("ctrl+alt+t"))
    );
}

#[test]
fn the_filter_matches_a_name_or_keys_of_a_chord() {
    let t = c("ctrl+shift+t");
    let tab = c("ctrl+shift+tab");
    let page_up = c("ctrl+shift+pageup");
    let f12 = c("f12");
    let go_to = c("ctrl+alt+1");
    for (query, name, chord, shown) in [
        ("", "New Tab", Some(&t), true),
        ("  ", "New Tab", Some(&t), true),
        ("new", "New Tab", Some(&t), true),
        ("TAB", "New Tab", Some(&t), true),
        ("ctrl+shift+t", "New Tab", Some(&t), true),
        ("CTRL+SHIFT+T", "New Tab", Some(&t), true),
        ("ctrl+shift+t", "Previous Tab", Some(&tab), false),
        ("shift+tab", "Previous Tab", Some(&tab), true),
        ("trl", "Find", Some(&c("ctrl+shift+f")), false),
        ("split", "Copy", Some(&c("ctrl+shift+c")), false),
        // Typed partly: whole keys, then the start of one.
        ("c", "Previous Tab", Some(&tab), true),
        ("ctrl+sh", "Previous Tab", Some(&tab), true),
        ("ctrl+shift", "Previous Tab", Some(&tab), true),
        ("ctrl+shift+", "Previous Tab", Some(&tab), true),
        ("ctrl+shift+ta", "Previous Tab", Some(&tab), true),
        ("ctrl+shift+ta", "New Tab", Some(&t), false),
        ("ctr+shift", "Previous Tab", Some(&tab), false),
        ("ctrl+a", "Go to Tab 1", Some(&go_to), true),
        ("f1", "Scratch", Some(&f12), false),
        ("f12", "Scratch", Some(&f12), true),
        // Either spelling: the page's PgUp, the file's pageup.
        ("ctrl+shift+pgup", "Move", Some(&page_up), true),
        ("ctrl+shift+pageup", "Move", Some(&page_up), true),
        ("shift+page", "Move", Some(&page_up), true),
        ("ctrl+shift+pagedown", "Move", Some(&page_up), false),
        // No chord: what the row shows.
        ("none", "Paste Raw", None, true),
        ("NONE", "Notes", None, true),
        ("ctrl", "Paste Raw", None, false),
    ] {
        let text = if chord.is_some() {
            ""
        } else {
            "Automatic (none free)"
        };
        let shown_text = if name == "Paste Raw" { "None" } else { text };
        assert_eq!(
            filter_matches(query, name, chord, shown_text),
            shown,
            "{query:?} on {name} {chord:?}"
        );
    }
}
