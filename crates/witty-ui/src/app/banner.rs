//! The banner's glue: [`ClientApp::current_banner`] reads the window's server connection, asks the model
//! (`crate::banner`) what to show, [`ClientApp::draw_banner`] draws it, and [`ClientApp::later`]
//! answers the "Later" button. An older server offers "Upgrade…" when the
//! keeper says it can hand its terminals over, else "Restart Now…", and
//! "Later". An upgrade's own banners come first (`upgrade`), and
//! [`ClientApp::banner_clicked`] carries out every button.

use egui::{Align, Color32, Frame, Layout, Margin, RichText, Stroke, Ui};

use super::{ClientApp, Confirmed, Dialog, Server};
use crate::banner::{BannerAction, ServerStatus, banner};
use crate::conn::Connection;
use crate::upgrade::UpgradeBanner;

/// The window's server connection as the banner sees it.
pub(super) fn server_status(server: &Server) -> ServerStatus<'_> {
    match server {
        Server::Connecting(_) => ServerStatus::Connecting,
        Server::Failed(e) => ServerStatus::Failed(e),
        Server::Live(_) | Server::Ended(..) => server
            .state()
            .map_or(ServerStatus::Connecting, ServerStatus::Conn),
    }
}

/// The confirmation "Restart server" shows.
pub(super) fn restart_server_dialog() -> Dialog {
    Dialog::Confirm {
        text: "Restarting the Witty server ends every terminal in every workspace, including \
               detached ones."
            .to_owned(),
        ok: "Restart server",
        then: Confirmed::RestartServer,
    }
}

/// The banner's fill: a dark red, whatever the scheme.
const BANNER_FILL: Color32 = Color32::from_rgb(0x6b, 0x24, 0x24);

/// The "server stopped" banner's panel: its own fill, no separator line.
fn banner_panel() -> egui::Panel {
    egui::Panel::top("witty-banner")
        .frame(
            Frame::new()
                .fill(BANNER_FILL)
                .inner_margin(Margin::symmetric(8, 4)),
        )
        .show_separator_line(false)
}

/// The banner button's look: white text on reds a step lighter than the
/// banner, whatever the scheme (the chrome's text and fills are made for
/// the chrome background, not for the banner's red).
fn banner_button_style(style: &mut egui::Style) {
    let w = &mut style.visuals.widgets;
    for (v, fill) in [
        (&mut w.inactive, Color32::from_rgb(0x8a, 0x34, 0x34)),
        (&mut w.hovered, Color32::from_rgb(0x9e, 0x3d, 0x3d)),
        (&mut w.active, Color32::from_rgb(0x7a, 0x2c, 0x2c)),
    ] {
        v.weak_bg_fill = fill;
        v.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    }
}

/// Draws the banner: `text` and `action`'s buttons, laid out first from the
/// right edge so they stay in the window (the text wraps in the width they
/// leave). Returns whether its main button and its other button (Later, Keep
/// Old Build) were clicked.
fn banner_buttons(ui: &mut Ui, text: String, action: BannerAction) -> (bool, bool) {
    let (mut main, mut other) = (false, false);
    banner_panel().show(ui, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.scope(|ui| {
                banner_button_style(ui.style_mut());
                let (main_label, other_label) = match action {
                    BannerAction::None => (None, None),
                    BannerAction::Reconnect => (Some("Restart"), None),
                    BannerAction::RestartNowOrLater { .. } => (Some("Restart Now…"), Some("Later")),
                    BannerAction::UpgradeOrLater { .. } => (Some("Upgrade…"), Some("Later")),
                    BannerAction::Later { .. } => (None, Some("Later")),
                    BannerAction::TryAgainOrLater { .. } => (Some("Try Again"), Some("Later")),
                    BannerAction::EndOldOrKeep => {
                        (Some("End Old Terminals…"), Some("Keep Old Build"))
                    }
                };
                // Right to left: the other button sits at the edge.
                if let Some(label) = other_label {
                    other = ui.button(label).clicked();
                }
                if let Some(label) = main_label {
                    main = ui.button(label).clicked();
                }
            });
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(text).color(Color32::WHITE)).wrap());
            });
        });
    });
    (main, other)
}

impl ClientApp {
    /// The "server stopped" banner, when the window has one, and what its buttons do.
    pub(super) fn draw_banner(&mut self, ui: &mut Ui) {
        if let Some((text, action)) = self.current_banner() {
            let (clicked, other) = banner_buttons(ui, text, action);
            self.banner_clicked(action, clicked, other);
        }
    }

    /// The banner for this window: an upgrade's, else its connection's.
    pub(super) fn current_banner(&self) -> Option<(String, BannerAction)> {
        match self.upgrade_banner() {
            UpgradeBanner::Connection => {}
            UpgradeBanner::Hidden => return None,
            UpgradeBanner::Shows(text, action) => return Some((text, action)),
        }
        let negotiated = self.server.conn().and_then(Connection::proto);
        banner(
            &server_status(&self.server),
            negotiated,
            self.life.later_chosen(),
            self.upgrade_offer(),
        )
    }

