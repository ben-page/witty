//! A selection drag held past an output's top or bottom edge keeps scrolling
//! it (#537): faster the farther it is, while the pointer is still or gone
//! from the window, and the copy is the exact slice of the text the head
//! reached. Once the drag is back inside, beside the view, released, ended by
//! a cover over the panes or a focus loss, or at the end the view can reach,
//! nothing scrolls or repaints.

use std::time::Duration;

use egui::ViewportId;

use super::super::selection::room;
use super::*;
use crate::app::test_support::settled;
use crate::pointer::Room;

/// The repaint `out` asked for.
fn delay(out: &FullOutput) -> Duration {
    out.viewport_output[&ViewportId::ROOT].repaint_delay
}

/// The text `out` copied with `Event::Copy`.
fn copy_of(out: &FullOutput) -> &str {
    match copied(out).as_slice() {
        [OutputCommand::CopyText(t)] => t,
        other => panic!("one copy, not {other:?}"),
    }
}

/// The frame after an input event, which egui repaints for itself whatever
/// the output does (it does after a move inside a short output, too): the
/// checks of no repaint start after it.
fn settle_after_input(o: &mut Out) {
    o.frame(&[]);
}

/// Presses the start of the line starting `prefix` (in view): its byte and
/// the press frame.
fn press_line(o: &mut Out, prefix: &str) -> (usize, Pos2, FullOutput) {
    let out = o.frame(&[]);
    let from = o.line_start(prefix);
    let start = o.pos_of(&out, from).expect("the line is in view");
    let press = o.frame(&[Event::PointerMoved(start), primary(start, true)]);
    (from, start, press)
}

