//! Ports implemented by adapter crates.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::agent::{AdapterId, AgentEvent, ForegroundProcess, ServerEntry};
use crate::client_state::ClientState;
use crate::context::{ContextAnswer, ContextFact, ContextFolder, ContextKey};
use crate::ids::TerminalId;
use crate::messaging::{AgentProcess, SavedMailbox};
use crate::saved::SavedLayout;
use crate::session::SessionRecord;

#[cfg(any(test, feature = "conformance"))]
pub mod context_conformance;
#[cfg(any(test, feature = "conformance"))]
pub mod store_conformance;

/// The cause of a failed store operation, kept apart from the rest of the error so
/// [`std::error::Error::source`] reaches it. Core stays pure, so it names no `std::io`
/// or `PathBuf` type: the adapter boxes its own cause, and passes the path as text.
pub type StoreCause = Box<dyn std::error::Error + Send + Sync>;

/// Errors from the store ports ([`SessionStore`], [`ClientStateStore`], [`ConsentStore`], [`LayoutStore`],
/// [`MessagingStore`], [`MailboxStore`]).
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The underlying storage failed. The one-line message is `<action> <path>: <cause>`.
    #[error("{action} {path}: {source}")]
    Io {
        /// What was being done, such as `"read"`, `"write"`, `"create"` or `"encode"`.
        action: &'static str,
        /// The file or folder involved, for display. A name that is not UTF-8 is shown lossily.
        path: String,
        /// The failure itself.
        #[source]
        source: StoreCause,
    },
    /// Stored data could not be understood.
    #[error("corrupt store: {0}")]
    Corrupt(String),
    /// The stored file was written by a newer version than this build supports. It is left
    /// untouched.
    #[error("{path} is store version {found}; this build supports up to version {supported}")]
    Newer {
        /// The file, for display. A name that is not UTF-8 is shown lossily.
        path: String,
        /// The version number the file carries. A number too large for `u64` is shown as `u64::MAX`.
        found: u64,
        /// The newest version this build reads and writes.
        supported: u32,
    },
}

/// Tells a caller whether a failed save is worth a `warn`: a store keeps refusing to save over a newer
/// file ([`StoreError::Newer`]) on every save, so only the first such refusal is. One per store instance.
#[derive(Debug, Default)]
pub struct NewerOnce(AtomicBool);

impl NewerOnce {
    /// A tracker that has seen no refusal.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// True when `e` deserves a `warn`: any error but [`StoreError::Newer`], and the first `Newer`.
    /// Later `Newer` refusals are false; log them at `debug`.
    pub fn is_first(&self, e: &StoreError) -> bool {
        !matches!(e, StoreError::Newer { .. }) || !self.0.swap(true, Ordering::Relaxed)
    }
}

/// Persistence of Recently closed session records.
///
/// Contract, for every implementation:
/// - **Thread.** The server calls `load` once, on the thread that starts it, and `save` on the
///   `witty-persist` writer thread, which owns the store. The store is moved there, so it is [`Send`].
/// - **Blocking.** Either call may block on storage. Neither may be called where blocking is unwelcome.
/// - **`save`** replaces the whole content. A reader sees the old content or the new, never a mix.
/// - **`load`** returns what was stored, or nothing when nothing was. It may clean up: remove leftover
///   temp files of crashed saves, or move an unreadable file aside and report [`StoreError::Corrupt`]; the
///   next `load` is then empty.
/// - **A newer file** stays untouched. A store can keep a separate history beside it and merge
///   histories on upgrade, newest first, giving sessions from the downgrade fresh ids.
///   A store unable to keep them apart returns [`StoreError::Newer`].
pub trait SessionStore: Send {
    /// Loads the records, newest first.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the store cannot be read, is corrupt, or cannot be kept apart from a newer file.
    fn load(&self) -> Result<Vec<SessionRecord>, StoreError>;

    /// Replaces the stored records with `items` (newest first).
    ///
    /// # Errors
    /// Returns [`StoreError`] if the store cannot be written, or only over a newer file.
    fn save(&self, items: &[SessionRecord]) -> Result<(), StoreError>;
}

