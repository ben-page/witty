//! Recently closed, the saved workspace layouts and the messages between agents are written on their own
//! thread: a slow disk (`fsync`, rename) must never stall the router
//! (standards §1.4).

use std::cell::Cell;
use std::convert::Infallible;
use std::io;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use witty_core::messaging::SavedMailbox;
use witty_core::{
    LayoutStore, MailboxStore, NewerOnce, SavedLayout, SessionRecord, SessionStore, StoreError,
};

use crate::join::{Joined, join_within};

/// How long a finishing server waits for its last saves of Recently closed, the layouts and the messages.
pub const STORE_WAIT: Duration = Duration::from_secs(5);

/// One save for the writer thread.
enum Save {
    Recent(Vec<SessionRecord>),
    Layout(SavedLayout),
    /// The sender, if any, is told whether this save, or a newer one that took its place, is on disk.
    Mailbox(Box<SavedMailbox>, Option<Sender<bool>>),
    /// Answered once every save queued before it is written.
    Flush(Sender<()>),
    /// Answered with the layouts on disk, once every save queued before it is written.
    Load(Sender<Result<SavedLayout, StoreError>>),
    /// The same with the messages on disk.
    LoadMailbox(Sender<Result<SavedMailbox, StoreError>>),
}

/// Writes Recently closed lists to a [`SessionStore`], saved workspace layouts to a [`LayoutStore`] and the
/// messages between agents to a [`MailboxStore`] on the `witty-persist` thread. Saves queue
/// without blocking; a newer save of a kind replaces an older one of that
/// kind that has not been written yet.
pub(crate) struct PersistWriter {
    tx: Option<Sender<Save>>,
    /// The loss of the thread was logged.
    lost_reported: Cell<bool>,
    thread: Option<thread::JoinHandle<()>>,
    /// Disconnected once the thread has ended (nothing is ever sent).
    ended: Receiver<Infallible>,
    /// How long [`finish`](Self::finish) waits for the last save.
    wait: Duration,
}