#[test]
fn a_drag_held_below_the_view_keeps_scrolling() {
    let all = lines(2000, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let (from, start, press) = press_line(&mut o, "line 00010");
    // 32 points below: 20 rows a second, 2 a frame.
    let below = pos2(start.x, o.view().bottom() + 32.0);
    let out = o.frame(&[Event::PointerMoved(below)]);
    let (first, _) = o.line_in_view(&out);
    let mut line = first;
    for i in 0..10 {
        let out = o.frame(&[]);
        let (now, _) = o.line_in_view(&out);
        assert!(now > line, "held frame {i}: line {now} after {line}");
        assert!(delay(&out) < Duration::from_secs(1), "held frame {i}");
        line = now;
    }
    let scrolled = all[first..line].matches('\n').count();
    assert!(scrolled >= 8, "{scrolled} lines in 10 frames");
    // Just past the edge, in frames 0.05 s apart, a row comes every fourth
    // or fifth frame: the frames between rows still ask for the next one
    // (egui repaints only the two passes after a scroll for itself).
    let edge = pos2(start.x, o.view().bottom() + 1.0);
    o.frame(&[Event::PointerMoved(edge)]);
    let before = line;
    let mut held = None;
    for i in 0..10 {
        let out = o.frame_after(0.05, &[]);
        let (now, _) = o.line_in_view(&out);
        assert!(now >= line, "slow frame {i}: line {now} after {line}");
        assert!(delay(&out) < Duration::from_secs(1), "slow frame {i}");
        line = now;
        held = Some(out);
    }
    let held = held.expect("slow frames");
    assert!(line > before, "the slow frames scrolled");
    o.frame(&[primary(edge, false)]);
    settle_after_input(&mut o);
    assert_eq!(delay(&o.frame(&[])), Duration::MAX, "released: no repaint");
    let out = o.frame(&[Event::Copy]);
    let t = copy_of(&out);
    let e = from + t.len();
    assert_eq!(all.get(from..e), Some(t), "the exact slice from the press");
    // The head's line was below the view at the press.
    let first_below = all[from..]
        .match_indices('\n')
        .map(|(i, _)| from + i + 1)
        .find(|&b| o.pos_of(&press, b).is_none())
        .expect("a line below the view");
    let head_line = all[..e].rfind('\n').map_or(0, |i| i + 1);
    assert!(head_line >= first_below, "{head_line} < {first_below}");
    // And no farther than the row just past the last held frame's view: a
    // head that jumped ahead of the view (a wrong height) fails here.
    let last_shown = all[line..]
        .match_indices('\n')
        .map(|(i, _)| line + i + 1)
        .take_while(|&b| o.pos_of(&held, b).is_some())
        .last()
        .expect("lines below the first in view");
    let past = all[last_shown..head_line].matches('\n').count();
    assert!(
        head_line >= last_shown && past <= 2,
        "the head's line is {past} lines past the last one shown"
    );
}

#[test]
fn a_drag_held_above_scrolls_back_to_the_start_and_then_rests() {
    let all = lines(2000, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    o.frame(&[]);
    let out = o.wheel(-1.0e7);
    assert!(
        o.pos_of(&out, o.line_end("line 01999")).is_some(),
        "the wheel reaches the end"
    );
    let (at, _) = o.line_in_view(&out);
    let start = o.pos_of(&out, at).expect("in view");
    o.frame(&[Event::PointerMoved(start), primary(start, true)]);
    // 120 points above: the 60 rows a second cap, 6 a frame.
    let above = pos2(start.x, o.view().top() - 120.0);
    // Each frame asks for the next until the view is at the start, where
    // the line the head is on (the first) is in view.
    let mut out = o.frame(&[Event::PointerMoved(above)]);
    let mut frames = 0;
    while delay(&out) < Duration::MAX {
        assert!(frames < 400, "the scroll reaches the start and rests");
        out = o.frame(&[]);
        frames += 1;
    }
    assert!(o.pos_of(&out, 0).is_some(), "it rests at the start");
    let out = o.frame(&[]);
    assert_eq!(delay(&out), Duration::MAX, "no room up: no repaint");
    o.frame(&[primary(above, false)]);
    let out = o.frame(&[Event::Copy]);
    assert_eq!(copy_of(&out), &all[..at], "the exact slice to the start");
}

#[test]
fn a_drag_back_inside_the_view_stops_scrolling() {
    let all = lines(2000, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let (_, start, _) = press_line(&mut o, "line 00010");
    o.frame(&[Event::PointerMoved(pos2(start.x, o.view().bottom() + 32.0))]);
    for _ in 0..3 {
        o.frame(&[]);
    }
    let out = o.frame(&[Event::PointerMoved(o.middle())]);
    let (line, _) = o.line_in_view(&out);
    settle_after_input(&mut o);
    for i in 0..3 {
        let out = o.frame(&[]);
        assert_eq!(o.line_in_view(&out).0, line, "frame {i} inside");
        assert_eq!(delay(&out), Duration::MAX, "frame {i} inside");
    }
}

#[test]
fn a_drag_beside_the_view_does_not_scroll() {
    let all = lines(2000, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let (_, start, _) = press_line(&mut o, "line 00010");
    let beside = pos2(o.view().left() - 20.0, start.y);
    let out = o.frame(&[Event::PointerMoved(beside)]);
    let (line, _) = o.line_in_view(&out);
    settle_after_input(&mut o);
    for i in 0..3 {
        let out = o.frame(&[]);
        assert_eq!(o.line_in_view(&out).0, line, "frame {i} beside");
        assert_eq!(delay(&out), Duration::MAX, "frame {i} beside");
    }
}

#[test]
fn a_drag_held_below_keeps_scrolling_after_the_pointer_leaves_the_window() {
    let all = lines(2000, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let (_, start, _) = press_line(&mut o, "line 00010");
    o.frame(&[Event::PointerMoved(pos2(start.x, o.view().bottom() + 32.0))]);
    o.frame(&[]);
    let out = o.frame(&[Event::PointerGone]);
    let mut line = o.line_in_view(&out).0;
    for i in 0..5 {
        let out = o.frame(&[]);
        let (now, _) = o.line_in_view(&out);
        assert!(now > line, "gone frame {i}: line {now} after {line}");
        assert!(delay(&out) < Duration::from_secs(1), "gone frame {i}");
        line = now;
    }
}

#[test]
fn a_short_output_held_below_does_not_repaint() {
    let all = lines(5, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let (_, start, _) = press_line(&mut o, "line 00001");
    let below = pos2(start.x, area(o.width).bottom() - 40.0);
    o.frame(&[Event::PointerMoved(below)]);
    settle_after_input(&mut o);
    for i in 0..3 {
        assert_eq!(
            delay(&o.frame(&[])),
            Duration::MAX,
            "frame {i}: no room down"
        );
    }
}

#[test]
fn a_drag_held_below_the_end_rests_there() {
    let all = lines(200, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let (_, start, _) = press_line(&mut o, "line 00010");
    let below = pos2(start.x, o.view().bottom() + 120.0);
    let mut out = o.frame(&[Event::PointerMoved(below)]);
    let mut frames = 0;
    while delay(&out) < Duration::MAX {
        assert!(frames < 100, "the scroll reaches the end and rests");
        out = o.frame(&[]);
        frames += 1;
    }
    let out = o.frame(&[]);
    assert!(
        o.pos_of(&out, o.line_end("line 00199")).is_some(),
        "it rests at the end"
    );
    assert_eq!(delay(&out), Duration::MAX, "no room down: no repaint");
}

#[test]
fn a_drag_held_below_ends_when_the_panes_are_covered() {
    let all = lines(2000, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let (from, start, _) = press_line(&mut o, "line 00010");
    let below = pos2(start.x, o.view().bottom() + 32.0);
    o.frame(&[Event::PointerMoved(below)]);
    let out = o.frame(&[]);
    assert!(
        delay(&out) < Duration::from_secs(1),
        "held below: scrolling"
    );
    assert!(settled(&out).is_empty(), "held: not yet settled");
    // A dialog opens over the panes with the button still held: the drag
    // ends as its release would.
    o.covered = true;
    let out = o.frame(&[]);
    let given = settled(&out);
    let [t] = given.as_slice() else {
        panic!("one primary selection, not {given:?}");
    };
    assert_eq!(
        all.get(from..from + t.len()),
        Some(t.as_str()),
        "from the press"
    );
    let (line, _) = o.line_in_view(&out);
    settle_after_input(&mut o);
    for i in 0..3 {
        let out = o.frame(&[]);
        assert_eq!(o.line_in_view(&out).0, line, "covered frame {i}");
        assert_eq!(delay(&out), Duration::MAX, "covered frame {i}");
    }
    // Uncovered, still held below: the ended drag scrolls no more and
    // moves no head.
    o.covered = false;
    for i in 0..3 {
        let out = o.frame(&[]);
        assert_eq!(o.line_in_view(&out).0, line, "uncovered frame {i}");
        assert_eq!(delay(&out), Duration::MAX, "uncovered frame {i}");
    }
    let out = o.frame(&[primary(below, false)]);
    assert!(settled(&out).is_empty(), "the release gives nothing more");
    assert_eq!(copy_of(&o.frame(&[Event::Copy])), t, "the selection stays");
}

#[test]
fn a_drag_held_below_ends_when_the_window_loses_focus() {
    let all = lines(2000, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let (from, start, _) = press_line(&mut o, "line 00010");
    o.frame(&[Event::PointerMoved(pos2(start.x, o.view().bottom() + 32.0))]);
    let out = o.frame(&[]);
    assert!(
        delay(&out) < Duration::from_secs(1),
        "held below: scrolling"
    );
    // egui clears only the keys on a focus loss: the button stays down.
    let out = o.frame(&[Event::WindowFocused(false)]);
    let given = settled(&out);
    let [t] = given.as_slice() else {
        panic!("one primary selection, not {given:?}");
    };
    assert_eq!(
        all.get(from..from + t.len()),
        Some(t.as_str()),
        "from the press"
    );
    let (line, _) = o.line_in_view(&out);
    settle_after_input(&mut o);
    for i in 0..3 {
        let out = o.frame(&[]);
        assert_eq!(o.line_in_view(&out).0, line, "unfocused frame {i}");
        assert_eq!(delay(&out), Duration::MAX, "unfocused frame {i}");
    }
}

#[test]
fn a_view_within_half_a_point_of_an_end_has_no_room_that_way() {
    // egui clamps the offset to the content less the view, and the view's
    // bottom (offset + its height) can land an ulp short of the content's.
    let h = 30_413.688_f32;
    let at = |top: f32, bottom: f32| Rect::from_min_max(pos2(0.0, top), pos2(500.0, bottom));
    let both = Room {
        up: true,
        down: true,
    };
    assert_eq!(room(at(1.0, 301.0), h), both);
    assert_eq!(room(at(h - 301.0, h - 1.0), h), both);
    let end = h.next_down();
    assert_eq!(
        room(at(end - 300.0, end), h),
        Room {
            up: true,
            down: false
        },
        "an ulp short of the end"
    );
    assert_eq!(
        room(at(1e-4, 300.0001), h),
        Room {
            up: false,
            down: true
        },
        "a hair below the start"
    );
}
