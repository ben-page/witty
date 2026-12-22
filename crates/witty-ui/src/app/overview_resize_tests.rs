//! The Overview's preview resizes the previewed terminal to the preview's box: once it has rested on the terminal
//! for `RESIZE_DWELL` in the focused window, and before the first input that needs it. Walking the list, a
//! terminal in the window's own panes (until typed into) and a preview with no box never do.

use egui::{Event, Key, Modifiers, Rect};
use witty_protocol::{ClientMsg, TerminalId};

use super::ClientApp;
use super::overview_tests::{move_keyboard, previewing_nine, resize, select_term, size_msgs};
use super::test_support::{AREA, FrameIn, term};
use crate::mirror::test_views::update;
use crate::overview::{KeyboardAt, RESIZE_DWELL};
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

/// Streams terminal 9's screen at `cols` x 24 to the preview.
fn stream_nine(app: &mut ClientApp, cols: u16) {
    let mut u = update(9, 1);
    u.cols = cols;
    u.rows = 24;
    app.overview.as_mut().expect("open").apply_preview(&u);
}

/// A window previewing terminal 9, streamed far wider than the box, the box prepared and nothing unsent; the
/// rest starts at the focused frame at the returned time (a whole second on the frames' clock, so the dwell's
/// end is exact). Returns the app, the box's fit and that time.
fn resting_setup() -> (ClientApp, (u16, u16), f64) {
    let mut app = previewing_nine(false, false, false);
    stream_nine(&mut app, 400);
    let t0 = app.ctx.input(|i| i.time).ceil() + 1.0;
    app.frame(FrameIn::idle().at(t0 - 0.5));
    let (_, fit) = box_in(&mut app, AREA);
    assert_eq!(nines_at(&mut app, t0), vec![]);
    (app, fit, t0)
}

/// Terminal 9's resizes among what a focused frame at `time` sends.
fn nines_at(app: &mut ClientApp, time: f64) -> Vec<ClientMsg> {
    nines_in(app, FrameIn::idle().at(time))
}

/// Terminal 9's resizes among what the frame `input` sends (the panes send their own sizes).
fn nines_in(app: &mut ClientApp, input: FrameIn) -> Vec<ClientMsg> {
    app.frame(input);
    let mut sent = size_msgs(app.take_sent());
    sent.retain(|m| matches!(m, ClientMsg::Resize { term, .. } if *term == NINE));
    sent
}

#[test]
fn a_preview_resting_on_a_terminal_resizes_it_to_the_box() {
    let (mut app, fit, t0) = resting_setup();
    let dwell = RESIZE_DWELL.as_secs_f64();
    assert_eq!(
        nines_at(&mut app, t0 + dwell - 0.01),
        vec![],
        "under the dwell"
    );
    assert_eq!(nines_at(&mut app, t0 + dwell), vec![resize(NINE, fit)]);
    assert_eq!(nines_at(&mut app, t0 + dwell + 1.0), vec![], "once");
}

#[test]
fn walking_on_before_the_dwell_ends_resizes_nothing() {
    let (mut app, fit, t0) = resting_setup();
    let dwell = RESIZE_DWELL.as_secs_f64();
    // On to terminal 2 (a pane of this window) and back: the rest starts again.
    select_term(&mut app, term(2));
    assert_eq!(nines_at(&mut app, t0 + dwell - 0.2), vec![]);
    select_term(&mut app, NINE);
    stream_nine(&mut app, 400);
    box_in(&mut app, AREA);
    let back = t0 + dwell - 0.1;
    assert_eq!(nines_at(&mut app, back), vec![]);
    assert_eq!(
        nines_at(&mut app, back + dwell - 0.01),
        vec![],
        "the rest restarted"
    );
    assert_eq!(nines_at(&mut app, back + dwell), vec![resize(NINE, fit)]);
}

#[test]
fn a_box_that_changes_size_restarts_the_rest() {
    let (mut app, fit, t0) = resting_setup();
    let dwell = RESIZE_DWELL.as_secs_f64();
    let big = Rect::from_min_size(AREA.min, AREA.size() * 1.5);
    let (_, grown) = box_in(&mut app, big);
    assert_ne!(grown, fit);
    let changed = t0 + dwell - 0.1;
    assert_eq!(nines_at(&mut app, changed), vec![]);
    assert_eq!(nines_at(&mut app, changed + dwell - 0.01), vec![]);
    assert_eq!(
        nines_at(&mut app, changed + dwell),
        vec![resize(NINE, grown)]
    );
}

#[test]
fn an_unfocused_window_resizes_nothing_by_resting() {
    let (mut app, _, t0) = resting_setup();
    for dt in [0.1, 1.0, 5.0] {
        let input = FrameIn::idle().at(t0 + dt).focused(false);
        assert_eq!(nines_in(&mut app, input), vec![]);
    }
}