impl PersistWriter {
    /// Starts the writer thread, which owns `store`, `layouts` and `mailbox`.
    /// [`finish`](Self::finish) waits at most `wait` for the last saves.
    ///
    /// # Errors
    /// The thread could not be started.
    pub(crate) fn spawn(
        store: Box<dyn SessionStore>,
        layouts: Box<dyn LayoutStore>,
        mailbox: Box<dyn MailboxStore>,
        wait: Duration,
    ) -> io::Result<Self> {
        let (tx, rx) = unbounded::<Save>();
        let (ended_tx, ended) = bounded::<Infallible>(0);
        let thread = thread::Builder::new()
            .name("witty-persist".into())
            .spawn(move || {
                // Dropped last, also on a panic: the store has gone first.
                let _ended = ended_tx;
                let (store, layouts, mailbox) = (store, layouts, mailbox);
                let (newer, newer_layouts) = (NewerOnce::new(), NewerOnce::new());
                let newer_mailbox = NewerOnce::new();
                // `recv` fails once the queue is closed and empty.
                while let Ok(first) = rx.recv() {
                    // Only the newest save of each kind matters.
                    let (mut recent, mut layout, mut flushes) = (None, None, Vec::new());
                    let (mut mail, mut mail_told) = (None, Vec::new());
                    let mut loads = Vec::new();
                    let save_mail = |m: &SavedMailbox, told: &mut Vec<Sender<bool>>| {
                        let saved = save_mailbox_logged(&*mailbox, &newer_mailbox, m);
                        for told in told.drain(..) {
                            let _ = told.send(saved);
                        }
                    };
                    for save in std::iter::once(first).chain(rx.try_iter()) {
                        match save {
                            Save::Recent(items) => recent = Some(items),
                            Save::Layout(l) => layout = Some(l),
                            Save::Mailbox(m, told) => {
                                mail = Some(m);
                                mail_told.extend(told);
                            }
                            Save::Flush(done) => flushes.push(done),
                            Save::Load(answer) => loads.push(answer),
                            // At once: a save queued after it may replace what nobody has read.
                            Save::LoadMailbox(answer) => {
                                if let Some(m) = mail.take() {
                                    save_mail(&m, &mut mail_told);
                                }
                                // Nobody takes it once the wait for it is over.
                                if answer.send(mailbox.load()).is_err() {
                                    mailbox.keep_unused();
                                }
                            }
                        }
                    }
                    if let Some(items) = recent {
                        save_logged(&*store, &newer, &items);
                    }
                    if let Some(l) = layout {
                        save_layout_logged(&*layouts, &newer_layouts, &l);
                    }
                    if let Some(m) = mail {
                        save_mail(&m, &mut mail_told);
                    }
                    for done in flushes {
                        let _ = done.send(());
                    }
                    for answer in loads {
                        let _ = answer.send(layouts.load());
                    }
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            lost_reported: Cell::new(false),
            thread: Some(thread),
            ended,
            wait,
        })
    }

    /// Queues `items` (newest first) to be written. Never blocks.
    pub(crate) fn save(&self, items: Vec<SessionRecord>) {
        self.queue(Save::Recent(items));
    }

    /// Queues the workspace layouts to be written. Never blocks.
    pub(crate) fn save_layout(&self, layout: SavedLayout) {
        self.queue(Save::Layout(layout));
    }

    /// Queues the messages between agents to be written. Never blocks.
    pub(crate) fn save_mailbox(&self, mailbox: SavedMailbox) {
        self.queue(Save::Mailbox(Box::new(mailbox), None));
    }

    /// The same for the last save. The receiver gets whether it is on disk once that is known, and is disconnected when
    /// the writer is gone.
    pub(crate) fn save_mailbox_last(&self, mailbox: SavedMailbox) -> Receiver<bool> {
        let (told, saved) = bounded(1);
        self.queue(Save::Mailbox(Box::new(mailbox), Some(told)));
        saved
    }

    /// A receiver that gets one message once every save queued before this call is written (or failed, logged).
    /// Disconnected instead when the writer is gone. Never blocks.
    pub(crate) fn flushed(&self) -> Receiver<()> {
        let (done, flushed) = bounded(1);
        self.queue(Save::Flush(done));
        flushed
    }

    /// Reads from disk on the writer thread, after every save queued before: for an upgrade's new server. Callable from
    /// any thread.
    pub(crate) fn loader(&self) -> Loader {
        Loader(self.tx.clone())
    }

    fn queue(&self, save: Save) {
        if let Some(tx) = &self.tx {
            // The queue is only closed once the thread has ended: after
            // `finish`, or because a store `save` panicked.
            if tx.send(save).is_err() && !self.lost_reported.replace(true) {
                tracing::error!("the persist thread is gone; nothing more is saved");
            }
        }
    }

    /// Closes the queue and waits for the last save to be written, at most
    /// the wait it was spawned with: a store that does not finish by then is
    /// left running, logged at `error`. Idempotent.
    pub(crate) fn finish(&mut self) {
        self.tx = None;
        let Some(t) = self.thread.take() else {
            return;
        };
        match join_within(&self.ended, Some(t), self.wait) {
            Joined::Ended { panicked: true } => tracing::error!("the persist thread panicked"),
            Joined::Ended { panicked: false } => {}
            Joined::TimedOut => tracing::error!(
                wait = ?self.wait,
                "the last save did not finish in time; Recently closed, the layouts or the messages may be stale"
            ),
        }
    }
}

/// Reads what is on disk on the persist thread ([`PersistWriter::loader`]).
pub(crate) struct Loader(Option<Sender<Save>>);

impl Loader {
    /// The layouts, which the new server restores when the older one sent none (ADR-0037, fallback step 3), waiting at
    /// most `wait` for the writer thread. `Err` says why there are none.
    pub(crate) fn layouts(&self, wait: Duration) -> Result<SavedLayout, String> {
        self.ask(Save::Load, "layouts", wait)
    }

