//! One headless egui frame for tests: a context with the chrome's fonts and
//! style, a screen size, input events, and what a frame drew and reported.
//! [`Control`] shows one control in it; [`FindsNothing`], [`HasForeign`] and
//! [`overfill_atlas`] make egui start its font atlas over. [`settled_costs`]
//! is how a test counts what a frame allocates.

use egui::epaint::{ClippedShape, FontsView, TextShape};
use egui::output::OutputEvent;
use egui::{
    Align, Color32, Context, Event, FallbackRequest, FontData, FontFamily, FontId, FontInsert,
    FontProvider, FontTweak, Key, Layout, Modifiers, PointerButton, Pos2, Rect, Shape, Ui, Vec2,
    vec2,
};

use crate::test_events::{button, page_down, press};

/// Counts what a test allocates (`witty_platform::conformance::allocations`).
#[global_allocator]
static ALLOCATOR: witty_platform::conformance::CountingAllocator =
    witty_platform::conformance::CountingAllocator;

/// Runs `check`, a comparison of what frames allocate, alone in a fresh process with the same allocation counter.
///
/// In debug builds egui shares one map of widget names across all contexts, and other tests' frames change the count
/// in two ways. They can evict names between two samples, so our frame allocates them again. And the end of every pass
/// takes the map's write lock: when more than 8 threads wait for it, `parking_lot` lists the ones to wake on the heap,
/// on the thread that unlocks. Under steady contention that is every frame.
pub(crate) fn isolated(check: impl FnOnce()) {
    let thread = std::thread::current();
    let test = thread
        .name()
        .expect("the test harness names each test thread");
    let args = ["--exact", test];
    if std::env::args_os().skip(1).eq(args) {
        check();
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "expected one successful run of {test}, got {}\n{stdout}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

/// What settled frames allocate: `frame` runs one frame and returns its
/// counts; the first two are left out, and each count is the least of the
/// next three.
///
/// The least, because a frame now and then allocates more, as when a buffer grows.
/// So an allocation that not every frame makes is not seen. That does not remove
/// what other tests' threads add to every frame: a comparison of whole frames
/// runs in [`isolated`].
pub fn settled_costs<const N: usize>(mut frame: impl FnMut() -> [u64; N]) -> [u64; N] {
    for _ in 0..2 {
        frame();
    }
    let frames = [frame(), frame(), frame()];
    std::array::from_fn(|i| frames.iter().map(|f| f[i]).min().unwrap_or_default())
}

/// A headless egui context that runs frames on a screen of one size.
pub struct HeadlessUi {
    /// The context the frames run in (its style, memory and fonts persist
    /// across frames).
    pub ctx: Context,
    /// The screen size of the next frame; change it between frames to resize.
    pub screen: Vec2,
}

/// Checks that a popup too tall for its room opens at its top after it was scrolled and closed: `opener` is the text
/// of what opens it with `with`, and `first` a text at its top. `draw` draws both.
pub(crate) fn assert_reopens_at_its_top(
    h: &mut HeadlessUi,
    (opener, with): (&str, PointerButton),
    first: &str,
    mut draw: impl FnMut(&mut Ui),
) {
    let mut settle = |h: &mut HeadlessUi, events| {
        let mut frames = vec![h.frame(events, &mut draw)];
        frames.extend((0..40).map(|_| h.frame(Vec::new(), &mut draw)));
        frames
    };
    for opening in 0..2 {
        let drawn = settle(h, Vec::new()).pop().expect("a frame");
        assert!(!drawn.has_text(first), "the popup is closed");
        let at = drawn.text_rect(opener).center();
        let mut events = vec![Event::PointerMoved(at)];
        events.extend([true, false].map(|down| button(at, with, down, Modifiers::NONE)));
        let frames = settle(h, events);
        // egui sizes the popup in its first frame and does not show it.
        for (n, drawn) in frames.iter().enumerate().skip(1) {
            assert!(
                drawn.has_text(first),
                "opening {opening}: {first:?} is out of view (frame {n})"
            );
        }
        let at = frames[40].text_rect(first).center();
        settle(h, page_down(at));
        let down = settle(h, page_down(at)).pop().expect("a frame");
        assert!(!down.has_text(first), "the wheel scrolled {first:?} away");
        settle(h, vec![press(Key::Escape)]);
    }
}

/// What one frame drew and reported.
#[derive(Clone, Default)]
pub struct Drawn {
    /// The frame's shapes, in paint order.
    pub shapes: Vec<ClippedShape>,
    /// The frame's output events (clicks with their widget info).
    pub events: Vec<OutputEvent>,
    /// The widgets the frame named for assistive technology, and where they
    /// were (empty unless the context has accesskit on).
    pub labels: Vec<(String, Rect)>,
    /// What the frame told assistive technology (empty as `labels`).
    pub nodes: Vec<egui::accesskit::Node>,
}

impl HeadlessUi {
    /// A context with the chrome's fonts and the `crisp-dark` chrome style,
    /// on a screen `screen` big. The first frames lay out with the fonts
    /// installed, so run one or two before measuring.
    #[must_use]
    pub fn new(screen: Vec2) -> Self {
        let ctx = Context::default();
        ctx.set_fonts(crate::chrome::fonts());
        let colors = crate::chrome::chrome_colors(
            &witty_config::scheme("crisp-dark").expect("crisp-dark is a built-in scheme"),
        );
        crate::chrome::apply_style(&ctx, &colors);
        Self { ctx, screen }
    }

    /// A context with the chrome's fonts and egui's own style, on a screen
    /// `screen` big.
    #[must_use]
    pub fn unstyled(screen: Vec2) -> Self {
        let ctx = Context::default();
        ctx.set_fonts(crate::chrome::fonts());
        Self { ctx, screen }
    }

    /// Runs one frame with `events`, drawing `ui` in it.
    pub fn frame(&mut self, events: Vec<Event>, ui: impl FnMut(&mut Ui)) -> Drawn {
        self.run(None, events, ui)
    }

    /// [`Self::frame`] at `time` on egui's clock (it must not go back).
    pub fn frame_at(&mut self, time: f64, events: Vec<Event>, ui: impl FnMut(&mut Ui)) -> Drawn {
        self.run(Some(time), events, ui)
    }

    fn run(&mut self, time: Option<f64>, events: Vec<Event>, ui: impl FnMut(&mut Ui)) -> Drawn {
        let mut out = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
                time,
                events,
                ..Default::default()
            },
            ui,
        );
        out.textures_delta.clear();
        let mut labels = Vec::new();
        let update = out.platform_output.accesskit_update;
        let nodes = update.into_iter().flat_map(|u| u.nodes);
        let nodes: Vec<_> = nodes.map(|(_, node)| node).collect();
        for node in &nodes {
            if let (Some(label), Some(b)) = (node.label(), node.bounds()) {
                #[allow(clippy::cast_possible_truncation)] // test: points fit an f32
                let rect = Rect::from_min_max(
                    Pos2::new(b.x0 as f32, b.y0 as f32),
                    Pos2::new(b.x1 as f32, b.y1 as f32),
                );
                labels.push((label.to_owned(), rect));
            }
        }
        Drawn {
            shapes: out.shapes,
            events: out.platform_output.events,
            labels,
            nodes,
        }
    }
}

