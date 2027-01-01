//! The row menu drawn: a label whose name was cut shows it whole under the mouse, and each menu opens at its first
//! entry, as tall as its entries, whatever menu was open before.

use egui::{Align2, Event, Key, Modifiers, Order, Rect, Vec2, pos2, vec2};
use witty_protocol::{ContextView, TerminalId, WireName, WirePath};

use super::{Beside, menu};
use crate::overview::Row;
use crate::overview::overlay::OverviewState;
use crate::overview::tests::{facts, mine, open, overlay_sample, press, t, ws};
use crate::test_events::{page_down, press_with};
use crate::test_frame::{Drawn, HeadlessUi};

/// Frames the pointer rests: a second of egui's clock, long enough for a tooltip to show.
const REST: usize = 60;

/// The row menu of terminal 1, which is in the repo `repo_name`, whose workspace it is not in.
fn menu_of_a_terminal_in(repo_name: &str) -> OverviewState {
    let mut view = overlay_sample();
    view.workspaces[0].tabs[0].terminals[0].view.context = Some(ContextView {
        repo: WirePath::new("/src/it/.git").expect("within the cap"),
        repo_name: WireName::cut(repo_name),
        ..ContextView::default()
    });
    let mut s = open();
    s.set_view(view);
    s.refresh(&[], mine());
    let row = s
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { id, .. } if *id == t(1)));
    s.select(row.expect("terminal 1's row"));
    press(&mut s, &press_with(Key::Enter, Modifiers::CTRL));
    assert!(s.menu().is_some(), "the menu is open");
    s
}

/// The last frame after the mouse has rested on the entry `label` of `s`'s menu, and whether a tooltip shows.
fn rest_on(s: OverviewState, label: &str) -> (Drawn, bool) {
    let h = HeadlessUi::new(vec2(1200.0, 800.0));
    let mut w = Window { h, s, row: None };
    // The pointer is in the window, off the menu: entering it is no movement.
    w.step(vec![Event::PointerMoved(pos2(1190.0, 790.0))]);
    w.step(Vec::new());
    let mut drawn = w.step(Vec::new());
    let at = drawn.text_rect(label).center();
    w.step(vec![Event::PointerMoved(at)]);
    for _ in 0..REST {
        drawn = w.step(Vec::new());
    }
    let tooltip = w.h.ctx.memory(|m| {
        let layers = m.areas().visible_layer_ids();
        layers.iter().any(|l| l.order == Order::Tooltip)
    });
    (drawn, tooltip)
}

#[test]
fn a_cut_repo_workspace_label_shows_whole_under_the_mouse() {
    let long = "r".repeat(60);
    let s = menu_of_a_terminal_in(&long);
    let cut = format!("Move to {}\u{2026} workspace", "r".repeat(47));
    let (drawn, tooltip) = rest_on(s, &cut);
    assert!(tooltip, "no tooltip");
    assert!(drawn.has_text(&format!("Move to {long} workspace")));

    let s = menu_of_a_terminal_in("short");
    let (_, tooltip) = rest_on(s, "Move to short workspace");
    assert!(!tooltip, "nothing was cut");
}

#[test]
fn overview_context_menu_uses_the_window_menu_style() {
    let s = menu_of_a_terminal_in("short");
    let label = "Move to short workspace";
    let menu = s.menu().unwrap();
    let highlighted = menu.labels()[menu.highlight()].clone();
    let (drawn, _) = rest_on(s, label);
    let c = crate::chrome::chrome_colors(&witty_config::scheme("crisp-dark").unwrap());
    assert_eq!(drawn.text_color(&highlighted), drawn.text_color(label));
    let row = drawn.text_rect(label);
    assert!(drawn.filled_rect_at(c.menu, row.center()).is_some());
    let hover = drawn
        .filled_rect_at(c.menu_hover, row.center())
        .expect("menu hover");
    assert!(hover.height() >= row.height() + 2. * crate::chrome::BUTTON_PADDING.y);
}

