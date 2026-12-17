use super::*;

#[test]
fn oversized_update_is_split_not_dropped() {
    let mut sent: Vec<TermUpdate> = Vec::new();
    let mut out = WriteOutcome::default();
    let rows = write_update(&mut sent, fake_update(10), &mut out, &mut limited).expect("split");
    assert!(!out.dropped);
    assert_eq!(usize::try_from(out.written).ok(), Some(sent.len()));
    assert_eq!(rows.len(), 10);
    assert!(sent.iter().all(|u| u.changed.len() <= 3));
    assert!(
        sent.iter()
            .all(|u| !u.full && u.seq == 7 && u.cursor.col == 2)
    );
    let mut idx: Vec<u16> = sent
        .iter()
        .flat_map(|u| u.changed.iter().map(|r| r.index))
        .collect();
    idx.sort_unstable();
    assert_eq!(idx, (0..10).collect::<Vec<_>>());
}

#[test]
fn unframeable_single_row_is_dropped_and_nothing_counts_as_written() {
    let mut sent: Vec<TermUpdate> = Vec::new();
    let mut out = WriteOutcome::default();
    let rows = write_update(&mut sent, fake_update(1), &mut out, &mut |_, _| {
        Err(io::ErrorKind::InvalidData.into())
    })
    .expect("drop is not an error");
    assert!(out.dropped);
    assert_eq!(out.written, 0);
    assert!(rows.is_empty() && sent.is_empty());
}

#[test]
fn other_write_errors_end_the_push() {
    let mut sent: Vec<TermUpdate> = Vec::new();
    let mut out = WriteOutcome::default();
    let e = write_update(&mut sent, fake_update(2), &mut out, &mut |_, _| {
        Err(io::ErrorKind::BrokenPipe.into())
    })
    .expect_err("error");
    assert_eq!(e.kind(), io::ErrorKind::BrokenPipe);
}
