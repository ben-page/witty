//! The notice line and the resize-mode hint: a non-interactive overlay at the
//! terminal area's bottom-left, so showing either never resizes the panes. It
//! goes above the toasts where the two would overlap: it takes no clicks, so it
//! can move, and their buttons stay put.
//! It draws from the `String` stored when the notice arrived and from the
//! `&'static` hint, and allocates nothing per frame.

use std::time::{Duration, Instant};

use egui::{Align2, Frame, Id, Rect, Ui, pos2};

use witty_protocol::CapError;

use super::{ClientApp, not_launched};
use crate::settings_state::SettingsFileError;

/// The notice line while resize mode is on.
const RESIZE_HINT: &str = "Resize panes: arrows (Shift: 5 cells); Enter or Esc to finish.";

/// Space between the overlay and the area's bottom-left corner, in points.
const MARGIN: f32 = 8.0;

/// The notice for a settings file with errors: how many, and the first.
/// Each error is a `ConfigError`'s text (it carries the line and column).
/// `errors` is not empty.
pub(super) fn settings_errors(errors: &[SettingsFileError]) -> String {
    let first = errors.first().map_or("", SettingsFileError::text);
    match errors.len() {
        1 => format!("The settings file has 1 error: {first}"),
        n => format!("The settings file has {n} errors; the first: {first}"),
    }
}

/// Allow six seconds for the first line and three per extra line, up to
/// eighteen seconds. Count every 80 characters on a long line separately.
fn notice_time(text: &str) -> Duration {
    let lines = text
        .lines()
        .map(|line| line.chars().count().div_ceil(80).max(1))
        .sum::<usize>()
        .clamp(1, 5);
    Duration::from_secs(6 + 3 * (lines as u64 - 1))
}

/// Both joining and drawing use the same deadline, computed once per notice.
fn timed_notice(text: String) -> (String, Instant) {
    let expires = Instant::now() + notice_time(&text);
    (text, expires)
}

/// The notice a window opens with when the settings file had errors at
/// start (`AppOptions::settings_errors`); `None` when it had none.
pub(super) fn startup_notice(errors: &[SettingsFileError]) -> Option<(String, Instant)> {
    (!errors.is_empty()).then(|| timed_notice(settings_errors(errors)))
}

impl ClientApp {
    /// Shows `text` on the notice line, replacing the notice shown.
    pub(super) fn show_notice(&mut self, text: impl Into<String>) {
        self.notice = Some(timed_notice(text.into()));
        self.notice_is_opening = false;
    }

    /// Shows the server's notice `text`, replacing the notice shown. One the window opened with stays above it while
    /// its time has not passed: the server's first usually comes as the window attaches, before that one was read.
    pub(super) fn show_server_notice(&mut self, text: String) {
        let opening = self
            .notice
            .take_if(|(_, expires)| self.notice_is_opening && Instant::now() < *expires);
        self.show_notice(match opening {
            Some((before, _)) => format!("{before}\n{text}"),
            None => text,
        });
    }

    /// The notice the window opens with: the settings file's errors at
    /// start ([`startup_notice`]), or none.
    pub(super) fn show_startup_notice(&mut self, errors: &[SettingsFileError]) {
        self.notice = startup_notice(errors);
        self.notice_is_opening = self.notice.is_some();
    }

    /// Shows that the window's first launch was refused at a wire cap (it
    /// started the shell instead), after any notice the window opened with.
    pub(super) fn note_refused_launch(&mut self, refused: Option<&CapError>) {
        let Some(e) = refused else { return };
        let text = match self.notice.take() {
            Some((before, _)) => format!("{before}\n{}", not_launched(e)),
            None => not_launched(e),
        };
        self.show_notice(text);
        self.notice_is_opening = true;
    }

    /// Draws the resize hint (while resize mode is on) or the current notice
    /// (until its deadline, then drops it). Returns the overlay's rect
    /// when one was drawn.
    pub(super) fn draw_notice(&mut self, ui: &Ui) -> Option<Rect> {
        let text: &str = if self.mode.resize().is_some() {
            RESIZE_HINT
        } else if let Some((text, expires)) = &self.notice {
            let remaining = expires.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.notice = None;
                return None;
            }
            self.ctx.request_repaint_after(remaining);
            text.as_str()
        } else {
            return None;
        };
        let area = self.mirror.overlay_area(self.ctx.content_rect());
        let id = Id::unique("witty-notice");
        let toasts = super::toasts::drawn_at(&self.ctx);
        let over_toasts = |notice: Rect| toasts.filter(|t| notice.right() + MARGIN > t.left());
        // By its width when last drawn; this frame's is checked below.
        let lifted = self
            .ctx
            .memory(|m| m.area_rect(id))
            .and_then(over_toasts)
            .map(|t| t.top());
        let bottom = lifted.unwrap_or(area.bottom()) - MARGIN;
        let shown = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .pivot(Align2::LEFT_BOTTOM)
            .fixed_pos(pos2(area.left() + MARGIN, bottom))
            .interactable(false)
            .show(ui.ctx(), |ui| {
                ui.set_max_width(area.width() / 2.0);
                Frame::popup(ui.style()).show(ui, |ui| ui.label(text));
            });
        let rect = shown.response.rect;
        if over_toasts(rect).is_some() != lifted.is_some() {
            self.ctx.request_repaint();
        }
        Some(rect)
    }
}

