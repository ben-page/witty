use super::frame_tests::{can_run, crisp_dark, frame_in, label, rows_for, settled, two_tabs};
use super::view::PAGE;
use super::*;
use crate::chrome::{MIN_CONTRAST, apply_style, chrome_colors, contrast32};
use crate::test_frame::{Drawn, HeadlessUi};
use egui::Key;
use jetty_config::{default_bindings, scheme};

/// Frames after which the palette has faded in (egui's 0.2 s at 60 a second).
const OPEN_FRAMES: usize = 15;

fn draw(h: &mut HeadlessUi, p: &mut Palette, facts: &WindowFacts<'_>) -> Drawn {
    h.frame(Vec::new(), |ui| {
        let _ = show(ui.ctx(), p, facts, None, &crisp_dark());
    })
}

#[test]
fn disabled_rows_are_drawn_faded_like_the_menus_and_enabled_rows_are_not() {
    let b = default_bindings();
    let tabs = [
        jetty_protocol::TabView::default(),
        jetty_protocol::TabView::default(),
    ];
    let facts = two_tabs(&b, &tabs, false);
    let mut p = rows_for(&facts);
    let mut h = settled(&mut p, &facts);
    let visuals = h.ctx.global_style().visuals.clone();
    // As the menus draw a disabled entry: an enabled row's look, faded by
    // the disabled alpha, label and shortcut both. egui fades by changing
    // the colours, the modal's own fade as it opens included, so compare two
    // rows once it is open, neither of them selected (Go to Tab 1 is).
    p.set_query("gototab", can_run(&facts));
    let mut drawn = Drawn::default();
    for _ in 0..OPEN_FRAMES {
        drawn = draw(&mut h, &mut p, &facts);
    }
    let shortcut = |label: &str| {
        let e = p.entries.iter().find(|e| e.label == label).unwrap();
        e.shortcut.clone().expect("a Go to Tab row has a shortcut")
    };
    let fade = |c: egui::Color32| c.gamma_multiply(visuals.disabled_alpha());
    let paint = |t: &str| drawn.text_painted_color(t);
    assert_eq!(paint("Go to Tab 5"), fade(paint("Go to Tab 2")));
    assert_eq!(
        paint(&shortcut("Go to Tab 5")),
        fade(paint(&shortcut("Go to Tab 2")))
    );
    assert!(visuals.disabled_alpha() < 1.0);
}

#[test]
fn a_highlighted_palette_row_reads() {
    let b = default_bindings();
    let tabs = [
        jetty_protocol::TabView::default(),
        jetty_protocol::TabView::default(),
    ];
    let facts = two_tabs(&b, &tabs, false);
    for name in ["crisp-dark", "solarized-light"] {
        let colors = chrome_colors(&scheme(name).expect("a built-in scheme"));
        let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
        apply_style(&h.ctx, &colors);
        let mut p = rows_for(&facts);
        p.set_query("gototab", can_run(&facts));
        let mut drawn = Drawn::default();
        for _ in 0..OPEN_FRAMES {
            drawn = h.frame(Vec::new(), |ui| {
                let _ = show(ui.ctx(), &mut p, &facts, None, &colors);
            });
        }
        let row = p.chosen().expect("a highlighted row");
        let shortcut = row.shortcut.as_deref().expect("a shortcut");
        for text in [row.label.as_str(), shortcut] {
            let fill = drawn.fill_under(text);
            assert_eq!(fill, colors.highlight, "{name}: under {text:?}");
            let r = contrast32(drawn.text_color(text), fill);
            assert!(r >= MIN_CONTRAST, "{name}: {text:?} reads {r:.2}");
        }
    }
}

