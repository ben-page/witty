//! A relaunch on its way ([`Relaunching`]): where the window goes, its wait for an activation token (as a launch
//! waits), the clipboard's text read back to tell whether this window still owns what it set, and what it carries
//! ([`carried`]); then, with the link worker, its [`RelaunchTicket`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use jetty_platform::ActivationToken;

use super::port::{CarriedText, Relaunch};
use crate::token_wait::{Answer, TOKEN_WAIT, TokenWait, TokenWaiter};

/// How long a relaunch waits for the clipboard's text, read back to tell whether this window still owns it (as
/// long as a launch waits for its activation token).
pub(crate) const CLIPBOARD_READ_WAIT: Duration = TOKEN_WAIT;

/// What a relaunch needs once its token has come: where to go.
#[derive(Debug)]
pub(crate) struct RelaunchTo {
    exe: PathBuf,
    args: Vec<String>,
}

impl RelaunchTo {
    /// The newer client `exe`, run with `args`.
    pub(crate) fn new(exe: PathBuf, args: Vec<String>) -> Self {
        Self { exe, args }
    }

    /// The relaunch to here, with `activation_token` and `carried`.
    pub(crate) fn relaunch(
        self,
        activation_token: Option<ActivationToken>,
        carried: CarriedText,
    ) -> Relaunch {
        Relaunch {
            exe: self.exe,
            args: self.args,
            activation_token,
            carried,
        }
    }
}

/// The relaunch waiting for its activation token: one item at most.
#[derive(Default)]
pub(crate) struct RelaunchWait(Option<TokenWait<RelaunchTo>>);

impl TokenWaiter for RelaunchWait {
    type Out = (RelaunchTo, Option<ActivationToken>);

    fn poll(&mut self, answer: Answer, now: Instant) -> Option<Self::Out> {
        if !self.0.as_ref()?.due(&answer, now) {
            return None;
        }
        Some(self.0.take()?.go(answer))
    }

    fn token_request(&mut self, now: Instant) -> bool {
        self.0.as_mut().is_some_and(|w| w.ask(now))
    }
}

/// The clipboard's text, read back for a relaunch.
#[derive(Debug, PartialEq, Eq)]
enum ClipboardRead {
    /// Asked for at this moment; no answer yet.
    Asked(Instant),
    /// The clipboard holds this text.
    Read(String),
    /// No answer in time (an empty clipboard, a hidden window, another owner that would not say).
    Unread,
}

/// A relaunch on its way: its token wait, where it goes once the token came, and the clipboard's answer.
pub(crate) struct Relaunching {
    wait: RelaunchWait,
    /// Where it goes, with its token, once the token came (or its wait passed).
    ready: Option<(RelaunchTo, Option<ActivationToken>)>,
    clipboard: ClipboardRead,
}

impl Relaunching {
    /// A relaunch to `to`, waiting for its token, and for the clipboard's text when it was asked for at
    /// `clipboard_asked`.
    pub(crate) fn new(to: RelaunchTo, clipboard_asked: Option<Instant>) -> Self {
        Self {
            wait: RelaunchWait(Some(TokenWait::new(to))),
            ready: None,
            clipboard: clipboard_asked.map_or(ClipboardRead::Unread, ClipboardRead::Asked),
        }
    }

    /// Whether the clipboard's answer is outstanding: only then is a frame's paste the answer to this relaunch's read.
    pub(crate) fn awaits_clipboard(&self) -> bool {
        matches!(self.clipboard, ClipboardRead::Asked(_))
    }

    /// Takes the clipboard's text from this frame's paste (`pasted`, the one the window asked for), or gives up on
    /// it once [`CLIPBOARD_READ_WAIT`] has passed at `now`. Returns the moment the read was asked when it is given
    /// up: its answer may still come, and nothing says whose it is ([`crate::upgrade::UpgradeUi`]'s stale paste).
    pub(crate) fn read_clipboard(
        &mut self,
        pasted: Option<String>,
        now: Instant,
    ) -> Option<Instant> {
        let ClipboardRead::Asked(at) = self.clipboard else {
            return None;
        };
        match pasted {
            Some(text) => self.clipboard = ClipboardRead::Read(text),
            None if now.saturating_duration_since(at) >= CLIPBOARD_READ_WAIT => {
                self.clipboard = ClipboardRead::Unread;
                return Some(at);
            }
            None => {}
        }
        None
    }

    /// When the clipboard was asked, while no answer came (a test's view of the wait).
    #[cfg(test)]
    pub(crate) fn clipboard_asked_at(&self) -> Option<Instant> {
        match self.clipboard {
            ClipboardRead::Asked(at) => Some(at),
            ClipboardRead::Read(_) | ClipboardRead::Unread => None,
        }
    }

    /// The token step's answer, stood in by a test: this relaunch's token is `token`, as if it came.
    #[cfg(test)]
    pub(crate) fn token_ready_for_test(&mut self, token: Option<ActivationToken>) {
        let Some(wait) = self.wait.0.take() else {
            panic!("the relaunch went already");
        };
        let (to, _) = wait.go(Answer::NotYet);
        self.ready = Some((to, token));
    }

    /// Whether the token has not come yet (nor its wait passed).
    pub(crate) fn needs_token(&self) -> bool {
        self.ready.is_none()
    }

    /// The token wait, for the window's token step.
    pub(crate) fn wait(&mut self) -> &mut RelaunchWait {
        &mut self.wait
    }

    /// The token step's answer: where to go and with which token, once it came.
    pub(crate) fn token_came(&mut self, ready: Option<(RelaunchTo, Option<ActivationToken>)>) {
        self.ready = ready;
    }

    /// The relaunch, once both its token and the clipboard have answered (or their waits passed).
    pub(crate) fn go(&mut self) -> Option<(RelaunchTo, Option<ActivationToken>, Option<String>)> {
        if matches!(self.clipboard, ClipboardRead::Asked(_)) {
            return None;
        }
        let (to, token) = self.ready.take()?;
        let read = match std::mem::replace(&mut self.clipboard, ClipboardRead::Unread) {
            ClipboardRead::Read(text) => Some(text),
            ClipboardRead::Asked(_) | ClipboardRead::Unread => None,
        };
        Some((to, token, read))
    }
}

/// One relaunch handed to the link worker, shared by the window and the worker's job: the window cancels it when it
/// gives up on it, and the worker then never runs it. Equal only to its own clones, so an answer names its relaunch.
#[derive(Clone, Debug, Default)]
pub(crate) struct RelaunchTicket(Arc<AtomicBool>);

impl RelaunchTicket {
    /// The window gave up on this relaunch: the worker must not run it.
    pub(crate) fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether the window gave up on this relaunch.
    pub(crate) fn cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

impl PartialEq for RelaunchTicket {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for RelaunchTicket {}

/// What a relaunch carries: the clipboard text this window set, only while the clipboard still holds it (`read`,
/// as egui hands a paste over: line ends made `\n`). The primary selection is never carried: egui cannot read it
/// back, so this window cannot tell whether it still owns it.
pub(crate) fn carried(copied: Option<&str>, read: Option<&str>) -> CarriedText {
    let owns = |text: &str| read == Some(text.replace("\r\n", "\n").as_str());
    CarriedText {
        clipboard: copied.filter(|t| owns(t)).map(str::to_owned),
        primary: None,
    }
}
