//! The lines under the messages of an activity panel's Messages page: for each agent this one exchanged messages with
//! what the user can do about it ([`Foot`]), and the switch that turns the messages off here. [`Pen`] puts lines of text
//! and buttons under each other without a layout of its own.

use std::sync::Arc;

use egui::{
    Color32, FontId, Galley, Id, Pos2, Rect, Response, Role, ScrollArea, Sense, Stroke, StrokeKind,
    TextStyle, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use witty_protocol::{ClientMsg, MessagesStateView, MessagesView, TerminalId};

use super::panel::{Ask, PageFrame};
use super::rows::whole_pixels;
use crate::chrome::{ChromeColors, EDGE_W};
use crate::galley_cache::{AtlasState, atlas_was_reset};
use crate::kept_text;
use crate::messages::{MessageFeed, WITTY};
use crate::tabs::char_width;
use crate::uncut::whole_tooltip;

/// The space between two lines at the bottom, in points.
pub(super) const LINE_GAP: f32 = 4.0;
/// The space above a line that names the agent of the button under it, in points, on top of [`LINE_GAP`]: 8 in all.
const NAME_GAP: f32 = 4.0;

/// What the button says that stops the messages between two agents, or allows them again.
pub(super) fn stop_words(stopped: bool) -> &'static str {
    if stopped {
        "Allow messages"
    } else {
        "Stop messages"
    }
}

/// What that button asks for, for parties `a` and `b` in either order.
pub(super) fn turn_pair(a: u64, b: u64, stopped: bool) -> Ask {
    Ask::Send(ClientMsg::SetPairStopped {
        a: a.min(b),
        b: a.max(b),
        stopped: !stopped,
    })
}

/// What the button says that shows the terminal of the agent `name`.
pub(super) fn go_to(name: &str) -> String {
    format!("Go to {name}")
}

/// The agents this one exchanged messages with, and how high their lines are.
#[derive(Default)]
pub(super) struct Partners {
    /// Each as this agent's party and theirs, by the other's id.
    pub(super) ids: Vec<(u64, u64)>,
    /// The feed's revision `ids` is of, and whether messages were turned off here.
    of: Option<(u64, bool)>,
    /// Their heights as wide as the page, which say whether they scroll.
    page: Heights,
    /// Their heights as wide as the scroll area's content.
    content: Heights,
}

/// How high each partner's lines are, for one [`Fit`] and one font atlas.
#[derive(Default)]
struct Heights {
    fit: Option<Fit>,
    /// A new font comes with a new atlas, also under the same [`FontId`].
    atlas: Option<AtlasState>,
    each: Vec<f32>,
}

/// What the heights of the partners' lines depend on.
#[derive(Clone, PartialEq)]
struct Fit {
    of: Option<(u64, bool)>,
    width: f32,
    scale: f32,
    font: FontId,
    padding: Vec2,
}

impl Heights {
    /// The height of all, with the space between them.
    fn total(&self) -> f32 {
        let with_gaps = self.each.iter().map(|h| h + LINE_GAP).sum::<f32>();
        (with_gaps - LINE_GAP).max(0.0)
    }
}

/// The lines under the messages.
pub(super) struct Foot<'a> {
    term: TerminalId,
    view: &'a MessagesView,
    feed: &'a MessageFeed,
    colors: &'a ChromeColors,
}

impl<'a> Foot<'a> {
    pub(super) fn of(page: &PageFrame<'a>, colors: &'a ChromeColors) -> Self {
        Self {
            term: page.term,
            view: page.view,
            feed: page.feed,
            colors,
        }
    }

