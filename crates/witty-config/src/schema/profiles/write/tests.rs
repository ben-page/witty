use toml_edit::DocumentMut;

use super::*;
use crate::ConfigError;
use crate::schema::test_support::{done, edit, loaded, refused};
use crate::schema::{
    Profile, ProfileCwd, ProfileSplit, SettingEdit, SettingValue, default_profiles,
};

/// Two hand-written profiles with comments: `Shell`, then `Notes` with a
/// command, a shortcut and a `[profiles.env]` sub-table; then `[font]`.
const TWO: &str = "# profiles\n[[profiles]]\nname = \"Shell\" # shell\n\n[[profiles]]\nname = \"Notes\"\ncommand = [\"notes\"]\nshortcut = \"ctrl+shift+k\" # k\n\n[profiles.env]\nA = \"1\" # a\n\n[font]\nsize_px = 15.0\n";

fn profile(name: &str) -> Profile {
    Profile {
        name: name.to_owned(),
        ..Profile::default()
    }
}

/// `p` as the dialog read it, unchanged.
fn kept(p: &Profile) -> ProfileWrite {
    ProfileWrite::new(Some(p.clone()), p.clone())
}

/// `p` as the dialog read it, changed by `change`.
fn changed(p: &Profile, change: impl FnOnce(&mut Profile)) -> ProfileWrite {
    let mut now = p.clone();
    change(&mut now);
    ProfileWrite::new(Some(p.clone()), now)
}

/// A profile the file did not have.
fn added(p: Profile) -> ProfileWrite {
    ProfileWrite::new(None, p)
}

/// The one edit that saves `writes`.
fn save(writes: &[ProfileWrite]) -> SettingEdit {
    edit("profiles", Some(SettingValue::Profiles(writes.to_vec())))
}

/// The list `writes` saves.
fn nows(writes: &[ProfileWrite]) -> Vec<Profile> {
    writes.iter().map(|w| w.now.clone()).collect()
}

/// Where `needle` first is in `out`; it must be there.
fn at(out: &str, needle: &str) -> usize {
    out.find(needle)
        .unwrap_or_else(|| panic!("{needle:?} not in {out}"))
}

#[test]
fn unchanged_writes_change_nothing() {
    let was = loaded(TWO).profiles;
    let writes: Vec<_> = was.iter().map(kept).collect();
    assert_eq!(done(TWO, &[save(&writes)]), TWO);
}

#[test]
fn an_edited_profile_changes_in_place() {
    let was = loaded(TWO).profiles;
    let writes = [
        kept(&was[0]),
        changed(&was[1], |p| {
            p.icon = Some("N".into());
            p.shortcut = None;
        }),
    ];
    let out = done(TWO, &[save(&writes)]);
    assert_eq!(
        out,
        TWO.replace("shortcut = \"ctrl+shift+k\" # k\n", "icon = \"N\"\n")
    );
    assert_eq!(loaded(&out).profiles, nows(&writes));
}

#[test]
fn env_changes_keep_the_env_s_form() {
    let was = loaded(TWO).profiles;
    let writes = [
        kept(&was[0]),
        changed(&was[1], |p| {
            p.env.remove("A");
            p.env.insert("B".into(), "2".into());
        }),
    ];
    let out = done(TWO, &[save(&writes)]);
    assert_eq!(out, TWO.replace("A = \"1\" # a\n", "B = \"2\"\n"));
    assert_eq!(loaded(&out).profiles, nows(&writes));

    // A profile with no `env` takes an inline one.
    let writes = [
        changed(&was[0], |p| {
            p.env.insert("C".into(), "3".into());
        }),
        kept(&was[1]),
    ];
    let out = done(TWO, &[save(&writes)]);
    assert_eq!(
        out,
        TWO.replace("# shell\n", "# shell\nenv = { C = \"3\" }\n")
    );
    assert_eq!(loaded(&out).profiles, nows(&writes));

    let text = "[[profiles]]\nname = \"E\"\nenv = { A = \"1\" } # e\n";
    let was = loaded(text).profiles;
    let writes = [changed(&was[0], |p| {
        p.env.remove("A");
        p.env.insert("B".into(), "2".into());
    })];
    let out = done(text, &[save(&writes)]);
    assert_eq!(out, "[[profiles]]\nname = \"E\"\nenv = { B = \"2\" } # e\n");
    assert_eq!(loaded(&out).profiles, nows(&writes));
}

