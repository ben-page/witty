//! The profile fields: what each text shows, the loader's checks on each
//! change, the environment rows, and how a reload treats a typed text.

use super::*;
use crate::settings_dialog::profiles::ProfilesDraft;
use crate::settings_dialog::profiles::test_support::base_list;

/// `Settings::default()` with `[Shell, Notes, Box]`.
fn state() -> Settings {
    let mut s = Settings::default();
    s.profiles = base_list();
    s
}

fn err(which: ProfileText, text: &str, i: usize) -> String {
    apply_text(which, text, &state(), i).expect_err("refused")
}

#[test]
fn texts_show_the_profile() {
    let s = state();
    assert_eq!(
        profile_text(ProfileText::Command, &s.profiles[2]),
        "ssh 'my box'"
    );
    assert_eq!(profile_text(ProfileText::Command, &s.profiles[0]), "");
    assert_eq!(profile_text(ProfileText::Icon, &s.profiles[0]), "");
    assert_eq!(profile_text(ProfileText::Name, &s.profiles[1]), "Notes");
    let mut p = s.profiles[0].clone();
    assert_eq!(profile_text(ProfileText::Folder, &p), "");
    p.cwd = ProfileCwd::Fixed("~/notes".into());
    assert_eq!(profile_text(ProfileText::Folder, &p), "~/notes");
}

#[test]
fn a_duplicate_name_gives_the_loader_message() {
    let s = state();
    let m = apply_text(ProfileText::Name, "Notes", &s, 0).expect_err("clash");
    assert!(m.contains("duplicate profile name \"Notes\""), "{m}");
    assert!(apply_text(ProfileText::Name, "Notes", &s, 1).is_ok());
    assert_eq!(
        apply_text(ProfileText::Name, "Zed", &s, 0).map(|p| p.name),
        Ok("Zed".to_owned())
    );
}

#[test]
fn icon_and_name_limits() {
    assert!(err(ProfileText::Icon, "abcde", 0).contains("longer than 4 characters"));
    assert!(apply_text(ProfileText::Icon, "日本語字", &state(), 0).is_ok());
    assert!(err(ProfileText::Name, &"n".repeat(65), 0).contains("1 to 64"));
}

#[test]
fn blank_icon_and_command_are_none() {
    let s = state();
    let mut s2 = s.clone();
    s2.profiles[1].icon = Some("x".into());
    let p = apply_text(ProfileText::Icon, "", &s2, 1).expect("ok");
    assert_eq!(p.icon, None);
    let p = apply_text(ProfileText::Command, "", &s, 1).expect("ok");
    assert_eq!(p.command, None);
    let p = apply_text(ProfileText::Command, "ssh 'a b'", &s, 0).expect("ok");
    assert_eq!(p.command, Some(vec!["ssh".into(), "a b".into()]));
}

#[test]
fn an_empty_program_is_refused() {
    assert!(err(ProfileText::Command, "''", 0).contains("command must name a program"));
}

#[test]
fn folder_takes_paths_only() {
    for bad in ["relative", "current"] {
        assert!(
            err(ProfileText::Folder, bad, 0).contains("invalid cwd"),
            "{bad}"
        );
    }
    for ok in ["~", "~/x", "/srv"] {
        let p = apply_text(ProfileText::Folder, ok, &state(), 0).expect(ok);
        assert_eq!(p.cwd, ProfileCwd::Fixed(ok.into()));
    }
}

fn env_state() -> Settings {
    let mut s = state();
    s.profiles[0].env.insert("A".into(), "1".into());
    s
}

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn env_rows() {
    let s = env_state();
    let mut e = EnvRows::new(&s.profiles[0].env);
    e.add();
    assert!(e.problem().expect("problem").contains("env name \"\""));
    assert_eq!(e.bad_rows(), [1]);
    assert_eq!(e.edit(1, true, "A".into(), &s, 0), None);
    assert!(
        e.problem()
            .expect("p")
            .contains("env name \"A\" is set twice")
    );
    assert_eq!(e.bad_rows(), [1]);
    assert_eq!(
        e.edit(1, true, "B".into(), &s, 0),
        Some(map(&[("A", "1"), ("B", "")]))
    );
    assert_eq!(e.problem(), None);
    assert_eq!(
        e.edit(1, false, "2".into(), &s, 0),
        Some(map(&[("A", "1"), ("B", "2")]))
    );
    assert_eq!(e.remove(0, &s, 0), Some(map(&[("B", "2")])));
    assert_eq!(e.rows(), [("B".to_owned(), "2".to_owned())]);
    assert_eq!(e.edit(0, false, "a\0b".into(), &s, 0), None);
    assert!(e.problem().is_some());
    assert_eq!(e.bad_rows(), [0]);
}

