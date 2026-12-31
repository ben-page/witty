//! A session's pushes: one paced batch of terminal updates. Each visible terminal with damage is snapshotted
//! under its lock, its rows encoded outside it and written as one `TermUpdate`; a panic in one terminal's
//! snapshot or encode is contained here.

use std::any::Any;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::time::{Duration, Instant};

use witty_core::TerminalId;
use witty_protocol::{EncodedRow, Pos, RowBuilder, ServerMsg, TermUpdate, write_msg};
use witty_term::ports::TermGuard;
use witty_term::{DamageKind, RawRows, encode_rows};

use super::{Session, Visible, lock_responsive};
use crate::latency::KeyStamps;

/// Buffers reused by every push; the encoded rows are encoded over (a one-row
/// 200x50 update took 2.60 µs instead of 5.87). Not allocation-free: each
/// frame is built in a fresh buffer by `write_msg` (a kept buffer measured
/// 1.72 µs against `write_msg`'s 1.90 on a one-row 200x50 frame, B/A 0.90, not
/// separated: too little for a new public function), and encoding allocates past
/// what the last update's rows held: a run or a row more than they had, and a
/// string per cell with zero-width characters.
pub(super) struct Scratch {
    rows: Vec<u16>,
    raw: RawRows,
    builder: RowBuilder,
    encoded: Vec<EncodedRow>,
    /// Row starts: the last snapshot's when its update carried none, else a
    /// buffer recycled from an update written (see `Visible::written`).
    row_starts: Vec<Pos>,
    /// The failed commands' rows, recycled the same way.
    failed_rows: Vec<u16>,
}

impl Scratch {
    pub(super) fn new() -> Self {
        Self {
            rows: Vec::new(),
            raw: RawRows::new(),
            builder: RowBuilder::new(),
            encoded: Vec::new(),
            row_starts: Vec::new(),
            failed_rows: Vec::new(),
        }
    }
}

/// Keep only placement and animation metadata after transmission.
pub(super) struct SentImages {
    placements: Vec<witty_protocol::ImagePlacement>,
    revisions: Vec<(u64, u64)>,
}

fn revisions(snapshot: &witty_protocol::ImageSnapshot) -> impl Iterator<Item = (u64, u64)> + '_ {
    snapshot
        .sources
        .iter()
        .filter_map(|s| Some((s.id, s.animation.as_ref()?.revision)))
}

impl Visible {
    /// A newly shown terminal always replaces any cached images, including with an empty set.
    /// Compare placements and revisions without comparing or keeping the encoded pixels.
    fn omit_unchanged_images(&self, update: &mut TermUpdate) {
        let placements = update
            .images
            .as_deref()
            .map_or(&[][..], |i| &i.placements[..]);
        if self.sent_images.as_ref().is_some_and(|sent| {
            sent.placements == placements
                && update
                    .images
                    .as_deref()
                    .into_iter()
                    .flat_map(revisions)
                    .eq(sent.revisions.iter().copied())
        }) {
            update.images = None;
        } else if update.images.is_none() {
            update.images = Some(Box::default());
        }
    }

    /// After an update of this terminal went to the writer (`out`): the row
    /// starts it carried become the last sent if any of its frames was
    /// written (every frame of a split update carries the same ones), and a
    /// dropped row asks for a full update, which carries them again. The
    /// buffer not kept goes to `spare`, for the next snapshot. The failed
    /// commands' rows are kept the same way.
    fn written(&mut self, out: &mut WriteOutcome, spare: &mut Scratch) {
        if let Some(starts) = out.row_starts.take() {
            spare.row_starts = if out.written > 0 {
                std::mem::replace(&mut self.sent_starts, starts)
            } else {
                starts
            };
        }
        if let Some(failed) = out.failed_rows.take() {
            spare.failed_rows = if out.written > 0 {
                std::mem::replace(&mut self.sent_failed, failed)
            } else {
                failed
            };
        }
        if let Some(placements) = out.images.take() {
            self.sent_images = Some(placements);
        }
        if let Some(colors) = out.colors.take() {
            self.sent_colors = Some(colors);
        }
        if out.dropped {
            self.needs_full = true;
        }
    }
}

impl Session {
    /// Pushes every pending terminal as one paced batch sharing `seq`.
    pub(super) fn push(&mut self, now: Duration) -> io::Result<()> {
        self.push_with(now, &mut snapshot)
    }

