//! A feed longer than the page: what is laid out, and where the list stands as messages arrive, change and go.

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase};
use witty_platform::conformance::allocations;
use witty_protocol::MAX_MESSAGES_PART;

use super::*;
use crate::test_frame::{isolated, settled_costs};

/// `n` messages of one to six lines, delivered in parts.
fn long_feed(n: u64) -> ClientApp {
    let mut app = page(MessagesStateView::On);
    let all: Vec<AgentMessageView> = (1..=n).map(numbered).collect();
    for (i, part) in all.chunks(MAX_MESSAGES_PART).enumerate() {
        app.deliver(feed(i == 0, part.to_vec(), Vec::new()));
    }
    app
}

/// Message `id`, whose first line names it.
fn numbered(id: u64) -> AgentMessageView {
    let mut words = format!("message {id}");
    for _ in 0..id % 6 {
        words.push_str("\nand one more line that is long enough to need a second row in the panel");
    }
    message(id, encounters(), level_map(), &words)
}

/// The messages drawn, by the number their first line names, with their tops.
fn drawn(app: &mut ClientApp) -> Vec<(u64, f32)> {
    let out = idle(app);
    let area = app.panel_rect(term(1));
    shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) if area.intersects(t.visual_bounding_rect()) => {
                let line = t.galley.text().lines().next()?;
                Some((line.strip_prefix("message ")?.parse().ok()?, t.pos.y))
            }
            _ => None,
        })
        .collect()
}

/// Turns the wheel over the list by `dy` points and lets it come to rest.
pub(super) fn wheel(app: &mut ClientApp, dy: f32) {
    wheel_at(app, app.panel_rect(term(1)).center(), dy);
}

/// The same with the pointer at `at`.
pub(super) fn wheel_at(app: &mut ClientApp, at: Pos2, dy: f32) {
    app.frame(vec![
        Event::PointerMoved(at),
        Event::MouseWheel {
            source: MouseWheelSource::Unknown,
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, dy),
            phase: TouchPhase::Move,
            modifiers: Modifiers::NONE,
        },
    ]);
    for _ in 0..8 {
        app.frame(FrameIn::idle());
    }
}

fn top_of(app: &mut ClientApp, id: u64) -> Option<f32> {
    drawn(app).into_iter().find(|d| d.0 == id).map(|d| d.1)
}

#[test]
fn a_long_feed_lays_out_only_visible_rows() {
    let mut app = long_feed(500);
    let seen = drawn(&mut app);
    assert_eq!(
        seen.last().map(|d| d.0),
        Some(500),
        "the newest is at the end"
    );
    assert!(seen.len() < 20, "{seen:?}");
    let laid_out = app.activity_outputs.galleys();
    assert!((1..20).contains(&laid_out), "{laid_out} texts laid out");
    // To the top: the oldest is there, and still no more than fits is laid out.
    wheel(&mut app, 1e6);
    let seen = drawn(&mut app);
    assert_eq!(seen.first().map(|d| d.0), Some(1), "{seen:?}");
    assert!(app.activity_outputs.galleys() < 20);
}

#[test]
fn the_list_follows_new_messages_unless_scrolled_up() {
    let mut app = long_feed(100);
    app.deliver(feed(false, vec![numbered(101)], Vec::new()));
    assert!(top_of(&mut app, 101).is_some());

    wheel(&mut app, 300.0);
    let before = drawn(&mut app);
    app.deliver(feed(false, vec![numbered(102)], Vec::new()));
    assert_eq!(drawn(&mut app), before, "what is read stays");
    wheel(&mut app, -1e6);
    assert!(top_of(&mut app, 102).is_some());
    app.deliver(feed(false, vec![numbered(103)], Vec::new()));
    assert!(
        top_of(&mut app, 103).is_some(),
        "at the end it follows again"
    );
}

/// Heights above the view are estimates until they are drawn. Correcting one moves no text on screen.
#[test]
fn scrolling_up_moves_the_text_by_the_wheel_alone() {
    let mut app = long_feed(200);
    for step in 0..40 {
        let before = drawn(&mut app);
        wheel(&mut app, 60.0);
        let after = drawn(&mut app);
        let both = before.iter().find_map(|b| {
            let a = after.iter().find(|a| a.0 == b.0)?;
            Some(a.1 - b.1)
        });
        let moved = both.expect("a message in both views");
        assert!((moved - 60.0).abs() < 1.0, "step {step}: moved {moved}");
    }
}