#[test]
fn a_rename_and_other_keys_are_one_save() {
    let was = loaded(TWO).profiles;
    let writes = [
        kept(&was[0]),
        changed(&was[1], |p| {
            p.name = "Work".into();
            p.command = Some(vec!["work".into(), "--now".into()]);
        }),
    ];
    let out = done(TWO, &[save(&writes)]);
    assert_eq!(
        out,
        TWO.replace(
            "name = \"Notes\"\ncommand = [\"notes\"]",
            "name = \"Work\"\ncommand = [\"work\", \"--now\"]"
        )
    );
    let names: Vec<String> = loaded(&out).profiles.into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["Shell", "Work"]);

    // Two profiles swap names in one save: each table is found by its
    // place, so the second rename does not find the first's new name.
    let writes = [
        changed(&was[0], |p| p.name = "Notes".into()),
        changed(&was[1], |p| p.name = "Shell".into()),
    ];
    let out = done(TWO, &[save(&writes)]);
    assert_eq!(
        out,
        TWO.replace("\"Shell\" # shell", "\"Notes\" # shell")
            .replace("name = \"Notes\"\ncommand", "name = \"Shell\"\ncommand")
    );
    assert_eq!(loaded(&out).profiles, nows(&writes));
}

#[test]
fn a_reorder_rewrites_the_tables_in_place() {
    let was = loaded(TWO).profiles;
    let writes = [kept(&was[1]), kept(&was[0])];
    let out = done(TWO, &[save(&writes)]);
    assert_eq!(
        out,
        "# profiles\n[[profiles]]\nname = \"Notes\"\ncommand = [\"notes\"]\nenv = { A = \"1\" }\nshortcut = \"ctrl+shift+k\"\n\n[[profiles]]\nname = \"Shell\"\n\n[font]\nsize_px = 15.0\n"
    );
    assert_eq!(loaded(&out).profiles, nows(&writes));
}

#[test]
fn an_append_preserves_comments_and_a_delete_rewrites() {
    let was = loaded(TWO).profiles;
    let logs = Profile {
        name: "Logs".into(),
        command: Some(vec!["journalctl".into(), "-f".into()]),
        ..Profile::default()
    };
    let writes = [kept(&was[0]), kept(&was[1]), added(logs)];
    let out = done(TWO, &[save(&writes)]);
    assert!(
        out.starts_with(TWO.split("[font]").next().unwrap()),
        "{out}"
    );
    assert!(at(&out, "\"Logs\"") < at(&out, "[font]"), "{out}");
    assert_eq!(loaded(&out).profiles, nows(&writes));

    let writes = [kept(&was[1])];
    let out = done(TWO, &[save(&writes)]);
    assert!(!out.contains("Shell"), "{out}");
    assert!(
        out.starts_with("# profiles\n[[profiles]]\nname = \"Notes\"\n"),
        "{out}"
    );
    assert!(out.ends_with("\n[font]\nsize_px = 15.0\n"), "{out}");
    assert_eq!(loaded(&out).profiles, nows(&writes));
}

