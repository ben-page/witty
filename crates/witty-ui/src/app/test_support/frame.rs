//! Running a frame and reading its output: [`FrameIn`] (one frame's input), the [`ClientApp`] methods that run
//! frames and egui passes, and the readers of a [`FullOutput`] (`shapes`, `text`, `button`, ...).
//!
//! A test runs the window's frames with [`ClientApp::frame`], the way to
//! run a frame without a GPU: egui runs a pass of a [`FrameIn`] (its events,
//! when it runs, the window's size and focus, shown or hidden) and the
//! window's own frame functions run in it, as eframe runs them
//! (`logic_frame`, then `ui_frame` when shown), with no render state: a
//! shown frame is `headless`'s `run_frame_in`, the body of the frame the
//! benches time.
//! `test_gpu`'s `ClientApp::gpu_frame`, the way to run one with a GPU, is
//! the same frame ([`ClientApp::frame_in`]) in a test frame with a headless
//! render state. The frame's time
//! (`now`) is egui's clock for the pass ([`frame_instant`]), never the wall
//! clock. [`ClientApp::frame_then`] also draws over the frame, as a popup
//! drawn later would.
//! [`ClientApp::settle`] runs a frame and drops what a window's first frames
//! send.
//!
//! The egui context has run two passes over [`AREA`], so `layer_id_at` finds the
//! panes' (background) layer there, as in a drawn window, and egui asks
//! for no repaint of its own. [`ClientApp::pass`] and
//! [`ClientApp::pass_in`] run one egui pass around one piece of drawing code
//! (not a frame) and return the repaint it asked for or egui's output;
//! [`ClientApp::hover`] moves the pointer between frames.
//! [`ClientApp::show_dialog`] runs window frames with the open dialog.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use egui::{Event, FullOutput, Galley, Pos2, RawInput, Rect, Shape, pos2};

use super::AREA;
use crate::app::dialog_frame::modal_id;
use crate::app::{ClientApp, Dialog};

/// A window `w` × `h` points at the origin.
pub(in crate::app) fn window(w: f32, h: f32) -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(w, h))
}

/// `app` with `dialog` open, shown for a few passes in `screen`.
pub(in crate::app) fn shown(dialog: Dialog, screen: Rect) -> (ClientApp, FullOutput) {
    let mut app = ClientApp::for_test();
    app.settle();
    assert!(app.open_dialog(dialog));
    let out = app.show_dialog(screen, 8, Vec::new());
    (app, out)
}

/// The dialog's rect: the modal's `Area` rect from egui's memory (the
/// area's size is its contents', the frame; the backdrop is a child `Ui`
/// that does not grow it).
pub(in crate::app) fn dialog_rect(app: &ClientApp) -> Rect {
    app.ctx
        .memory(|m| m.area_rect(modal_id()))
        .expect("the dialog is shown")
}

/// Every shape egui drew, nested lists flattened.
pub(in crate::app) fn shapes(out: &FullOutput) -> Vec<&Shape> {
    fn walk<'a>(s: &'a Shape, all: &mut Vec<&'a Shape>) {
        if let Shape::Vec(v) = s {
            for s in v {
                walk(s, all);
            }
        } else {
            all.push(s);
        }
    }
    let mut all = Vec::new();
    for c in &out.shapes {
        walk(&c.shape, &mut all);
    }
    all
}

