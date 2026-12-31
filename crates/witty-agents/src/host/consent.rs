//! The consent question: when to ask about an adapter's global integration, and the
//! user's answers.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use witty_platform::FileStamp;

use witty_core::TerminalId;
use witty_core::{AdapterId, AgentEvent};
use witty_core::{ConsentState, ConsentStore, NewerOnce, StoreError};

use super::Registered;
use crate::files::{Symlink, open_regular, read_capped};
use crate::guard::guarded;

/// The user's consent answers: stored (`Added`, `Never`) and for this run (asked, and the
/// questions not yet answered).
pub(super) struct Consent {
    store: Box<dyn ConsentStore>,
    /// Whether a refusal to save over a newer file has been warned about.
    newer: NewerOnce,
    stored: Vec<(AdapterId, ConsentState)>,
    /// The adapters asked about, or answered, in this run: each gets one question per run.
    asked: HashSet<AdapterId>,
    pending: HashMap<AdapterId, FileStamp>,
}

impl Consent {
    pub(super) fn new(store: Box<dyn ConsentStore>) -> Self {
        let stored = store.load().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "agent consent not loaded; asking again");
            Vec::new()
        });
        Self {
            store,
            newer: NewerOnce::new(),
            stored,
            asked: HashSet::new(),
            pending: HashMap::new(),
        }
    }

    /// Whether the user may be asked about `id` now: not `Never`, not asked or answered already
    /// in this run. A stored `Added` does not stop a question: the caller asks only when
    /// the integration is missing, and then it was removed or went stale.
    fn may_ask(&self, id: &AdapterId) -> bool {
        let never = self
            .stored
            .iter()
            .any(|(a, s)| a == id && *s == ConsentState::Never);
        !never && !self.asked.contains(id)
    }

    /// Take the stamp from the question so a delayed Add cannot authorise a different file.
    pub(super) fn answer(&mut self, id: &AdapterId) -> Option<FileStamp> {
        self.pending.remove(id)
    }

    /// Stores `state` for `id`, keeping it for this run whether or not the store saves it. A
    /// failed save is logged here and returned, for the caller to tell the user if it matters.
    pub(super) fn remember(
        &mut self,
        id: &AdapterId,
        state: ConsentState,
    ) -> Result<(), StoreError> {
        match self.stored.iter_mut().find(|(a, _)| a == id) {
            Some(item) => item.1 = state,
            None => self.stored.push((id.clone(), state)),
        }
        self.store.save(&self.stored).inspect_err(|e| {
            // A newer store file refuses every save: say so once at `warn`.
            if self.newer.is_first(e) {
                tracing::warn!(adapter = %id, error = %e, "agent consent not saved");
            } else {
                tracing::debug!(adapter = %id, error = %e, "agent consent not saved");
            }
        })
    }

    /// "Not now": `id` counts as asked, so it is not asked again until the server restarts,
    /// even when no question was pending (a second window answering after a failed Add).
    pub(super) fn not_now(&mut self, id: &AdapterId) {
        self.asked.insert(id.clone());
    }

    /// The Add about `id` failed: its question counts as not asked, so the next detection by
    /// process asks again. A stored "Never" is untouched.
    pub(super) fn add_failed(&mut self, id: &AdapterId) {
        self.asked.remove(id);
    }

    /// Whether a question about `id`'s integration waits for its answer; with `None`, about any.
    pub(super) fn is_asking(&self, id: Option<&AdapterId>) -> bool {
        id.map_or(!self.pending.is_empty(), |id| self.pending.contains_key(id))
    }

    /// The server dropped the question about `id` unanswered (its terminal exited before a
    /// window answered it): a question still pending counts as not asked, so the next detection
    /// by process asks again. One already answered or never asked is untouched, so a drop never
    /// undoes a Not now or a Never, nor asks again a question already answered.
    pub(super) fn dropped(&mut self, id: &AdapterId) {
        if self.pending.remove(id).is_some() {
            self.asked.remove(id);
        }
    }

    /// The integration was written. A failed save of `Added` stays a log only: a stored `Added`
    /// stops no question, so losing it changes what Witty asks in no run.
    pub(super) fn added(&mut self, id: &AdapterId) {
        let _logged = self.remember(id, ConsentState::Added);
    }

    /// The question about `adapter`'s global integration for an agent found in `terminal`, if
    /// the integration is missing from its file and the user may be asked; asking counts as the
    /// one question of this run. The caller asks only for an agent detected by process: a
    /// profile with launch hooks needs no global change and a status record alone is not trusted.
    pub(super) fn offer(
        &mut self,
        terminal: TerminalId,
        adapter: &Registered,
    ) -> Option<AgentEvent> {
        let id = adapter.id.clone();
        if !self.may_ask(&id) {
            return None;
        }
        let integration = guarded("integration", || adapter.adapter.integration())??;
        let global = guarded("global integration", || integration.global_integration())??;
        let (current, stamp) = read_settings(Path::new(&global.path))
            .inspect_err(|e| {
                tracing::debug!(adapter = %id, error = %e, "settings unreadable; not asking");
            })
            .ok()?;
        // An adapter that panics here asks nothing.
        if guarded("integration present", || {
            integration.integration_present(current.as_deref())
        }) != Some(false)
        {
            return None;
        }
        self.asked.insert(id.clone());
        self.pending.insert(id.clone(), stamp);
        Some(AgentEvent::ConsentNeeded {
            terminal,
            adapter: id,
            agent_name: adapter.name.clone(),
            integration: global,
            file_exists: current.is_some(),
        })
    }
}

