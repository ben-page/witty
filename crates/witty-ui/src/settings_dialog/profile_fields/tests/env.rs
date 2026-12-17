//! The environment rows of a profile: what they show, keep and refuse.

use super::*;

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

#[test]
fn env_rows_keep_their_ids() {
    let s = env_state();
    let mut e = EnvRows::new(&s.profiles[0].env);
    e.add();
    let ids = e.ids().to_vec();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    // A remove leaves the other row its id; an add takes a new one.
    e.remove(0, &s, 0);
    assert_eq!(e.ids(), [ids[1]]);
    e.add();
    assert!(!ids.contains(&e.ids()[1]), "{:?} after {ids:?}", e.ids());
    // A rebuild from a change made elsewhere takes new ids too.
    let seen: Vec<u32> = ids.iter().chain(e.ids()).copied().collect();
    assert_eq!(
        e.edit(0, true, "B".into(), &s, 0),
        None,
        "row 1 has no name"
    );
    assert_eq!(
        e.edit(1, true, "C".into(), &s, 0),
        Some(map(&[("B", ""), ("C", "")]))
    );
    e.follow(&map(&[("D", "1")]));
    assert_eq!(e.rows(), [("D".to_owned(), "1".to_owned())]);
    assert!(!seen.contains(&e.ids()[0]), "{:?} after {seen:?}", e.ids());
}

#[test]
fn a_remove_can_leave_a_bad_row() {
    let s = env_state();
    let mut e = EnvRows::new(&s.profiles[0].env);
    e.add();
    e.add();
    // Removing the named row leaves two blank ones: both bad, no map.
    assert_eq!(e.remove(0, &s, 0), None);
    assert_eq!(e.bad_rows(), [0, 1]);
    assert!(e.problem().is_some());
    // Removing those gives the empty map.
    assert_eq!(e.remove(0, &s, 0), None);
    assert_eq!(e.remove(0, &s, 0), Some(BTreeMap::new()));
    assert_eq!(e.problem(), None);
}

#[test]
fn env_rows_follow_a_change_only_while_valid() {
    let s = env_state();
    let mut e = EnvRows::new(&s.profiles[0].env);
    e.follow(&map(&[("A", "2")]));
    assert_eq!(e.rows(), [("A".to_owned(), "2".to_owned())]);
    // A row with a problem is the user's: a change elsewhere waits.
    e.add();
    e.follow(&map(&[("Z", "9")]));
    assert_eq!(e.rows().len(), 2, "kept as typed");
    assert_eq!(e.rows()[0].0, "A");
}

#[test]
fn a_name_with_nul_or_equals_is_refused() {
    let s = env_state();
    for name in ["A=B", "="] {
        let mut e = EnvRows::new(&s.profiles[0].env);
        assert_eq!(e.edit(0, true, name.into(), &s, 0), None, "{name:?}");
        assert_eq!(e.bad_rows(), [0], "{name:?}");
        let why = e.problem().expect("a problem");
        assert!(why.contains("contain no '='"), "{name:?}: {why}");
    }
    // A NUL is the loader's rule.
    let mut e = EnvRows::new(&s.profiles[0].env);
    assert_eq!(e.edit(0, true, "A\0B".into(), &s, 0), None);
    let why = e.problem().expect("a problem");
    assert!(why.contains("an env name holds a NUL character"), "{why}");
}

/// Edits row `n`'s name or value on fresh rows of profile 0's env; the rows marked, and whether a message shows.
fn marked_after(name_or_value: bool, n: usize, text: String, s: &Settings) -> (Vec<usize>, bool) {
    let mut e = EnvRows::new(&s.profiles[0].env);
    assert_eq!(e.edit(n, name_or_value, text, s, 0), None);
    (e.bad_rows().to_vec(), e.problem().is_some())
}

#[test]
fn a_refused_variable_marks_its_own_row() {
    // A 5000-byte name: the row is marked by where the loader placed the
    // problem, whatever its message quotes.
    let (bad, shown) = marked_after(true, 0, "n".repeat(5000), &env_state());
    assert_eq!((bad, shown), (vec![0], true));
}

#[test]
fn a_refused_nul_name_marks_its_own_row() {
    // The loader's message for a NUL names no variable.
    let (bad, shown) = marked_after(true, 0, "A\0B".into(), &env_state());
    assert_eq!((bad, shown), (vec![0], true));
}

#[test]
fn a_refused_long_value_marks_its_own_row() {
    // The message quotes a name over 64 chars shortened.
    let mut s = env_state();
    s.profiles[0].env.insert("k".repeat(100), String::new());
    let long = s.profiles[0].env.keys().position(|k| k.len() == 100);
    let (bad, shown) = marked_after(false, long.expect("row"), "v".repeat(5000), &s);
    assert_eq!((bad, shown), (vec![long.expect("row")], true));
}

#[test]
fn a_message_about_something_else_marks_no_row() {
    let mut s = env_state();
    s.profiles[0].name = "A".into();
    s.profiles[1].name = "A".into();
    let mut e = EnvRows::new(&BTreeMap::new());
    e.add();
    assert_eq!(e.edit(0, true, "A".into(), &s, 0), None);
    let why = e.problem().expect("the duplicate profile name shows");
    assert!(why.contains("duplicate profile name \"A\""), "{why}");
    assert_eq!(e.bad_rows(), [] as [usize; 0]);
}
