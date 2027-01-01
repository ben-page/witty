//! How a list submenu taller than the window opens, from the keyboard and
//! with the mouse, from a bar at the top and at the bottom: at its top, or
//! with the current tab in view, wherever it or another list was scrolled to
//! before; and laid out from its first frame as in every later one, no title
//! on two lines.

use egui::{Event, Rect, Vec2, vec2};
use witty_config::MenuPosition;
use witty_protocol::{SessionId, SessionView, TabView, WireChars, WireName};

use super::mode::MenuBarMode;
use super::scroll_tests::{TAB_MENU, bar_frame_at, facts};
use super::tree::TOP_MENUS;
use super::*;
use crate::command::WindowFacts;
use crate::test_events::{click_at, page_down};
use crate::test_frame::{Drawn, HeadlessUi};

/// A window too short for the lists.
const SHORT: Vec2 = vec2(1000.0, 420.0);

/// How a test opens the lists.
#[derive(Clone, Copy, Debug, PartialEq)]
enum By {
    /// Menu mode's open path.
    Keys,
    /// Clicks and hovers.
    Mouse,
}

const WAYS: [(By, MenuPosition); 4] = [
    (By::Keys, MenuPosition::Top),
    (By::Keys, MenuPosition::Bottom),
    (By::Mouse, MenuPosition::Top),
    (By::Mouse, MenuPosition::Bottom),
];

/// A title a narrow row would break: it has a space.
fn title(i: usize) -> String {
    format!("user@host: ~/projects/number-{i:02}")
}

fn titled_tabs(n: usize) -> Vec<TabView> {
    let mut tabs = super::scroll_tests::tabs(n as u64);
    for (i, t) in tabs.iter_mut().enumerate() {
        t.title = WireChars::cut(title(i));
    }
    tabs
}

fn closed(n: usize) -> Vec<SessionView> {
    (0..n)
        .map(|i| SessionView {
            id: SessionId::from(i as u64 + 1),
            title: WireName::cut(format!("closed {i:02}")),
            cwd: None,
            last_command: None,
            profile: None,
        })
        .collect()
}

/// A window whose bar's Tab menu the test opens.
struct Window<'a> {
    h: HeadlessUi,
    cx: WindowFacts<'a>,
    by: By,
    side: MenuPosition,
    mode: MenuBarMode,
    highlight: Option<usize>,
}

impl<'a> Window<'a> {
    fn new(cx: WindowFacts<'a>, (by, side): (By, MenuPosition)) -> Self {
        let mut w = Self {
            h: HeadlessUi::new(SHORT),
            cx,
            by,
            side,
            mode: MenuBarMode::Off,
            highlight: None,
        };
        w.settle(Vec::new());
        w
    }

    fn step(&mut self, events: Vec<Event>) -> Drawn {
        bar_frame_at(
            &mut self.h,
            self.side,
            &self.cx,
            &self.mode,
            self.highlight,
            events,
        )
        .1
    }

    /// A frame with `events`, then enough without for a scroll to end.
    fn settle(&mut self, events: Vec<Event>) -> Drawn {
        let mut drawn = self.step(events);
        for _ in 0..40 {
            drawn = self.step(Vec::new());
        }
        drawn
    }

    /// Opens the Tab menu's list `name`; the frames from then on.
    fn open(&mut self, name: &str) -> Vec<Drawn> {
        let first = match self.by {
            By::Keys => {
                let at = menu_entries(&TOP_MENUS[TAB_MENU], &self.cx)
                    .iter()
                    .position(|e| e.label == name)
                    .unwrap();
                if self.mode == MenuBarMode::Off {
                    self.mode = MenuBarMode::Open(vec![TAB_MENU]);
                    self.settle(Vec::new());
                }
                self.mode = MenuBarMode::Open(vec![TAB_MENU, at]);
                Vec::new()
            }
            By::Mouse => {
                if !self.step(Vec::new()).has_text(name) {
                    let tab = self.step(Vec::new()).text_rect("Tab").center();
                    self.step(vec![Event::PointerMoved(tab)]);
                    self.settle(click_at(tab));
                }
                let entry = self.step(Vec::new()).text_rect(name).center();
                self.step(vec![Event::PointerMoved(entry)]);
                click_at(entry)
            }
        };
        let mut drawn = vec![self.step(first)];
        drawn.extend((0..12).map(|_| self.step(Vec::new())));
        drawn
    }