    /// [`push`](Self::push) with any snapshot of one terminal, so a panic in
    /// it can be tested.
    pub(super) fn push_with(&mut self, now: Duration, snap: &mut impl Snapshot) -> io::Result<()> {
        let seq = self.seq + 1;
        // One reading for the push: the epoch plus the iteration's `now`, so
        // every terminal's snapshot sees the same time.
        let at = self.epoch + now;
        let mut sent = false;
        let mut result = Ok(());
        let mut pending = std::mem::take(&mut self.pending);
        let mut retry = Vec::new();
        for id in pending.drain(..) {
            match self.push_terminal(id, seq, at, snap, &mut sent) {
                Ok(Pushed::Done) => {}
                Ok(Pushed::Retry) => retry.push(id),
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        pending.clear();
        pending.append(&mut retry);
        self.pending = pending;
        if sent {
            self.seq = seq;
            self.pacer.pushed(seq, now);
        }
        result
    }

    /// One terminal's step of a push (batch `seq`): locks it, takes its
    /// snapshot and writes the update; `sent` is set when something was
    /// written. A terminal no longer visible is skipped.
    fn push_terminal(
        &mut self,
        id: TerminalId,
        seq: u64,
        now: Instant,
        snap: &mut impl Snapshot,
        sent: &mut bool,
    ) -> io::Result<Pushed> {
        let Some(v) = self.visible.iter_mut().find(|v| v.id == id) else {
            return Ok(Pushed::Done);
        };
        // Only a query's wait gives up, and this wait is not one; were it
        // to, the terminal's damage stays pending, never dropped. Were this
        // ever reached it would busy-loop on a zero wait: it is unreachable,
        // as `lock_responsive` returns `Ok(None)` only for queries.
        let Some(guard) = lock_responsive(
            &v.state,
            &mut self.stream,
            &self.out,
            &mut self.deferred,
            &mut self.line,
            None,
        )?
        else {
            return Ok(Pushed::Retry);
        };
        // Asked under the terminal's lock (see `crate::damage`).
        let primary = self.damage.is_primary(v.id);
        if primary && !v.primary {
            v.needs_full = true;
        }
        v.primary = primary;
        let full = (
            &mut v.needs_full,
            &mut v.seen_releases,
            primary,
            v.sent_starts.as_slice(),
            v.sent_colors.as_deref(),
            v.sent_failed.as_slice(),
        );
        // Under the terminal's lock, before its state is read.
        let queued = self.latency.on().then(witty_platform::monotonic_ns);
        let id = v.id;
        // Contained so one terminal's bug does not end this window's
        // session. What a panic leaves is safe to touch: the terminal's
        // lock (`SharedTerm`) unlocks on unwind and does
        // not poison, and this session never reads the terminal again;
        // `needs_full` belongs to its entry, which is dropped; and the
        // reused buffers are replaced (`skip_panicked`).
        let snapped = panic::catch_unwind(AssertUnwindSafe(|| {
            snap(guard, id, full, seq, now, &mut self.scratch)
        }));
        let mut update = match snapped {
            Ok(Some(update)) => update,
            Ok(None) => return Ok(Pushed::Done),
            Err(p) => {
                self.skip_panicked(id, &*p);
                return Ok(Pushed::Done);
            }
        };
        v.omit_unchanged_images(&mut update);
        self.write_pushed(id, update, seq, queued, sent)?;
        Ok(Pushed::Done)
    }

    /// Writes terminal `id`'s `update` of batch `seq` (snapshotted at
    /// `queued`, for the latency trace); `sent` is set when something was
    /// written.
    fn write_pushed(
        &mut self,
        id: TerminalId,
        update: TermUpdate,
        seq: u64,
        queued: Option<u64>,
        sent: &mut bool,
    ) -> io::Result<()> {
        let mut out = WriteOutcome::default();
        let rows = write_update(&mut self.stream, update, &mut out, &mut |w, m| {
            write_msg(w, m)
        })?;
        // Keep the row buffer for the next push.
        self.scratch.encoded = rows;
        *sent |= out.written > 0;
        if let Some(v) = self.visible.iter_mut().find(|v| v.id == id) {
            v.written(&mut out, &mut self.scratch);
        }
        if let Some(queued) = queued
            && out.written > 0
        {
            trace_answer(&self.latency, id, seq, queued);
        }
        Ok(())
    }

    /// After terminal `t`'s snapshot panicked: forgets the reused buffers
    /// and stops reading `t`.
    fn skip_panicked(&mut self, t: TerminalId, panic: &(dyn Any + Send)) {
        // The panic may have left any reused buffer half-written (rows
        // taken, a builder in the middle of a row): the next snapshot starts
        // from empty ones, as the first push did.
        self.scratch = Scratch::new();
        self.stop_reading(t, "snapshot", panic);
    }
}

/// Logs the key that the update of `t` with `seq`, snapshotted at `queued`
/// and just written, answered, if any: one line per key (see
/// `crate::latency`).
fn trace_answer(latency: &KeyStamps, t: TerminalId, seq: u64, queued: u64) {
    if let Some(key) = latency.answer(t, queued) {
        let pushed = witty_platform::monotonic_ns();
        tracing::info!(
            target: "witty_latency",
            t = t.get(),
            seq,
            key,
            queued,
            pushed,
            "key answered"
        );
    }
}

/// What [`write_update`] did.
#[derive(Default)]
struct WriteOutcome {
    /// A row too large to frame was dropped.
    dropped: bool,
    /// Frames written.
    written: u32,
    /// The row starts the update carried (`None` when it carried none),
    /// handed back for reuse.
    row_starts: Option<Vec<Pos>>,
    /// The failed commands' rows it carried, handed back too.
    failed_rows: Option<Vec<u16>>,
    images: Option<SentImages>,
    colors: Option<Box<witty_protocol::ScreenColors>>,
}

/// Writes `update`, splitting it in halves while a frame is too large
/// (`InvalidData`). Every part keeps the same `seq` (duplicate acks are
/// ignored); the parts are partial (`full == false`) and together carry every
/// row. A single row that cannot fit is logged and dropped, and sets
/// `out.dropped`. `out.written` counts frames that reached the wire. Other errors propagate. Returns the row buffer for reuse.
fn write_update<W>(
    w: &mut W,
    update: TermUpdate,
    out: &mut WriteOutcome,
    write: &mut dyn FnMut(&mut W, &ServerMsg) -> io::Result<()>,
) -> io::Result<Vec<EncodedRow>> {
    let msg = ServerMsg::TermUpdate(update);
    let written = write(w, &msg);
    let ServerMsg::TermUpdate(mut u) = msg else {
        return Ok(Vec::new());
    };
    match written {
        Ok(()) => {
            out.written += 1;
            if let Some(images) = u.images.take() {
                out.images = Some(SentImages {
                    revisions: revisions(&images).collect(),
                    placements: images.placements.into_vec(),
                });
            }
            if let Some(colors) = u.colors.take() {
                out.colors = Some(colors);
            }
            out.row_starts = std::mem::take(&mut u.row_starts);
            out.failed_rows = std::mem::take(&mut u.failed_rows);
            Ok(u.changed)
        }
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            if u.changed.len() < 2 {
                tracing::warn!(terminal = u.term.0, error = %e, "update dropped");
                out.dropped = true;
                out.row_starts = std::mem::take(&mut u.row_starts);
                out.failed_rows = std::mem::take(&mut u.failed_rows);
                u.changed.clear();
                return Ok(u.changed);
            }
            let tail = u.changed.split_off(u.changed.len() / 2);
            // `TermUpdate` is non-exhaustive: copy the header, then swap rows.
            let head = std::mem::take(&mut u.changed);
            let images = u.images.take();
            let mut second = u.clone();
            u.images = images;
            second.changed = tail;
            second.full = false;
            u.changed = head;
            u.full = false;
            let mut head = write_update(w, u, out, write)?;
            let mut tail = write_update(w, second, out, write)?;
            head.append(&mut tail);
            Ok(head)
        }
        Err(e) => Err(e),
    }
}

/// How one terminal's step of a push ended (an error ends the push).
enum Pushed {
    Done,
    /// Its damage stays pending for the next push.
    Retry,
}

/// State of the view making a snapshot, including the last successful palette.
pub(super) type SnapshotState<'a> = (
    &'a mut bool,
    &'a mut Option<u64>,
    bool,
    &'a [Pos],
    Option<&'a witty_protocol::ScreenColors>,
    &'a [u16],
);