    /// "Later": closes a window the server refused, with no `Detach` (the
    /// server never attached it); on a connected window, hides the banner.
    pub(super) fn later(&mut self, closes_window: bool) {
        if closes_window {
            if !self.guard_git("Close this window?", "Close", Confirmed::DismissWindow) {
                self.close_empty_window();
            }
        } else {
            self.life.choose_later();
        }
    }

    /// The banner's Restart Now…: asks before stopping the older server.
    pub(super) fn ask_restart_server(&mut self) {
        self.open_dialog(restart_server_dialog());
    }

    /// Carries out the banner's button: `main` is the first (Restart, Restart Now…, Upgrade…, Try Again, End Old
    /// Terminals…), `other` the second (Later, Keep Old Build).
    pub(super) fn banner_clicked(&mut self, action: BannerAction, main: bool, other: bool) {
        // `main` wins when both were clicked in one frame.
        match (action, main, other) {
            (BannerAction::Reconnect, true, _) => {
                if !self.guard_git(
                    "Reconnect to the server?",
                    "Reconnect",
                    Confirmed::Reconnect,
                ) {
                    self.restart();
                }
            }
            (BannerAction::RestartNowOrLater { .. }, true, _) => self.ask_restart_server(),
            (BannerAction::UpgradeOrLater { .. }, true, _) => self.ask_upgrade(),
            (BannerAction::TryAgainOrLater { .. }, true, _) => self.try_upgrade_again(),
            (BannerAction::EndOldOrKeep, true, _) => self.ask_end_old_terminals(),
            (
                BannerAction::RestartNowOrLater { closes_window }
                | BannerAction::UpgradeOrLater { closes_window }
                | BannerAction::Later { closes_window }
                | BannerAction::TryAgainOrLater { closes_window },
                false,
                true,
            ) => self.later(closes_window),
            // Keep Old Build: this window closes; the old build's windows serve on.
            (BannerAction::EndOldOrKeep, false, true) => self.later(true),
            // No button, or one these banners do not have: Later has only the second, Reconnect only the first.
            (BannerAction::None | BannerAction::Later { .. }, true, _)
            | (BannerAction::None | BannerAction::Reconnect, false, true)
            | (_, false, false) => {}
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

    #[test]
    fn the_banner_button_reads_on_every_scheme() {
        use crate::chrome::{apply_style_to, chrome_colors, contrast32};
        for name in witty_config::SCHEME_NAMES {
            let mut st = egui::Style::default();
            apply_style_to(
                &mut st,
                &chrome_colors(&witty_config::scheme(name).unwrap()),
            );
            banner_button_style(&mut st);
            let w = &st.visuals.widgets;
            for (state, v) in [
                ("rest", w.inactive),
                ("hover", w.hovered),
                ("pressed", w.active),
            ] {
                // A transparent fill shows the banner's own.
                let fill = if v.weak_bg_fill.a() == 0 {
                    BANNER_FILL
                } else {
                    v.weak_bg_fill
                };
                let r = contrast32(v.fg_stroke.color, fill);
                assert!(r >= 4.5, "{name}: banner button text at {state} is {r:.2}");
            }
        }
    }

    /// The line segments a panel drew in one headless frame.
    fn panel_lines(panel: impl FnOnce() -> egui::Panel) -> usize {
        let ctx = egui::Context::default();
        let mut panel = Some(panel);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            if let Some(p) = panel.take() {
                p().show(ui, |ui| ui.label("notice"));
            }
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter(|cs| matches!(cs.shape, egui::Shape::LineSegment { .. }))
            .count()
    }

    #[test]
    fn the_banner_draws_no_separator_line() {
        assert_eq!(panel_lines(banner_panel), 0, "banner");
    }

    #[test]
    fn a_long_banner_wraps_inside_a_narrow_window() {
        use super::super::test_support::window;
        let screen = window(600.0, 400.0);
        let mut app = ClientApp::for_test();
        crate::chrome::install_fonts(&app.ctx);
        app.server = super::super::Server::Failed("The Witty server could not start. ".repeat(6));
        let mut out = None;
        for t in 1..=3 {
            out = Some(app.pass_in(screen, f64::from(t), Vec::new(), |app, ui| {
                app.chrome(ui);
            }));
        }
        let texts: Vec<(String, egui::Rect)> = out
            .expect("a frame")
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Text(t) => {
                    Some((t.galley.text().to_owned(), t.visual_bounding_rect()))
                }
                _ => None,
            })
            .collect();
        assert!(
            texts.iter().any(|(t, _)| t == "Restart"),
            "no Restart button: {texts:?}"
        );
        let (_, body) = texts
            .iter()
            .find(|(t, _)| t.starts_with("The Witty server could not start."))
            .expect("the banner's text");
        assert!(body.left() < 20.0, "the text starts at {}", body.left());
        assert!(body.height() > 30.0, "one line, {} high", body.height());
        for (text, rect) in &texts {
            assert!(
                rect.right() <= screen.right(),
                "{text:?} ends at {} in a window {} wide",
                rect.right(),
                screen.width()
            );
        }
    }
}
