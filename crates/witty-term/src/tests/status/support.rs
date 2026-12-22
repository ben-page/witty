//! OSC 99 support queries and ordering.
use super::*;

#[test]
fn osc99_support_is_in_order_across_splits_and_preserves_pending_titles() {
    let query = osc("99;i=a_1-+.:p=?;");
    let want = osc("99;i=a_1-+.:p=?;p=title,body:o=always:u=0,1,2");
    for split in 0..query.len() {
        let mut t = term();
        feed(&mut t, &osc("99;i=a_1-+.:d=0;Title"));
        assert_eq!(writes(&mut t, &query[..split]), b"");
        let input = format!("{}\x1b[5n{}", &query[split..], osc("7501;?"));
        let result = fed(&mut t, input.as_bytes(), Instant::now());
        assert_eq!(result.events(), []);
        assert_eq!(
            result.replies(),
            [want.as_bytes(), b"\x1b[0n", STATUS_REPLY].concat()
        );
        let events = feed(&mut t, &osc("99;i=a_1-+.:p=body;Body"));
        assert_eq!(
            notifications(&events),
            [notification(NotifySource::Osc99, Some("Title"), "Body")]
        );
    }
}

#[test]
fn osc99_support_rejects_malformed_queries_and_never_answers_its_own_reply() {
    let mut t = term();
    let id = "a".repeat(64);
    let answer = writes(&mut t, &osc(&format!("99;p=?:i={id};")));
    assert_eq!(
        answer,
        osc(&format!("99;i={id}:p=?;p=title,body:o=always:u=0,1,2")).as_bytes()
    );
    assert_eq!(fed(&mut t, &answer, Instant::now()).replies(), b"");
    for fields in [
        "p=?;",
        "i=:p=?;",
        "i=q:p=?",
        "i=q:p=?;text",
        "i=q:i=r:p=?;",
        "i=a b:p=?;",
        "i=x:p=?:p=body;",
        "i=ab%20:p=?;",
        &format!("i={id}a:p=?;"),
    ] {
        assert_eq!(
            writes(&mut t, &osc(&format!("99;{fields}"))),
            b"",
            "{fields}"
        );
    }
}

#[test]
fn osc99_support_flood_keeps_only_whole_replies() {
    let mut t = term();
    let query = osc("99;i=q:p=?;");
    let reply = osc("99;i=q:p=?;p=title,body:o=always:u=0,1,2");
    let n = crate::MAX_BATCH_REPLY_BYTES / reply.len();
    let input = format!("{}\x1b[5n", query.repeat(n + 2));
    let result = fed(&mut t, input.as_bytes(), Instant::now());
    assert_eq!(result.replies().len(), n * reply.len());
    assert_eq!(result.replies(), reply.repeat(n).as_bytes());
}