/// One terminal's snapshot, as [`snapshot`] takes it.
pub(super) trait Snapshot:
    FnMut(
    TermGuard<'_>,
    TerminalId,
    SnapshotState<'_>,
    u64,
    Instant,
    &mut Scratch,
) -> Option<TermUpdate>
{
}

impl<F> Snapshot for F where
    F: FnMut(
        TermGuard<'_>,
        TerminalId,
        SnapshotState<'_>,
        u64,
        Instant,
        &mut Scratch,
    ) -> Option<TermUpdate>
{
}

/// Takes the terminal's damage and copies the changed rows under its lock
/// (`st`), then encodes them outside it. `None` if nothing changed. A
/// session that is not the terminal's damage consumer (`primary`, see
/// `crate::damage`) copies every row and leaves the damage alone.
/// `seen_releases` is the session's last value of `sync_releases` (`None`
/// before its first snapshot: no released frame is owed); `now` is
/// the time a synchronized update's deadline is measured against; while one
/// holds the terminal nothing is sent, not even a full update the session
/// owes (`needs_full` stays set). The update carries the row starts when it
/// is full or they differ from `sent_starts`, the last this session wrote for
/// the terminal; otherwise `None`. So do the failed commands' rows, against
/// `sent_failed`.
fn snapshot(
    mut st: TermGuard<'_>,
    id: TerminalId,
    (needs_full, seen_releases, primary, sent_starts, sent_colors, sent_failed): SnapshotState<'_>,
    seq: u64,
    now: Instant,
    s: &mut Scratch,
) -> Option<TermUpdate> {
    let (cols, rows) = st.size();
    let kind = if primary {
        st.take_damage(now, &mut s.rows)
    } else if st.sync_deadline().is_some_and(|deadline| deadline > now)
        && seen_releases.is_none_or(|seen| seen == st.sync_releases())
    {
        // Mid synchronized update: keep the previous frame, as
        // `take_damage` does; its end marks the terminal again. An
        // overdue deadline is no longer a hold, and an update released
        // since this session's last snapshot owes it a frame even if
        // another has begun (a session with no snapshot yet is owed none).
        DamageKind::None
    } else {
        // Another session may take the damage: every row, damage untouched.
        s.rows.clear();
        s.rows.extend(0..rows);
        DamageKind::Full
    };
    // After `take_damage`, which may release an overdue update itself.
    *seen_releases = Some(st.sync_releases());
    // Still mid synchronized update with no frame owed: a full update this
    // session owes waits too (`needs_full` stays), or it would show the
    // half-drawn frame. The update's end, or the reader's flush at its
    // deadline, marks the terminal again.
    if kind == DamageKind::None && st.sync_deadline().is_some_and(|deadline| deadline > now) {
        return None;
    }
    if *needs_full {
        s.rows.clear();
        s.rows.extend(0..rows);
    } else if kind == DamageKind::None {
        return None;
    }
    let full = *needs_full || kind == DamageKind::Full;
    st.snapshot_rows(&s.rows, &mut s.raw);
    let cursor = st.cursor();
    let modes = st.modes();
    let viewport_offset = st.viewport_offset();
    let history = st.history();
    st.row_starts(&mut s.row_starts);
    st.failed_rows(&mut s.failed_rows);
    let oldest = st.oldest();
    let images = st.visible_images();
    let colors = if full {
        st.screen_colors(sent_colors)
    } else {
        None
    };
    drop(st);
    *needs_full = false;
    // Compared outside the lock. Left in the scratch when unchanged.
    let row_starts =
        (full || s.row_starts != sent_starts).then(|| std::mem::take(&mut s.row_starts));
    let failed_rows =
        (full || s.failed_rows != sent_failed).then(|| std::mem::take(&mut s.failed_rows));
    // The rows of the update last written are encoded over, their storage reused.
    encode_rows(&s.raw, &mut s.builder, &mut s.encoded);
    Some(TermUpdate {
        term: id.into(),
        seq,
        cols,
        rows,
        changed: std::mem::take(&mut s.encoded),
        full,
        cursor,
        modes,
        viewport_offset,
        history,
        row_starts,
        oldest,
        images,
        colors,
        failed_rows,
    })
}

#[cfg(test)]
mod clock_tests;
#[cfg(test)]
mod tests;
