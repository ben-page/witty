//! A page break must preserve the graph's unfinished edges.
use super::*;

fn node(id: &str, parents: &[&str]) -> Commit {
    Commit {
        oid: id.to_owned(),
        parents: parents.iter().copied().map(String::from).collect(),
        author: String::new(),
        date: String::new(),
        subject: String::new(),
        refs: String::new(),
    }
}

#[test]
fn merge_lanes_meet_at_the_common_parent_on_either_side_of_a_page_break() {
    let commits = [
        node("m", &["a", "b"]),
        node("a", &["r"]),
        node("b", &["r"]),
        node("r", &[]),
    ];
    let mut walk = Walk::default();
    walk.layout(None, 0, Frontier::default(), &commits);
    let rows = &walk.graph.lanes;
    assert_eq!(rows[0].outgoing.len(), 2);
    assert_eq!(rows[1].column, 0);
    assert_eq!(rows[2].column, 1);
    assert!(rows[2].outgoing.iter().any(|&(a, b, _)| a == 1 && b == 0));
    assert_eq!(rows[3].incoming.len(), 1);
    assert_eq!(rows[3].outgoing, []);
    for at in 1..commits.len() {
        let offset = u32::try_from(at).unwrap();
        let mut split = Walk::default();
        split.layout(None, 0, Frontier::default(), &commits[..at]);
        assert_eq!(split.graph.lanes, rows[..at]);
        assert!(split.resume(Some("m"), offset).is_none());
        assert!(split.resume(None, offset + 1).is_none());
        let carry = split.resume(None, offset).unwrap();
        split.layout(None, offset, carry, &commits[at..]);
        assert_eq!(split.graph.lanes, rows[at..]);
    }
}

#[test]
fn exceeding_the_lane_cap_suppresses_edges_instead_of_combining_unrelated_columns() {
    let commits: Vec<_> = (0..=MAX_LANES)
        .map(|i| node(&format!("tip{i}"), &[&format!("base{i}")]))
        .collect();
    let mut walk = Walk::default();
    walk.layout(None, 0, Frontier::default(), &commits);
    assert!(walk.graph.overflow);
    assert_eq!(walk.graph.lanes.len(), MAX_LANES);
    let offset = u32::try_from(commits.len()).unwrap();
    let carry = walk.resume(None, offset).unwrap();
    walk.layout(None, offset, carry, &[node("base0", &[])]);
    assert!(walk.graph.overflow);
    assert_eq!(walk.graph.lanes, []);
}

#[test]
fn search_fields_are_bounded_and_dates_are_utc_calendar_days() {
    for bad in [
        "now",
        "2024-13-01",
        "1900-02-29",
        "2025-04-31",
        "--all",
        "2024-1-1",
    ] {
        assert!(!valid_day(bad), "{bad}");
    }
    let mut filter = Filter {
        since: "2000-02-29".into(),
        until: "2024-02-29".into(),
        object: "abcdef".into(),
        ..Filter::default()
    };
    assert!(filter.valid());
    filter.since = "2025-01-01".into();
    assert!(!filter.valid());
    filter.since.clear();
    filter.object = "HEAD".into();
    assert!(!filter.valid());
    filter.object.clear();
    filter.message = "a\0b".into();
    assert!(!filter.valid());
    filter.message = "a".repeat(MAX_TERM + 1);
    assert!(!filter.valid());
    filter.message.clear();
    filter.follow = true;
    assert!(!filter.valid());
    filter.path = Some(b"path".to_vec());
    assert!(filter.valid());
    filter.literal = "other".into();
    assert!(!filter.valid());
}
