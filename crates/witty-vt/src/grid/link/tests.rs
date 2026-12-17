//! Tests for the link table: interning, retirement, collection.

use super::*;

#[test]
fn equal_links_share_an_id() {
    let mut links = Links::new();
    let a = links.intern(Some(b"x"), "u").ok();
    assert_eq!(links.intern(Some(b"x"), "u").ok(), a);
    assert_ne!(links.intern(None, "u").ok(), a, "no id is another link");
    assert_ne!(
        links.intern(Some(b"y"), "u").ok(),
        a,
        "another id is another link"
    );
    assert_ne!(
        links.intern(Some(b"x"), "v").ok(),
        a,
        "another URI is another link"
    );
    assert_eq!(links.len(), 4);
    let found = a.and_then(|a| links.get(a)).map(|l| (l.uri(), l.has_id()));
    assert_eq!(found, Some(("u", true)));
}

#[test]
fn collect_frees_unreferenced_links_and_reuses_their_ids() {
    let mut links = Links::new();
    let ids: Vec<LinkId> = (0..4)
        .filter_map(|n| links.intern(None, &format!("u{n}")).ok())
        .collect();
    links.collect([ids[2]]);
    assert_eq!(links.len(), 1);
    assert!(links.get(ids[0]).is_none());
    assert_eq!(links.get(ids[2]).map(Link::uri), Some("u2"));
    assert_eq!(
        links.intern(None, "w"),
        Ok(LinkId(0)),
        "lowest free id first"
    );
    assert_eq!(
        links.intern(None, "u0"),
        Ok(LinkId(1)),
        "a freed link interns again"
    );
    assert_eq!(links.intern(None, "z"), Ok(LinkId(3)));
}

#[test]
fn collect_ignores_ids_past_the_table() {
    let mut links = Links::new();
    let a = links.intern(None, "u").ok();
    links.collect(a.into_iter().chain([LinkId(900)]));
    assert_eq!(links.len(), 1);
}

#[test]
fn long_uris_ask_for_a_collection_by_bytes() {
    let mut links = Links::new();
    let long = "u".repeat(4096);
    let mut n = 0;
    while !links.wants_collect() {
        assert!(links.intern(None, &format!("{long}{n}")).is_ok());
        n += 1;
    }
    assert!(
        n <= COLLECT_FLOOR_BYTES / 4096 + 1,
        "{n} links of 4 KiB before a collection: the byte budget did not apply"
    );
    links.collect([]);
    assert_eq!(links.len(), 0);
    assert!(!links.wants_collect());
}

#[test]
fn past_the_ceiling_new_links_are_refused_but_known_ones_answer() {
    let mut links = Links::with_ceiling(cost(2) * 2);
    let a = links.intern(None, "u1");
    assert!(a.is_ok());
    assert!(links.intern(None, "u2").is_ok());
    assert_eq!(links.intern(None, "u3"), Err(Refused::Full));
    assert!(links.take_retry(), "the first refusal collects and retries");
    assert_eq!(links.intern(None, "u4"), Err(Refused::Full));
    assert!(!links.take_retry(), "the next ones do not");
    assert_eq!(links.intern(None, "u1"), a, "a known link still answers");
    assert_eq!(links.len(), 2, "the table stopped growing");
    links.collect(a.ok());
    assert!(links.intern(None, "u3").is_ok(), "a collection made room");
    assert!(!links.take_retry());
}

#[test]
fn retries_come_once_every_retry_every_refusals() {
    let mut links = Links::with_ceiling(0);
    let due: Vec<usize> = (1..=2 * RETRY_EVERY + 1)
        .filter(|_| links.intern(None, "u").is_err() && links.take_retry())
        .collect();
    assert_eq!(
        due.len(),
        3,
        "refusals 1, 1 + {RETRY_EVERY} and 1 + 2 * {RETRY_EVERY}"
    );
}

#[test]
fn successes_between_refusals_do_not_reset_the_count() {
    let mut links = Links::with_ceiling(cost(4) * 2);
    let big = "b".repeat(100);
    let mut due = 0;
    for n in 0..2 * RETRY_EVERY {
        assert_eq!(links.intern(None, &big), Err(Refused::Full));
        due += usize::from(links.take_retry());
        links.collect([]);
        assert!(links.intern(None, &format!("s{n:03}")).is_ok());
    }
    assert_eq!(due, 2, "refusals 1 and 1 + {RETRY_EVERY} only");
    links.reset_refusals();
    assert_eq!(links.intern(None, &big), Err(Refused::Full));
    assert!(
        links.take_retry(),
        "a reset count retries on the next refusal"
    );
}
