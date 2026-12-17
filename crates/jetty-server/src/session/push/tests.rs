use super::super::test_support::lock;
use super::*;
use crate::client::{QueueBudget, SharedStream, Shown, outbox};
use crate::damage::ClientDamage;
use crate::router::RouterMsg;
use crossbeam_channel::{bounded, unbounded};
use jetty_core::WindowId;
use jetty_platform::{accept, connect_at, listen_at, set_read_timeout};
use jetty_protocol::FrameReader;
use jetty_term::EventBatch;
use jetty_term::TermState;
use jetty_term::ports::SharedTerm;
use std::sync::Arc;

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
        ),
        seq,
        Instant::now(),
        s,
    );
    let Some(update) = snapped else {
        return Vec::new();
    };
    let mut sent = Vec::new();
    let mut out = WriteOutcome::default();
    s.encoded = write_update(&mut sent, update, &mut out, write).expect("no write error");
    v.written(&mut out, &mut s.row_starts);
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
mod latency;
mod panics;
mod row_starts;
mod sync_update;
mod write_update;