#[test]
fn a_click_on_a_disabled_row_does_nothing() {
    let b = default_bindings();
    let tabs = [
        jetty_protocol::TabView::default(),
        jetty_protocol::TabView::default(),
    ];
    let facts = two_tabs(&b, &tabs, false);
    let mut p = rows_for(&facts);
    let mut h = settled(&mut p, &facts);
    p.set_query("gototab", can_run(&facts));
    // The modal re-centres as its list shrinks: measure once it has.
    let _ = draw(&mut h, &mut p, &facts);
    let _ = draw(&mut h, &mut p, &facts);
    let drawn = draw(&mut h, &mut p, &facts);
    let at = |t: &str| drawn.text_rect(t).center();
    assert_eq!(
        frame_in(
            &mut h,
            &mut p,
            &facts,
            crate::test_events::click_at(at("Go to Tab 5"))
        ),
        PaletteOutcome::Open
    );
    assert_eq!(label(&p), Some("Go to Tab 1"), "the selection did not move");
    // egui hit-tests against the previous frame: hover, then click.
    let second_row = at("Go to Tab 2");
    frame_in(
        &mut h,
        &mut p,
        &facts,
        vec![egui::Event::PointerMoved(second_row)],
    );
    assert_eq!(
        frame_in(
            &mut h,
            &mut p,
            &facts,
            crate::test_events::click_at(second_row)
        ),
        PaletteOutcome::Run(PaletteTarget::Builtin(CommandId::GoToTab2))
    );
}

#[test]
fn a_row_that_becomes_runnable_while_the_palette_is_open_becomes_enabled() {
    let b = default_bindings();
    let tabs = [
        jetty_protocol::TabView::default(),
        jetty_protocol::TabView::default(),
    ];
    let mut p = rows_for(&two_tabs(&b, &tabs, false));
    let none = two_tabs(&b, &tabs, false);
    let mut h = settled(&mut p, &none);
    p.set_query("copy", can_run(&none));
    assert_eq!(
        frame_in(
            &mut h,
            &mut p,
            &none,
            vec![crate::test_events::press(Key::Enter)]
        ),
        PaletteOutcome::Open
    );
    assert!(p.chosen().is_none());
    // The user selects text; the same open palette now offers Copy.
    let some = two_tabs(&b, &tabs, true);
    let drawn = draw(&mut h, &mut p, &some);
    assert_eq!(drawn.text_color("Copy"), crisp_dark().highlight_text);
    assert_eq!(label(&p), Some("Copy"), "the selection moved onto it");
    assert_eq!(
        frame_in(
            &mut h,
            &mut p,
            &some,
            vec![crate::test_events::press(Key::Enter)]
        ),
        PaletteOutcome::Run(PaletteTarget::Builtin(CommandId::Copy))
    );
}

#[test]
fn a_selected_row_that_stops_being_runnable_hands_the_selection_on() {
    let b = default_bindings();
    let tabs = [
        jetty_protocol::TabView::default(),
        jetty_protocol::TabView::default(),
    ];
    let some = two_tabs(&b, &tabs, true);
    let none = two_tabs(&b, &tabs, false);
    let mut p = rows_for(&some);
    let mut h = settled(&mut p, &some);
    p.set_query("copy", can_run(&some));
    assert_eq!(label(&p), Some("Copy"));
    let _ = draw(&mut h, &mut p, &none);
    assert!(p.chosen().is_none(), "no enabled row matches");
}

/// Four rows, `e0 e1 d2 d3`: the `d` rows cannot run.
fn two_and_two() -> Palette {
    let row = |label: &str| PaletteEntry {
        label: label.to_owned(),
        keywords: String::new(),
        shortcut: None,
        target: PaletteTarget::Command(Command::NewTab),
        uncut: None,
    };
    Palette::new(["e0", "e1", "d2", "d3"].map(row).into())
}

fn not_d(e: &PaletteEntry) -> bool {
    !e.label.starts_with('d')
}

#[test]
fn page_down_over_disabled_rows_reaches_the_last_enabled_row() {
    let mut p = two_and_two();
    p.set_query("", not_d);
    assert_eq!(label(&p), Some("e0"));
    p.move_selection(PAGE, not_d);
    assert_eq!(label(&p), Some("e1"));
}

#[test]
fn page_up_over_disabled_rows_reaches_the_first_enabled_row() {
    // `d0 d1 e2 e3`, the selection on the last row.
    let mut p = two_and_two();
    p.entries.reverse();
    for (e, l) in p.entries.iter_mut().zip(["d0", "d1", "e2", "e3"]) {
        l.clone_into(&mut e.label);
    }
    p.set_query("", not_d);
    p.move_selection(2, not_d);
    assert_eq!(label(&p), Some("e3"));
    p.move_selection(-PAGE, not_d);
    assert_eq!(label(&p), Some("e2"));
}