    /// The messages between agents, as [`layouts`](Self::layouts) reads the layouts.
    pub(crate) fn mailbox(&self, wait: Duration) -> Result<SavedMailbox, String> {
        self.ask(Save::LoadMailbox, "messages", wait)
    }

    fn ask<T>(
        &self,
        load: impl FnOnce(Sender<Result<T, StoreError>>) -> Save,
        what: &str,
        wait: Duration,
    ) -> Result<T, String> {
        // No room: the writer thread knows then whether its answer was taken.
        let (answer, loaded) = bounded(0);
        let sent = self.0.as_ref().map(|tx| tx.send(load(answer)));
        if !matches!(sent, Some(Ok(()))) {
            return Err("the persist thread is gone".to_owned());
        }
        match loaded.recv_timeout(wait) {
            Ok(loaded) => loaded.map_err(|e| e.to_string()),
            Err(_) => Err(format!("the {what} were not read within {wait:?}")),
        }
    }
}

/// Runs `save`, and once more after an I/O failure. A persistent failure must still let other saves through.
fn retried(what: &str, save: impl Fn() -> Result<(), StoreError>) -> Result<(), StoreError> {
    match save() {
        Err(e @ StoreError::Io { .. }) => {
            tracing::debug!(error = %e, "retrying the save of {what}");
            save()
        }
        result => result,
    }
}

/// Saves `items`, trying again before the following layout can drop the only copy of a session that failed to start.
fn save_logged(store: &dyn SessionStore, newer: &NewerOnce, items: &[SessionRecord]) {
    if let Err(e) = retried("Recently closed", || store.save(items)) {
        if newer.is_first(&e) {
            tracing::warn!(error = %e, "could not save Recently closed, sessions may be lost");
        } else {
            tracing::debug!(error = %e, "could not save Recently closed");
        }
    }
}

/// Saves `layout`; a refusal is logged as [`save_logged`] logs one.
fn save_layout_logged(store: &dyn LayoutStore, newer: &NewerOnce, layout: &SavedLayout) {
    if let Err(e) = store.save(layout) {
        if newer.is_first(&e) {
            tracing::warn!(error = %e, "could not save the workspace layouts");
        } else {
            tracing::debug!(error = %e, "could not save the workspace layouts");
        }
    }
}

/// Saves `mailbox` as [`save_logged`] saves its list. Whether it is on disk.
fn save_mailbox_logged(
    store: &dyn MailboxStore,
    newer: &NewerOnce,
    mailbox: &SavedMailbox,
) -> bool {
    let saved = retried("the messages between agents", || store.save(mailbox));
    if let Err(e) = &saved {
        if newer.is_first(e) {
            tracing::warn!(error = %e, "could not save the messages between agents");
        } else {
            tracing::debug!(error = %e, "could not save the messages between agents");
        }
    }
    saved.is_ok()
}

impl Drop for PersistWriter {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use std::sync::{Arc, Mutex};

    use crossbeam_channel::{Receiver, Sender, bounded};
    use witty_core::{SavedWorkspace, SessionId, StoreError, UnixSeconds};

    use super::*;
    use crate::NoMailbox;
    use crate::router::test_support::{LIVENESS, capture_logs};

    type Seen = Arc<Mutex<Vec<Vec<SessionRecord>>>>;

    fn rec(n: u64) -> Vec<SessionRecord> {
        vec![SessionRecord {
            id: SessionId::from(n),
            cwd: None,
            title: format!("s{n}"),
            closed_at_unix: UnixSeconds(n),
            last_command: None,
            agent: None,
            profile: None,
        }]
    }

    /// Records every save; the first blocks until `gate` sends.
    struct Store {
        seen: Seen,
        started: Sender<()>,
        gate: Receiver<()>,
    }

