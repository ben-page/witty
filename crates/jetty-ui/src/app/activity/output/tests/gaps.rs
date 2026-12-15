//! A selection's triple-click, Escape and multibyte text (#537).

use egui::Key;

use super::*;
use crate::test_events::tap;

#[test]
fn a_triple_click_selects_the_line() {
    let all = lines(50, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let out = o.frame(&[]);
    let at = o.line_start("line 00003") + "line 00003: Comp".len();
    let at = o.pos_of(&out, at).expect("in view");
    // Three presses a tenth of a second apart.
    for _ in 0..3 {
        o.frame_after(0.05, &[Event::PointerMoved(at), primary(at, true)]);
        o.frame_after(0.05, &[primary(at, false)]);
    }
    let want = &all[o.line_start("line 00003")..o.line_end("line 00003")];
    assert_eq!(want, "line 00003: Compiling crate-3 ");
    let out = o.frame(&[Event::Copy]);
    assert_eq!(copied(&out), [&OutputCommand::CopyText(want.into())]);
}

#[test]
fn escape_ends_the_selection() {
    let all = lines(50, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let out = o.frame(&[]);
    let (from, to) = (o.line_start("line 00002"), o.line_end("line 00004"));
    drag_copy(&mut o, &out, from, to);
    o.frame(&tap(Key::Escape));
    assert_eq!(
        copied(&o.frame(&[Event::Copy])),
        Vec::<&OutputCommand>::new()
    );
    // Escape mid-drag: the motion after it selects nothing.
    o.time += 1.0;
    let out = o.frame(&[]);
    let start = o.pos_of(&out, from).expect("in view");
    let mid = o.pos_of(&out, o.line_end("line 00003")).expect("in view");
    let end = o.pos_of(&out, to).expect("in view");
    o.frame(&[Event::PointerMoved(start), primary(start, true)]);
    o.frame(&[Event::PointerMoved(mid)]);
    assert!(o.outputs.has_selection(), "the drag selects");
    o.frame(&tap(Key::Escape));
    o.frame(&[Event::PointerMoved(end)]);
    assert!(!o.outputs.has_selection(), "the motion selects nothing");
    let released = o.frame(&[primary(end, false)]);
    assert_eq!(copied(&released), Vec::<&OutputCommand>::new());
    assert_eq!(
        copied(&o.frame(&[Event::Copy])),
        Vec::<&OutputCommand>::new()
    );
}

#[test]
fn a_multibyte_selection_copies_whole_characters() {
    let line = "héllo wörld 日本語 🎉";
    let all = format!("{line}\n").repeat(20);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let out = o.frame(&[]);
    // In the second line: 日, 本, 語 and the line's end.
    let ri = line.len() + 1 + line.find('日').expect("日");
    let (hon, go) = (ri + '日'.len_utf8(), ri + "日本".len());
    let end = 2 * line.len() + 1;
    let [ri_x, hon_x, go_x, end_x] =
        [ri, hon, go, end].map(|at| o.pos_of(&out, at).expect("in view"));
    let y = ri_x.y;
    // From a quarter into 日 to past 🎉, beside the line.
    let inside = pos2(ri_x.x + (hon_x.x - ri_x.x) / 4.0, y);
    let past = pos2(end_x.x + 40.0, y);
    o.frame(&[Event::PointerMoved(inside), primary(inside, true)]);
    o.frame(&[Event::PointerMoved(past)]);
    o.frame(&[primary(past, false)]);
    let want = &all[ri..end];
    assert_eq!(want, "日本語 🎉");
    let out = o.frame(&[Event::Copy]);
    assert_eq!(copied(&out), [&OutputCommand::CopyText(want.into())]);
    // A double-click on 本 selects the word.
    o.time += 1.0;
    let on = pos2(f32::midpoint(hon_x.x, go_x.x), y);
    for _ in 0..2 {
        o.frame(&[Event::PointerMoved(on), primary(on, true)]);
        o.frame(&[primary(on, false)]);
    }
    let out = o.frame(&[Event::Copy]);
    assert_eq!(copied(&out), [&OutputCommand::CopyText("日本語".into())]);
    // Across the cut of a long line of two-byte characters: the exact slice.
    // One byte before them puts the cut's limit inside a character (and
    // keeps the first two chunks' texts apart, as `pos_of` needs).
    let all = format!("x{}", "é".repeat(LINE_CUT_BYTES + 10));
    let (chunks, _) = split(&all);
    let cut = chunks[0].bytes.end;
    assert_eq!(cut, LINE_CUT_BYTES - 1, "cut before the character");
    assert_eq!(chunks[1].bytes.start, cut, "a cut, not a newline");
    let (mut o, out) = at_join(&all);
    let (from, to) = (cut - 2 * 10, cut + 2 * 5);
    drag_copy(&mut o, &out, from, to);
    assert_eq!(all[from..to].chars().count(), 15);
}
