//! A text the loader refused is checked again when another edit may have made
//! it valid.

use super::*;

/// The ids of the rows of `base_list`, in order, with their indexes.
fn order() -> Vec<(RowId, usize)> {
    let d = ProfilesDraft::new(&base_list());
    (0..3).map(|i| (d.id_at(i).expect("row"), i)).collect()
}

#[test]
fn a_refused_name_passes_once_the_other_is_renamed() {
    let mut s = state();
    let order = order();
    let (shell, _) = order[0];
    let mut fields = ProfileFields::default();
    assert_eq!(
        fields.edit(shell, ProfileText::Name, "Notes".into(), &s, 0),
        None
    );
    assert!(fields.first_problem([shell]).is_some());
    s.profiles[1].name = "Work".into();
    let got = fields.recheck(&mut s, &order);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, shell);
    assert_eq!(got[0].1.name, "Notes");
    assert_eq!(s.profiles[0].name, "Notes", "written into the settings");
    assert_eq!(fields.first_problem([shell]), None);
}

#[test]
fn competing_texts_settle_in_list_order() {
    let mut s = state();
    s.profiles[2].name = "Z".into();
    let order = order();
    let (first, second) = (order[0].0, order[1].0);
    let mut fields = ProfileFields::default();
    for (id, i) in [(first, 0), (second, 1)] {
        assert_eq!(
            fields.edit(id, ProfileText::Name, "Z".into(), &s, i),
            None,
            "row {i}"
        );
    }
    s.profiles[2].name = "Y".into();
    let got = fields.recheck(&mut s, &order);
    assert_eq!(got.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [first]);
    assert_eq!(got[0].1.name, "Z");
    assert_eq!(fields.first_problem([first]), None);
    let f = fields.text(second, ProfileText::Name, &s.profiles[1]);
    assert_eq!(f.text(), "Z");
    assert_eq!(f.problem(), Some("duplicate profile name \"Z\""));
    assert_eq!(fields.recheck(&mut s, &order), vec![], "it settles");
    assert_eq!(s.profiles[0].name, "Z");
    assert_eq!(s.profiles[1].name, "Notes");
}

#[test]
fn a_still_refused_text_gets_the_new_message() {
    let mut s = state();
    let order = order();
    let (shell, _) = order[0];
    let mut fields = ProfileFields::default();
    fields.edit(shell, ProfileText::Name, "Notes".into(), &s, 0);
    // The clash is gone, but another profile now has a problem the loader
    // refuses the settings for.
    s.profiles[1].name = "Work".into();
    s.profiles[2].icon = Some("abcde".into());
    assert_eq!(fields.recheck(&mut s, &order), vec![]);
    let f = fields.text(shell, ProfileText::Name, &s.profiles[0]);
    let m = f.problem().expect("still refused");
    assert!(m.contains("longer than 4 characters"), "{m}");
    assert_eq!(s.profiles[0].name, "Shell", "nothing written");
}

#[test]
fn an_env_row_with_a_problem_passes_the_same_way() {
    let mut s = state();
    // Two profiles named alike: the loader refuses the settings with any
    // environment of Shell's, whatever the rows hold.
    s.profiles[2].name = "Notes".into();
    let order = order();
    let (shell, _) = order[0];
    let mut fields = ProfileFields::default();
    let e = fields.env(shell, &s.profiles[0]);
    e.add();
    assert_eq!(e.edit(0, true, "A".into(), &s, 0), None);
    assert!(e.problem().is_some());
    assert_eq!(fields.recheck(&mut s, &order), vec![], "still clashing");
    assert!(fields.env(shell, &s.profiles[0]).problem().is_some());
    s.profiles[2].name = "Box".into();
    let got = fields.recheck(&mut s, &order);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, shell);
    let expected: BTreeMap<String, String> = [("A".to_owned(), String::new())].into();
    assert_eq!(got[0].1.env, expected);
    assert_eq!(s.profiles[0].env, expected, "written into the settings");
    assert_eq!(fields.first_problem([shell]), None);
}

#[test]
fn nothing_changes_without_a_problem() {
    let mut s = state();
    let order = order();
    let mut fields = ProfileFields::default();
    let (shell, _) = order[0];
    fields.edit(shell, ProfileText::Name, "Zed".into(), &s, 0);
    s.profiles[2].name = "Other".into();
    let before = s.clone();
    assert_eq!(fields.recheck(&mut s, &order), vec![]);
    assert_eq!(s, before);
}

#[test]
fn a_rotation_of_names_settles_whatever_the_order() {
    let mut s = state();
    s.profiles[1].name = "B".into();
    s.profiles[2].name = "C".into();
    let order = order();
    let (first, second) = (order[0].0, order[1].0);
    let mut fields = ProfileFields::default();
    assert_eq!(
        fields.edit(first, ProfileText::Name, "B".into(), &s, 0),
        None
    );
    assert_eq!(
        fields.edit(second, ProfileText::Name, "C".into(), &s, 1),
        None
    );
    s.profiles[2].name = "D".into();
    let got = fields.recheck(&mut s, &order);
    assert_eq!(
        got.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        [second, first]
    );
    let names: Vec<_> = s.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["B", "C", "D"]);
    assert_eq!(fields.first_problem([first, second]), None);
}
