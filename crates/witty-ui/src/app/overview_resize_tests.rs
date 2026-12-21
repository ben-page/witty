//! Typing into the Overview's preview resizes the previewed terminal to the preview's box, once, before the first
//! input that needs it; looking, and a preview with no box, never do.

use egui::{Event, Key, Modifiers, Rect};
use witty_protocol::{ClientMsg, TerminalId};

use super::ClientApp;
use super::overview_tests::{move_keyboard, previewing_nine, resize, size_msgs};
use super::test_support::{AREA, FrameIn};
use crate::mirror::test_views::update;
use crate::overview::KeyboardAt;
use crate::test_events::{press, press_with, text};

const NINE: TerminalId = TerminalId(9);

/// The preview's grid rect and fit in a window of `window`, as the render pass prepares them.
fn box_in(app: &mut ClientApp, window: Rect) -> (Rect, (u16, u16)) {
    let (_, grid) = app.overview_layout(window, window).expect("open");
    let fit = app.preview_fit(grid);
    app.preview_grid(grid);
    (grid, fit)
}

/// A window previewing terminal 9, streamed at `size` (`None`: far wider than the box), the keyboard in the
/// preview, the box prepared and nothing unsent. Returns the app and the box's fit.
fn typing_setup(size: Option<(u16, u16)>) -> (ClientApp, (u16, u16)) {
    let mut app = previewing_nine(false, false, false);
    app.frame(FrameIn::new(vec![]).after(0.1));
    let (_, fit) = box_in(&mut app, AREA);
    let (cols, rows) = size.unwrap_or((400, 24));
    let mut u = update(9, 1);
    u.cols = cols;
    u.rows = rows;
    app.overview.as_mut().expect("open").apply_preview(&u);
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(FrameIn::new(vec![]).after(0.1));
    box_in(&mut app, AREA);
    app.take_sent();
    (app, fit)
}

fn type_a(app: &mut ClientApp) -> Vec<ClientMsg> {
    app.frame(FrameIn::new(vec![press(Key::A), text("a")]).after(0.1));
    app.take_sent()
}

fn key_index(sent: &[ClientMsg]) -> usize {
    sent.iter()
        .position(|m| matches!(m, ClientMsg::Key { term: t, .. } if *t == NINE))
        .unwrap_or_else(|| panic!("no Key in {sent:?}"))
}

#[test]
fn typing_in_the_preview_resizes_its_terminal_to_the_box() {
    let (mut app, fit) = typing_setup(None);
    let sent = type_a(&mut app);
    assert_eq!(size_msgs(sent.clone()), vec![resize(NINE, fit)], "{sent:?}");
    let at = sent
        .iter()
        .position(|m| matches!(m, ClientMsg::Resize { .. }))
        .expect("a resize");
    assert!(at < key_index(&sent), "{sent:?}");
}

#[test]
fn typing_again_sends_no_second_resize() {
    let (mut app, fit) = typing_setup(None);
    let mut sent = type_a(&mut app);
    sent.extend(type_a(&mut app));
    assert_eq!(size_msgs(sent.clone()), vec![resize(NINE, fit)], "{sent:?}");
}

#[test]
fn pasting_into_the_preview_resizes_first() {
    let (mut app, fit) = typing_setup(None);
    app.frame(
        FrameIn::new(vec![press_with(Key::V, Modifiers::CTRL | Modifiers::SHIFT)]).after(0.1),
    );
    app.frame(FrameIn::new(vec![Event::Paste("x".to_owned())]).after(0.1));
    let sent = app.take_sent();
    assert_eq!(size_msgs(sent.clone()), vec![resize(NINE, fit)], "{sent:?}");
    let at = sent
        .iter()
        .position(|m| matches!(m, ClientMsg::Resize { .. }))
        .expect("a resize");
    let paste = sent
        .iter()
        .position(|m| matches!(m, ClientMsg::Paste { term: t, .. } if *t == NINE))
        .unwrap_or_else(|| panic!("no Paste in {sent:?}"));
    assert!(at < paste, "{sent:?}");
}

#[test]
fn typing_into_a_preview_that_already_fits_sends_no_resize() {
    let (_, fit) = typing_setup(None);
    let (mut app, _) = typing_setup(Some(fit));
    let sent = type_a(&mut app);
    assert!(
        sent.iter().any(|m| matches!(m, ClientMsg::Key { .. })),
        "{sent:?}"
    );
    assert_eq!(size_msgs(sent.clone()), vec![], "{sent:?}");
}

#[test]
fn a_preview_box_that_grows_while_typing_resizes_again() {
    let (mut app, fit) = typing_setup(None);
    assert_eq!(size_msgs(type_a(&mut app)), vec![resize(NINE, fit)]);
    // The server applied it: the update shows the box's size.
    let mut u = update(9, 2);
    u.cols = fit.0;
    u.rows = fit.1;
    app.overview.as_mut().expect("open").apply_preview(&u);
    box_in(&mut app, AREA);
    // A larger window, so a larger box.
    let big = Rect::from_min_size(AREA.min, AREA.size() * 1.5);
    let (_, grown) = box_in(&mut app, big);
    assert_ne!(grown, fit);
    assert_eq!(size_msgs(type_a(&mut app)), vec![resize(NINE, grown)]);
}

#[test]
fn a_preview_with_no_room_sends_no_size() {
    let (mut app, _) = typing_setup(None);
    app.overview
        .as_mut()
        .expect("open")
        .set_preview_drawn(false);
    box_in(&mut app, AREA);
    let sent = type_a(&mut app);
    assert_eq!(size_msgs(sent.clone()), vec![], "{sent:?}");
    assert!(sent.iter().all(|m| !matches!(
        m,
        ClientMsg::Resize { cols: 0, .. } | ClientMsg::Resize { rows: 0, .. }
    )));
}

#[test]
fn a_terminal_resized_elsewhere_is_asked_again() {
    let (mut app, fit) = typing_setup(None);
    assert_eq!(size_msgs(type_a(&mut app)), vec![resize(NINE, fit)]);
    // Another window resized it back before this window's next key.
    let mut u = update(9, 2);
    u.cols = 300;
    u.rows = 24;
    app.overview.as_mut().expect("open").apply_preview(&u);
    box_in(&mut app, AREA);
    assert_eq!(size_msgs(type_a(&mut app)), vec![resize(NINE, fit)]);
}

#[test]
fn the_box_fit_respects_the_renderers_grid_limit() {
    let (mut app, natural) = typing_setup(None);
    app.grid_limit = super::grid_limit_tests::half_limit(natural.0, natural.1);
    let (_, fit) = box_in(&mut app, AREA);
    assert_eq!(fit.0, natural.0);
    assert!(fit.1 < natural.1, "{fit:?} under {natural:?}");
    // The panes ask again under the new limit; only terminal 9's is the preview's.
    let mut sent = size_msgs(type_a(&mut app));
    sent.retain(|m| matches!(m, ClientMsg::Resize { term, .. } if *term == NINE));
    assert_eq!(sent, vec![resize(NINE, fit)]);
}
