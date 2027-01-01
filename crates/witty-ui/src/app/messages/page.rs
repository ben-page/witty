//! The Overview's Messages page: every conversation between two agents, the chosen one in full beside the list, and in
//! the footer the switches that turn messages on for each kind of agent. In a window without room for both, the chosen
//! conversation takes the list's place, with a way back.
//!
//! The page covers the panes, so it does for its texts what the window does for the panes': it keeps their selection,
//! copies it, and Escape drops it before Escape closes the sheet.
//!
//! `list` holds the conversations and draws them, `naming` names them, `talk` draws the chosen one.

use std::time::{Duration, UNIX_EPOCH};

use egui::{Align, Button, Context, Event, Key, Layout, Modifiers, Rect, ScrollArea, TextEdit, Ui};
use egui::{TextStyle, UiBuilder};
use witty_config::Action;
use witty_platform::{LocalTime, local_time};
use witty_protocol::{
    ClientMsg, ConsentKindView, ConsentView, KindChangeView, KindView, MAX_AGENT_ID,
    OverviewRequest, OverviewView, WireText,
};

use self::list::Conversations;
use self::talk::{Talk, TalkFrame, card_stack, talk_ui};
use super::panel::Ask;
use crate::app::activity::{OutputCache, OutputInput, unix_ms_now};
use crate::app::{ClientApp, Dialog, dialog_frame};
use crate::chrome::{ChromeColors, text_field};
use crate::galley_cache::AtlasState;
use crate::hover::Hover as _;
use crate::kept_text;
use crate::messages::MessageFeed;
use crate::overview::frame;
use crate::overview::toolbar::{Picked, Tab};
use crate::selection::CopyTarget;
use crate::shortcuts::shortcut_pressed;

mod list;
mod naming;
mod talk;

/// The list's width beside a conversation, in points.
const LIST_W: f32 = 290.0;
/// The space between the list and the conversation, in points.
const SPLIT: f32 = 12.0;
/// The least width of a conversation beside the list, in points. With less, the page is one column.
const TALK_LEAST: f32 = 240.0;
/// The space under a text that stands above the list, in points.
const TEXT_GAP: f32 = 12.0;

/// What the Messages page keeps while it is open.
#[derive(Default)]
pub(in crate::app) struct MessagesPage {
    query: String,
    list: Conversations,
    talk: Talk,
    /// In one column, the chosen conversation is shown and not the list.
    reading: bool,
    outputs: OutputCache,
    /// The kind of agent that the user turned messages on for here: the question about it takes the page's place.
    turning_on: Option<WireText<MAX_AGENT_ID>>,
    /// The tabs take the keyboard in the first frame: the user came here with the arrows.
    on_tabs: bool,
}

/// What the page draws from.
struct Sources<'a> {
    colors: &'a ChromeColors,
    feed: &'a MessageFeed,
    view: Option<(&'a OverviewView, u64)>,
    /// Now, where the user is.
    today: Option<LocalTime>,
}

/// What the user asked for on the page.
#[derive(Default)]
struct Asked {
    ask: Option<Ask>,
    tab: Option<Picked>,
    close: bool,
}

impl ClientApp {
    /// Opens the Messages page over the Overview, which knows every agent; not while a dialog is open. `on_tabs`: the
    /// tabs have the keyboard, not the search.
    pub(in crate::app) fn open_messages(&mut self, on_tabs: bool) {
        let page = MessagesPage {
            on_tabs,
            ..MessagesPage::default()
        };
        if !self.open_dialog(Dialog::Messages(Box::new(page))) {
            return;
        }
        if self.overview.is_none() {
            self.open_overview(OverviewRequest::Show);
        }
        if let Some(ov) = &mut self.overview {
            ov.set_preview_drawn(false);
        }
        self.ctx.request_repaint();
    }

    /// Draws the page and does what the user asked for on it.
    pub(in crate::app) fn show_messages(&mut self) {
        let rects = frame::layout(
            self.ctx.content_rect(),
            self.mirror.area(),
            self.has_workspace(),
        )
        .without_show();
        let pressed = |action| shortcut_pressed(&self.ctx, &self.bindings, action);
        if pressed(Action::OpenOverview) {
            self.close_sheet();
            return;
        }
        if pressed(Action::WorkspaceManager) {
            self.sheet_to_manage(false);
            return;
        }
        let copy = pressed(Action::Copy);
        let Some(Dialog::Messages(page)) = self.dialog.as_mut() else {
            return;
        };
        let feed = self.messages.feed();
        // Before the frame, whose events may end the selection.
        let panels = self.mirror.activity_panels();
        let selected = page.outputs.selected_text(panels, feed);
        let copied = selected.filter(|_| take_copy(&self.ctx) || copy);
        let copied = copied.map(str::to_owned);
        let has_selection = selected.is_some();
        let now = Duration::from_millis(unix_ms_now());
        let sheet = frame::Sheet {
            rects: &rects,
            ime: self.settings.get().keyboard.ime,
        };
        let sources = Sources {
            colors: &self.chrome,
            feed,
            view: self.overview.as_ref().and_then(|o| o.view()),
            today: local_time(UNIX_EPOCH + now),
        };
        let asked = page.show(&self.ctx, &sources, sheet, has_selection);
        if let Some(Ask::Send(ClientMsg::SetAgentMessages { adapter, on })) = &asked.ask {
            page.turning_on = on.then(|| adapter.clone());
        }
        if let Some(text) = copied {
            self.set_clipboard(CopyTarget::Clipboard, text);
        }
        if let Some(Picked { tab, by_key }) = asked.tab {
            match tab {
                Tab::List(group) => return self.sheet_to_list(group),
                Tab::Manage => return self.sheet_to_manage(by_key),
                Tab::Messages => {}
            }
        }
        match asked.ask {
            Some(Ask::GoTo(term)) => self.sheet_to_terminal(term),
            _ if asked.close => self.close_sheet(),
            Some(ask) => self.messages_asked(ask),
            None => {}
        }
    }
}