    /// Brings `partners` up to date. None while messages are turned off here: nothing goes to them then. An agent that
    /// two parties turned out to be may have written to itself, and is no partner.
    pub(super) fn find(&self, partners: &mut Partners) {
        let off = self.view.state == MessagesStateView::TurnedOff;
        let of = Some((self.feed.revision(), off));
        if partners.of == of {
            return;
        }
        partners.of = of;
        partners.ids.clear();
        if off {
            return;
        }
        for m in self.feed.of_terminal(self.term) {
            let (this, other) = if m.from.term == Some(self.term) {
                (m.from.id, m.to.id)
            } else {
                (m.to.id, m.from.id)
            };
            if other == WITTY || other == this {
                continue;
            }
            let ids = &mut partners.ids;
            if let Err(i) = ids.binary_search_by_key(&(other, this), |&(a, b)| (b, a)) {
                ids.insert(i, (this, other));
            }
        }
    }

    /// Makes `heights` those of the partners `ids`, which are of `of`, in lines `width` wide.
    fn measure(
        &self,
        ui: &Ui,
        width: f32,
        ids: &[(u64, u64)],
        of: Option<(u64, bool)>,
        heights: &mut Heights,
    ) {
        let fit = Some(Fit {
            of,
            width,
            scale: ui.pixels_per_point(),
            font: TextStyle::Button.resolve(ui.style()),
            padding: ui.spacing().button_padding,
        });
        let atlas = AtlasState::of(ui.ctx());
        if heights.fit == fit && !atlas_was_reset(heights.atlas.as_ref(), &atlas) {
            return;
        }
        heights.fit = fit;
        heights.atlas = Some(atlas);
        heights.each.clear();
        let height = |&(this, other): &(u64, u64)| {
            self.partner(&mut Pen::measuring(ui, width), this, other, &mut None)
        };
        heights.each.extend(ids.iter().map(height));
    }

    /// The height of all the partners' lines in a page `width` wide.
    pub(super) fn partners_height(&self, ui: &Ui, width: f32, partners: &mut Partners) -> f32 {
        let Partners { ids, of, page, .. } = partners;
        self.measure(ui, width, ids, *of, page);
        page.total()
    }

    /// The partners' lines, in a scroll area as high as `ui`.
    pub(super) fn partners_ui(&self, ui: &mut Ui, partners: &mut Partners, ask: &mut Option<Ask>) {
        let Partners {
            ids,
            of,
            content: heights,
            ..
        } = partners;
        ScrollArea::vertical()
            .id_salt(("witty-message-partners", self.term))
            .min_scrolled_height(0.0)
            .auto_shrink(false)
            .show_viewport(ui, |ui, view| {
                let width = ui.available_width();
                self.measure(ui, width, ids, *of, heights);
                let min = ui.max_rect().min;
                let mut top = 0.0;
                for (&(this, other), height) in ids.iter().zip(&heights.each) {
                    if top < view.bottom() && top + height > view.top() {
                        let mut pen = Pen::at(ui, min + vec2(0.0, top), width);
                        self.partner(&mut pen, this, other, ask);
                    }
                    top += height + LINE_GAP;
                }
                ui.allocate_space(vec2(width, heights.total()));
            });
    }

    /// One agent's lines: Stop or Allow, or while the user is asked about it, where to answer. Their height.
    fn partner(&self, pen: &mut Pen<'_>, this: u64, other: u64, ask: &mut Option<Ask>) -> f32 {
        let name = self.feed.party(other).map_or("", |p| p.name.as_str());
        let pair = self.feed.pair(this, other);
        let id = Id::unique(("witty-message-partner", self.term, this, other));
        let ink = self.colors.text;
        if let Some(asking) = pair.and_then(|p| p.asking) {
            if asking == self.term {
                pen.wrapped(id, ("asks here", name), ink, || {
                    format!(
                        "This agent asks whether to go on with {name}. Answer in this terminal."
                    )
                });
            } else {
                pen.wrapped(id, ("asks there", name), ink, || {
                    format!("{name} asks whether to go on with this agent. Answer in its terminal.")
                });
                let whole = || go_to(name);
                if pen.button(id.with("button"), ("Go to", name), whole) {
                    *ask = Some(Ask::GoTo(asking));
                }
            }
            return pen.height();
        }
        let stopped = pair.is_some_and(|p| p.stopped);
        let verb = stop_words(stopped);
        let whole = || format!("{verb} with {name}");
        let clicked = if pen.fits((verb, name), whole) {
            pen.button(id.with("button"), (verb, name), whole)
        } else {
            // The button alone never says "Stop <name>", which would read as stopping the agent.
            pen.name(id, name, ink);
            pen.short_button(id.with("button"), verb, whole)
        };
        if clicked {
            *ask = Some(turn_pair(this, other, stopped));
        }
        pen.height()
    }