    impl SessionStore for Store {
        fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
            Ok(Vec::new())
        }
        fn save(&self, items: &[SessionRecord]) -> Result<(), StoreError> {
            let first = {
                let mut seen = self.seen.lock().expect("seen");
                seen.push(items.to_vec());
                seen.len() == 1
            };
            if first {
                let _ = self.started.send(());
                let _ = self.gate.recv();
            }
            Ok(())
        }
    }

    fn store() -> (Store, Seen, Receiver<()>, Sender<()>) {
        let seen: Seen = Arc::default();
        let (started_tx, started_rx) = bounded(1);
        let (gate_tx, gate_rx) = bounded(1);
        (
            Store {
                seen: Arc::clone(&seen),
                started: started_tx,
                gate: gate_rx,
            },
            seen,
            started_rx,
            gate_tx,
        )
    }

    /// Records every layout save.
    #[derive(Clone, Default)]
    struct Layouts(Arc<Mutex<Vec<SavedLayout>>>);

    impl LayoutStore for Layouts {
        fn load(&self) -> Result<SavedLayout, StoreError> {
            Ok(SavedLayout::default())
        }
        fn save(&self, layout: &SavedLayout) -> Result<(), StoreError> {
            self.0.lock().expect("layouts").push(layout.clone());
            Ok(())
        }
    }

    fn layout(name: &str) -> SavedLayout {
        SavedLayout {
            workspaces: vec![SavedWorkspace {
                id: None,
                name: name.into(),
                renamed: false,
                directory: None,
                repo: None,
                tabs: Vec::new(),
                active_tab: 0,
                scratch: None,
                shown: false,
            }],
        }
    }

    #[test]
    fn layouts_coalesce_beside_recently_closed() {
        let (store, seen, started, gate) = store();
        let layouts = Layouts::default();
        let mut w = PersistWriter::spawn(
            Box::new(store),
            Box::new(layouts.clone()),
            Box::new(NoMailbox),
            LONG,
        )
        .expect("spawn");
        w.save(rec(1));
        started.recv().expect("first save started");
        w.save_layout(layout("a"));
        w.save(rec(2));
        w.save_layout(layout("b"));
        gate.send(()).expect("release");
        w.finish();
        assert_eq!(*seen.lock().expect("seen"), vec![rec(1), rec(2)]);
        assert_eq!(*layouts.0.lock().expect("layouts"), vec![layout("b")]);
    }

    /// `flushed` answers once every save queued before it is written, and not before: an upgrade waits on it so a
    /// new server that reads the layouts from disk reads the ones it began with.
    #[test]
    fn flushed_answers_once_what_was_queued_before_is_written() {
        let (store, seen, started, gate) = store();
        let layouts = Layouts::default();
        let mut w = PersistWriter::spawn(
            Box::new(store),
            Box::new(layouts.clone()),
            Box::new(NoMailbox),
            LONG,
        )
        .expect("spawn");
        // Declared after the writer, so a failing assert drops it first: the writer's drop waits for the save it holds.
        let gate = gate;
        w.save(rec(1));
        started.recv().expect("first save started");
        w.save_layout(layout("a"));
        let flushed = w.flushed();
        assert!(flushed.try_recv().is_err(), "answered before the save ran");
        gate.send(()).expect("release");
        assert_eq!(flushed.recv_timeout(LIVENESS), Ok(()));
        assert_eq!(*layouts.0.lock().expect("layouts"), vec![layout("a")]);
        assert_eq!(*seen.lock().expect("seen"), vec![rec(1)]);
        w.finish();
        assert!(
            w.flushed().recv_timeout(LIVENESS).is_err(),
            "a finished writer answers nothing"
        );
    }

    /// Records every mailbox save, and one of [`UNUSED`] where what it gave was not used.
    #[derive(Clone, Default)]
    struct Mailboxes(Arc<Mutex<Vec<SavedMailbox>>>);