/// The search box's id.
fn search_id() -> egui::Id {
    egui::Id::unique("witty-message-search")
}

/// Whether this frame's events ask for a copy. They no longer do then: the search box would copy its own selection.
fn take_copy(ctx: &Context) -> bool {
    ctx.input_mut(|i| {
        let before = i.events.len();
        i.events.retain(|e| !matches!(e, Event::Copy));
        i.events.len() < before
    })
}

impl MessagesPage {
    /// Whether the user called up `v` here.
    pub(in crate::app) fn waits_for(&self, v: &ConsentView) -> bool {
        matches!(v.kind, ConsentKindView::Messages { .. })
            && self.turning_on.as_ref() == Some(&v.adapter)
    }

    /// The user answered what they called up here.
    pub(in crate::app) fn stop_waiting(&mut self) {
        self.turning_on = None;
    }

    /// Draws the page. `has_selection`: a message's text is selected as the frame starts.
    fn show(
        &mut self,
        ctx: &Context,
        s: &Sources<'_>,
        sheet: frame::Sheet<'_>,
        has_selection: bool,
    ) -> Asked {
        let escape = dialog_frame::escape_pressed(ctx) && !egui::Popup::is_any_open(ctx);
        let atlas = || AtlasState::of(ctx);
        let input = OutputInput::Open {
            pressed_panes: ctx.input(|i| i.pointer.any_pressed()),
            escape: escape && has_selection,
        };
        self.outputs.begin_frame(atlas, input);
        self.list.refresh(s.feed, s.view, &self.query);

        let mut asked = Asked::default();
        let on_tabs = std::mem::take(&mut self.on_tabs);
        let talk_w = sheet.rects.toolbar.width() - LIST_W - SPLIT;
        let two_columns = sheet.rects.shows_preview() && talk_w >= TALK_LEAST;
        let mut ask = None;
        let (tab, close, turned) = frame::sheet_page(
            ctx,
            dialog_frame::modal_id(),
            (Tab::Messages, on_tabs),
            sheet,
            s.colors,
            |typed, search, _, content| {
                if typed {
                    // Before the box is drawn, which takes the text then.
                    search.memory_mut(|m| m.request_focus(search_id()));
                }
                self.search_ui(search, s, two_columns, &mut ask);
                self.content_ui(content, s, two_columns, &mut ask);
            },
            |ui| kinds_ui(ui, s),
        );
        self.outputs.end_frame(atlas);
        asked.ask = turned.or(ask);
        asked.tab = tab;
        asked.close = close || (escape && !has_selection);
        asked
    }

    /// The search box, which has the keyboard whenever nothing else on the page has it, and the keys that go to the
    /// list while it is there: Up and Down choose, Enter opens.
    fn search_ui(
        &mut self,
        ui: &mut Ui,
        s: &Sources<'_>,
        two_columns: bool,
        ask: &mut Option<Ask>,
    ) {
        let edit = TextEdit::singleline(&mut self.query)
            .id(search_id())
            .hint_text("Search messages")
            .desired_width(f32::INFINITY);
        let id = ui.make_persistent_id("witty-message-search-keys");
        let had_keyboard = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        if had_keyboard {
            // Before the box takes them.
            let key = |key| ui.input_mut(|i| i.count_and_consume_key(Modifiers::NONE, key));
            let down = key(Key::ArrowDown);
            let up = key(Key::ArrowUp);
            self.list.step(down, up);
        }
        let field = text_field(ui, s.colors, edit);
        if field.changed() {
            self.list.refresh(s.feed, s.view, &self.query);
            self.reading = false;
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.enter(s.feed, two_columns, ask);
        }
        if ui.memory(|m| m.focused().is_none()) {
            field.request_focus();
        }
        let has_focus = field.has_focus();
        ui.data_mut(|d| d.insert_temp(id, has_focus));
    }