/// Persistence of the saved workspace layouts (ADR-0034). A missing store loads empty.
///
/// Contract, for every implementation:
/// - **Thread.** The server calls `load` once, on the thread that starts it, and `save` on the
///   `witty-persist` writer thread, which owns the store. The store is moved there, so it is [`Send`].
/// - **Blocking.** Either call may block on storage. Neither may be called where blocking is unwelcome.
/// - **`save`** replaces the whole content. A reader sees the old content or the new, never a mix, and a failed
///   save leaves the old content whole.
/// - **`load`** returns what was stored, or an empty [`SavedLayout`] when nothing was. It may clean up: remove
///   leftover temp files of crashed saves, or move an unreadable file aside and report [`StoreError::Corrupt`];
///   the next `load` is then empty.
/// - **A newer file** is never changed by a build that cannot read it, nor moved aside. `load` gives the latest
///   layouts this build reads, or an empty [`SavedLayout`], and `save` writes beside the newer file.
///   [`StoreError::Newer`] is for a store that cannot keep them apart, and either call may return it.
/// - **An unread file.** What `load` found but could not read (its permissions, a failing disk) is left as it is by
///   `load`, and kept, set aside, by the next `save`: never removed or written over.
/// - **Order.** `load` comes before the first `save`: a save may remove older files that `load` read.
pub trait LayoutStore: Send {
    /// Loads the saved layouts, or an empty [`SavedLayout`] when nothing is stored.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the store cannot be read, or is corrupt with nothing else to load.
    fn load(&self) -> Result<SavedLayout, StoreError>;

    /// Replaces the stored layouts with `layout`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the store cannot be written, or only over a newer file.
    fn save(&self, layout: &SavedLayout) -> Result<(), StoreError>;
}

/// Why [`LayoutCodec::decode`] gave no layout.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LayoutDecodeError {
    /// The bytes are a layout of a newer version than this build reads (an upgrade from a newer build, or a
    /// downgrade). Nothing in them was read.
    #[error("the layout is version {found}; this build reads up to version {supported}")]
    Newer {
        /// The version the bytes carry. A number too large for `u64` is shown as `u64::MAX`.
        found: u64,
        /// The newest version this build reads.
        supported: u32,
    },
    /// The bytes are not a layout.
    #[error("the layout cannot be read: {0}")]
    Corrupt(String),
}

/// The saved layouts as bytes, in the stored format and its versions (ADR-0034), so they can travel without a file:
/// an upgrade sends the older server's layouts to the newer one in them (ADR-0037).
///
/// Contract, for every implementation:
/// - **Thread.** Shared as `Arc<dyn LayoutCodec>`, so it is [`Send`] and [`Sync`]; any thread may call either method.
/// - **Blocking.** Neither touches storage; both are pure transformations of their input.
/// - **Round trip.** `decode(&encode(layout))` gives `layout` back, up to what [`LayoutStore::load`] would drop of a
///   saved one.
/// - **Versions.** `decode` reads the bytes of this build's version and of every older one (migrated); bytes of a
///   newer version are [`LayoutDecodeError::Newer`], anything else that is not a layout
///   [`LayoutDecodeError::Corrupt`].
pub trait LayoutCodec: Send + Sync {
    /// `layout` as bytes of this build's version.
    fn encode(&self, layout: &SavedLayout) -> Vec<u8>;

    /// The layout in `bytes`.
    ///
    /// # Errors
    /// [`LayoutDecodeError::Newer`] for a newer version, [`LayoutDecodeError::Corrupt`] for bytes that are not a
    /// layout.
    fn decode(&self, bytes: &[u8]) -> Result<SavedLayout, LayoutDecodeError>;
}

/// Persistence of [`ClientState`]. A missing store loads as the default.
///
/// Contract, for every implementation:
/// - **Thread.** Shared as `Arc<dyn ClientStateStore>`, so it is [`Send`] and [`Sync`]. The client loads once on
///   its main thread before the window opens; the UI saves on a short-lived thread it spawns for each save, so
///   saves can overlap.
/// - **Blocking.** Either call may block on storage.
/// - **`save`** replaces the whole content. A reader sees the old content or the new, never a mix, and
///   overlapping saves leave one whole file.
/// - **`load`** may clean up: remove leftover temp files of crashed saves, or move an unreadable file aside and
///   report [`StoreError::Corrupt`]; the next `load` is then the default.
/// - **A newer file** stays untouched. A store can save beside it and use the latest complete state
///   on upgrade. A store unable to keep the files apart returns [`StoreError::Newer`].
pub trait ClientStateStore: Send + Sync {
    /// Loads the state, or the default when nothing is stored.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the store cannot be read, is corrupt, or cannot be kept apart from a newer file.
    fn load(&self) -> Result<ClientState, StoreError>;

    /// Replaces the stored state.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the store cannot be written, or only over a newer file.
    fn save(&self, state: &ClientState) -> Result<(), StoreError>;
}

/// A provider's "unknown": it could not tell, and can be asked again after `after`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextRetry {
    /// The time left until the provider would try again; the host asks no sooner.
    pub after: std::time::Duration,
}

