use std::sync::{Arc, Mutex};

use super::*;
use crate::TrayError;
use crate::model::{Notification, Shown};
use crate::ports::{Notifier, ShownStore};

/// A store in memory; its clones share the entries.
#[derive(Clone, Default)]
struct MemStore(Arc<Mutex<Vec<(u32, String)>>>);

impl MemStore {
    fn with(entries: &[(u32, &str)]) -> Self {
        let s = Self::default();
        *s.0.lock().unwrap() = entries.iter().map(|&(i, s)| (i, s.to_owned())).collect();
        s
    }

    fn entries(&self) -> Vec<(u32, String)> {
        self.0.lock().unwrap().clone()
    }
}

impl ShownStore for MemStore {
    fn load(&self) -> Vec<(u32, String)> {
        self.entries()
    }

    fn save(&self, shown: &[(u32, String)]) -> Result<(), TrayError> {
        *self.0.lock().unwrap() = shown.to_vec();
        Ok(())
    }
}

/// A store whose saves always fail.
struct BrokenStore;

impl ShownStore for BrokenStore {
    fn load(&self) -> Vec<(u32, String)> {
        vec![(3, ":1.5".into())]
    }

    fn save(&self, _: &[(u32, String)]) -> Result<(), TrayError> {
        Err(std::io::Error::other("disk full").into())
    }
}

/// A call the fake notifier saw.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Call {
    Notify,
    Close(u32, String),
}

/// A notification service that logs its calls on `calls` (shared with its clones' logs when given one) and
/// answers each show with the next id from `server`; `close` fails when `close_fails`.
struct FakeNotifier {
    calls: Arc<Mutex<Vec<Call>>>,
    next: Arc<Mutex<u32>>,
    server: String,
    close_fails: bool,
}

impl FakeNotifier {
    fn new(server: &str) -> Self {
        Self {
            calls: Arc::default(),
            next: Arc::new(Mutex::new(100)),
            server: server.into(),
            close_fails: false,
        }
    }

    /// Another fake from `server` sharing this one's log and ids.
    fn sibling(&self, server: &str) -> Self {
        Self {
            calls: Arc::clone(&self.calls),
            next: Arc::clone(&self.next),
            server: server.into(),
            close_fails: false,
        }
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
}

impl Notifier for FakeNotifier {
    fn body_markup(&self) -> Result<bool, TrayError> {
        Ok(true)
    }

    fn notify(&self, _: &Notification) -> Result<Shown, TrayError> {
        self.calls.lock().unwrap().push(Call::Notify);
        let mut next = self.next.lock().unwrap();
        *next += 1;
        Ok(Shown {
            id: *next,
            server: self.server.clone(),
        })
    }

    fn close(&self, id: u32, server: &str) -> Result<(), TrayError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Close(id, server.into()));
        if self.close_fails {
            Err(std::io::Error::other("gone").into())
        } else {
            Ok(())
        }
    }
}

fn note() -> Notification {
    Notification {
        workspace: String::new(),
        summary: "s".into(),
        body: "b".into(),
        urgency: 1,
        expiry: crate::model::Expiry::ServiceDefault,
    }
}

fn close(id: u32, server: &str) -> Call {
    Call::Close(id, server.into())
}

#[test]
fn body_markup_closes_the_recorded_notifications_first() {
    let store = MemStore::with(&[(3, ":1.5")]);
    let fake = FakeNotifier::new(":1.5");
    let log = fake.sibling(":1.5");
    let n = RecordingNotifier::new(fake, ShownRecord::new(Box::new(store.clone())));
    assert!(n.body_markup().unwrap(), "body_markup passes through");
    assert_eq!(log.calls(), [close(3, ":1.5")], "the start cleans up");
    assert_eq!(store.entries(), [], "the record is cleared");
    let shown = n.notify(&note()).unwrap();
    assert_eq!(shown.id, 101);
    assert_eq!(
        log.calls(),
        [close(3, ":1.5"), Call::Notify],
        "once per record"
    );
    assert_eq!(
        store.entries(),
        [entry(101, ":1.5")],
        "the old entry is gone"
    );
    n.notify(&note()).unwrap();
    assert_eq!(
        log.calls(),
        [close(3, ":1.5"), Call::Notify, Call::Notify],
        "the cleanup runs once"
    );

    // A close as the first call cleans up first too.
    let store = MemStore::with(&[(3, ":1.5"), (4, ":1.6")]);
    let fake = FakeNotifier::new(":1.5");
    let log = fake.sibling(":1.5");
    let n = RecordingNotifier::new(fake, ShownRecord::new(Box::new(store.clone())));
    n.close(9, ":1.5").unwrap();
    assert_eq!(
        log.calls(),
        [close(3, ":1.5"), close(4, ":1.6"), close(9, ":1.5")]
    );
    assert_eq!(store.entries(), []);
}

#[test]
fn a_recorded_notification_is_closed_at_its_own_server() {
    let store = MemStore::with(&[(3, ":1.5")]);
    let fake = FakeNotifier::new(":1.9");
    let log = fake.sibling(":1.9");
    let n = RecordingNotifier::new(fake, ShownRecord::new(Box::new(store.clone())));
    let shown = n.notify(&note()).unwrap();
    assert_eq!(shown.server, ":1.9");
    assert_eq!(log.calls(), [close(3, ":1.5"), Call::Notify]);
    assert_eq!(store.entries(), [entry(101, ":1.9")]);
}