#[cfg(test)]
mod tests {
    use egui::Rect;
    use witty_protocol::{ServerMsg, SplitDir};

    use super::super::test_support::{AREA, FrameIn, split, term, term_view};
    use super::*;

    /// A laid-out two-pane app.
    fn app() -> ClientApp {
        let mut app = ClientApp::for_test();
        app.show(split(SplitDir::Right, term(1), term(2)));
        app.add_term(term(1), term_view(80, 24, 0, 0));
        app.add_term(term(2), term_view(80, 24, 0, 0));
        app
    }

    /// The space `chrome` leaves for the panes in one window frame: the area
    /// the frame laid the panes out in.
    fn left_by_chrome(app: &mut ClientApp, time: f64) -> Rect {
        app.frame(FrameIn::idle().at(time));
        app.mirror.area()
    }

    #[test]
    fn chrome_leaves_the_same_area_with_a_notice_or_the_resize_hint() {
        let mut a = app();
        let plain = left_by_chrome(&mut a, 1.0);
        a.show_notice("x");
        assert_eq!(left_by_chrome(&mut a, 2.0), plain, "notice");
        a.notice = None;
        let tab = a.active_tab_id().expect("a tab");
        a.enter_mode(crate::key_mode::KeyMode::Resize(tab));
        assert!(a.mode.resize().is_some());
        assert_eq!(left_by_chrome(&mut a, 3.0), plain, "resize hint");
    }

    #[test]
    fn notice_is_not_interactable() {
        let mut a = app();
        a.show_notice("x");
        let mut rect = None;
        for t in [1.0, 2.0] {
            a.pass_in(AREA, t, Vec::new(), |app, ui| rect = app.draw_notice(ui));
        }
        let rect = rect.expect("the notice is drawn");
        let at = rect.center();
        assert!(
            a.mirror.panes().any(|p| p.outer.contains(at)),
            "the notice sits over a pane"
        );
        assert_eq!(
            a.ctx.layer_id_at(at),
            Some(egui::LayerId::background()),
            "the click reaches the panes' layer"
        );
        // The keyboard on pane 2: a press that reaches pane 1 focuses it.
        a.mirror.focus(term(2));
        a.take_sent();
        a.press_at(at);
        assert!(!a.take_sent().is_empty(), "the pane took the click");
    }

    #[test]
    fn a_startup_settings_error_shows_as_a_notice() {
        assert_eq!(startup_notice(&[]), None, "no error, no notice");
        let (text, _) = startup_notice(&["bad key at line 3".into()]).expect("a notice");
        assert_eq!(text, "The settings file has 1 error: bad key at line 3");
        let two: [SettingsFileError; 2] =
            ["bad key at line 3".into(), "bad value at line 9".into()];
        let (text, _) = startup_notice(&two).expect("a notice");
        assert_eq!(
            text,
            "The settings file has 2 errors; the first: bad key at line 3"
        );
        let mut a = app();
        a.notice = startup_notice(&two);
        let mut drawn = None;
        a.pass_in(AREA, 1.0, Vec::new(), |app, ui| drawn = app.draw_notice(ui));
        assert!(drawn.is_some(), "the first frame draws it");
    }

    #[test]
    fn each_line_counts_in_groups_of_eighty_characters() {
        for (text, seconds) in [
            (String::new(), 6),
            ("界".repeat(80), 6),
            ("界".repeat(81), 9),
            ("x".repeat(160), 9),
            ("x".repeat(161), 12),
            (format!("{}\r\nnext", "x".repeat(80)), 9),
            (format!("{}\nnext", "x".repeat(81)), 12),
            ("one\n\nthree\nfour".to_owned(), 15),
            ("x".repeat(321), 18),
            ("line\n".repeat(100), 18),
        ] {
            assert_eq!(notice_time(&text), Duration::from_secs(seconds), "{text:?}");
        }
    }