    const UNUSED: u64 = 999;

    impl MailboxStore for Mailboxes {
        fn load(&self) -> Result<SavedMailbox, StoreError> {
            let last = self.0.lock().expect("mailboxes").last().cloned();
            Ok(last.unwrap_or_default())
        }
        fn save(&self, mailbox: &SavedMailbox) -> Result<(), StoreError> {
            self.0.lock().expect("mailboxes").push(mailbox.clone());
            Ok(())
        }
        fn keep_unused(&self) {
            self.0.lock().expect("mailboxes").push(mailbox(UNUSED));
        }
    }

    fn mailbox(last_message: u64) -> SavedMailbox {
        SavedMailbox {
            last_message,
            ..SavedMailbox::default()
        }
    }

    /// What an upgrade's new server reads is what was saved last, not what it began with.
    #[test]
    fn the_messages_are_read_after_the_saves_queued_before() {
        let (store, _seen, _started, _gate) = store();
        let w = PersistWriter::spawn(
            Box::new(store),
            Box::new(Layouts::default()),
            Box::new(Mailboxes::default()),
            LONG,
        )
        .expect("spawn");
        w.save_mailbox(mailbox(3));
        assert_eq!(w.loader().mailbox(LIVENESS), Ok(mailbox(3)));
    }

    /// The disk was so slow that the server went on without its messages. Its next save must not replace them unseen,
    /// also where the writer comes to both at once.
    #[test]
    fn messages_read_too_late_are_kept_before_the_next_save() {
        let (store, _seen, started, gate) = store();
        let mailboxes = Mailboxes::default();
        let mut w = PersistWriter::spawn(
            Box::new(store),
            Box::new(Layouts::default()),
            Box::new(mailboxes.clone()),
            LONG,
        )
        .expect("spawn");
        // Declared after the writer, as above.
        let gate = gate;
        w.save(rec(1));
        started.recv().expect("first save started");
        w.save_mailbox(mailbox(1));
        assert!(w.loader().mailbox(Duration::from_millis(1)).is_err());
        w.save_mailbox(mailbox(2));
        gate.send(()).expect("release");
        w.finish();
        assert_eq!(
            *mailboxes.0.lock().expect("mailboxes"),
            [mailbox(1), mailbox(UNUSED), mailbox(2)]
        );
    }

    #[test]
    fn flushed_waits_for_the_mailbox() {
        let (store, _seen, started, gate) = store();
        let mailboxes = Mailboxes::default();
        let mut w = PersistWriter::spawn(
            Box::new(store),
            Box::new(Layouts::default()),
            Box::new(mailboxes.clone()),
            LONG,
        )
        .expect("spawn");
        // Declared after the writer, as above.
        let gate = gate;
        w.save(rec(1));
        started.recv().expect("first save started");
        w.save_mailbox(mailbox(1));
        w.save_mailbox(mailbox(2));
        let flushed = w.flushed();
        assert!(flushed.try_recv().is_err(), "answered before the save ran");
        gate.send(()).expect("release");
        assert_eq!(flushed.recv_timeout(LIVENESS), Ok(()));
        assert_eq!(*mailboxes.0.lock().expect("mailboxes"), vec![mailbox(2)]);
        w.finish();
    }

    /// The last save says whether it is on disk, also when a newer one was written in its place.
    #[test]
    fn the_last_mailbox_save_tells_whether_it_is_on_disk() {
        let (store, _seen, started, gate) = store();
        let mailboxes = Mailboxes::default();
        let mut w = PersistWriter::spawn(
            Box::new(store),
            Box::new(Layouts::default()),
            Box::new(mailboxes.clone()),
            LONG,
        )
        .expect("spawn");
        // Declared after the writer, as above.
        let gate = gate;
        w.save(rec(1));
        started.recv().expect("first save started");
        let saved = w.save_mailbox_last(mailbox(1));
        w.save_mailbox(mailbox(2));
        assert!(saved.try_recv().is_err(), "answered before the save ran");
        gate.send(()).expect("release");
        assert_eq!(saved.recv_timeout(LIVENESS), Ok(true));
        assert_eq!(*mailboxes.0.lock().expect("mailboxes"), vec![mailbox(2)]);
        w.finish();
        let gone = w.save_mailbox_last(mailbox(3)).recv_timeout(LIVENESS);
        assert!(gone.is_err(), "a finished writer saves nothing");
    }

