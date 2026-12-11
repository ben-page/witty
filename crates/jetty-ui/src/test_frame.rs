//! One headless egui frame for tests: a context with the chrome's fonts and
//! style, a screen size, input events, and what a frame drew and reported.

use egui::epaint::ClippedShape;
use egui::output::OutputEvent;
use egui::{Color32, Context, Event, Pos2, Rect, Shape, Ui, Vec2};

/// A headless egui context that runs frames on a screen of one size.
pub struct HeadlessUi {
    /// The context the frames run in (its style, memory and fonts persist
    /// across frames).
    pub ctx: Context,
    /// The screen size of the next frame; change it between frames to resize.
    pub screen: Vec2,
}

/// What one frame drew and reported.
#[derive(Clone, Default)]
pub struct Drawn {
    /// The frame's shapes, in paint order.
    pub shapes: Vec<ClippedShape>,
    /// The frame's output events (clicks with their widget info).
    pub events: Vec<OutputEvent>,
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
            &jetty_config::scheme("crisp-dark").expect("crisp-dark is a built-in scheme"),
        );
        crate::chrome::apply_style(&ctx, &colors);
        Self { ctx, screen }
    }

    /// Runs one frame with `events`, drawing `ui` in it.
    pub fn frame(&mut self, events: Vec<Event>, ui: impl FnMut(&mut Ui)) -> Drawn {
        let mut out = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
                events,
                ..Default::default()
            },
            ui,
        );
        out.textures_delta.clear();
        Drawn {
            shapes: out.shapes,
            events: out.platform_output.events,
        }
    }
}

impl Drawn {
    /// The first text shape drawn with exactly the text `text`.
    fn text(&self, text: &str) -> &egui::epaint::TextShape {
        self.shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                Shape::Text(t) if t.galley.text() == text => Some(t),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no text {text:?} drawn"))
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
        let t = self.text(text);
        t.override_text_color.unwrap_or_else(|| {
            let own = t.galley.job.sections[0].format.color;
            if own == Color32::PLACEHOLDER {
                t.fallback_color
            } else {
                own
            }
        })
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
        self.shapes.iter().find_map(|cs| match &cs.shape {
            Shape::Rect(r) if r.fill == fill && r.rect.contains(at) => Some(r.rect),
            _ => None,
        })
    }

    /// The vertical centre of the text `text` the frame drew.
    #[must_use]
    pub fn text_center_y(&self, text: &str) -> f32 {
        self.text(text).visual_bounding_rect().center().y
    }
}

/// The events of a primary click at `pos`: the pointer moves there, presses
/// and releases.
#[must_use]
pub fn click_at(pos: Pos2) -> Vec<Event> {
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![Event::PointerMoved(pos), button(true), button(false)]
}