#[test]
fn a_terminal_in_the_windows_panes_is_not_resized_by_resting() {
    let mut app = previewing_nine(true, true, false);
    let t0 = app.ctx.input(|i| i.time).ceil() + 1.0;
    app.frame(FrameIn::idle().at(t0));
    let (_, fit) = box_in(&mut app, AREA);
    assert_ne!(fit, (80, 24), "the box does not fit the pane's terminal");
    app.take_sent();
    for dt in [0.1, 1.0, 5.0] {
        assert_eq!(nines_at(&mut app, t0 + dt), vec![]);
    }
}

/// The position of the first message in `sent` that `is` matches.
fn index_of(sent: &[ClientMsg], is: impl Fn(&ClientMsg) -> bool) -> usize {
    sent.iter()
        .position(is)
        .unwrap_or_else(|| panic!("not in {sent:?}"))
}

/// [`resting_setup`] after the rest's resize went out. Returns the app and the time of the frame that sent it.
fn rested_setup() -> (ClientApp, f64) {
    let (mut app, fit, t0) = resting_setup();
    let rested = t0 + RESIZE_DWELL.as_secs_f64();
    assert_eq!(nines_at(&mut app, rested), vec![resize(NINE, fit)]);
    (app, rested)
}

#[test]
fn moving_the_preview_off_a_terminal_gives_its_size_back() {
    let (mut app, rested) = rested_setup();
    select_term(&mut app, term(2));
    app.frame(FrameIn::idle().at(rested + 0.1));
    let sent = app.take_sent();
    let back = index_of(&sent, |m| *m == resize(NINE, (400, 24)));
    // Before the server hears the preview moved: it takes a resize only for a terminal the window shows or previews.
    let moved = index_of(
        &sent,
        |m| matches!(m, ClientMsg::Preview { term: Some(t) } if *t == term(2)),
    );
    assert!(back < moved, "{sent:?}");
    // Given back once.
    assert_eq!(nines_at(&mut app, rested + 1.0), vec![]);
}

#[test]
fn closing_the_overview_gives_the_size_back() {
    let (mut app, _) = rested_setup();
    app.close_overview();
    let sent = app.take_sent();
    let back = index_of(&sent, |m| *m == resize(NINE, (400, 24)));
    let closed = index_of(&sent, |m| *m == ClientMsg::Preview { term: None });
    assert!(back < closed, "{sent:?}");
}

#[test]
fn a_preview_with_no_room_gives_the_size_back() {
    let (mut app, _) = rested_setup();
    let ov = app.overview.as_mut().expect("open");
    ov.set_preview_drawn(false);
    let sent: Vec<ClientMsg> = ov
        .take_effects()
        .into_iter()
        .filter_map(|e| match e {
            crate::overview::overlay::Effect::Send(m) => Some(m),
            _ => None,
        })
        .collect();
    // This inspects the raw Overview effect before ClientApp adds the measured cell size.
    let back = index_of(&sent, |m| {
        matches!(
            m,
            ClientMsg::Resize {
                term: NINE,
                cols: 400,
                rows: 24,
                cell_px: None
            }
        )
    });
    let gone = index_of(&sent, |m| *m == ClientMsg::Preview { term: None });
    assert!(back < gone, "{sent:?}");
}

#[test]
fn a_preview_that_resized_nothing_gives_nothing_back() {
    let (mut app, _, t0) = resting_setup();
    select_term(&mut app, term(2));
    assert_eq!(nines_at(&mut app, t0 + 0.1), vec![]);
    app.close_overview();
    assert_eq!(size_msgs(app.take_sent()), vec![]);
}

#[test]
fn typing_then_moving_off_gives_the_size_back() {
    let (mut app, fit) = typing_setup(None);
    assert_eq!(size_msgs(type_a(&mut app)), vec![resize(NINE, fit)]);
    select_term(&mut app, term(2));
    app.frame(FrameIn::idle().after(0.1));
    let sent = size_msgs(app.take_sent());
    assert!(sent.contains(&resize(NINE, (400, 24))), "{sent:?}");
}

#[test]
fn the_size_given_back_is_the_one_before_the_first_resize() {
    let (mut app, rested) = rested_setup();
    // The server applied the box's size; then the box grows and the preview rests again.
    let (_, fit) = box_in(&mut app, AREA);
    let mut u = update(9, 2);
    u.cols = fit.0;
    u.rows = fit.1;
    app.overview.as_mut().expect("open").apply_preview(&u);
    let big = Rect::from_min_size(AREA.min, AREA.size() * 1.5);
    let (_, grown) = box_in(&mut app, big);
    let dwell = RESIZE_DWELL.as_secs_f64();
    assert_eq!(nines_at(&mut app, rested + 0.1), vec![]);
    assert_eq!(
        nines_at(&mut app, rested + 0.1 + dwell),
        vec![resize(NINE, grown)]
    );
    app.close_overview();
    let sent = size_msgs(app.take_sent());
    assert_eq!(sent.last(), Some(&resize(NINE, (400, 24))), "{sent:?}");
}
