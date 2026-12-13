//! The banner's rules: what it says and which buttons it offers for each
//! state of the server connection, as a pure decision ([`banner`]) the view draws. An
//! older server offers "Upgrade…" when the keeper says it can hand its
//! terminals over, else "Restart Now…", and "Later" (the window's glue is in
//! `app/banner.rs`, where an upgrade's own banners come first).

use jetty_protocol::PROTO_VERSION;
use std::cmp::Ordering;

use crate::conn::ConnState;

/// The server connection as the banner sees it, so [`banner`] needs no socket.
pub(crate) enum ServerStatus<'a> {
    Connecting,
    Failed(&'a str),
    Conn(ConnState),
}

/// What the window can do about an older server, as the keeper said (ADR-0037).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpgradeOffer {
    /// The keeper has not answered yet: only "Later".
    Asking,
    /// The server can hand its terminals over: "Upgrade…".
    Upgrade,
    /// It cannot (no keeper, or a server from before the handoff): "Restart Now…".
    RestartNow,
}

/// The banner's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BannerAction {
    /// No button.
    None,
    /// "Restart": connect again, starting the server if needed.
    Reconnect,
    /// "Restart Now…" (stop the older server and start this version's, once
    /// confirmed) and "Later". Later closes the window when the server
    /// refused it (`closes_window`), and otherwise hides the banner.
    RestartNowOrLater { closes_window: bool },
    /// "Upgrade…" (hand the older server's terminals to this version's, once
    /// confirmed) and "Later", which does as above.
    UpgradeOrLater { closes_window: bool },
    /// "Later" alone, while the keeper is asked what to offer.
    Later { closes_window: bool },
    /// "Try Again" (connect again after another upgrade) and "Later".
    TryAgainOrLater { closes_window: bool },
    /// "End Old Terminals…" (stop the older server and start this version's,
    /// once confirmed with the list) and "Keep Old Build" (close this window).
    EndOldOrKeep,
}

/// Whether `server` (welcomed at `negotiated`) reached an older server: one
/// that refused this window as older, or welcomed it at an older protocol.
pub(crate) fn older_server(server: &ServerStatus, negotiated: Option<u32>) -> bool {
    match server {
        ServerStatus::Conn(ConnState::Incompatible { server_proto, .. }) => {
            *server_proto < PROTO_VERSION
        }
        ServerStatus::Conn(ConnState::Ready) => negotiated.is_some_and(|n| n < PROTO_VERSION),
        ServerStatus::Connecting | ServerStatus::Failed(_) | ServerStatus::Conn(_) => false,
    }
}

/// What the banner shows for `server`, given the negotiated protocol version
/// (`None` before `Welcome`), whether the user chose Later on a connected
/// window, and what the keeper said about an older server (`offer`).
pub(crate) fn banner(
    server: &ServerStatus,
    negotiated: Option<u32>,
    later: bool,
    offer: UpgradeOffer,
) -> Option<(String, BannerAction)> {
    match server {
        ServerStatus::Connecting | ServerStatus::Conn(ConnState::Connecting) => {
            Some(("Connecting to the Jetty server…".into(), BannerAction::None))
        }
        ServerStatus::Failed(text) => Some(((*text).to_owned(), BannerAction::Reconnect)),
        ServerStatus::Conn(ConnState::ServerGone) => {
            Some(("The Jetty server stopped.".into(), BannerAction::Reconnect))
        }
        ServerStatus::Conn(ConnState::Incompatible {
            server_version,
            server_proto,
        }) => Some(incompatible_banner(server_version, *server_proto, offer)),
        // Unreachable while one protocol version is supported: the window
        // works, and the server is older than this build.
        ServerStatus::Conn(ConnState::Ready) => match negotiated {
            Some(n) if n < PROTO_VERSION && !later => Some(older_connected_banner(n, offer)),
            _ => None,
        },
        ServerStatus::Conn(ConnState::Closed | ConnState::HandedOff) => None,
    }
}

/// The banner for a window welcomed at the older protocol `n`: the server
/// can be upgraded or restarted from here, as `offer` says, or left for later.
fn older_connected_banner(n: u32, offer: UpgradeOffer) -> (String, BannerAction) {
    let closes_window = false;
    match offer {
        UpgradeOffer::Asking => (
            format!("The Jetty server is from an older version (protocol {n})."),
            BannerAction::Later { closes_window },
        ),
        UpgradeOffer::Upgrade => (
            format!(
                "The Jetty server is from an older version (protocol {n}). Upgrade it to \
                 finish the update; every terminal keeps running."
            ),
            BannerAction::UpgradeOrLater { closes_window },
        ),
        UpgradeOffer::RestartNow => (
            format!(
                "The Jetty server is from an older version (protocol {n}). Restart it to \
                 finish the update; every terminal ends."
            ),
            BannerAction::RestartNowOrLater { closes_window },
        ),
    }
}