    /// Closes every menu.
    fn close(&mut self) {
        match self.by {
            By::Keys => self.mode = MenuBarMode::Off,
            By::Mouse => {
                let away = egui::pos2(SHORT.x - 4.0, SHORT.y / 2.0);
                self.step(vec![Event::PointerMoved(away)]);
                self.step(click_at(away));
            }
        }
        let drawn = self.settle(Vec::new());
        assert!(!drawn.has_text("Go to Tab"), "the menu is closed");
    }
}

/// The row reading `text`, whole inside the window and its clip.
fn shows(drawn: &Drawn, text: &str) -> bool {
    drawn.shapes.iter().any(|cs| {
        matches!(&cs.shape, egui::Shape::Text(t) if t.galley.text() == text
            && cs.clip_rect.contains_rect(Rect::from_min_size(t.pos, t.galley.size()).shrink(1.0)))
    })
}

#[test]
fn a_long_list_opens_at_its_top_wherever_it_was_scrolled_to() {
    let (tabs, closed) = (titled_tabs(40), closed(40));
    let cx = WindowFacts {
        closed: &closed,
        ..facts(&tabs, &[])
    };
    for way in WAYS {
        let mut w = Window::new(cx, way);
        let open = w.open("Go to Tab").pop().unwrap();
        assert!(shows(&open, &title(0)), "{way:?}: opened at the top");
        let at = open.text_rect(&title(1)).center();
        let down = w.settle(page_down(at));
        assert!(!shows(&down, &title(0)), "{way:?}: the wheel scrolled it");
        // Straight to the other list, then back after closing.
        for (n, drawn) in w.open("Recently Closed").iter().enumerate() {
            let any = drawn.has_text("closed 03");
            assert!(
                !any || shows(drawn, "closed 00"),
                "{way:?}: Recently Closed opens scrolled (frame {n})"
            );
        }
        w.close();
        for (n, drawn) in w.open("Go to Tab").iter().enumerate() {
            let any = drawn.has_text(&title(3)) || drawn.has_text(&title(20));
            assert!(
                !any || shows(drawn, &title(0)),
                "{way:?}: Go to Tab opens scrolled (frame {n})"
            );
        }
    }
}

#[test]
fn go_to_tab_opens_with_the_current_tab_in_view() {
    let tabs = titled_tabs(40);
    for current in [0, 5, 20, 39] {
        let cx = WindowFacts {
            active_tab: Some(tabs[current].id),
            ..facts(&tabs, &[])
        };
        for way in WAYS {
            let mut w = Window::new(cx, way);
            // Twice: the second opening finds what the first left.
            for _ in 0..2 {
                let frames = w.open("Go to Tab");
                let first = frames
                    .iter()
                    .position(|d| (0..40).any(|i| d.has_text(&title(i))))
                    .expect("the list is drawn");
                for (n, drawn) in frames[first..].iter().enumerate() {
                    assert!(
                        shows(drawn, &title(current)),
                        "{way:?}: tab {current} is out of view (frame {n}): {:?}",
                        rows(drawn)
                    );
                }
                w.close();
            }
        }
    }
}

#[test]
fn in_menu_mode_a_highlight_past_the_current_tab_is_brought_into_view() {
    let tabs = titled_tabs(40);
    let cx = WindowFacts {
        active_tab: Some(tabs[20].id),
        ..facts(&tabs, &[])
    };
    for side in [MenuPosition::Top, MenuPosition::Bottom] {
        let mut w = Window::new(cx, (By::Keys, side));
        w.open("Go to Tab");
        for to in [0, 39, 12] {
            w.highlight = Some(to);
            let drawn = w.settle(Vec::new());
            assert!(
                shows(&drawn, &title(to)),
                "{side:?}: row {to}: {:?}",
                rows(&drawn)
            );
        }
    }
}

