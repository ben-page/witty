//! What the loop does with the server's messages and with a click's activation token: the Overview and the
//! notification messages in, the `ShowOverview` ask and the window launch out.

use std::time::Instant;

use witty_protocol::{ClientMsg, ServerMsg, WireToken};

use super::{Ended, Loop, Next, TOKEN_KEEP, checked};
use crate::launch::{Launch, Launcher};
use crate::ports::ConfigWriter;

impl<L: Launcher, W: ConfigWriter> Loop<'_, L, W> {
    pub(super) fn server(&mut self, msg: ServerMsg, now: Instant) -> Next {
        match msg {
            ServerMsg::Overview(view) => {
                let actions = self.policy.on_view(&view, &self.settings, now);
                self.apply(actions);
                self.view = view;
                let actions = self.notice.on_overview(self.notice_conditions());
                self.apply_notice(actions);
                self.refresh_tray();
            }
            ServerMsg::TerminalNotification(n) => {
                let actions = self.policy.on_program(&n, &self.view, &self.settings, now);
                self.apply(actions);
            }
            ServerMsg::OpenWindow { workspace } => {
                let token = self.take_token(now);
                self.launch(Launch::AttachWorkspace(workspace), token);
            }
            ServerMsg::OpenOverview { request } => {
                let token = self.take_token(now);
                self.launch(Launch::Overview(request), token);
            }
            ServerMsg::WindowClosed => {
                tracing::info!("the server closed the tray's connection");
                return Next::Stop(Ended::ServerClosed);
            }
            // The handshake (`connect_tray`) takes `Welcome` and `Incompatible`; the rest are a window's, and the tray
            // shows none of them.
            ServerMsg::Welcome { .. }
            | ServerMsg::Incompatible { .. }
            | ServerMsg::Workspace(_)
            | ServerMsg::TermUpdate(_)
            | ServerMsg::SelectedText { .. }
            | ServerMsg::ClosedSessions(_)
            | ServerMsg::ForegroundBusy { .. }
            | ServerMsg::Notice { .. }
            | ServerMsg::TabDropOffered { .. }
            | ServerMsg::Workspaces(_)
            | ServerMsg::RepoOffer { .. }
            | ServerMsg::Activity { .. }
            | ServerMsg::ActivityOutput { .. }
            | ServerMsg::ConsentRequest(_)
            | ServerMsg::ConsentWithdrawn { .. }
            | ServerMsg::Raise { .. }
            | ServerMsg::OverviewRequest(_)
            | ServerMsg::Span { .. }
            | ServerMsg::SearchResult { .. }
            | ServerMsg::NeedsYou { .. }
            | ServerMsg::WittyMode { .. }
            | ServerMsg::SearchMatches { .. }
            | ServerMsg::QuickMatches { .. }
            | ServerMsg::AgentMessages { .. }
            | ServerMsg::HandedOff
            | ServerMsg::Link { .. }
            // An upgrade is told to windows only; the tray sees its server's connection end.
            | ServerMsg::Upgrading
            | ServerMsg::Relaunch { .. }
            | ServerMsg::UpgradeAborted { .. }
            // The server's exit is told to windows only; the tray sees its server's connection end.
            | ServerMsg::Exiting
            // Nothing in the tray closes a terminal.
            | ServerMsg::CloseAsks { .. }
            // Nothing in the tray moves a tab.
            | ServerMsg::GitResult { .. }
            | ServerMsg::GitChanged { .. }
            | ServerMsg::Installed { .. }
            | ServerMsg::GitExpired { .. }
            | ServerMsg::GitEvent { .. }
            | ServerMsg::LayoutPanels { .. }
            | ServerMsg::HostingResult { .. }
        | ServerMsg::ClipboardQuestion { .. }
        | ServerMsg::ClipboardWrite { .. }
        | ServerMsg::Placed { .. }
            // Nothing in the tray sends `Sync`.
            | ServerMsg::Synced { .. } => {}
        }
        Next::Continue
    }

    /// Sends the server the message `msg` builds around `token` (a click's: when the host gave none, the maker
    /// makes one, so this is only for click paths), and keeps the token for the window launch the
    /// server may ask for in reply (`OpenWindow`, `OpenOverview`).
    pub(super) fn ask(
        &mut self,
        token: Option<String>,
        now: Instant,
        msg: impl FnOnce(Option<WireToken>) -> ClientMsg,
    ) {
        let token = checked(self.click_token_for(token));
        self.token = token.as_ref().map(|t| (t.as_str().to_owned(), now));
        let _ = self.out.send(msg(token));
    }

    /// The token for a click: the host's, if this display can use it, else one the [`ClickToken`] makes.
    pub(super) fn click_token_for(&self, host: Option<String>) -> Option<String> {
        host.filter(|t| self.click_token.serves(t))
            .or_else(|| self.click_token.mint())
    }

    /// The kept token, if it is at most [`TOKEN_KEEP`] old; it is used once.
    pub(super) fn take_token(&mut self, now: Instant) -> Option<String> {
        self.token
            .take()
            .filter(|(_, at)| now.saturating_duration_since(*at) <= TOKEN_KEEP)
            .map(|(t, _)| t)
    }

    pub(super) fn launch(&self, what: Launch, token: Option<String>) {
        if let Err(e) = self
            .launcher
            .launch(what, checked(token).map(WireToken::into_string))
        {
            tracing::warn!(error = %e, "could not open a window");
        }
    }
}
