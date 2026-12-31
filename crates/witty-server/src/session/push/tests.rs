use super::super::test_support::lock;
use super::*;
use crate::client::{QueueBudget, SharedStream, Shown, outbox};
use crate::damage::ClientDamage;
use crate::router::RouterMsg;
use crossbeam_channel::{bounded, unbounded};
use std::sync::Arc;
use witty_core::WindowId;
use witty_platform::{accept, connect_at, listen_at, set_read_timeout};
use witty_protocol::FrameReader;
use witty_term::EventBatch;
use witty_term::TermState;
use witty_term::ports::SharedTerm;

fn scratch() -> Scratch {
    Scratch::new()
}

fn fake_update(rows: u16) -> TermUpdate {
    let mut u = TermUpdate::default();
    u.seq = 7;
    u.rows = rows;
    u.full = true;
    u.cursor.col = 2;
    u.changed = (0..rows)
        .map(|index| {
            let mut r = EncodedRow::default();
            r.index = index;
            r
        })
        .collect();
    u
}

/// A terminal as `show` adds it, its damage consumed by this session:
/// its first update full.
fn visible(state: &SharedTerm) -> Visible {
    Visible {
        id: TerminalId::from(1),
        state: state.clone(),
        needs_full: true,
        primary: true,
        seen_releases: None,
        sent_starts: Vec::new(),
        sent_images: None,
        sent_colors: None,
        sent_failed: Vec::new(),
    }
}

/// One push of `v`, as `push_terminal` and `write_pushed` take it, its
/// frames handed to `write`: the updates written, in order.
fn push_view(
    v: &mut Visible,
    s: &mut Scratch,
    seq: u64,
    write: &mut dyn FnMut(&mut Vec<TermUpdate>, &ServerMsg) -> io::Result<()>,
) -> Vec<TermUpdate> {
    let state = v.state.clone();
    let snapped = snapshot(
        lock(&state),
        v.id,
        (
            &mut v.needs_full,
            &mut v.seen_releases,
            v.primary,
            &v.sent_starts,
            v.sent_colors.as_deref(),
            &v.sent_failed,
        ),
        seq,
        Instant::now(),
        s,
    );
    let Some(mut update) = snapped else {
        return Vec::new();
    };
    v.omit_unchanged_images(&mut update);
    let mut sent = Vec::new();
    let mut out = WriteOutcome::default();
    s.encoded = write_update(&mut sent, update, &mut out, write).expect("no write error");
    v.written(&mut out, s);
    sent
}

/// Writes every update.
#[expect(
    clippy::unnecessary_wraps,
    reason = "a writer for `write_update`, which may fail"
)]
fn record(sent: &mut Vec<TermUpdate>, m: &ServerMsg) -> io::Result<()> {
    if let ServerMsg::TermUpdate(u) = m {
        sent.push(u.clone());
    }
    Ok(())
}

fn feed(state: &SharedTerm, bytes: &[u8]) {
    state.with(|s| s.feed(bytes, Instant::now(), &mut EventBatch::new()));
}

/// The one update a push wrote.
fn only(mut sent: Vec<TermUpdate>) -> TermUpdate {
    assert_eq!(sent.len(), 1, "{sent:?}");
    sent.remove(0)
}
/// Refuses updates of more than 3 rows; records the rest.
fn limited(sent: &mut Vec<TermUpdate>, m: &ServerMsg) -> io::Result<()> {
    let ServerMsg::TermUpdate(u) = m else {
        return Ok(());
    };
    if u.changed.len() > 3 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    sent.push(u.clone());
    Ok(())
}

mod damage;
mod failed_rows;
mod latency;
mod panics;
mod row_starts;
mod sync_update;
mod write_update;

#[test]
fn image_delivery_is_per_session_and_only_on_change() {
    let state = SharedTerm::new(TermState::new(10, 4, 0));
    let (mut v, mut s) = (visible(&state), scratch());
    feed(
        &state,
        b"\x1b_Ga=T,i=32,p=2,t=d,f=24,s=1,v=1,c=1,r=1,C=1;/wAA\x1b\\",
    );
    let shown = only(push_view(&mut v, &mut s, 1, &mut record))
        .images
        .expect("image shown");
    assert_eq!(shown.sources[0].data.as_ref(), [255, 0, 0]);
    feed(&state, b"\x1b[3;1Htext");
    assert!(
        only(push_view(&mut v, &mut s, 2, &mut record))
            .images
            .is_none()
    );
    let mut second = visible(&state);
    second.primary = false;
    let frames = push_view(&mut second, &mut s, 3, &mut limited);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].images.as_deref(), Some(&*shown));
    assert!(frames[1].images.is_none());
    assert!(
        only(push_view(&mut second, &mut s, 4, &mut record))
            .images
            .is_none()
    );
    let mut reconnect = visible(&state);
    assert_eq!(
        only(push_view(&mut reconnect, &mut s, 5, &mut record))
            .images
            .as_deref(),
        Some(&*shown)
    );
    feed(&state, b"\x1b_Ga=d,d=A\x1b\\");
    let cleared = only(push_view(&mut v, &mut s, 6, &mut record))
        .images
        .expect("placements cleared");
    assert!(cleared.placements.is_empty());
    assert!(cleared.sources.is_empty());
}

#[test]
fn animation_changes_reach_each_window_without_resending_on_typing() {
    let state = SharedTerm::new(TermState::new(10, 4, 0));
    let (mut v, mut s) = (visible(&state), scratch());
    let mut push = |v: &mut Visible, seq| only(push_view(v, &mut s, seq, &mut record)).images;
    feed(
        &state,
        b"\x1b_Ga=T,i=32,p=1,f=24,s=1,v=1,c=1,r=1,C=1;/wAA\x1b\\",
    );
    let original = push(&mut v, 1).unwrap();
    feed(&state, b"\x1b_Ga=f,i=32,f=24,s=1,v=1;AP8A\x1b\\");
    let added = push(&mut v, 2).unwrap();
    assert_eq!(original.placements, added.placements);
    assert_eq!(added.sources[0].animation.as_ref().unwrap().frames.len(), 2);
    feed(&state, b"\x1b_Ga=a,i=32,s=3,c=2\x1b\\");
    let running = push(&mut v, 3).unwrap();
    assert_eq!(running.sources[0].animation.as_ref().unwrap().current, 1);
    assert_ne!(added, running);
    feed(&state, b"\x1b[3;1Htext");
    assert!(push(&mut v, 4).is_none());
    assert_eq!(push(&mut visible(&state), 5).unwrap(), running);
    feed(&state, b"\x1b_Ga=d,d=f,i=32,r=2\x1b\\");
    let removed = push(&mut v, 6).unwrap();
    assert_ne!(running, removed);
}