/// Finds context facts about a folder (git today). Implemented by adapter crates.
pub trait ContextProvider: Send {
    /// Stable id of the provider, such as `"git"`.
    fn id(&self) -> &'static str;

    /// The context of `folder`, whose paths are absolute. There are three outcomes:
    ///
    /// - `Ok(Some(fact))`: the folder has this context.
    /// - `Ok(None)`: the provider looked and the folder has none (not a repository, gone, not absolute).
    /// - `Err(retry)`: the provider could not tell (its tool failed, timed out or is backing off). The host asks
    ///   again after `retry.after`; [`ContextService::locate`] says what a terminal is sent meanwhile.
    ///
    /// Called only on the context host's thread. It never panics on any input. A provider blocks only within
    /// bounds: its child process has a timeout, and its spawn and every filesystem call it makes have a deadline,
    /// after which the answer is `Err(retry)`. A call that has not returned keeps its path refused until it does
    /// and for a cool-down after, and with too many stuck the provider refuses every folder. A killed child that
    /// does not exit within a short wait is reaped on a thread of its own.
    ///
    /// # Errors
    /// Returns [`ContextRetry`] when the answer is unknown.
    fn resolve(&mut self, folder: &ContextFolder) -> Result<Option<ContextFact>, ContextRetry>;

    /// Absolute files whose modification time changing means `fact` may be stale. Each lies in a canonical folder
    /// (every symlink on the way to it resolved): the host's check of a file that does not answer refuses every file
    /// on its mount, found by comparing paths, so a path through a symlinked folder would refuse the wrong mount.
    ///
    /// `watch` is asked right after `resolve` returned `fact`; a provider may answer only for the fact its last
    /// `resolve` returned.
    fn watch(&self, fact: &ContextFact) -> Vec<String>;
}

/// Receives resolved contexts.
///
/// Called on the context host's thread; it must not block. An answer can arrive for a terminal already
/// passed to [`ContextService::forget`]; the implementation must drop it. One can also arrive for a folder the
/// terminal has left since: the answer names its folder.
pub trait ContextSink: Send + Sync {
    /// Takes one answer: the context now known for `answer.key`, and the folder it is for.
    fn context(&self, answer: ContextAnswer);
}

/// Resolves contexts off the caller's thread. Every method returns at once and answers arrive through the
/// [`ContextSink`].
pub trait ContextService: Send {
    /// Looks up the context of `folder`, whose paths are absolute, for `key`.
    ///
    /// A probe gets one answer, the empty context if its lookup is unknown.
    ///
    /// For a terminal, a first request, or one whose folder (either path) is not the one last asked for, owes an
    /// answer for that folder. It is sent even if it equals the last answer, so a move to a folder with an equal
    /// context is answered, and so is a move away and back. A later request replaces an earlier one: of several
    /// folders asked for in a row, only the last is sure of an answer. Once it is answered, a repeated request is like
    /// a [`refresh`](Self::refresh): only a changed context is sent.
    ///
    /// While a terminal's lookup is unknown:
    ///
    /// - never answered: nothing is sent, and the answer stays owed until the lookup is known;
    /// - last answered for the same place (equal logical paths, and canonical paths that are equal or not both known):
    ///   that context stands, and an owed answer carries it;
    /// - last answered for another place: the empty context is sent, once.
    fn locate(&self, key: ContextKey, folder: ContextFolder);

    /// Looks the terminal's last located folder up again, as its context may have changed. An equal context is
    /// not sent again, unless an answer is still owed.
    fn refresh(&self, terminal: TerminalId);

    /// Drops everything held for a closed terminal: no later answer is computed for it.
    ///
    /// This is not a barrier. A resolve already running, or an answer already handed to the
    /// [`ContextSink`], may still be delivered after `forget` returns, so the sink's owner must drop an
    /// answer for a terminal it no longer knows.
    fn forget(&self, terminal: TerminalId);
}

/// Starts a [`ContextService`] that answers through `sink`. The composition root builds one.
pub trait ContextSpawner: Send {
    /// Starts the service.
    fn start(self: Box<Self>, sink: Arc<dyn ContextSink>) -> Box<dyn ContextService>;
}

/// Receives the agent host's events.
///
/// Called on the agent host's thread; it must not block.
pub trait AgentSink: Send + Sync {
    /// Takes one event.
    fn event(&self, ev: AgentEvent);
}