#[test]
fn a_show_is_recorded_and_a_close_forgets_it() {
    let store = MemStore::default();
    let record = ShownRecord::new(Box::new(store.clone()));
    let mut fake = FakeNotifier::new(":1.5");
    fake.close_fails = true;
    let n = RecordingNotifier::new(fake, record.clone());
    let a = n.notify(&note()).unwrap();
    let b = n.notify(&note()).unwrap();
    let c = n.notify(&note()).unwrap();
    assert_eq!(
        store.entries(),
        [
            entry(a.id, ":1.5"),
            entry(b.id, ":1.5"),
            entry(c.id, ":1.5")
        ]
    );
    // The same id at another server is another notification.
    n.close(a.id, ":1.6").unwrap_err();
    assert_eq!(store.entries().len(), 3);
    // A failed close forgets it all the same.
    n.close(a.id, ":1.5").unwrap_err();
    assert_eq!(store.entries(), [entry(b.id, ":1.5"), entry(c.id, ":1.5")]);
    // The record forgets one the service learned closed.
    record.forget(c.id, ":1.5");
    assert_eq!(store.entries(), [entry(b.id, ":1.5")]);
    record.forget(c.id, ":1.5");
    assert_eq!(store.entries(), [entry(b.id, ":1.5")]);
}

#[test]
fn without_a_record_calls_pass_straight_through() {
    let store = MemStore::with(&[(3, ":1.5")]);
    let fake = FakeNotifier::new(":1.5");
    let log = fake.sibling(":1.5");
    let n = MaybeRecording::new(fake, None);
    n.notify(&note()).unwrap();
    n.close(9, ":1.5").unwrap();
    assert_eq!(log.calls(), [Call::Notify, close(9, ":1.5")]);
    assert_eq!(store.entries(), [entry(3, ":1.5")], "no record is touched");
    let record = ShownRecord::new(Box::new(store.clone()));
    let fake = FakeNotifier::new(":1.5");
    let log = fake.sibling(":1.5");
    let n = MaybeRecording::new(fake, Some(&record));
    n.notify(&note()).unwrap();
    assert_eq!(log.calls(), [close(3, ":1.5"), Call::Notify]);
}

#[test]
fn a_save_error_does_not_fail_the_call() {
    let fake = FakeNotifier::new(":1.5");
    let log = fake.sibling(":1.5");
    let n = RecordingNotifier::new(fake, ShownRecord::new(Box::new(BrokenStore)));
    let shown = n.notify(&note()).unwrap();
    n.close(shown.id, &shown.server).unwrap();
    assert_eq!(
        log.calls(),
        [close(3, ":1.5"), Call::Notify, close(shown.id, ":1.5")]
    );
}

#[test]
fn cleanup_runs_once_per_record() {
    let store = MemStore::with(&[(3, ":1.5")]);
    let record = ShownRecord::new(Box::new(store.clone()));
    let first = FakeNotifier::new(":1.5");
    let log = first.sibling(":1.5");
    let second = first.sibling(":1.5");
    let old = RecordingNotifier::new(first, record.clone());
    let new = RecordingNotifier::new(second, record);
    old.close(7, ":1.5").unwrap();
    new.notify(&note()).unwrap();
    old.notify(&note()).unwrap();
    assert_eq!(
        log.calls(),
        [
            close(3, ":1.5"),
            close(7, ":1.5"),
            Call::Notify,
            Call::Notify
        ]
    );
}

#[test]
fn two_notifiers_share_one_record() {
    let store = MemStore::default();
    let record = ShownRecord::new(Box::new(store.clone()));
    let a_fake = FakeNotifier::new(":1.5");
    let b_fake = a_fake.sibling(":1.6");
    let a = RecordingNotifier::new(a_fake, record.clone());
    let b = RecordingNotifier::new(b_fake, record);
    let one = a.notify(&note()).unwrap();
    let two = b.notify(&note()).unwrap();
    assert_eq!(
        store.entries(),
        [entry(one.id, ":1.5"), entry(two.id, ":1.6")]
    );
    // One's close forgets what the other showed.
    b.close(one.id, ":1.5").unwrap();
    assert_eq!(store.entries(), [entry(two.id, ":1.6")]);
}

#[test]
fn the_record_keeps_at_most_128() {
    let initial: Vec<(u32, String)> = (1..=200).map(|i| entry(i, ":1.1")).collect();
    let store = MemStore(Arc::new(Mutex::new(initial)));
    let fake = FakeNotifier::new(":1.5");
    let log = fake.sibling(":1.5");
    let n = RecordingNotifier::new(fake, ShownRecord::new(Box::new(store.clone())));
    for _ in 0..130 {
        n.notify(&note()).unwrap();
    }
    let closes: Vec<_> = log
        .calls()
        .into_iter()
        .filter(|c| matches!(c, Call::Close(..)))
        .collect();
    let newest: Vec<_> = (73..=200).map(|i| close(i, ":1.1")).collect();
    assert_eq!(closes, newest, "a record read is cut to its newest 128");
    let kept: Vec<_> = (103..=230).map(|i| entry(i, ":1.5")).collect();
    assert_eq!(store.entries(), kept, "the oldest are dropped");
}
