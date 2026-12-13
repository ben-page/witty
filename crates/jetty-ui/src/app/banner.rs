//! The banner's glue: [`ClientApp::current_banner`] reads the window's link, asks the model
//! (`crate::banner`) what to show, [`ClientApp::draw_banner`] draws it, and [`ClientApp::later`]
//! answers the "Later" button. An older server offers "Restart Now…" and "Later".

use egui::{Align, Color32, Frame, Layout, Margin, RichText, Stroke, Ui};

use super::{ClientApp, Confirmed, Dialog, Link};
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

/// The confirmation "Restart server" shows.
pub(super) fn restart_server_dialog() -> Dialog {
    Dialog::Confirm {
        text: "Restarting the Jetty server ends every terminal in every workspace, including \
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
    egui::Panel::top("jetty-banner")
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

impl ClientApp {
    /// The "server stopped" banner, when the window has one, and what its buttons do.
    pub(super) fn draw_banner(&mut self, ui: &mut Ui) {
        if let Some((text, action)) = self.current_banner() {
            let mut clicked = false;
            let mut later = false;
            // The buttons are laid out first, from the right edge, so they
            // stay in the window; the text wraps in the width they leave.
            banner_panel().show(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.scope(|ui| {
                        banner_button_style(ui.style_mut());
                        match action {
                            BannerAction::None => {}
                            BannerAction::Reconnect => clicked = ui.button("Restart").clicked(),
                            BannerAction::RestartNowOrLater { .. } => {
                                later = ui.button("Later").clicked();
                                clicked = ui.button("Restart Now…").clicked();
                            }
                        }
                    });
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(text).color(Color32::WHITE)).wrap());
                    });
                });
            });
            match action {
                BannerAction::Reconnect if clicked => self.restart(),
                BannerAction::RestartNowOrLater { closes_window } => {
                    if clicked {
                        self.ask_restart_server();
                    } else if later {
                        self.later(closes_window);
                    }
                }
                _ => {}
            }
        }
    }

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

    /// The banner's Restart Now…: asks before stopping the older server.
    pub(super) fn ask_restart_server(&mut self) {
        self.open_dialog(restart_server_dialog());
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
        for name in jetty_config::SCHEME_NAMES {
            let mut st = egui::Style::default();
            apply_style_to(
                &mut st,
                &chrome_colors(&jetty_config::scheme(name).unwrap()),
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
        app.link = super::super::Link::Failed("The Jetty server could not start. ".repeat(6));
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
            .find(|(t, _)| t.starts_with("The Jetty server could not start."))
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