    /// Enter: the chosen conversation, where one column shows the list, or else the terminal that asks about it.
    fn enter(&mut self, feed: &MessageFeed, two_columns: bool, ask: &mut Option<Ask>) {
        let Some(chosen) = self.list.chosen() else {
            return;
        };
        if !two_columns && !self.reading {
            self.reading = true;
        } else if let Some(term) = feed.pair(chosen.a, chosen.b).and_then(|p| p.asking) {
            *ask = Some(Ask::GoTo(term));
        }
    }

    /// The list and the chosen conversation, or one of them.
    fn content_ui(
        &mut self,
        ui: &mut Ui,
        s: &Sources<'_>,
        two_columns: bool,
        ask: &mut Option<Ask>,
    ) {
        let mut area = ui.max_rect();
        if !area.is_positive() {
            return;
        }
        if let Some(text) = self.empty_text(s.feed) {
            let font = TextStyle::Body.resolve(ui.style());
            let make = || text.to_owned();
            let galley = kept_text::wrapped(ui.ctx(), text, &font, area.width(), make);
            let height = galley.size().y;
            let line = ui.interact(area, ui.scope_id().with("empty"), egui::Sense::hover());
            line.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
            ui.painter().galley(area.min, galley, s.colors.text);
            area.min.y = (area.top() + height + TEXT_GAP).min(area.bottom());
        }
        let is_talk = self.list.chosen().is_some();
        let reading = self.reading && is_talk;
        if two_columns || !reading {
            let mut at = area;
            if two_columns {
                at.set_width(LIST_W);
            }
            let builder = part("list", at);
            let clicked = ui
                .scope_builder(builder, |ui| {
                    ui.shrink_clip_rect(at);
                    self.list.ui(ui, s, ask)
                })
                .inner;
            // In a wide window too: it stays open when the window gets narrow.
            self.reading |= clicked;
        }
        if two_columns {
            area.min.x += LIST_W + SPLIT;
        } else if !reading {
            return;
        }
        let Some(chosen) = self.list.chosen() else {
            return;
        };
        let mut f = TalkFrame {
            sources: s,
            outputs: &mut self.outputs,
            one_column: !two_columns,
        };
        let builder = part("talk", area).ui_stack_info(card_stack(s.colors));
        let back = ui
            .scope_builder(builder, |ui| {
                ui.shrink_clip_rect(area);
                talk_ui(ui, chosen, &mut self.talk, &mut f, ask)
            })
            .inner;
        if back {
            self.reading = false;
        }
    }

    /// What the page says when it lists no conversation.
    fn empty_text(&self, feed: &MessageFeed) -> Option<&'static str> {
        if !self.list.is_empty() {
            None
        } else if !feed.is_loaded() {
            Some("Loading…")
        } else if self.list.is_searching() {
            Some("No conversation matches.")
        } else if feed.kinds().iter().any(|k| k.on) {
            Some("No messages yet. Ask an agent to message another by its tab name.")
        } else {
            Some("Messages between agents are off. Turn them on below for each kind of agent.")
        }
    }
}

/// A part of the page at `rect`, whose id does not depend on the parts before it.
fn part(name: &'static str, rect: Rect) -> UiBuilder {
    UiBuilder::new()
        .max_rect(rect)
        .scope_id(egui::Id::unique(("witty-messages-page", name)))
}

/// The switches in the footer, one for each kind of agent: they show what the server says, and a click asks it for the
/// other. They scroll sideways where they don't fit.
fn kinds_ui(ui: &mut Ui, s: &Sources<'_>) -> Option<Ask> {
    let mut ask = None;
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        // The footer has room for a switch and the bar at rest, not for the room a bar gets elsewhere.
        let scroll = &mut ui.spacing_mut().scroll;
        scroll.floating_allocated_width = scroll.floating_width + 2.0;
        ScrollArea::horizontal()
            .id_salt("witty-message-kinds")
            .min_scrolled_width(0.0)
            .show(ui, |ui| {
                let selection = &mut ui.visuals_mut().selection;
                selection.bg_fill = s.colors.accent;
                selection.stroke.color = s.colors.accent_text;
                for kind in s.feed.kinds() {
                    if kind_ui(ui, kind) {
                        let (adapter, on) = (kind.adapter.clone(), !kind.on);
                        ask = Some(Ask::Send(ClientMsg::SetAgentMessages { adapter, on }));
                    }
                }
            });
    });
    ask
}

/// One kind's switch; whether it was clicked. While the kind is being changed, it says so and takes no click.
fn kind_ui(ui: &mut Ui, kind: &KindView) -> bool {
    let name = &kind.name;
    if let Some(change) = kind.change {
        let doing = match change {
            KindChangeView::TurningOn => "Turning on…",
            KindChangeView::TurningOff => "Turning off…",
        };
        ui.add_enabled(false, Button::new(format!("{name}: {doing}")));
        return false;
    }
    let (is, turn) = if kind.on {
        ("On", "off")
    } else {
        ("Off", "on")
    };
    let button = Button::new(format!("{name}: {is}")).selected(kind.on);
    let tip = |ui: &mut Ui| {
        ui.label(format!("Turn {turn} messages for {name}"));
    };
    ui.add(button).hover_ui(tip).clicked()
}