/// The banner for a server speaking protocol `server_proto`: an older one
/// can be upgraded or restarted from here (as `offer` says) or left for
/// later; for a newer one this window must go.
fn incompatible_banner(
    server_version: &str,
    server_proto: u32,
    offer: UpgradeOffer,
) -> (String, BannerAction) {
    let ours = env!("CARGO_PKG_VERSION");
    match server_proto.cmp(&PROTO_VERSION) {
        Ordering::Less => {
            let (server, window) = builds(server_version, server_proto);
            let closes_window = true;
            let older = format!(
                "Jetty was updated: the running server ({server}) is older than this window \
                 ({window})."
            );
            match offer {
                UpgradeOffer::Asking => (older, BannerAction::Later { closes_window }),
                UpgradeOffer::Upgrade => (
                    format!(
                        "{older} Upgrade it now (every terminal keeps running) or later (this \
                         window closes; your other windows keep working)."
                    ),
                    BannerAction::UpgradeOrLater { closes_window },
                ),
                UpgradeOffer::RestartNow => (
                    format!(
                        "{older} Restart it now (every terminal ends) or later (this window \
                         closes; your other windows keep working)."
                    ),
                    BannerAction::RestartNowOrLater { closes_window },
                ),
            }
        }
        Ordering::Greater => {
            let (server, window) = builds(server_version, server_proto);
            (
                format!(
                    "This window ({window}) is older than the running server ({server}). Close \
                     it and start Jetty again."
                ),
                BannerAction::None,
            )
        }
        // A server of this protocol does not refuse this window; never offer
        // to stop it.
        Ordering::Equal => (
            format!(
                "The running Jetty server (version {server_version}, protocol {server_proto}) \
                 refused this window (version {ours}, protocol {PROTO_VERSION})."
            ),
            BannerAction::None,
        ),
    }
}

/// How the banner names the server's build and this window's, for a server
/// of version `server_version` speaking another protocol: by version, unless
/// the versions are the same (the version is not bumped for every protocol
/// change), and then by protocol, so the two never read alike.
fn builds(server_version: &str, server_proto: u32) -> (String, String) {
    let ours = env!("CARGO_PKG_VERSION");
    if server_version == ours {
        (
            format!("protocol {server_proto}"),
            format!("protocol {PROTO_VERSION}"),
        )
    } else {
        (
            format!("version {server_version}"),
            format!("version {ours}"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: u32 = PROTO_VERSION;
    /// The keeper offers no upgrade: the banner as before the keeper.
    const R: UpgradeOffer = UpgradeOffer::RestartNow;

    fn incompatible(server_proto: u32) -> ServerStatus<'static> {
        ServerStatus::Conn(ConnState::Incompatible {
            server_version: "0.0.9".into(),
            server_proto,
        })
    }

    #[test]
    fn older_server_offers_restart_now_and_later() {
        let (text, action) = banner(&incompatible(P - 1), None, false, R).expect("banner");
        assert_eq!(
            action,
            BannerAction::RestartNowOrLater {
                closes_window: true
            }
        );
        assert_eq!(
            text,
            format!(
                "Jetty was updated: the running server (version 0.0.9) is older than this \
                 window (version {}). Restart it now (every terminal ends) or later (this window \
                 closes; your other windows keep working).",
                env!("CARGO_PKG_VERSION"),
            )
        );
    }

    #[test]
    fn newer_server_offers_no_button() {
        let (text, action) = banner(&incompatible(P + 1), None, false, R).expect("banner");
        assert_eq!(action, BannerAction::None);
        assert_eq!(
            text,
            format!(
                "This window (version {}) is older than the running server (version 0.0.9). \
                 Close it and start Jetty again.",
                env!("CARGO_PKG_VERSION"),
            )
        );
    }

    #[test]
    fn a_server_of_this_version_is_told_apart_by_its_protocol() {
        let ours = env!("CARGO_PKG_VERSION");
        let same = |server_proto| {
            ServerStatus::Conn(ConnState::Incompatible {
                server_version: ours.into(),
                server_proto,
            })
        };
        let (older, _) = banner(&same(P - 1), None, false, R).expect("banner");
        assert_eq!(
            older,
            format!(
                "Jetty was updated: the running server (protocol {}) is older than this window \
                 (protocol {P}). Restart it now (every terminal ends) or later (this window \
                 closes; your other windows keep working).",
                P - 1
            )
        );
        let (newer, _) = banner(&same(P + 1), None, false, R).expect("banner");
        assert_eq!(
            newer,
            format!(
                "This window (protocol {P}) is older than the running server (protocol {}). \
                 Close it and start Jetty again.",
                P + 1
            )
        );
        assert!(!older.contains(ours) && !newer.contains(ours));
    }

    #[test]
    fn connected_on_an_older_protocol_offers_later_that_hides() {
        let ready = || ServerStatus::Conn(ConnState::Ready);
        let (text, action) = banner(&ready(), Some(P - 1), false, R).expect("banner");
        assert_eq!(
            action,
            BannerAction::RestartNowOrLater {
                closes_window: false
            }
        );
        assert_eq!(
            text,
            format!(
                "The Jetty server is from an older version (protocol {}). Restart it to finish \
                 the update; every terminal ends.",
                P - 1
            )
        );
        assert_eq!(banner(&ready(), Some(P - 1), true, R), None);
    }

    #[test]
    fn connected_on_this_protocol_shows_nothing() {
        let ready = ServerStatus::Conn(ConnState::Ready);
        assert_eq!(banner(&ready, Some(P), false, R), None);
        assert_eq!(banner(&ready, None, false, R), None);
    }

    #[test]
    fn the_other_states_keep_their_actions() {
        assert_eq!(
            banner(&ServerStatus::Conn(ConnState::ServerGone), None, false, R).map(|b| b.1),
            Some(BannerAction::Reconnect)
        );
        assert_eq!(
            banner(&ServerStatus::Failed("x"), None, false, R),
            Some(("x".to_owned(), BannerAction::Reconnect))
        );
        assert_eq!(
            banner(&ServerStatus::Connecting, None, false, R).map(|b| b.1),
            Some(BannerAction::None)
        );
        assert_eq!(
            banner(&ServerStatus::Conn(ConnState::Closed), None, false, R),
            None
        );
    }
}