/// The primary selections (egui's `TextSelectionSettled`) `out` gave.
pub(in crate::app) fn settled(out: &FullOutput) -> Vec<String> {
    out.platform_output
        .commands
        .iter()
        .filter_map(|c| match c {
            egui::OutputCommand::TextSelectionSettled(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// The rects of the paint callbacks (the grids the renderer draws) in `out`.
pub(in crate::app) fn callback_rects(out: &FullOutput) -> Vec<Rect> {
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Callback(cb) => Some(cb.rect),
            _ => None,
        })
        .collect()
}

/// The drawn galley of `text` and its rect on screen.
pub(in crate::app) fn text(out: &FullOutput, text: &str) -> (std::sync::Arc<Galley>, Rect) {
    shapes(out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == text => {
                Some((t.galley.clone(), t.galley.rect.translate(t.pos.to_vec2())))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{text:?} is drawn"))
}

/// The button labelled `label`: the smallest drawn rect around its text.
pub(in crate::app) fn button(out: &FullOutput, label: &str) -> Rect {
    let (_, inside) = text(out, label);
    around(out, inside, label)
}

/// The button labelled `label` inside `area`, where other buttons share its
/// label (every tab has a `×`): the smallest drawn rect around its text.
pub(in crate::app) fn button_in(out: &FullOutput, label: &str, area: Rect) -> Rect {
    let inside = shapes(out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == label => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                area.contains_rect(r).then_some(r)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label:?} is drawn in {area:?}"));
    around(out, inside, label)
}

/// The smallest drawn rect around `inside`, the text of the button
/// labelled `label`.
fn around(out: &FullOutput, inside: Rect, label: &str) -> Rect {
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r) if r.rect.contains_rect(inside) => Some(r.rect),
            _ => None,
        })
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .unwrap_or_else(|| panic!("{label:?} has a button"))
}

/// One pass's input: the window is `screen`, the clock reads `time`.
fn input_at(screen: Rect, time: f64, events: Vec<Event>) -> RawInput {
    RawInput {
        screen_rect: Some(screen),
        time: Some(time),
        events,
        ..RawInput::default()
    }
}

/// The start of every test's egui clock as an [`Instant`].
static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

/// The frame's time (`now`) a test frame at `time` on egui's clock gives
/// the window's logic, as eframe's `logic` reads the clock once per frame:
/// timed state (the Overview preview's seen dwell) follows the time the
/// test chose, however long the test takes to run.
pub(in crate::app) fn frame_instant(time: f64) -> Instant {
    *EPOCH + Duration::from_secs_f64(time)
}

/// The `eframe::Frame` the tests' frames run with: no window, no render
/// state. eframe builds it for its own test harness (kittest); here only.
fn test_eframe() -> eframe::Frame {
    eframe::Frame::_new_kittest()
}

/// When a test frame runs.
#[derive(Clone, Copy, Debug)]
enum At {
    /// Seconds after the last pass.
    After(f64),
    /// At this time on egui's clock (it must not go back).
    Time(f64),
}

/// What one test frame gives the window: its events, when it runs, the
/// window's size, whether the window has window focus and whether it
/// is shown. [`FrameIn::new`] (or a `Vec<Event>`) is a shown, focused
/// window of [`AREA`] a second after the last pass, so presses in separate
/// frames are separate clicks.
#[derive(Clone, Debug)]
pub(in crate::app) struct FrameIn {
    dropped_files: Vec<egui::DroppedFileHandle>,
    events: Vec<Event>,
    at: At,
    screen: Rect,
    focused: bool,
    shown: bool,
    closing: bool,
}

impl FrameIn {
    /// Drop this group of files in the frame.
    pub(in crate::app) fn dropping(mut self, files: Vec<egui::DroppedFileHandle>) -> Self {
        self.dropped_files = files;
        self
    }

    /// `events` in a shown, focused window of [`AREA`], a second after the
    /// last pass.
    pub(in crate::app) fn new(events: Vec<Event>) -> Self {
        Self {
            events,
            at: At::After(1.0),
            dropped_files: Vec::new(),
            screen: AREA,
            focused: true,
            shown: true,
            closing: false,
        }
    }

    /// A frame with no events.
    pub(in crate::app) fn idle() -> Self {
        Self::new(Vec::new())
    }

    /// Runs `dt` seconds after the last pass (a tenth of a second: a press
    /// and the next frame's release are an egui click).
    pub(in crate::app) fn after(mut self, dt: f64) -> Self {
        self.at = At::After(dt);
        self
    }

    /// Runs at `time` on egui's clock (it must not go back).
    pub(in crate::app) fn at(mut self, time: f64) -> Self {
        self.at = At::Time(time);
        self
    }

    /// In a window of `screen`.
    pub(in crate::app) fn screen(mut self, screen: Rect) -> Self {
        self.screen = screen;
        self
    }

    /// With the window focused (`true`) or not.
    pub(in crate::app) fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// The user asked to close the window (its close button): the viewport's `close_requested`.
    pub(in crate::app) fn closing(mut self) -> Self {
        self.closing = true;
        self
    }

    /// A hidden window: eframe runs only `logic`, through egui's
    /// `run_logic`, which takes the window's focus from the input and leaves
    /// the rest as the last drawn pass left it. A hidden frame takes no
    /// events (eframe would keep them for the next shown pass).
    pub(in crate::app) fn hidden(mut self) -> Self {
        self.shown = false;
        self
    }
}

impl From<Vec<Event>> for FrameIn {
    fn from(events: Vec<Event>) -> Self {
        Self::new(events)
    }
}

/// A context settled over [`AREA`]: a pass registers the background layer
/// there (the panes'). The first pass asks for another; after the second,
/// egui is settled.
pub(super) fn settled_ctx() -> egui::Context {
    let ctx = egui::Context::default();
    for _ in 0..2 {
        ctx.run_ui(input_at(AREA, 0.0, Vec::new()), |_| {})
            .drop_without_applying_deltas();
    }
    ctx
}

impl ClientApp {
    /// Runs one egui pass at `time` seconds with no input events, calling
    /// `draw` with the root `Ui` (the panes' layer). Returns the repaint delay
    /// the pass asked for (`Duration::MAX`: none). egui itself asks for
    /// repaints for two passes after any input; [`Self::for_test`] and
    /// [`Self::hover`] wait those out, so the delay is the app's. `time` must
    /// not go back from one pass to the next (egui asserts it).
    pub(in crate::app) fn pass(
        &mut self,
        time: f64,
        mut draw: impl FnMut(&mut Self, &mut egui::Ui),
    ) -> Duration {
        self.pass_with(time, Vec::new(), |app, ui| draw(app, ui))
    }

    /// Moves the pointer to `pos` (`None`: off the window) at `time`, drawing
    /// nothing, and lets egui settle.
    pub(in crate::app) fn hover(&mut self, time: f64, pos: Option<Pos2>) {
        let ev = pos.map_or(Event::PointerGone, Event::PointerMoved);
        self.pass_with(time, vec![ev], |_, _| {});
        self.pass_with(time, Vec::new(), |_, _| {});
    }

    /// The one way a test runs a frame of the window: egui runs a pass of
    /// `input` and, as eframe does, the window's [`logic_frame`] alone for
    /// a hidden window, or [`logic_frame`] then [`ui_frame`] for a shown
    /// one, with a test [`eframe::Frame`] that has no render state (so the
    /// panes' renderer steps are skipped). Returns what egui produced (an
    /// empty output for a hidden window).
    ///
    /// [`logic_frame`]: ClientApp::logic_frame
    /// [`ui_frame`]: ClientApp::ui_frame
    pub(in crate::app) fn frame(&mut self, input: impl Into<FrameIn>) -> FullOutput {
        self.frame_then(input, |_| {})
    }

    /// [`Self::frame`], with `after` called at the end of a shown window's
    /// pass, as a popup drawn later in the frame would be.
    pub(in crate::app) fn frame_then(
        &mut self,
        input: impl Into<FrameIn>,
        after: impl FnMut(&egui::Context),
    ) -> FullOutput {
        self.frame_in(input, &mut test_eframe(), after)
    }

    /// [`Self::frame_then`] in `frame`, which the window's frame functions
    /// get: [`test_eframe`]'s, or one with a render state (`test_gpu`).
    pub(in crate::app) fn frame_in(
        &mut self,
        input: impl Into<FrameIn>,
        frame: &mut eframe::Frame,
        after: impl FnMut(&egui::Context),
    ) -> FullOutput {
        let input = input.into();
        debug_assert!(
            input.shown || input.events.is_empty(),
            "a hidden frame takes no events"
        );
        let time = match input.at {
            At::After(dt) => self.ctx.input(|i| i.time) + dt,
            At::Time(t) => t,
        };
        let mut raw = RawInput {
            dropped_files: input.dropped_files,
            focused: input.focused,
            ..input_at(input.screen, time, input.events)
        };
        if input.closing {
            raw.viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .events
                .push(egui::ViewportEvent::Close);
        }
        let now = frame_instant(time);
        if !input.shown {
            let ctx = self.ctx.clone();
            let _ = ctx.run_logic(&raw, |ctx| self.logic_frame(ctx, frame, now));
            return FullOutput::default();
        }
        self.run_frame_in(raw, now, frame, after)
    }

    pub(super) fn pass_with(
        &mut self,
        time: f64,
        events: Vec<Event>,
        draw: impl FnMut(&mut Self, &mut egui::Ui),
    ) -> Duration {
        self.pass_in(AREA, time, events, draw)
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::MAX, |v| v.repaint_delay)
    }

    /// Runs one egui pass in a window of `screen` at `time` seconds with
    /// `events`, calling `draw` with the root `Ui`, and returns what egui
    /// produced (its shapes and viewport commands). `time` must not go back.
    pub(in crate::app) fn pass_in(
        &mut self,
        screen: Rect,
        time: f64,
        events: Vec<Event>,
        draw: impl FnMut(&mut Self, &mut egui::Ui),
    ) -> egui::FullOutput {
        self.run_pass(input_at(screen, time, events), draw)
    }

    /// Runs one window frame and drops what it sent: what a window's first
    /// frames send (its window focus, prefs and pace, the keyboard's terminal, the
    /// panes' sizes), so a test sees only what it causes.
    pub(in crate::app) fn settle(&mut self) {
        self.frame(FrameIn::idle());
        self.take_sent();
    }

    /// Shows the open dialog for `frames` window frames ([`Self::frame`]) in
    /// a window of `screen`, each a second after the last, giving `events` to
    /// the last; returns that frame's output. egui needs a few passes to
    /// size a new dialog and centre it.
    pub(in crate::app) fn show_dialog(
        &mut self,
        screen: Rect,
        frames: usize,
        mut events: Vec<Event>,
    ) -> egui::FullOutput {
        let mut out = egui::FullOutput::default();
        for n in 1..=frames {
            let time = self.ctx.input(|i| i.time) + 1.0;
            let ev = if n == frames {
                std::mem::take(&mut events)
            } else {
                Vec::new()
            };
            out = self.frame(FrameIn::new(ev).at(time).screen(screen));
        }
        out
    }
}