/// The server drops the oldest messages when it holds too many.
#[test]
fn dropping_messages_above_the_view_moves_nothing() {
    let mut app = long_feed(100);
    wheel(&mut app, 400.0);
    let before = drawn(&mut app);
    assert_ne!(before, []);
    app.deliver(ServerMsg::AgentMessages {
        reset: false,
        messages: WireVec::default(),
        dropped: WireVec::cut((1..=20).collect()),
        pairs: WireVec::default(),
        kinds: WireVec::default(),
    });
    assert_eq!(drawn(&mut app), before);
}

/// A settled frame costs the same with one message in view and with five, which fit without a scroll bar.
#[test]
fn an_unchanged_frame_allocates_nothing_for_a_message() {
    isolated(|| {
        let cost = |n: u64| {
            let mut messages: Vec<AgentMessageView> = (1..=n)
                .map(|id| message(id, encounters(), level_map(), "Hello"))
                .collect();
            messages[0].state = DeliveryView::Waiting;
            for m in messages.iter_mut().skip(1).step_by(2) {
                m.state = DeliveryView::Waiting;
            }
            let mut app = holding(messages, Vec::new());
            for _ in 0..10 {
                app.frame(FrameIn::idle());
            }
            assert_eq!(drawn_hellos(&mut app), usize::try_from(n).expect("few"));
            let [cost] = settled_costs(|| [allocations(|| app.frame(FrameIn::idle())).1]);
            cost
        };
        let costs = [1, 2, 3, 4, 5].map(cost);
        assert_eq!(costs, [costs[0]; 5]);
    });
}

fn drawn_hellos(app: &mut ClientApp) -> usize {
    let out = idle(app);
    let drawn = drawn_in(&out, app.panel_rect(term(1)));
    drawn.iter().filter(|t| *t == "Hello").count()
}

/// A settled frame costs the same for each partner's line, in view or not.
#[test]
fn an_unchanged_frame_allocates_nothing_for_a_partner() {
    isolated(|| {
        let cost = |n: u64| {
            let messages = (1..=n)
                .map(|i| {
                    let to = party(100 + i, &format!("Agent {i}"), None);
                    message(i, encounters(), to, "Hello")
                })
                .collect();
            let mut app = holding(messages, Vec::new());
            for _ in 0..10 {
                app.frame(FrameIn::idle());
            }
            let out = idle(&mut app);
            let drawn = drawn_in(&out, app.panel_rect(term(1)));
            let stops = drawn.iter().filter(|t| t.starts_with("Stop")).count();
            let [cost] = settled_costs(|| [allocations(|| app.frame(FrameIn::idle())).1]);
            (stops, cost)
        };
        // All in view, without a scroll bar.
        let few = [1, 2, 3].map(cost);
        assert_eq!(few.map(|c| c.0), [1, 2, 3]);
        assert_eq!(few.map(|c| c.1), [few[0].1; 3]);
        // More than fit, which costs a scroll bar once.
        let many = [20, 40].map(cost);
        assert_eq!(many[0], many[1]);
        assert!(many[0].0 < 6, "only lines in view are drawn: {many:?}");
    });
}

/// From half the window down past where the page scrolls as a whole and where its header scrolls with it.
const LOWER: [f32; 7] = [250.0, 180.0, 160.0, 140.0, 100.0, 75.0, 60.0];

/// The first text that starts with `start` and shows in terminal 1's panel.
fn topmost(app: &mut ClientApp, start: &str) -> Option<String> {
    let out = idle(app);
    let panel = app.panel_rect(term(1));
    let shown = |s: &&egui::epaint::ClippedShape| {
        s.clip_rect
            .intersect(panel)
            .intersect(s.shape.visual_bounding_rect())
            .is_positive()
    };
    out.shapes
        .iter()
        .filter(shown)
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text().starts_with(start) => {
                t.galley.text().lines().next().map(str::to_owned)
            }
            _ => None,
        })
}

/// `n` messages of four lines, on a page `width` wide.
fn talk_of(n: u64, width: f32) -> ClientApp {
    let mut app = page_of_width(width, MessagesStateView::On);
    let messages = (1..=n)
        .map(|i| {
            let words = format!("message {i}\nand\nthree\nmore");
            message(i, encounters(), level_map(), &words)
        })
        .collect();
    app.deliver(feed(true, messages, Vec::new()));
    app
}

