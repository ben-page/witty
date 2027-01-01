//! The port an upgrade reaches the keeper, the starter and the `exec` through ([`UpgradePort`]), the types it names,
//! and the text a window carries across its relaunch ([`CarriedText`]). The composition root implements the port
//! (`apps/client`); [`NoUpgrade`] stands in where there is none.

use std::io;
use std::path::PathBuf;

use witty_platform::ActivationToken;

/// One server the keeper parents, as its `ListServers` answer names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerSeen {
    /// The server's pid.
    pub pid: u32,
    /// The handoff protocol version it speaks; 0: it cannot hand its terminals over.
    pub takeover_proto: u32,
}

/// How an upgrade this window ran ended: the starter's exit and its one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TakeOver {
    /// The new build's server took over (exit 0).
    Done(String),
    /// Another upgrade is in progress (exit 75): try again after it.
    Busy(String),
    /// It did not happen, and why (any other exit, or the starter could not run). A server may serve all the same:
    /// the older one, or this build's, started plain when there was nothing to take over.
    Failed(String),
}

/// A window replacing itself with the newer build's client (ADR-0037).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relaunch {
    /// The newer client, as the older server named it.
    pub exe: PathBuf,
    /// The arguments the older server chose (what the window shows again).
    pub args: Vec<String>,
    /// The windowing system's activation token for the new window, if one arrived in time.
    pub activation_token: Option<ActivationToken>,
    /// What this window last put on the clipboard, if anything.
    pub copied: Option<Copied>,
}

/// The clipboard text a window set last, for the client that replaces it. It is carried only while the clipboard
/// still holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copied {
    /// The text.
    pub text: String,
    /// The window read the clipboard back, and it held the text. `false` says less: a window that is not drawn gets
    /// no answer, so the port asks the compositor where it can.
    pub held: bool,
}

/// What the replaced window handed this one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Handed {
    /// The texts it carried.
    pub text: CarriedText,
    /// The clipboard holds [`CarriedText::clipboard`] already: the window only remembers it.
    pub clipboard_set: bool,
}

/// The keeper, the starter and the `exec`, as the window reaches them for an upgrade; the composition root builds
/// it (`apps/client`). Every method blocks: the window calls them off the UI thread, [`Self::relaunch`] on its link
/// worker.
pub trait UpgradePort: Send + Sync {
    /// The servers the keeper parents; empty when no keeper answers (it is not started for this).
    fn servers(&self) -> Vec<ServerSeen>;
    /// Runs an upgrade to this build (its `witty-server --take-over`) and waits for its end.
    fn take_over(&self) -> TakeOver;
    /// The command lines of the terminals the keeper holds for server `pid`; empty when it holds none or does not
    /// answer.
    fn held_terminals(&self, pid: u32) -> Vec<String>;
    /// Replaces this process with `relaunch`'s client (finding out whether the clipboard still holds the copied text,
    /// writing its memory file, then `exec`, which replaces the whole process from any thread); returns only when
    /// that failed, with why.
    fn relaunch(&self, relaunch: Relaunch) -> io::Error;
}

/// The port where upgrades are not supported (another platform): no server can hand over, so the banner keeps
/// "Restart Now…".
pub struct NoUpgrade;

impl UpgradePort for NoUpgrade {
    fn servers(&self) -> Vec<ServerSeen> {
        Vec::new()
    }

    fn take_over(&self) -> TakeOver {
        TakeOver::Failed("upgrades are not supported here".to_owned())
    }

    fn held_terminals(&self, _pid: u32) -> Vec<String> {
        Vec::new()
    }

    fn relaunch(&self, _relaunch: Relaunch) -> io::Error {
        io::Error::new(io::ErrorKind::Unsupported, "relaunch is not supported here")
    }
}

/// The text a window carries across its relaunch: its clipboard and primary selection (ADR-0037, at most
/// [`Self::MAX_TEXT`] each, else not carried). The relaunching window writes it to the memory file the new client
/// inherits ([`Self::to_bytes`]); the new client reads it back ([`Self::from_bytes`]). The format is one version
/// byte, then each text as a little-endian `u32` length (0: none) and its UTF-8 bytes: an older build writes it and
/// every later one reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CarriedText {
    /// What the window last put on the clipboard.
    pub clipboard: Option<String>,
    /// What the window last offered as the primary selection.
    pub primary: Option<String>,
}