#[test]
fn a_file_without_profiles_gets_the_whole_list() {
    let text = "[font]\nsize_px = 15.0\n";
    let built = default_profiles();
    let writes: Vec<_> = built[..1].iter().map(kept).collect();
    assert_eq!(done(text, &[save(&writes)]), text);

    // A reorder writes both.
    let writes = [kept(&built[1]), kept(&built[0])];
    let out = done(text, &[save(&writes)]);
    assert!(out.starts_with(text), "{out}");
    assert!(
        at(&out, "\"Claude Code here\"") < at(&out, "\"Shell\""),
        "{out}"
    );
    assert_eq!(loaded(&out).profiles, nows(&writes));

    // So does one edit of one of them.
    let writes = [
        changed(&built[0], |p| p.icon = Some("$".into())),
        kept(&built[1]),
    ];
    let out = done(text, &[save(&writes)]);
    assert!(out.starts_with(text), "{out}");
    assert_eq!(loaded(&out).profiles, nows(&writes));
}

#[test]
fn an_inline_profiles_array_stays_inline() {
    let text = "profiles = [{ name = \"A\" }]\n";
    let was = loaded(text).profiles;
    let writes = [changed(&was[0], |p| p.icon = Some("a".into()))];
    let out = done(text, &[save(&writes)]);
    assert_eq!(out, "profiles = [{ name = \"A\", icon = \"a\" }]\n");
    assert_eq!(loaded(&out).profiles, nows(&writes));

    let writes = [kept(&was[0]), added(profile("B"))];
    let out = done(text, &[save(&writes)]);
    assert_eq!(out, "profiles = [{ name = \"A\" }, { name = \"B\" }]\n");
    assert_eq!(loaded(&out).profiles, nows(&writes));
}

#[test]
fn tables_with_another_table_between_them_stay_where_the_first_was() {
    let text = "# first\n[[profiles]]\nname = \"A\"\n\n[font]\nsize_px = 15.0\n\n[[profiles]]\nname = \"B\" # b\n";
    let was = loaded(text).profiles;
    // In place: every other byte stays.
    let writes = [
        kept(&was[0]),
        changed(&was[1], |p| p.icon = Some("b".into())),
    ];
    assert_eq!(
        done(text, &[save(&writes)]),
        format!("{text}icon = \"b\"\n")
    );
    // A rewrite goes where the first table was.
    let writes = [kept(&was[1]), kept(&was[0])];
    let out = done(text, &[save(&writes)]);
    assert_eq!(
        out,
        "# first\n[[profiles]]\nname = \"B\"\n\n[[profiles]]\nname = \"A\"\n\n[font]\nsize_px = 15.0\n"
    );
    assert_eq!(loaded(&out).profiles, nows(&writes));
}