/// Looks up the processes of a terminal, for the agent host: its foreground's, and its shell's children. Called on the
/// host's thread only.
pub trait ProcessLookup: Send {
    /// The identity of process `pid` (no environment or open files), or `None` if it is gone.
    fn foreground(&self, pid: u32) -> Option<ForegroundProcess>;
    /// The processes of every process group, by the group's id; a bounded number of each. One look at all the system's
    /// processes, which takes milliseconds, so ask once for many groups. Default: none.
    fn groups(&self) -> HashMap<u32, Vec<u32>> {
        HashMap::new()
    }
    /// The child processes of process `pid`, a bounded number of them; empty once it is gone. Asked on every tick for
    /// every terminal whose shell is in front, so it must be cheap. Default: none.
    fn children(&self, pid: u32) -> Vec<u32> {
        let _ = pid;
        Vec::new()
    }
    /// A bounded sample of regular files process `pid` holds open directly in the
    /// absolute folders `dirs`. Default: none.
    fn open_files(&self, pid: u32, dirs: &[String]) -> Vec<String> {
        let _ = (pid, dirs);
        Vec::new()
    }
    /// The moment that it is now, on the clock of [`ForegroundProcess::start_ticks`]. Default: not known.
    fn now(&self) -> Option<ProcessClock> {
        None
    }
    /// Environment variable `name` of process `pid`, if set. Default: none.
    fn env_var(&self, pid: u32, name: &str) -> Option<String> {
        let _ = (pid, name);
        None
    }
}

/// A moment on the clock that processes' start times are told by. The clock begins with each start of the machine, so
/// only moments of one start compare.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessClock {
    /// Names the start of the machine.
    pub boot: String,
    /// Ticks since then, as [`ForegroundProcess::start_ticks`] counts them.
    pub ticks: u64,
}

/// The user's stored answer about adding an agent's global integration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsentState {
    /// The user let Witty add the integration.
    Added,
    /// The user asked never to be offered it.
    Never,
}

/// Persistence of agent integration consent. A missing store loads empty.
///
/// Contract, for every implementation:
/// - **Thread.** The agent host owns the store, so it is [`Send`]. `load` runs when the host is built, and `save`
///   on the agent host's thread whenever an answer changes.
/// - **Blocking.** Either call may block on storage.
/// - **`save`** replaces the whole content. A reader sees the old content or the new, never a mix.
/// - **`load`** may clean up: remove leftover temp files of crashed saves, or move an unreadable file aside and
///   report [`StoreError::Corrupt`]; the next `load` is then empty.
/// - **A newer file** stays untouched. A store can save beside it and keep the latest answer per adapter
///   on upgrade. A store unable to keep the files apart returns [`StoreError::Newer`].
pub trait ConsentStore: Send {
    /// Loads the stored answers.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the store cannot be read, is corrupt, or cannot be kept apart from a newer file.
    fn load(&self) -> Result<Vec<(AdapterId, ConsentState)>, StoreError>;

    /// Replaces the stored answers with `items`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the store cannot be written, or only over a newer file.
    fn save(&self, items: &[(AdapterId, ConsentState)]) -> Result<(), StoreError>;
}

/// The user's stored answer about messages between agents, for one kind of agent (ADR-0022), and how far the agent's
/// configuration follows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessagingAnswer {
    /// The kind's adapter.
    pub adapter: AdapterId,
    /// What the user said; `None` while no answer of theirs stands. See [`is_on`](Self::is_on).
    pub state: Option<ConsentState>,
    /// The agent's configuration is being changed. It is stored before the first change and until the last one is done,
    /// so whoever finds it in a store knows that a server stopped in between and that anything of Witty's can be left.
    pub changing: bool,
    /// The user was told what became of it: that something of Witty's can be left, or that a yes does not count. They
    /// are told once, however many servers find it so.
    pub told: bool,
    /// The entry that was set up when they were turned on. A yes without one does not count until the user gives it
    /// again, though what it added can still be there.
    pub set_up: Option<ServerEntry>,
    /// When they were turned on, if that is known: a session that started earlier does not have them.
    pub since: Option<ProcessClock>,
    /// Whether the agent's shared server was told of them, which reaches the sessions that it runs.
    pub reloaded: bool,
    /// The permission rules that the user had before Witty would have added them. They stay when messages are turned
    /// off.
    pub users_rules: Vec<String>,
}

impl MessagingAnswer {
    /// Nothing is known about `adapter`.
    #[must_use]
    pub fn new(adapter: AdapterId) -> Self {
        Self {
            adapter,
            state: None,
            changing: false,
            told: false,
            set_up: None,
            since: None,
            reloaded: false,
            users_rules: Vec::new(),
        }
    }