#[test]
fn env_rows_keep_their_order() {
    let s = state();
    let mut e = EnvRows::new(&BTreeMap::new());
    e.add();
    assert_eq!(e.edit(0, true, "Z".into(), &s, 0), Some(map(&[("Z", "")])));
    e.add();
    assert_eq!(
        e.edit(1, true, "A".into(), &s, 0),
        Some(map(&[("A", ""), ("Z", "")]))
    );
    let names: Vec<_> = e.rows().iter().map(|r| r.0.as_str()).collect();
    assert_eq!(names, ["Z", "A"]);
    // The draft takes the map; following it does not reorder the rows.
    e.follow(&map(&[("A", ""), ("Z", "")]));
    let names: Vec<_> = e.rows().iter().map(|r| r.0.as_str()).collect();
    assert_eq!(names, ["Z", "A"]);
}

fn first_id() -> (RowId, Profile) {
    let d = ProfilesDraft::new(&base_list());
    (d.id_at(0).expect("row"), d.list()[0].clone())
}

#[test]
fn a_text_with_a_problem_survives_a_reload() {
    let (id, p) = first_id();
    let s = state();
    let mut fields = ProfileFields::default();
    assert_eq!(
        fields.edit(id, ProfileText::Name, "Notes".into(), &s, 0),
        None
    );
    assert_eq!(fields.first_problem([id]), Some(id));
    let mut renamed = p.clone();
    renamed.name = "Elsewhere".into();
    let f = fields.text(id, ProfileText::Name, &renamed);
    assert_eq!(f.text(), "Notes");
    assert!(f.problem().is_some());
}

#[test]
fn a_valid_text_follows_a_reload() {
    let (id, p) = first_id();
    let s = state();
    let mut fields = ProfileFields::default();
    let got = fields.edit(id, ProfileText::Name, "Zed".into(), &s, 0);
    assert_eq!(got.map(|p| p.name), Some("Zed".to_owned()));
    assert_eq!(fields.first_problem([id]), None);
    let mut other = p.clone();
    other.name = "Elsewhere".into();
    assert_eq!(
        fields.text(id, ProfileText::Name, &other).text(),
        "Elsewhere"
    );
}

#[test]
fn typed_text_that_normalises_is_not_replaced_next_frame() {
    let (id, p) = first_id();
    let s = state();
    let mut fields = ProfileFields::default();
    let got = fields.edit(id, ProfileText::Command, "ssh ".into(), &s, 0);
    let applied = got.expect("accepted");
    assert_eq!(applied.command, Some(vec!["ssh".to_owned()]));
    assert_eq!(
        fields.text(id, ProfileText::Command, &applied).text(),
        "ssh "
    );
    let mut with_icon = p.clone();
    with_icon.icon = None;
    let got = fields.edit(id, ProfileText::Icon, " ".into(), &s, 0);
    assert_eq!(got.expect("accepted").icon, None);
    assert_eq!(fields.text(id, ProfileText::Icon, &with_icon).text(), " ");
}

#[test]
fn a_blank_folder_is_refused() {
    assert!(err(ProfileText::Folder, "", 0).contains("invalid cwd"));
}

#[test]
fn first_problem_follows_the_list_order() {
    let d = ProfilesDraft::new(&base_list());
    let (a, b) = (d.id_at(0).expect("row"), d.id_at(1).expect("row"));
    let s = state();
    let mut fields = ProfileFields::default();
    assert_eq!(
        fields.edit(a, ProfileText::Name, "Notes".into(), &s, 0),
        None
    );
    assert_eq!(fields.edit(b, ProfileText::Name, "Box".into(), &s, 1), None);
    assert_eq!(fields.first_problem([b, a]), Some(b));
    assert_eq!(fields.first_problem([a, b]), Some(a));
}

#[test]
fn retain_drops_fields_of_gone_rows() {
    let (id, p) = first_id();
    let mut fields = ProfileFields::default();
    fields.text(id, ProfileText::Icon, &p);
    fields.env(id, &p);
    fields.retain(|_| false);
    assert!(fields.texts.is_empty() && fields.envs.is_empty());
}

#[test]
fn reset_forgets_a_text_with_a_problem() {
    let (id, p) = first_id();
    let s = state();
    let mut fields = ProfileFields::default();
    assert_eq!(
        fields.edit(id, ProfileText::Folder, "relative".into(), &s, 0),
        None
    );
    assert_eq!(fields.first_problem([id]), Some(id));
    fields.reset(id, ProfileText::Folder);
    assert_eq!(fields.first_problem([id]), None);
    assert_eq!(fields.text(id, ProfileText::Folder, &p).text(), "");
}