/// A profile with every key set, `env` holding a quoted and a dotted name.
fn full() -> Profile {
    Profile {
        schemes: Some(["crisp-light".into(), "crisp-dark".into()]),
        name: "Box".into(),
        command: Some(vec!["ssh".into(), "my box".into(), String::new()]),
        cwd: ProfileCwd::Fixed("~".into()),
        env: [("A B", "x\"y"), ("a.b", "1")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
        icon: Some(">_".into()),
        shortcut: Some("ctrl+alt+p".into()),
        agent: Some("claude-code".into()),
        split: Some(ProfileSplit::Default),
    }
}

#[test]
fn every_key_round_trips_a_rewrite() {
    let writes = [added(full()), added(profile("日本"))];
    for text in ["", TWO] {
        let out = done(text, &[save(&writes)]);
        assert_eq!(loaded(&out).profiles, nows(&writes), "{out}");
        let doc: DocumentMut = out.parse().unwrap();
        let bare = doc["profiles"]
            .as_array_of_tables()
            .unwrap()
            .get(1)
            .unwrap();
        let keys: Vec<&str> = bare.iter().map(|(k, _)| k).collect();
        assert_eq!(keys, ["name"], "{out}");
    }
}

#[test]
fn a_refused_list_is_refused() {
    let err = refused(TWO, &[save(&[added(profile("A")), added(profile("A"))])]);
    assert!(err.to_string().contains("duplicate profile name"), "{err}");
    // An empty list.
    let err = refused(TWO, &[save(&[])]);
    assert!(err.to_string().contains("at least one profile"), "{err}");
    // Any other value, or none, for `profiles`.
    for value in [Some(SettingValue::Str("x".into())), None] {
        let err = refused(TWO, &[edit("profiles", value.clone())]);
        assert!(
            matches!(err, ConfigError::Edit { .. }),
            "{value:?}: {err:?}"
        );
    }
    // A list of profiles for any other key.
    let list = Some(SettingValue::Profiles(vec![added(profile("A"))]));
    for e in [
        edit("font.size_px", list.clone()),
        edit("profiles.name", list),
    ] {
        let err = refused(TWO, std::slice::from_ref(&e));
        assert!(matches!(err, ConfigError::Edit { .. }), "{e:?}: {err:?}");
    }
}

#[test]
fn a_file_without_profiles_gets_them_at_its_end() {
    // The last root key is in `[b]`, but `[a.c]` comes after it. The
    // loader knows none of these tables, so the writer is called directly.
    let text = "[a]\nx = 1\n[b]\ny = 2\n[a.c]\nz = 3\n";
    let mut doc: DocumentMut = text.parse().expect("the fixture parses");
    let built = default_profiles();
    write_profiles(&mut doc, &[kept(&built[1]), kept(&built[0])], &built).expect("the write");
    let out = doc.to_string();
    assert!(out.starts_with(text), "{out}");
    assert!(at(&out, "[a.c]") < at(&out, "[[profiles]]"), "{out}");
}

#[test]
fn a_nameless_table_is_not_a_new_profile_s() {
    // The loader refuses the nameless table, so the file's list is not
    // the writes' `was` list: the list is rewritten, not edited in place.
    let text = "[[profiles]]\nicon = \"x\"\n";
    let writes = [added(profile("A"))];
    let out = done(text, &[save(&writes)]);
    assert_eq!(out, "[[profiles]]\nname = \"A\"\n");
}

#[test]
fn every_key_round_trips_an_inline_rewrite() {
    let text = "profiles = [{ name = \"A\" }] # mine\n";
    let writes = [added(full()), added(profile("日本"))];
    let out = done(text, &[save(&writes)]);
    assert_eq!(loaded(&out).profiles, nows(&writes), "{out}");
    let doc: DocumentMut = out.parse().unwrap();
    let list = doc["profiles"].as_array().expect("still an inline array");
    let env = list
        .get(0)
        .and_then(|p| p.as_inline_table())
        .and_then(|p| p.get("env"))
        .expect("Box's env");
    assert!(env.is_inline_table(), "{out}");
    assert!(out.ends_with("] # mine\n"), "its decor stays: {out}");
}

#[test]
fn a_profiles_value_that_is_not_a_list_is_replaced() {
    // The loader refuses each; a Save of the dialog's list replaces it
    // where it was: a value with an inline array, a table with tables.
    let writes = [added(profile("A"))];
    let value = "profiles = \"x\"\n[font]\nsize_px = 15.0\n";
    assert_eq!(
        done(value, &[save(&writes)]),
        "profiles = [{ name = \"A\" }]\n[font]\nsize_px = 15.0\n"
    );
    let table = "[profiles]\nname = \"x\"\n\n[font]\nsize_px = 15.0\n";
    assert_eq!(
        done(table, &[save(&writes)]),
        "[[profiles]]\nname = \"A\"\n\n[font]\nsize_px = 15.0\n"
    );
}

#[test]
fn profile_desktop_scheme_pairs_survive_rewrite_and_are_optional() {
    let input = TWO.replace(
        "# shell",
        "# shell\nschemes = [\"crisp-light\", \"crisp-dark\"]",
    );
    let was = loaded(&input).profiles;
    let writes = [kept(&was[1]), kept(&was[0])];
    let out = done(&input, &[save(&writes)]);
    assert_eq!(loaded(&out).profiles, nows(&writes));
    assert_eq!(out.matches("schemes").count(), 1);
}