/// The Overview's state and a window its row menu is drawn in.
struct Window {
    h: HeadlessUi,
    s: OverviewState,
    /// Where the list draws the selected row.
    row: Option<Rect>,
}

impl Window {
    fn new(screen: Vec2) -> Self {
        let (h, s) = (HeadlessUi::new(screen), open());
        let mut w = Self { h, s, row: None };
        w.step(Vec::new());
        w
    }

    /// A frame with `events`, and what the pointer did in it carried out.
    fn step(&mut self, events: Vec<Event>) -> Drawn {
        let colors = crate::chrome::chrome_colors(&witty_config::scheme("crisp-dark").unwrap());
        let mut did = None;
        let drawn = self.h.frame(events, |ui| {
            did = Some(menu(ui.ctx(), &self.s, self.row, &colors));
        });
        self.s.apply_menu(did.expect("a pass"), facts());
        drawn
    }

    /// A frame with `events`, then enough without for a scroll to end.
    fn settle(&mut self, events: Vec<Event>) -> Drawn {
        self.step(events);
        (0..40).map(|_| self.step(Vec::new())).last().unwrap()
    }

    /// Opens the menu of `term`'s row, in place of any open one; the frames from then on.
    fn open(&mut self, term: TerminalId) -> Vec<Drawn> {
        let rows = self.s.rows();
        let row = rows
            .iter()
            .position(|r| matches!(r, Row::Terminal { id, .. } if *id == term));
        self.s.select(row.expect("the terminal's row"));
        self.s.open_menu(None, facts());
        (0..12).map(|_| self.step(Vec::new())).collect()
    }

    /// The open menu's labels.
    fn labels(&self) -> Vec<String> {
        self.s.menu().expect("the menu is open").labels().to_vec()
    }
}

/// Whether the entry reading `label` is on one line, whole inside its clip.
fn shows(drawn: &Drawn, label: &str) -> bool {
    drawn.shapes.iter().any(|cs| {
        matches!(&cs.shape, egui::Shape::Text(t) if t.galley.text() == label
            && t.galley.rows.len() == 1
            && cs.clip_rect.contains_rect(Rect::from_min_size(t.pos, t.galley.size()).shrink(1.0)))
    })
}

#[test]
fn a_menu_taller_than_the_window_opens_at_its_first_entry() {
    // Terminal 1's menu and terminal 3's are both taller than this window.
    for (next, closes) in [(1, true), (3, true), (3, false)] {
        let what = format!("terminal {next}'s menu, the first one closed before: {closes}");
        let mut w = Window::new(vec2(600.0, 90.0));
        let drawn = w.open(t(1)).pop().unwrap();
        let labels = w.labels();
        assert!(shows(&drawn, &labels[0]), "{what}: the first opening");
        let at = drawn.text_rect(&labels[0]).center();
        let down = w.settle(page_down(at));
        assert!(!shows(&down, &labels[0]), "{what}: the wheel scrolled it");
        if closes {
            w.s.close_menu();
            w.settle(Vec::new());
        }
        let frames = w.open(t(next));
        let labels = w.labels();
        assert!(!shows(frames.last().unwrap(), labels.last().unwrap()));
        for (n, drawn) in frames.iter().enumerate() {
            let any = labels.iter().any(|l| drawn.has_text(l));
            assert!(
                !any || shows(drawn, &labels[0]),
                "{what}: opens scrolled (frame {n})"
            );
        }
    }
}

#[test]
fn a_menu_opened_after_a_shorter_one_shows_all_its_entries() {
    for closes in [true, false] {
        let mut w = Window::new(vec2(600.0, 600.0));
        w.open(t(3));
        let short = w.labels().len();
        if closes {
            w.s.close_menu();
            w.settle(Vec::new());
        }
        let frames = w.open(t(1));
        let labels = w.labels();
        assert!(short < labels.len());
        for (n, drawn) in frames.iter().enumerate() {
            let hidden: Vec<_> = labels.iter().filter(|l| !shows(drawn, l)).collect();
            assert!(
                hidden.is_empty() || hidden.len() == labels.len(),
                "the shorter one closed before: {closes}: frame {n} hides {hidden:?}"
            );
        }
        assert!(shows(frames.last().unwrap(), &labels[0]));
    }
}