    /// The line that turns this terminal's messages off, or on again. Its height.
    pub(super) fn turn(&self, pen: &mut Pen<'_>, ask: &mut Option<Ask>) -> f32 {
        let on = match self.view.state {
            MessagesStateView::Off | MessagesStateView::NeedsRestart { .. } => return 0.0,
            MessagesStateView::On | MessagesStateView::NotYet { .. } => false,
            MessagesStateView::TurnedOff => true,
        };
        let id = Id::unique(("witty-messages-turn", self.term));
        if on {
            pen.wrapped(id, "messages off", self.colors.text, || {
                "Messages are off in this terminal.".to_owned()
            });
        }
        let (words, short) = if on {
            ("Turn on messages here", "Turn on messages")
        } else {
            ("Turn off messages here", "Turn off messages")
        };
        let whole = || words.to_owned();
        let clicked = if pen.fits(words, whole) {
            pen.button(id.with("button"), words, whole)
        } else {
            pen.short_button(id.with("button"), short, whole)
        };
        if clicked {
            let term = self.term;
            *ask = Some(Ask::Send(ClientMsg::SetTerminalMessages { term, on }));
        }
        pen.height()
    }
}

/// Puts lines under each other from a point, or only measures them. Its texts are kept ([`kept_text`]) and it makes no
/// child `Ui`, so lines that do not change allocate nothing.
pub(super) struct Pen<'a> {
    ui: &'a Ui,
    /// Where the lines start, or `None` to measure only.
    min: Option<Pos2>,
    width: f32,
    font: FontId,
    /// The height of the lines so far.
    y: f32,
    /// The buttons are primary ones, in these colours.
    primary: Option<&'a ChromeColors>,
}

impl<'a> Pen<'a> {
    pub(super) fn at(ui: &'a Ui, min: Pos2, width: f32) -> Self {
        Self {
            min: Some(min),
            ..Self::measuring(ui, width)
        }
    }

    pub(super) fn measuring(ui: &'a Ui, width: f32) -> Self {
        Self {
            ui,
            min: None,
            width,
            font: TextStyle::Button.resolve(ui.style()),
            y: 0.0,
            primary: None,
        }
    }

    /// Makes the buttons primary ones.
    pub(super) fn primary(self, colors: &'a ChromeColors) -> Self {
        Self {
            primary: Some(colors),
            ..self
        }
    }

    pub(super) fn height(&self) -> f32 {
        self.y
    }

    /// Takes the next line, `size` large; its place, unless this only measures.
    fn next(&mut self, size: Vec2) -> Option<Rect> {
        if self.y > 0.0 {
            self.y += LINE_GAP;
        }
        let y = self.y;
        self.y += whole_pixels(self.ui, size.y);
        self.min
            .map(|min| Rect::from_min_size(pos2(min.x, min.y + y), size))
    }

    /// The room for a button's text.
    fn room(&self) -> f32 {
        self.width - 2.0 * self.ui.spacing().button_padding.x
    }

    /// Whether a button has room for the text `make` builds, which `key` names.
    fn fits(&self, key: impl std::hash::Hash, make: impl FnOnce() -> String) -> bool {
        kept_text::keyed(self.ui.ctx(), key, &self.font, make)
            .size()
            .x
            <= self.room()
    }

    /// How large a button is that says the text `make` builds, which `key` names, cut to the room.
    pub(super) fn button_size(&self, key: impl std::hash::Hash, make: impl Fn() -> String) -> Vec2 {
        let glyph = |c| char_width(self.ui, c, &self.font);
        let room = self.room();
        let label = kept_text::keyed_cut(self.ui.ctx(), key, &self.font, room, glyph, make);
        self.around(&label.galley)
    }