    /// Bring the deadline closer without sleeping.
    fn advance(a: &mut ClientApp, seconds: u64) {
        a.notice.as_mut().expect("a notice").1 -= Duration::from_secs(seconds);
    }

    fn drawn_after(a: &mut ClientApp, seconds: u64) -> bool {
        advance(a, seconds);
        let mut drawn = None;
        a.pass_in(AREA, 1.0, Vec::new(), |app, ui| drawn = app.draw_notice(ui));
        drawn.is_some()
    }

    #[test]
    fn a_long_opening_notice_joins_only_while_its_own_time_lasts() {
        for seconds in [6, 9] {
            let mut a = app();
            a.take_startup_errors(vec!["界".repeat(81).as_str().into()]);
            let before = shown(&a).expect("opening notice").to_owned();
            advance(&mut a, seconds);

            a.deliver(ServerMsg::notice("first"));

            if seconds == 6 {
                assert_eq!(shown(&a), Some(format!("{before}\nfirst").as_str()));
                assert!(drawn_after(&mut a, 9));
            } else {
                assert_eq!(shown(&a), Some("first"));
            }
        }
    }

    #[test]
    fn long_notices_count_characters_and_stop_at_eighteen_seconds() {
        let mut a = app();
        a.show_notice("界".repeat(80));
        assert!(!drawn_after(&mut a, 6));
        a.show_notice("界".repeat(81));
        assert!(drawn_after(&mut a, 6));
        assert!(!drawn_after(&mut a, 3));
        a.show_notice("界".repeat(800));
        assert!(drawn_after(&mut a, 15));
        assert!(!drawn_after(&mut a, 3));
    }

    #[test]
    fn notice_expires() {
        let mut a = app();
        a.show_notice("x");
        assert!(!drawn_after(&mut a, 6));
        assert!(a.notice.is_none());
    }

    const OPENING: &str = "The settings file has 1 error: bad key";

    /// An app whose window opened with [`OPENING`].
    fn opened_with_an_error() -> ClientApp {
        let mut a = app();
        a.take_startup_errors(vec!["bad key".into()]);
        a
    }

    fn shown(a: &ClientApp) -> Option<&str> {
        a.notice.as_ref().map(|(text, _)| text.as_str())
    }

    #[test]
    fn the_servers_first_notice_goes_under_the_one_the_window_opened_with() {
        let mut a = opened_with_an_error();
        advance(&mut a, 3);
        let before = Instant::now();

        a.deliver(ServerMsg::notice("first"));
        assert_eq!(shown(&a), Some(format!("{OPENING}\nfirst").as_str()));
        let expires = a.notice.as_ref().expect("a notice").1;
        assert!(
            expires >= before + Duration::from_secs(9),
            "both get the full time"
        );
        assert!(drawn_after(&mut a, 6));

        a.deliver(ServerMsg::notice("second"));
        assert_eq!(shown(&a), Some("second"), "the second replaces both");
        assert!(!drawn_after(&mut a, 6));
    }

    #[test]
    fn a_window_that_opened_with_no_notice_has_no_opening_one() {
        let mut a = app();
        a.take_startup_errors(Vec::new());
        assert!(!a.notice_is_opening);
    }

    #[test]
    fn a_refused_first_launch_stays_above_the_servers_first_notice() {
        let mut a = opened_with_an_error();
        let e = CapError::BadText { field: "path" };
        a.note_refused_launch(Some(&e));

        a.deliver(ServerMsg::notice("first"));

        let expected = format!("{OPENING}\n{}\nfirst", not_launched(&e));
        assert_eq!(shown(&a), Some(expected.as_str()));
        assert!(drawn_after(&mut a, 9));
        a.deliver(ServerMsg::notice("later"));
        assert_eq!(shown(&a), Some("later"));
    }

    #[test]
    fn an_opening_notice_whose_time_has_passed_is_not_brought_back() {
        let mut a = opened_with_an_error();
        advance(&mut a, 6);

        a.deliver(ServerMsg::notice("first"));

        assert_eq!(shown(&a), Some("first"));
    }

    /// The notice the window shows itself is not one it opened with, so the server's next replaces it too.
    #[test]
    fn a_notice_the_window_shows_itself_replaces_the_one_it_opened_with() {
        let mut a = opened_with_an_error();

        a.show_notice("its own");
        assert_eq!(shown(&a), Some("its own"));

        a.deliver(ServerMsg::notice("first"));
        assert_eq!(shown(&a), Some("first"));
    }
}