/// A window `height` tall with an entry for each of `others` more workspaces in the menu of terminal 1's row, which is
/// drawn with its top at `top`.
fn with_workspaces(height: f32, others: u64, top: f32) -> Window {
    let mut w = Window::new(vec2(900.0, height));
    let mut view = overlay_sample();
    for n in 0..others {
        let other = ws(100 + n, &format!("workspace {n}"), None, None, Vec::new());
        view.workspaces.try_push(other).expect("within the cap");
    }
    w.s.set_view(view);
    w.s.refresh(&[], mine());
    w.row = Some(Rect::from_min_size(pos2(50.0, top), vec2(300.0, 24.0)));
    w
}

/// How many of `w`'s menu's entries `drawn` shows, and the menu's rect.
fn shown_in(w: &Window, drawn: &Drawn) -> (usize, Rect) {
    let n = w.labels().iter().filter(|l| shows(drawn, l)).count();
    let rect = w.h.ctx.memory(|m| m.area_rect(super::row_menu_id()));
    (n, rect.expect("the menu's area"))
}

#[test]
fn a_long_menu_uses_the_room_beside_its_row() {
    // The row near the window's top, and near its bottom.
    for top in [40.0, 1300.0] {
        let mut w = with_workspaces(1400.0, 25, top);
        let row = w.row.unwrap();
        let frames = w.open(t(1));
        let mut placed = None;
        for (n, drawn) in frames.iter().enumerate().skip(1) {
            let (shown, rect) = shown_in(&w, drawn);
            assert_eq!(shown, w.labels().len(), "row at {top}: frame {n}");
            assert!(rect.height() > 500.0, "{rect:?}");
            let gap = if top < 700.0 {
                rect.top() - row.bottom()
            } else {
                row.top() - rect.bottom()
            };
            assert!((0.0..=1.0).contains(&gap), "row at {top}: {rect:?}");
            assert_eq!(*placed.get_or_insert(rect), rect, "frame {n} moved it");
        }
    }
}

#[test]
fn a_menu_too_long_for_either_side_scrolls_on_the_larger_one() {
    for (top, above) in [(300.0, false), (700.0, true)] {
        let mut w = with_workspaces(1000.0, 60, top);
        let row = w.row.unwrap();
        let frames = w.open(t(1));
        let drawn = frames.last().unwrap();
        let (shown, rect) = shown_in(&w, drawn);
        // No label wraps when the scroll bar comes.
        let all = 20..w.labels().len();
        assert!(all.contains(&shown), "row at {top}: {shown}");
        assert_eq!(shown_in(&w, &frames[1]).0, shown, "the first frame seen");
        assert!(shows(drawn, &w.labels()[0]));
        assert!(
            !rect.intersects(row.shrink(1.0)),
            "it covers its row: {rect:?}"
        );
        assert_eq!(rect.top() < row.top(), above, "{rect:?}");
        assert!(rect.height() > 600.0, "{rect:?}");
    }
}

#[test]
fn a_menu_in_a_low_window_may_cover_its_row() {
    let mut w = with_workspaces(360.0, 25, 170.0);
    let drawn = w.open(t(1)).pop().unwrap();
    let (_, rect) = shown_in(&w, &drawn);
    assert!(rect.height() > 320.0, "it uses the window: {rect:?}");
    assert!(Rect::from_min_size(pos2(0.0, 0.0), w.h.screen).contains_rect(rect));
}

#[test]
fn a_menu_asked_for_near_the_bottom_opens_above_the_pointer() {
    let window = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 1000.0));
    let at = pos2(200.0, 900.0);
    let place = |wanted| Beside::point(at).place(wanted, window);
    assert_eq!(place(90.0).0, Align2::LEFT_TOP);
    assert_eq!(place(500.0), (Align2::LEFT_BOTTOM, at, 900.0));
}