#[test]
fn a_scrolled_list_keeps_its_place_in_a_low_pane_and_back() {
    for width in [360.0, 160.0] {
        let mut app = talk_of(32, width);
        let high = app.panel_rect(term(1)).height();
        wheel(&mut app, 700.0);
        let before = topmost(&mut app, "message ");
        assert!(before.is_some());
        for height in LOWER
            .into_iter()
            .chain(LOWER.into_iter().rev())
            .chain([high])
        {
            lower(&mut app, height);
            let now = topmost(&mut app, "message ");
            assert_eq!(now, before, "{width} x {height}");
        }
    }
}

#[test]
fn a_place_picked_in_a_low_pane_stays_when_it_grows() {
    for width in [360.0, 160.0] {
        for low in [140.0, 75.0] {
            let mut app = talk_of(32, width);
            let high = app.panel_rect(term(1)).height();
            lower(&mut app, low);
            let out = idle(&mut app);
            let panel = app.panel_rect(term(1));
            let over = drawn_as(&out, "message ")
                .into_iter()
                .map(|(at, clip)| at.intersect(clip).intersect(panel))
                .find(Rect::is_positive)
                .expect("a message in view");
            wheel_at(&mut app, over.center(), 1000.0);
            // The lowest pane shows less of the list than one message.
            while topmost(&mut app, "message ").is_none() {
                wheel_at(&mut app, over.center(), 15.0);
            }
            let picked = topmost(&mut app, "message ");
            assert_ne!(picked.as_deref(), Some("message 32"));
            for height in [100.0, 160.0, 250.0, high] {
                lower(&mut app, height);
                let now = topmost(&mut app, "message ");
                assert_eq!(now, picked, "{width} x {low}, then {height}");
            }
        }
    }
}

#[test]
fn a_selection_stays_in_a_low_pane_and_back() {
    for width in [360.0, 160.0] {
        let mut app = talk_of(32, width);
        let high = app.panel_rect(term(1)).height();
        wheel(&mut app, 700.0);
        let out = idle(&mut app);
        let (at, _) = drawn_as(&out, "message ")
            .into_iter()
            .find(|(at, clip)| clip.contains_rect(*at))
            .expect("a whole message in view");
        // A double click on its first line's first word.
        let word = at.min + vec2(10.0, 6.0);
        app.frame(vec![Event::PointerMoved(word)]);
        let press = |down| vec![primary(word, down)];
        for (down, after) in [(true, 0.1), (false, 0.05), (true, 0.05), (false, 0.05)] {
            app.frame(FrameIn::new(press(down)).after(after));
        }
        for height in LOWER.into_iter().chain([high]) {
            lower(&mut app, height);
            assert!(app.window_facts().has_selection, "{width} x {height}");
            app.run(Command::Copy);
            let copied = copied(&app.frame(FrameIn::idle()));
            assert_eq!(copied, ["message"], "{width} x {height}");
        }
    }
}

#[test]
fn the_partners_keep_their_place_in_a_low_pane_and_back() {
    let mut app = page_of_width(360.0, MessagesStateView::On);
    let high = app.panel_rect(term(1)).height();
    app.deliver(feed(true, four_lines_to(20), Vec::new()));
    let out = idle(&mut app);
    let over = drawn_as(&out, "Stop messages")[0].0.center();
    wheel_at(&mut app, over, -200.0);
    let before = topmost(&mut app, "Stop messages");
    assert_ne!(before.as_deref(), Some("Stop messages with Agent 1"));
    // Below 140 points they are under the edge.
    for height in [250.0, 140.0, 75.0, 140.0, 250.0, high] {
        lower(&mut app, height);
        if height > 75.0 {
            let now = topmost(&mut app, "Stop messages");
            assert_eq!(now, before, "at {height}");
        }
    }
}

#[test]
fn a_note_keeps_its_place_after_a_low_pane() {
    let mut app = page_of_width(160.0, restart());
    lower(&mut app, 180.0);
    let note = |app: &mut ClientApp| drawn_as(&idle(app), "This agent started")[0].0;
    let unscrolled = note(&mut app);
    wheel(&mut app, -20.0);
    let before = note(&mut app);
    assert_eq!(before.top(), unscrolled.top() - 20.0);
    // The lowest pane scrolls as a whole, its note with it.
    lower(&mut app, 60.0);
    lower(&mut app, 180.0);
    assert_eq!(note(&mut app), before);
}
