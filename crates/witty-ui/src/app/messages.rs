//! The messages between agents in this window: the subscription to them, what a click on them asks for, and their
//! drawing beside an agent's terminal and in the Overview.
//!
//! The window is subscribed only while something on screen shows messages ([`ClientApp::needs_message_feed`]), and holds
//! none otherwise. How many an agent has comes with its terminal, so a count needs no subscription.
//!
//! `rows` draws a list of messages, `panel` the Messages page of an activity panel, `foot` that page's controls, `page`
//! the Overview's Messages page, and `tests` holds them to their behaviour through whole frames.

use std::collections::HashMap;

use witty_protocol::{ClientMsg, ServerMsg, TerminalId};

use self::panel::{Ask, PageState};
use super::{ClientApp, Dialog};
use crate::ConnState;
use crate::messages::{MessageFeed, PanelPage};
use crate::raise::Bring;
use crate::selection::CopyTarget;

mod foot;
pub(super) mod page;
pub(super) mod panel;
pub(super) mod rows;

/// The window's messages between agents.
#[derive(Default)]
pub(super) struct MessagesUi {
    feed: MessageFeed,
    /// The server was last asked to send them.
    subscribed: bool,
    /// What each Messages page keeps between frames.
    pages: HashMap<TerminalId, PageState>,
}

impl MessagesUi {
    /// The messages, empty while the window is not subscribed.
    pub(super) fn feed(&self) -> &MessageFeed {
        &self.feed
    }

    /// What `term`'s Messages page draws from.
    pub(super) fn page(&mut self, term: TerminalId) -> (&MessageFeed, &mut PageState) {
        (&self.feed, self.pages.entry(term).or_default())
    }

    /// Takes a part of the feed. One that was on its way when the subscription ended changes nothing.
    pub(super) fn apply(&mut self, msg: &ServerMsg) {
        if self.subscribed {
            self.feed.apply(msg);
        }
    }

    /// Notes that the server is asked to send the messages, or to stop, which drops them.
    fn subscribe(&mut self, on: bool) {
        self.subscribed = on;
        if !on {
            self.feed.clear();
            self.pages.clear();
        }
    }
}

impl ClientApp {
    /// Whether something on screen shows messages: the Overview's page, or a panel. The page keeps them while a question
    /// has its place.
    fn needs_message_feed(&self) -> bool {
        match self.dialog.as_ref() {
            Some(Dialog::Messages(_)) => return true,
            Some(Dialog::Consent(c)) if c.back.is_some() => return true,
            _ => {}
        }
        let shows =
            |&(term, _): &(TerminalId, _)| self.mirror.panel_page(term) == PanelPage::Messages;
        self.mirror.panels().iter().any(shows)
    }

    /// Subscribes to the messages once something shows them, and ends that once nothing does. After the frame is drawn,
    /// so a page opened in it is asked for at once. A new connection starts without a subscription.
    pub(super) fn sync_message_feed(&mut self) {
        let on = self.needs_message_feed();
        if on != self.messages.subscribed && self.conn_state() == Some(ConnState::Ready) {
            self.messages.subscribe(on);
            self.send(ClientMsg::SubscribeMessages { on });
        }
    }

    /// Does what a click among the messages asked for.
    pub(super) fn messages_asked(&mut self, ask: Ask) {
        match ask {
            Ask::Send(msg) => self.send(msg),
            Ask::GoTo(term) => self.reveal_with_token(Bring::Terminal(term)),
            Ask::Copy(text) => self.set_clipboard(CopyTarget::Clipboard, text),
        }
    }
}

#[cfg(test)]
mod tests;