impl Drawn {
    /// The first text shape drawn with exactly the text `text`.
    fn text(&self, text: &str) -> &TextShape {
        self.shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                Shape::Text(t) if t.galley.text() == text => Some(t),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no text {text:?} drawn"))
    }

    /// Whether the frame drew exactly the text `text`.
    #[must_use]
    pub fn has_text(&self, text: &str) -> bool {
        self.shapes
            .iter()
            .any(|cs| matches!(&cs.shape, Shape::Text(t) if t.galley.text() == text))
    }

    /// The galley rect of the text `text` the frame drew.
    #[must_use]
    pub fn text_rect(&self, text: &str) -> Rect {
        let t = self.text(text);
        Rect::from_min_size(t.pos, t.galley.size())
    }

    /// The colour the frame drew the text `text` in.
    #[must_use]
    pub fn text_color(&self, text: &str) -> Color32 {
        ink(self.text(text))
    }

    /// The colour the frame's painter left on the text `text` once its
    /// opacity applied: egui fades a painter's shapes by changing their
    /// colours, so a faded text shows here, not in [`Self::text_color`].
    #[must_use]
    pub fn text_painted_color(&self, text: &str) -> Color32 {
        self.text(text).fallback_color
    }

    /// The labels of the widgets the frame reported clicked.
    #[must_use]
    pub fn clicked_labels(&self) -> Vec<String> {
        self.events
            .iter()
            .filter_map(|e| match e {
                OutputEvent::Clicked(info) => info.label.clone(),
                _ => None,
            })
            .collect()
    }

    /// The rectangle filled with `fill` holding `at` that the frame drew.
    #[must_use]
    pub fn filled_rect_at(&self, fill: Color32, at: Pos2) -> Option<Rect> {
        // egui groups a popup frame and its shadow into a single shape.
        fn find(shape: &Shape, fill: Color32, at: Pos2) -> Option<Rect> {
            match shape {
                Shape::Rect(r) if r.fill == fill && r.rect.contains(at) => Some(r.rect),
                Shape::Vec(parts) => parts.iter().find_map(|part| find(part, fill, at)),
                _ => None,
            }
        }
        self.shapes.iter().find_map(|cs| find(&cs.shape, fill, at))
    }