/// The rows of the list `drawn` shows: each title's text, place and lines.
fn rows(drawn: &Drawn) -> Vec<(String, Rect, usize)> {
    drawn
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.text().contains("user@host") => Some((
                t.galley.text().to_owned(),
                Rect::from_min_size(t.pos, t.galley.size()),
                t.galley.rows.len(),
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn a_long_list_keeps_the_layout_of_its_first_frame() {
    let tabs = titled_tabs(40);
    for way in WAYS {
        let mut w = Window::new(facts(&tabs, &[]), way);
        let frames = w.open("Go to Tab");
        let mut shown = frames.iter().map(rows).filter(|r| !r.is_empty());
        let first = shown.next().expect("the list is drawn");
        for (text, _, lines) in &first {
            assert_eq!(*lines, 1, "{way:?}: {text:?} is on two lines");
        }
        for later in shown {
            assert_eq!(first, later, "{way:?}: a row moved");
        }
    }
}

/// The room kept for the scroll bar is the bar's: a list that scrolls is
/// wider than one of the same titles that does not by that alone.
#[test]
fn a_long_list_is_as_wide_as_its_rows_and_its_bar() {
    let width = |n: usize, way| {
        let tabs = titled_tabs(n);
        let mut w = Window::new(facts(&tabs, &[]), way);
        let drawn = w.open("Go to Tab").pop().unwrap();
        let row = drawn.text_rect(&title(1)).center();
        let list = w.h.ctx.layer_id_at(row).expect("the list's layer");
        let drop_down = w.h.ctx.memory(|m| m.area_rect(list.id)).unwrap();
        let text = rows(&drawn)
            .iter()
            .fold(0.0, |x: f32, r| x.max(r.1.right()));
        assert!(
            drop_down.right() - text < 60.0,
            "{way:?}: {drop_down:?} ends far from its rows' text at {text}"
        );
        let bar = w.h.ctx.global_style().spacing.scroll.allocated_width();
        (drop_down.width(), bar)
    };
    for way in WAYS {
        let ((short, _), (long, bar)) = (width(8, way), width(40, way));
        assert!(
            (long - short - bar).abs() < 4.0,
            "{way:?}: {long} points wide, {short} without a bar of {bar}"
        );
    }
}

/// Neither a list that scrolls nor a short one cuts its widest row, wherever
/// the pixels fall.
#[test]
fn no_title_that_fits_is_cut_at_any_scale() {
    for n in [3, 40] {
        let tabs = titled_tabs(n);
        for scale in [1.0, 1.1, 1.25, 1.5, 1.75, 2.0] {
            for way in WAYS {
                let mut w = Window::new(facts(&tabs, &[]), way);
                w.h.ctx.set_pixels_per_point(scale);
                w.settle(Vec::new());
                for (f, drawn) in w.open("Go to Tab").iter().enumerate() {
                    for cs in &drawn.shapes {
                        if let egui::Shape::Text(t) = &cs.shape {
                            let (text, cut) = (t.galley.text(), t.galley.elided);
                            assert!(!cut, "{way:?} at {scale}, frame {f}: {text:?} is cut");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_title_wider_than_the_window_is_cut_with_an_ellipsis() {
    let mut tabs = titled_tabs(40);
    for t in &mut tabs {
        let wide = "user@host: a title of words ".repeat(4);
        t.title = WireChars::cut(wide);
    }
    for way in WAYS {
        let mut w = Window::new(facts(&tabs, &[]), way);
        w.h.screen.x = 330.0;
        let frames = w.open("Go to Tab");
        let mut shown = frames.iter().map(rows).filter(|r| !r.is_empty());
        let first = shown.next().expect("the list is drawn");
        assert_eq!(first[0].2, 1, "{way:?}: on two lines");
        for later in shown {
            assert_eq!(first, later, "{way:?}: a row moved");
        }
        let drawn = frames.last().unwrap();
        let cut = drawn.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::Shape::Text(t) if t.galley.text().contains("user@host")
                && t.galley.elided)
        });
        assert!(cut, "{way:?}: no ellipsis");
    }
}
