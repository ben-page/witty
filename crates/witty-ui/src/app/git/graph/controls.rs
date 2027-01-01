//! The quick filter only touches the displayed page. The search form sends a new
//! bounded request against the same frozen tips and starts at the first match.

use super::{ChromeColors, History, Input, Intent, history};
use crate::chrome;
use crate::hover::Hover as _;
use crate::menus::opens_at_top;
use egui::{Button, Key, Label, Popup, PopupCloseBehavior, ScrollArea, TextEdit, Ui};
use witty_core::git::{
    MAX_COMMITS, MAX_PATH,
    history::{MAX_TERM, valid_day},
    label_control,
};
use witty_protocol::{WireText, review::NamedPath};

pub(super) fn draw(
    ui: &mut Ui,
    h: &mut History,
    input: Input<'_>,
    c: &ChromeColors,
) -> Option<Intent> {
    let mut action = None;
    let width = ui.available_width();
    let wide = width > 605.0;
    let layout = egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(!wide);
    ui.allocate_ui_with_layout(egui::vec2(width, 26.), layout, |ui| {
        if let Some(q) = paging(ui, input) {
            action = Some(Intent::History(q));
        }
        if let Some(q) = h.draft.show(ui, input, c) {
            action = Some(Intent::History(q));
        }
        if let Some(q) = h.refs.show(ui, input, c) {
            action = Some(Intent::History(q));
        }
        let size = egui::vec2(ui.available_size_before_wrap().x.max(66.), 26.);
        ui.allocate_ui_with_layout(
            size,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.strong("Commits");
                if wide {
                    quick(ui, h, c);
                }
            },
        );
    });
    if !wide {
        quick(ui, h, c);
    }
    if let Some(p) = input.page {
        if p.request.at.is_some() || *p.request.filter != history::Filter::default() {
            ui.horizontal(|ui| {
                if ui.small_button("Reset").clicked() {
                    action = Some(Intent::History(history::Request::first()));
                }
                let label = h
                    .description
                    .get_or_insert_with(|| description(&p.request, &input.data.references));
                ui.add(Label::new(label.as_str()).truncate())
                    .hover_text(label.as_str());
            });
        }
        if p.incomplete {
            ui.colored_label(
                c.warn_text,
                "Partial history. Narrow the search to see more.",
            );
        }
    }
    if input.graph().shallow {
        ui.colored_label(
            c.dim,
            "Shallow repository · earlier history may be missing.",
        );
    }
    if input.graph().overflow {
        ui.colored_label(c.warn_text, "Some graph edges exceed the lane limit.");
    }
    ui.add_space(3.0);
    action
}

fn paging(ui: &mut Ui, input: Input<'_>) -> Option<history::Request> {
    let offset = input.page.map_or(0, |page| page.request.offset);
    let more = input
        .page
        .map_or(input.data.more_commits, |p| p.more_commits);
    if offset == 0 && !more {
        return None;
    }
    let size = u32::try_from(MAX_COMMITS).unwrap_or_default();
    let older = ui.add_enabled(more, Button::new("Older")).clicked();
    let newer = ui.add_enabled(offset > 0, Button::new("Newer")).clicked();
    if ui.available_width() >= 310.0 {
        let end = offset.saturating_add(u32::try_from(input.commits().len()).unwrap_or_default());
        ui.label(format!("{}–{end}", offset.saturating_add(1)));
    }
    if !newer && !older {
        return None;
    }
    let mut q = input.request();
    q.offset = if newer {
        offset.saturating_sub(size)
    } else {
        offset.saturating_add(size)
    };
    Some(q)
}

fn quick(ui: &mut Ui, h: &mut History, c: &ChromeColors) {
    let edit = TextEdit::singleline(&mut h.search)
        .hint_text("Filter this page by message, author, ref or ID")
        .char_limit(MAX_TERM)
        .desired_width(ui.available_width());
    chrome::text_field(ui, c, edit);
}

fn description(q: &history::Request, refs: &[witty_protocol::GitReference]) -> String {
    let f = &q.filter;
    let mut parts = Vec::new();
    if let Some(at) = &q.at {
        let mut matching = refs.iter().filter(|r| r.oid.as_ref() == Some(at));
        let source = match (matching.next(), matching.next()) {
            (Some(reference), None) => reference.name.as_str(),
            _ => at.get(..10).unwrap_or(at),
        };
        parts.push(format!("From {source}"));
    }
    for (field, value) in [
        ("Author", f.author.as_str()),
        ("Message", &f.message),
        ("Since", &f.since),
        ("Through", &f.until),
        ("ID", &f.object),
        ("Path", &f.literal),
    ] {
        if !value.is_empty() {
            parts.push(format!("{field} {value}"));
        }
    }
    if let Some(path) = &f.path {
        parts.push(format!("Path {}", path.label));
    }
    if f.follow {
        parts.push("Following renames".to_owned());
    }
    parts.join("   ·   ")
}

#[derive(Default, Clone)]
pub(super) struct Draft {
    author: String,
    message: String,
    since: String,
    until: String,
    object: String,
    literal: String,
    selected: Option<NamedPath>,
    follow: bool,
}

