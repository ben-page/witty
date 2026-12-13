//! The banner's glue: [`ClientApp::current_banner`] reads the window's link, asks the model
//! (`crate::banner`) what to show, and [`ClientApp::later`] answers the "Later" button. An older
//! server offers "Restart Now…" and "Later".

use super::{ClientApp, Link};
use crate::banner::{BannerAction, LinkStatus, banner};
use crate::conn::Connection;

/// The window's link as the banner sees it.
fn link_status(link: &Link) -> LinkStatus<'_> {
    match link {
        Link::Connecting(_) => LinkStatus::Connecting,
        Link::Failed(e) => LinkStatus::Failed(e),
        Link::Live(_) | Link::Ended(..) => link
            .state()
            .map_or(LinkStatus::Connecting, LinkStatus::Conn),
    }
}

impl ClientApp {
    /// The banner for this window's link.
    pub(super) fn current_banner(&self) -> Option<(String, BannerAction)> {
        let negotiated = self.link.conn().and_then(Connection::proto);
        banner(
            &link_status(&self.link),
            negotiated,
            self.life.later_chosen(),
        )
    }

    /// "Later": closes a window the server refused, with no `Detach` (the
    /// server never attached it); on a connected window, hides the banner.
    pub(super) fn later(&mut self, closes_window: bool) {
        if closes_window {
            self.life.mark_detached();
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            self.life.choose_later();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_closes_a_refused_window() {
        let mut app = ClientApp::for_test();
        let out = app.pass_in(
            super::super::test_support::AREA,
            1.0,
            Vec::new(),
            |app, _| {
                app.later(true);
            },
        );
        let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(
            commands.contains(&egui::ViewportCommand::Close),
            "{commands:?}"
        );
        assert_eq!(app.take_sent(), Vec::new(), "no Detach");
        assert!(app.life.detached(), "on_exit sends no Detach either");
    }

    #[test]
    fn later_on_a_connected_window_hides_the_banner() {
        let mut app = ClientApp::for_test();
        app.later(false);
        assert!(app.life.later_chosen());
        assert_eq!(app.take_sent(), Vec::new());
    }
}