/// A settings file's bytes (following a symlink, never waiting on a FIFO), `None` if it does
/// not exist; anything but a regular file is an error.
pub(super) fn read_settings(path: &Path) -> io::Result<(Option<Vec<u8>>, FileStamp)> {
    match open_regular(path, Symlink::Follow) {
        Ok((file, meta)) => Ok((Some(read_capped(file)?), FileStamp::of(&meta))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((None, FileStamp::absent())),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::{mkfifo, within_5s};
    use std::sync::{Arc, Mutex};

    /// Refuses every save as a newer file refuses it.
    struct NewerStore;

    impl ConsentStore for NewerStore {
        fn load(&self) -> Result<Vec<(AdapterId, ConsentState)>, StoreError> {
            Ok(Vec::new())
        }
        fn save(&self, _: &[(AdapterId, ConsentState)]) -> Result<(), StoreError> {
            Err(StoreError::Newer {
                path: "consent.json".into(),
                found: 9,
                supported: 1,
            })
        }
    }

    #[test]
    fn a_newer_store_file_is_warned_about_once() {
        #[derive(Clone, Default)]
        struct Buf(Arc<Mutex<Vec<u8>>>);
        impl io::Write for Buf {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        crate::host::tests::keep_log_sites_asking();
        let buf = Buf::default();
        let sink = buf.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let mut consent = Consent::new(Box::new(NewerStore));
            let id = AdapterId::new("claude-code").unwrap();
            assert!(consent.remember(&id, ConsentState::Never).is_err());
            assert!(consent.remember(&id, ConsentState::Added).is_err());
        });
        let log = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        assert_eq!(log.matches("WARN").count(), 1, "{log}");
        assert_eq!(log.matches("DEBUG").count(), 1, "{log}");
    }

    /// The settings file is read through a symlink (dotfiles keep it elsewhere), but a FIFO at
    /// its path never stalls the host thread: it is unreadable, so nothing is asked.
    #[test]
    fn read_settings_follows_symlinks_and_never_waits_on_a_fifo() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.json");
        std::fs::write(&target, "{}").unwrap();
        let link = dir.path().join("settings.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(read_settings(&link).unwrap().0, Some(b"{}".to_vec()));
        assert_eq!(read_settings(&dir.path().join("none")).unwrap().0, None);

        let fifo = dir.path().join("fifo.json");
        mkfifo(&fifo);
        let answer = within_5s(move || read_settings(&fifo).map_err(|e| e.kind()));
        assert_eq!(answer, Err(io::ErrorKind::InvalidInput));
    }
}