    /// Refuses every layout save as a newer file refuses it.
    struct NewerLayouts;

    impl LayoutStore for NewerLayouts {
        fn load(&self) -> Result<SavedLayout, StoreError> {
            Ok(SavedLayout::default())
        }
        fn save(&self, _: &SavedLayout) -> Result<(), StoreError> {
            Err(StoreError::Newer {
                path: "layouts.json".into(),
                found: 9,
                supported: 1,
            })
        }
    }

    #[test]
    fn a_newer_layouts_file_is_warned_about_once() {
        let log = capture_logs(|| {
            let newer = NewerOnce::new();
            save_layout_logged(&NewerLayouts, &newer, &layout("a"));
            save_layout_logged(&NewerLayouts, &newer, &layout("b"));
        });
        assert_eq!(log.matches("WARN").count(), 1, "{log}");
        assert_eq!(log.matches("DEBUG").count(), 1, "{log}");
    }

    /// Longer than any test waits for: the store's wait never runs out in a
    /// test that does not mean it to.
    const LONG: Duration = Duration::from_secs(600);

    /// Runs `finish` twice on its own thread; `true` once both returned
    /// within [`LIVENESS`].
    fn finish_twice_returns(mut w: PersistWriter) -> bool {
        let (tx, rx) = bounded(1);
        thread::spawn(move || {
            w.finish();
            w.finish();
            let _ = tx.send(());
        });
        rx.recv_timeout(LIVENESS).is_ok()
    }

    #[test]
    fn the_recording_store_meets_the_store_contract() {
        use witty_core::conformance::{Retention, session_store_conformance};
        session_store_conformance(
            || {
                let (store, _seen, _started, gate) = store();
                // The first save blocks until the gate sends; open it before the suite runs.
                gate.send(()).expect("pre-release");
                store
            },
            Retention::Discards,
        );
    }

    #[test]
    fn saves_coalesce_to_the_latest() {
        let (store, seen, started, gate) = store();
        let mut w = PersistWriter::spawn(
            Box::new(store),
            Box::new(Layouts::default()),
            Box::new(NoMailbox),
            LONG,
        )
        .expect("spawn");
        w.save(rec(1));
        started.recv().expect("first save started");
        w.save(rec(2));
        w.save(rec(3));
        gate.send(()).expect("release");
        w.finish();
        assert_eq!(*seen.lock().expect("seen"), vec![rec(1), rec(3)]);
    }

    #[test]
    fn finish_writes_the_last_save() {
        let (store, seen, _started, gate) = store();
        gate.send(()).expect("pre-release");
        let mut w = PersistWriter::spawn(
            Box::new(store),
            Box::new(Layouts::default()),
            Box::new(NoMailbox),
            LONG,
        )
        .expect("spawn");
        w.save(rec(1));
        w.finish();
        w.finish();
        assert_eq!(*seen.lock().expect("seen"), vec![rec(1)]);
    }

    #[test]
    fn finish_gives_up_on_a_store_that_never_returns() {
        let (store, seen, started, gate) = store();
        let w = PersistWriter::spawn(
            Box::new(store),
            Box::new(Layouts::default()),
            Box::new(NoMailbox),
            Duration::from_millis(50),
        )
        .expect("spawn");
        w.save(rec(1));
        started.recv().expect("first save started");
        // The gate is never opened while `finish` waits: the save never
        // returns.
        assert!(finish_twice_returns(w), "finish waited on the store");
        assert_eq!(*seen.lock().expect("seen"), vec![rec(1)]);
        drop(gate);
    }