    /// The size of a button around `label`.
    fn around(&self, label: &Galley) -> Vec2 {
        let spacing = self.ui.spacing();
        let size = label.size() + 2.0 * spacing.button_padding;
        size.max(vec2(0.0, spacing.interact_size.y))
    }

    /// A text that wraps: `key` names it and `make` builds it.
    pub(super) fn wrapped(
        &mut self,
        id: Id,
        key: impl std::hash::Hash,
        ink: Color32,
        make: impl FnOnce() -> String,
    ) {
        let galley = kept_text::wrapped(self.ui.ctx(), key, &self.font, self.width, make);
        if let Some(rect) = self.next(galley.size()) {
            let line = self.ui.interact(rect, id, Sense::hover());
            line.widget_info(|| WidgetInfo::labeled(Role::Label, true, galley.text()));
            self.ui.painter().galley(rect.min, galley, ink);
        }
    }

    /// The name of the agent that the next button is about, cut to the width.
    fn name(&mut self, id: Id, name: &str, ink: Color32) {
        self.y += NAME_GAP;
        let glyph = |c| char_width(self.ui, c, &self.font);
        let label = kept_text::cut(self.ui.ctx(), name, &self.font, self.width, glyph);
        if let Some(rect) = self.next(label.galley.size()) {
            let line = self.ui.interact(rect, id, Sense::hover());
            line.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
            if label.cut {
                whole_tooltip(&line, "name", || Some(name.into()));
            }
            self.ui.painter().galley(rect.min, label.galley, ink);
        }
    }

    /// A button that says what `whole` builds, which `key` names, cut to the room; whether it was clicked.
    pub(super) fn button(
        &mut self,
        id: Id,
        key: impl std::hash::Hash,
        whole: impl Fn() -> String,
    ) -> bool {
        let glyph = |c| char_width(self.ui, c, &self.font);
        let room = self.room();
        let label = kept_text::keyed_cut(self.ui.ctx(), key, &self.font, room, glyph, &whole);
        self.put_button(id, label.galley, label.cut, whole)
    }

    /// A button that says `words`, short for what `whole` builds: its accessible name and its tooltip.
    pub(super) fn short_button(&mut self, id: Id, words: &str, whole: impl Fn() -> String) -> bool {
        let label = kept_text::text(self.ui.ctx(), words, &self.font);
        self.put_button(id, label, true, whole)
    }

    fn put_button(
        &mut self,
        id: Id,
        label: Arc<Galley>,
        shortened: bool,
        whole: impl Fn() -> String,
    ) -> bool {
        let Some(rect) = self.next(self.around(&label)) else {
            return false;
        };
        let resp = self.ui.interact(rect, id, Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, whole()));
        if shortened {
            whole_tooltip(&resp, "whole", || Some(whole().into()));
        }
        paint_button(self.ui, &resp, label, self.primary);
        resp.clicked()
    }
}

/// Paints a framed button as egui's own, or as a primary one ([`dialog_frame::primary_button`]) in its colours.
///
/// [`dialog_frame::primary_button`]: crate::app::dialog_frame::primary_button
fn paint_button(ui: &Ui, resp: &Response, label: Arc<Galley>, primary: Option<&ChromeColors>) {
    let look = ui.style().interact(resp);
    let (rect, painter) = (resp.rect.expand(look.expansion), ui.painter());
    let (fill, edge, ink) = match primary {
        None => (look.weak_bg_fill, look.bg_stroke, look.text_color()),
        Some(c) => {
            let lit = resp.hovered() || resp.has_focus();
            let edge = if lit { c.accent_text } else { c.accent };
            (c.accent, Stroke::new(EDGE_W, edge), c.accent_text)
        }
    };
    painter.rect(rect, look.corner_radius, fill, edge, StrokeKind::Inside);
    let at = resp.rect.center() - label.size() / 2.0;
    painter.galley(at, label, ink);
}