    /// Whether messages are on by this answer: the user said yes, all that takes is done, and it is known what that was.
    #[must_use]
    pub fn is_on(&self) -> bool {
        self.state == Some(ConsentState::Added) && !self.changing && self.set_up.is_some()
    }
}

/// All the answers about messages, as they are stored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessagingAnswers {
    /// At most one for each kind.
    pub items: Vec<MessagingAnswer>,
    /// The server process whose last save this is, made for the newer server that takes over from it (ADR-0037). That one
    /// can so tell it from an older copy, which may lack a "no". Any other save removes it.
    pub handed_over_by: Option<AgentProcess>,
    /// The kinds about which the user said yes just as an upgrade began, so that nothing was done about it. They are no
    /// answers and never count as a yes: the next server tells the user that messages were not turned on, once.
    pub missed: Vec<AdapterId>,
}

/// Persistence of the answers about messages between agents. A missing store loads empty. The contract is
/// [`ConsentStore`]'s, but `load` too runs on the agent host's thread, once no other server uses the store.
pub trait MessagingStore: Send {
    /// Loads the stored answers.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the store cannot be read, is corrupt, or cannot be kept apart from a newer file.
    fn load(&self) -> Result<MessagingAnswers, StoreError>;

    /// Replaces the stored answers with `answers`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the store cannot be written, or only over a newer file.
    fn save(&self, answers: &MessagingAnswers) -> Result<(), StoreError>;
}

/// Persistence of the messages between agents (ADR-0022). A missing store loads empty.
///
/// The content is what agents wrote to each other: a store keeps it readable by the user only, temporary and
/// set-aside copies included, and logs no message text or name.
///
/// Contract, for every implementation:
/// - **Thread.** The `witty-persist` writer thread owns the store and calls `save` there. The store is moved there,
///   so it is [`Send`].
/// - **Blocking.** Either call may block on storage. Neither may be called where blocking is unwelcome.
/// - **`save`** replaces the whole content. A reader sees the old content or the new, never a mix, and a failed
///   save leaves the old content whole.
/// - **`load`** returns what was saved, or an empty [`SavedMailbox`] when nothing was. It may clean up: remove
///   leftover temp files of crashed saves, or move an unreadable file aside and report [`StoreError::Corrupt`];
///   the next `load` is then empty.
/// - **A newer file** is never changed by a build that cannot read it, nor moved aside. `load` gives the latest
///   mailbox this build reads, or an empty one, and `save` writes beside the newer file. [`StoreError::Newer`] is
///   for a store that cannot keep them apart, and either call may return it.
/// - **An unread file.** What `load` found but could not read is left as it is by `load`, and kept, set aside, by
///   the next `save`.
/// - **Order.** `load` comes before the first `save`.
pub trait MailboxStore: Send {
    /// Loads the saved mailbox. [`Mailbox::restore`](crate::messaging::Mailbox::restore) checks what it holds.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the store cannot be read, is corrupt, or cannot be kept apart from a newer file.
    fn load(&self) -> Result<SavedMailbox, StoreError>;

    /// Replaces the saved mailbox with `mailbox`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the store cannot be written, or only over a newer file.
    fn save(&self, mailbox: &SavedMailbox) -> Result<(), StoreError>;

    /// The file it keeps, for display, where one that `load` could not read stays beside it, under that name with more
    /// after it. `None` for a store without files.
    fn file(&self) -> Option<String> {
        None
    }

    /// What the last `load` gave came too late to be used: the next `save` keeps it as it does an unread file.
    fn keep_unused(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stores move to the threads that write them: a boxed store is `Send` because its trait is.
    fn newer() -> StoreError {
        StoreError::Newer {
            path: "f".into(),
            found: 9,
            supported: 1,
        }
    }

    #[test]
    fn only_the_first_newer_refusal_is_first() {
        let once = NewerOnce::new();
        assert!(once.is_first(&newer()));
        assert!(!once.is_first(&newer()));
        assert!(!once.is_first(&newer()));
    }

    #[test]
    fn other_errors_are_always_first() {
        let once = NewerOnce::new();
        assert!(once.is_first(&StoreError::Corrupt("x".into())));
        assert!(once.is_first(&StoreError::Corrupt("x".into())));
        assert!(
            once.is_first(&newer()),
            "an earlier other error does not use up the Newer"
        );
    }

    #[test]
    fn the_store_traits_are_send() {
        fn send<T: Send + ?Sized>() {}
        fn send_sync<T: Send + Sync + ?Sized>() {}
        send::<dyn SessionStore>();
        send::<dyn ConsentStore>();
        send_sync::<dyn ClientStateStore>();
    }
}