impl CarriedText {
    /// The most bytes of each text carried; a longer one is not carried.
    pub const MAX_TEXT: usize = 1 << 20;
    /// The most bytes the file can hold.
    pub const MAX_BYTES: usize = 1 + 2 * (4 + Self::MAX_TEXT);
    /// The format's version byte.
    const VERSION: u8 = 1;

    /// Whether there is nothing to carry.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.clipboard.is_none() && self.primary.is_none()
    }

    /// The file's bytes; a text over [`Self::MAX_TEXT`] is left out.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![Self::VERSION];
        for text in [&self.clipboard, &self.primary] {
            let text = text
                .as_deref()
                .filter(|t| t.len() <= Self::MAX_TEXT)
                .unwrap_or("");
            let len = u32::try_from(text.len()).unwrap_or(0);
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(text.as_bytes());
        }
        out
    }

    /// The texts in `bytes`; `None` for another version or a malformed file. An empty or non-UTF-8 text is none.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (&version, mut rest) = bytes.split_first()?;
        if version != Self::VERSION {
            return None;
        }
        let mut next = || -> Option<Option<String>> {
            let (len, after) = rest.split_first_chunk::<4>()?;
            let len = usize::try_from(u32::from_le_bytes(*len)).ok()?;
            if len > Self::MAX_TEXT || len > after.len() {
                return None;
            }
            let (text, after) = after.split_at(len);
            rest = after;
            Some(
                String::from_utf8(text.to_vec())
                    .ok()
                    .filter(|t| !t.is_empty()),
            )
        };
        let clipboard = next()?;
        let primary = next()?;
        Some(Self { clipboard, primary })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carried_text_reads_back_and_refuses_what_it_cannot_read() {
        let one = CarriedText {
            clipboard: Some("été 日本 ✓\n".into()),
            primary: None,
        };
        assert_eq!(CarriedText::from_bytes(&one.to_bytes()), Some(one));
        assert_eq!(
            CarriedText::default().to_bytes(),
            [1, 0, 0, 0, 0, 0, 0, 0, 0],
            "pinned: version 1, two empty texts"
        );
        assert_eq!(
            both_bytes(),
            [1, 1, 0, 0, 0, b'a', 1, 0, 0, 0, b'b'],
            "pinned: each text's little-endian length, then its bytes"
        );
        // A text over the cap is not carried; the other still is.
        let big = CarriedText {
            clipboard: Some("x".repeat(CarriedText::MAX_TEXT + 1)),
            primary: Some("small".into()),
        };
        assert_eq!(
            CarriedText::from_bytes(&big.to_bytes()),
            Some(CarriedText {
                clipboard: None,
                primary: Some("small".into()),
            })
        );
        let at_cap = CarriedText {
            clipboard: Some("y".repeat(CarriedText::MAX_TEXT)),
            primary: Some("z".repeat(CarriedText::MAX_TEXT)),
        };
        assert_eq!(at_cap.to_bytes().len(), CarriedText::MAX_BYTES);
        assert_eq!(CarriedText::from_bytes(&at_cap.to_bytes()), Some(at_cap));
        // Another version, a cut file, a length past the end: nothing.
        let mut other = both_bytes();
        other[0] = 2;
        assert_eq!(CarriedText::from_bytes(&other), None);
        let cut = both_bytes();
        assert_eq!(CarriedText::from_bytes(&cut[..cut.len() - 1]), None);
        assert_eq!(CarriedText::from_bytes(&[]), None);
        assert_eq!(CarriedText::from_bytes(&[1, 9, 0, 0, 0, b'a']), None);
    }

    fn both_bytes() -> Vec<u8> {
        CarriedText {
            clipboard: Some("a".into()),
            primary: Some("b".into()),
        }
        .to_bytes()
    }
}
