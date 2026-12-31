use super::*;

const FAILED: &[u8] = b"\x1b]133;A\x07$ x\r\n\x1b]133;C\x07\x1b]133;D;1\x07\x1b]133;A\x07$ ";

#[test]
fn failed_rows_are_sent_when_they_change() {
    let state = SharedTerm::new(TermState::new(10, 3, 10));
    let (mut v, mut s) = (visible(&state), scratch());
    let first = only(push_view(&mut v, &mut s, 1, &mut record));
    assert_eq!(first.failed_rows, Some(vec![]), "a full update has them");
    feed(&state, FAILED);
    let marked = only(push_view(&mut v, &mut s, 2, &mut record));
    assert_eq!(marked.failed_rows, Some(vec![0]));
    feed(&state, b"ls");
    let typed = only(push_view(&mut v, &mut s, 3, &mut record));
    assert_eq!(typed.failed_rows, None, "{typed:?}");
    feed(&state, b"\r\n\r\n\r\n");
    let scrolled = only(push_view(&mut v, &mut s, 4, &mut record));
    assert_eq!(scrolled.failed_rows, Some(vec![]));
    state.with(|t| t.scroll(10));
    let back = only(push_view(&mut v, &mut s, 5, &mut record));
    assert_eq!(back.failed_rows, Some(vec![0]));
}

#[test]
fn a_mark_on_a_row_in_history_is_pushed_without_other_changes() {
    let state = SharedTerm::new(TermState::new(10, 3, 10));
    let (mut v, mut s) = (visible(&state), scratch());
    feed(
        &state,
        b"\x1b]133;A\x07$ x\r\n\x1b]133;C\x071\r\n2\r\n3\r\n",
    );
    state.with(|t| t.scroll(10));
    let first = only(push_view(&mut v, &mut s, 1, &mut record));
    assert_eq!(first.failed_rows, Some(vec![]));
    feed(&state, b"\x1b]133;D;1\x07");
    let marked = only(push_view(&mut v, &mut s, 2, &mut record));
    assert_eq!(marked.failed_rows, Some(vec![0]));
}
