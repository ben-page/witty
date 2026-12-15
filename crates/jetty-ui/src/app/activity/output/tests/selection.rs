//! What a selection in an output covers and copies.

use super::*;

#[test]
fn a_press_beside_short_lines_selects_and_a_right_click_keeps_it() {
    let all = lines(400, 1);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let out = o.frame(&[]);
    let from = o.line_start("line 00002");
    let to = o.line_end("line 00004");
    let start = o.pos_of(&out, from).expect("in view");
    let end = o.pos_of(&out, to).expect("in view");
    // Blank space right of the line's end, short of the scroll bar.
    let beside = pos2(o.view().right() - 40.0, end.y);
    assert!(beside.x > end.x + 100.0);
    o.frame(&[Event::PointerMoved(start), primary(start, true)]);
    o.frame(&[Event::PointerMoved(beside)]);
    o.frame(&[primary(beside, false)]);
    let want = OutputCommand::CopyText(all[from..to].to_owned());
    assert_eq!(copied(&o.frame(&[Event::Copy])), [&want]);
    // A right-click on the text keeps the selection.
    let secondary = |pressed| button(start, PointerButton::Secondary, pressed, Modifiers::NONE);
    o.frame(&[Event::PointerMoved(start), secondary(true)]);
    o.frame(&[secondary(false)]);
    assert_eq!(copied(&o.frame(&[Event::Copy])), [&want]);
}

#[test]
fn a_selection_across_two_chunks_copies_both_parts() {
    let all = lines(400, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let out = o.frame(&[]);
    // Scroll the end of the first chunk to the middle of the view.
    let first = drawn_chunks(&out, &all)[0];
    let h = first.galley.size().y;
    let out = o.wheel(-(h - OUTPUT_MAX_H / 2.0));
    let (chunks, _) = split(&all);
    let boundary = chunks[0].bytes.end;
    let from = all[..boundary].rfind('\n').expect("two lines") + 1;
    let to = boundary + 1 + all[boundary + 1..].find('\n').expect("a line");
    let to = to + 1 + all[to + 1..].find('\n').expect("a line");
    let start = o
        .pos_of(&out, from)
        .expect("the first chunk's last line in view");
    let end = o
        .pos_of(&out, to)
        .expect("the second chunk's second line in view");
    assert_eq!(drawn_chunks(&out, &all).len(), 2, "two chunks in view");
    o.frame(&[Event::PointerMoved(start), primary(start, true)]);
    o.frame(&[Event::PointerMoved(pos2(
        start.x + 30.0,
        f32::midpoint(start.y, end.y),
    ))]);
    o.frame(&[Event::PointerMoved(end)]);
    let released = o.frame(&[primary(end, false)]);
    let want = all[from..to].to_owned();
    assert!(want.contains('\n'), "{want:?}");
    assert_eq!(
        copied(&released),
        [&OutputCommand::TextSelectionSettled(want.clone())],
        "the release sets the primary selection"
    );
    let out = o.frame(&[Event::Copy]);
    assert_eq!(copied(&out), [&OutputCommand::CopyText(want.clone())]);
    // The selection is painted in both chunks.
    let painted = drawn_chunks(&out, &all)
        .iter()
        .filter(|t| {
            t.galley.rows.iter().any(|r| {
                r.visuals
                    .mesh
                    .vertices
                    .iter()
                    .any(|v| v.color == o.ctx.global_style().visuals.selection.bg_fill)
            })
        })
        .count();
    assert_eq!(painted, 2, "both chunks show the selection");
    // A press elsewhere ends it: a copy copies nothing.
    o.frame(&[
        Event::PointerMoved(pos2(5.0, 5.0)),
        primary(pos2(5.0, 5.0), true),
    ]);
    o.frame(&[primary(pos2(5.0, 5.0), false)]);
    assert_eq!(
        copied(&o.frame(&[Event::Copy])),
        Vec::<&OutputCommand>::new()
    );
}

#[test]
fn a_selection_whose_middle_is_scrolled_out_copies_all_of_it() {
    let all = lines(2000, 9);
    let mut o = Out::new(Some(&all), 360.0, 1.0);
    let out = o.frame(&[]);
    let from = o.line_start("line 00001");
    let start = o.pos_of(&out, from).expect("line 1 in view");
    o.frame(&[Event::PointerMoved(start), primary(start, true)]);
    // Held down, the pointer still: the wheel scrolls to the end.
    let wheel = |dy: f32| Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(0.0, dy),
        phase: TouchPhase::Move,
        source: MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    };
    let last = o.line_start("line 01999");
    let mut end = None;
    for _ in 0..400 {
        let out = o.frame(&[wheel(-2_000.0)]);
        if let Some(p) = o.pos_of(&out, o.line_end("line 01999")) {
            end = Some(p);
            break;
        }
    }
    let end = end.expect("the last line comes into view");
    assert!(last > from + 100_000, "the middle is far out of view");
    o.frame(&[Event::PointerMoved(end)]);
    let out = o.frame(&[]);
    let end = o
        .pos_of(&out, o.line_end("line 01999"))
        .expect("the last line stays in view");
    o.frame(&[Event::PointerMoved(end)]);
    o.frame(&[primary(end, false)]);
    let out = o.frame(&[Event::Copy]);
    let want = all[from..o.line_end("line 01999")].to_owned();
    assert_eq!(copied(&out), [&OutputCommand::CopyText(want)]);
}

#[test]
fn a_double_click_selects_a_word_and_shift_extends() {
    let all = lines(50, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let out = o.frame(&[]);
    let word = o.line_start("line 00002") + "line 00002: Comp".len();
    let at = o.pos_of(&out, word).expect("in view");
    for _ in 0..2 {
        o.frame(&[Event::PointerMoved(at), primary(at, true)]);
        o.frame(&[primary(at, false)]);
    }
    let out = o.frame(&[Event::Copy]);
    assert_eq!(copied(&out), [&OutputCommand::CopyText("Compiling".into())]);
    // A shift-press extends it to the end of line 4.
    let to = o.line_end("line 00004");
    let end = o.pos_of(&out, to).expect("in view");
    // Long enough after the double-click that the press is not a third click.
    o.time += 1.0;
    let shift = Modifiers::SHIFT;
    o.frame(&[
        Event::ModifiersChanged(shift),
        Event::PointerMoved(end),
        button(end, PointerButton::Primary, true, shift),
    ]);
    o.frame(&[button(end, PointerButton::Primary, false, shift)]);
    o.frame(&[Event::ModifiersChanged(Modifiers::NONE)]);
    let from = o.line_start("line 00002") + "line 00002: ".len();
    let out = o.frame(&[Event::Copy]);
    assert_eq!(
        copied(&out),
        [&OutputCommand::CopyText(all[from..to].to_owned())]
    );
}