impl From<&history::Filter> for Draft {
    fn from(f: &history::Filter) -> Self {
        Self {
            author: f.author.to_string(),
            message: f.message.to_string(),
            since: f.since.to_string(),
            until: f.until.to_string(),
            object: f.object.to_string(),
            literal: f.literal.to_string(),
            selected: f.path.clone(),
            follow: f.follow,
        }
    }
}

impl Draft {
    fn show(
        &mut self,
        ui: &mut Ui,
        input: Input<'_>,
        c: &ChromeColors,
    ) -> Option<history::Request> {
        let button = ui.button("Search history");
        if button.clicked() {
            *self = input
                .page
                .map_or_default(|p| Self::from(p.request.filter.as_ref()));
        }
        let mut action = None;
        Popup::from_toggle_button_response(&button)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                let area = ui.ctx().content_rect();
                ui.set_width((area.width() - 34.0).clamp(150.0, 335.0));
                let height = (area.height() - 110.0).max(120.0);
                // Else its room is its size last frame, and what is in it cannot grow.
                ui.set_max_height(height);
                let form = ScrollArea::vertical().max_height(height);
                opens_at_top(ui, form).show(ui, |ui| {
                    ui.strong("Search history");
                    ui.weak("Literal text · commit dates in UTC");
                    let enter = self.fields(ui, c);
                    let valid = self.validate();
                    if let Err(message) = valid {
                        ui.colored_label(c.error_text, message);
                    }
                    ui.horizontal_wrapped(|ui| {
                        let submit = ui
                            .add_enabled(valid.is_ok(), Button::new("Search"))
                            .clicked();
                        if (submit || enter)
                            && valid.is_ok()
                            && let Some(filter) = self.filter()
                        {
                            let mut q = input.request();
                            *q.filter = filter;
                            q.offset = 0;
                            action = Some(q);
                            ui.close();
                        }
                        if ui.button("Clear").clicked() {
                            *self = Self::default();
                        }
                        if ui.button("Cancel").clicked() {
                            ui.close();
                        }
                    });
                });
            });
        action
    }

    fn fields(&mut self, ui: &mut Ui, c: &ChromeColors) -> bool {
        let mut enter = false;
        let mut field = |ui: &mut Ui, value: &mut String, hint: &str| {
            let edit = TextEdit::singleline(value)
                .hint_text(hint)
                .desired_width(ui.available_width())
                .char_limit(MAX_PATH + 1);
            let response = chrome::text_field(ui, c, edit);
            enter |= response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        };
        field(ui, &mut self.message, "Message contains");
        field(ui, &mut self.author, "Author name or email");
        field(ui, &mut self.object, "Commit ID or prefix");
        field(ui, &mut self.since, "From YYYY-MM-DD");
        field(ui, &mut self.until, "Through YYYY-MM-DD");
        if let Some(path) = &self.selected {
            let remove = ui
                .horizontal(|ui| {
                    let remove = ui.small_button("Remove path").clicked();
                    ui.add(Label::new(path.label.as_str()).truncate())
                        .hover_text(path.label.as_str());
                    remove
                })
                .inner;
            if remove {
                self.selected = None;
            }
        } else {
            field(ui, &mut self.literal, "File or folder from repository root");
        }
        let has_path = self.selected.is_some() || !self.literal.is_empty();
        if !has_path {
            self.follow = false;
        }
        ui.add_enabled_ui(has_path, |ui| {
            ui.checkbox(&mut self.follow, "Follow file renames");
        });
        enter
    }

    fn validate(&self) -> Result<(), &'static str> {
        if [&self.since, &self.until]
            .iter()
            .any(|s| !s.is_empty() && !valid_day(s))
        {
            return Err("Use dates from 1970 in YYYY-MM-DD format.");
        }
        if !self.until.is_empty() && self.since > self.until {
            return Err("The end date precedes the start date.");
        }
        if self.object.len() > 64 || !self.object.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Enter up to 64 hexadecimal characters.");
        }
        if self.author.len() > MAX_TERM || self.message.len() > MAX_TERM {
            return Err("Author and message each allow 512 bytes.");
        }
        if [&self.author, &self.message, &self.literal]
            .iter()
            .any(|s| s.chars().any(label_control))
        {
            return Err("Remove control characters from the search.");
        }
        if !self.literal.is_empty()
            && (self.literal.len() > MAX_PATH
                || self
                    .literal
                    .split('/')
                    .any(|s| matches!(s, "" | "." | ".." | ".git")))
        {
            return Err("Enter a repository-relative path, up to 4096 bytes.");
        }
        Ok(())
    }

    fn filter(&self) -> Option<history::Filter> {
        Some(history::Filter {
            author: WireText::try_new(&self.author).ok()?,
            message: WireText::try_new(&self.message).ok()?,
            since: WireText::try_new(&self.since).ok()?,
            until: WireText::try_new(&self.until).ok()?,
            object: WireText::try_new(&self.object).ok()?,
            literal: WireText::try_new(&self.literal).ok()?,
            path: self.selected.clone(),
            follow: self.follow,
        })
    }
}