    /// The fill under the text `text`: the last opaque rectangle drawn before
    /// it that holds its centre.
    #[must_use]
    pub fn fill_under(&self, text: &str) -> Color32 {
        let at = self.text_rect(text).center();
        self.shapes
            .iter()
            .take_while(|cs| !matches!(&cs.shape, Shape::Text(t) if t.galley.text() == text))
            .filter_map(|cs| match &cs.shape {
                Shape::Rect(r) if r.fill.is_opaque() && r.rect.contains(at) => Some(r.fill),
                _ => None,
            })
            .last()
            .unwrap_or_else(|| panic!("no fill under {text:?}"))
    }

    /// The vertical centre of the text `text` the frame drew.
    #[must_use]
    pub fn text_center_y(&self, text: &str) -> f32 {
        self.text(text).visual_bounding_rect().center().y
    }
}

/// The colour `t` is drawn in: its painter's override, else its text's own,
/// else (laid out in [`Color32::PLACEHOLDER`]) the one it was painted with.
#[must_use]
pub fn ink(t: &TextShape) -> Color32 {
    t.override_text_color
        .unwrap_or_else(|| match t.galley.job.sections[0].format.color {
            Color32::PLACEHOLDER => t.fallback_color,
            own => own,
        })
}

/// A font provider that finds nothing, as the system's is for Latin text.
pub struct FindsNothing;

impl FontProvider for FindsNothing {
    fn fonts_for_family(&self, _family: &FontFamily) -> Vec<FontInsert> {
        Vec::new()
    }

    fn font_for(&self, _request: &FallbackRequest<'_>) -> Option<FontInsert> {
        None
    }
}

/// A character the chrome's fonts lack and [`HasForeign`]'s has, of another
/// width than the box drawn for a missing one.
pub const FOREIGN: &str = "\u{500}";

/// A font provider with one font, which has [`FOREIGN`], drawn `scale` times
/// its size.
pub struct HasForeign {
    /// The font's size, of the text's.
    pub scale: f32,
}

impl FontProvider for HasForeign {
    fn fonts_for_family(&self, _family: &FontFamily) -> Vec<FontInsert> {
        Vec::new()
    }

    fn font_for(&self, _request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let font = include_bytes!("../../witty-render/testdata/fonts/LiberationMono-Regular.ttf");
        let font = FontData::from_static(font).tweak(FontTweak {
            scale: self.scale,
            ..FontTweak::default()
        });
        Some(FontInsert::new("foreign", font, Vec::new()))
    }
}

/// How many galleys egui's own cache holds after a frame that laid out no
/// text through egui: the marker that tells one font atlas from the next
/// (`galley_cache::AtlasState`).
pub const MARKER_GALLEYS: usize = 1;

/// Lays out large glyphs until egui will start its font atlas over in the
/// next pass. Quick only in a small atlas (`RawInput::max_texture_side` 1024).
pub fn overfill_atlas(ctx: &Context) {
    let mut size = 60.0;
    while ctx.fonts(|f: &FontsView<'_>| f.font_atlas_fill_ratio()) <= 0.8 {
        assert!(size < 400.0, "the atlas does not fill");
        let font = FontId::proportional(size);
        ctx.fonts_mut(|f| f.layout_no_wrap("MWQ@".to_owned(), font, Color32::WHITE));
        size += 5.0;
    }
}

/// Draws `add` in a right-to-left control column, as the settings dialog's
/// rows do.
fn column(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), 40.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), add);
}

/// Draws a control in a frame; what it picked.
type Draw<T> = Box<dyn FnMut(&mut Ui) -> Option<T>>;

/// A context showing one control for a few frames; `frame` runs one more
/// with `events` and returns what it drew and what the control picked.
pub struct Control<T> {
    ui: HeadlessUi,
    draw: Draw<T>,
    /// The control column's right edge in the last frame.
    pub right: f32,
}

impl<T> Control<T> {
    /// `draw` shown for three frames, so egui knows its widgets.
    pub fn new(draw: impl FnMut(&mut Ui) -> Option<T> + 'static) -> Self {
        let mut c = Self {
            ui: HeadlessUi::new(vec2(600.0, 200.0)),
            draw: Box::new(draw),
            right: 0.0,
        };
        for _ in 0..3 {
            c.frame(Vec::new());
        }
        c
    }

    /// Runs a frame with `events`: what it drew, what the control picked.
    pub fn frame(&mut self, events: Vec<Event>) -> (Drawn, Option<T>) {
        let mut picked = None;
        let draw = &mut self.draw;
        let mut right = 0.0;
        let drawn = self.ui.frame(events, |ui| {
            right = ui.max_rect().right();
            column(ui, |ui| picked = draw(ui));
        });
        self.right = right;
        (drawn, picked)
    }

    /// Tab, then Space: what the focused item picks.
    pub fn tab_and_space(&mut self) -> Option<T> {
        self.frame(vec![press(Key::Tab)]);
        self.frame(vec![press(Key::Space)]).1
    }
}