    #[test]
    fn finish_waits_for_a_save_that_ends_within_the_wait() {
        let (store, seen, started, gate) = store();
        let w = PersistWriter::spawn(
            Box::new(store),
            Box::new(Layouts::default()),
            Box::new(NoMailbox),
            LONG,
        )
        .expect("spawn");
        w.save(rec(1));
        started.recv().expect("first save started");
        w.save(rec(2));
        // Opened while `finish` may already be waiting: the save in flight
        // and the queued one are both written before it returns.
        let release = thread::spawn(move || gate.send(()).expect("release"));
        assert!(finish_twice_returns(w), "finish returned");
        release.join().expect("release thread");
        assert_eq!(*seen.lock().expect("seen"), vec![rec(1), rec(2)]);
    }

    /// Record the order of both stores' writes while only Recently closed fails.
    #[derive(Clone)]
    struct Fault {
        writes: Sender<&'static str>,
        failure: fn() -> StoreError,
    }

    impl SessionStore for Fault {
        fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
            Ok(Vec::new())
        }
        fn save(&self, _: &[SessionRecord]) -> Result<(), StoreError> {
            self.writes.send("recent").expect("record recent");
            Err((self.failure)())
        }
    }

    impl LayoutStore for Fault {
        fn load(&self) -> Result<SavedLayout, StoreError> {
            Ok(SavedLayout::default())
        }
        fn save(&self, _: &SavedLayout) -> Result<(), StoreError> {
            self.writes.send("layout").expect("record layout");
            Ok(())
        }
    }

    /// The first layout follows the attempts at Recently closed. A later layout still
    /// reaches disk and neither a flush nor shutdown waits for a permanent fault to clear.
    fn writes_despite(failure: fn() -> StoreError) -> Vec<&'static str> {
        let (writes, seen) = unbounded();
        let fault = Fault { writes, failure };
        let w = PersistWriter::spawn(
            Box::new(fault.clone()),
            Box::new(fault),
            Box::new(NoMailbox),
            LIVENESS,
        )
        .expect("spawn");
        w.save(rec(1));
        w.save_layout(layout("first"));
        assert_eq!(w.flushed().recv_timeout(LIVENESS), Ok(()));
        w.save_layout(layout("later"));
        assert!(finish_twice_returns(w), "the writer did not finish");
        seen.try_iter().collect()
    }

    #[test]
    fn a_persistent_recent_write_error_gets_one_retry_before_layouts_continue() {
        let writes = writes_despite(|| StoreError::Io {
            action: "write",
            path: "recently-closed.json".into(),
            source: Box::new(io::Error::other("always fails")),
        });
        assert_eq!(writes, ["recent", "recent", "layout", "layout"]);
    }

    #[test]
    fn a_recent_write_refusal_is_not_retried() {
        let writes = writes_despite(|| StoreError::Newer {
            path: "recently-closed.json".into(),
            found: 2,
            supported: 1,
        });
        assert_eq!(writes, ["recent", "layout", "layout"]);
    }

    /// Refuses every save as a newer file refuses it.
    struct NewerStore;

    impl SessionStore for NewerStore {
        fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
            Ok(Vec::new())
        }
        fn save(&self, _: &[SessionRecord]) -> Result<(), StoreError> {
            Err(StoreError::Newer {
                path: "recent.json".into(),
                found: 9,
                supported: 1,
            })
        }
    }

    #[test]
    fn a_newer_store_file_is_warned_about_once() {
        let log = capture_logs(|| {
            let newer = NewerOnce::new();
            save_logged(&NewerStore, &newer, &rec(1));
            save_logged(&NewerStore, &newer, &rec(2));
        });
        assert_eq!(log.matches("WARN").count(), 1, "{log}");
        assert_eq!(log.matches("DEBUG").count(), 1, "{log}");
    }
}
