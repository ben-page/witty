//! A single commit can appear in several reflog rows. Keep the row for highlighting
//! and submit the immutable object ID of the selected entry, never its selector.
use super::super::row;
use super::{Context, Details, Intent, Request, State, short, write::Footer};
use crate::hover::Hover as _;
use crate::{chrome, line_text};
use egui::{FontId, Sense, TextEdit, Ui, vec2};
use witty_protocol::write::{manage::Name, recovery::Entry};

impl State {
    pub(super) fn log(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        footer: &mut Footer<'_>,
    ) -> Option<Intent> {
        let pull = self.sources(ui);
        if pull.is_some() {
            return pull;
        }
        let Details::Log(entries) = self.answer.as_ref()? else {
            return None;
        };
        let filter = chrome::text_field(
            ui,
            cx.c,
            TextEdit::singleline(&mut self.filter)
                .margin(egui::Margin::symmetric(9, 7))
                .desired_width(f32::INFINITY)
                .hint_text("Filter by subject, ref or commit ID"),
        );
        let needle = self.filter.trim().to_lowercase();
        let rows: Vec<_> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                needle.is_empty()
                    || e.oid.contains(&needle)
                    || e.label.to_lowercase().contains(&needle)
            })
            .collect();
        if !rows.iter().any(|(i, _)| Some(*i) == self.log_row) {
            self.log_row = None;
        }
        let height = (ui.ctx().content_rect().height() * 0.38)
            .clamp(96., 330.)
            .min((f32::from(u16::try_from(entries.len()).unwrap_or(u16::MAX)) * 48.).max(96.));
        crate::app::dialog_frame::inset(ui).show(ui, |ui| {
            ui.set_min_size(vec2(ui.available_width(), height));
            ui.spacing_mut().item_spacing.y = 2.;
            if rows.is_empty() {
                ui.weak(if entries.is_empty() {
                    "No commits found."
                } else {
                    "No matching entries."
                });
            }
            let mut list = egui::ScrollArea::vertical()
                .id_salt(("entries", self.lost))
                .max_height(height);
            if filter.changed() {
                list = list.vertical_scroll_offset(0.);
            }
            list.show_rows(ui, 46., rows.len(), |ui, visible| {
                for &(index, entry) in &rows[visible] {
                    if entry_row(ui, cx, entry, self.log_row == Some(index)) {
                        self.log_row = Some(index);
                    }
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!("{} of {} entries", rows.len(), entries.len()));
            ui.weak("Up to 512 per lookup");
        });
        let target = self.log_row.and_then(|i| entries.get(i));
        ui.horizontal_wrapped(|ui| {
            ui.label("New branch name");
            if let Some(e) = target {
                ui.monospace(short(&e.oid)).hover_text(e.oid.as_str());
            }
        });
        ui.add_enabled_ui(target.is_some(), |ui| {
            let hint = if target.is_some() {
                "Branch name"
            } else {
                "Select a commit first"
            };
            chrome::text_field(
                ui,
                cx.c,
                TextEdit::singleline(&mut self.name)
                    .margin(egui::Margin::symmetric(9, 7))
                    .desired_width(f32::INFINITY)
                    .hint_text(hint),
            );
        });
        let name = Name::try_new(&self.name)
            .ok()
            .filter(|n| witty_core::git::manage::valid_name(n));
        footer.review(
            "Review recovery",
            target.zip(name).map(|(e, name)| {
                Intent::Recovery(Request::Recover {
                    at: e.oid.clone(),
                    name,
                })
            }),
        );
        None
    }
}

fn entry_row(ui: &mut Ui, cx: &Context<'_>, entry: &Entry, selected: bool) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 46.), Sense::click());
    r.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            selected,
            entry.label.as_str(),
        )
    });
    row::background(ui, &r, selected, cx.c);
    let (source, subject) = entry.label.split_once("   ").unwrap_or(("", &entry.label));
    let x = rect.left() + 9.;
    let right = rect.right() - 6.;
    let y = rect.center().y;
    line_text::paint(
        ui.painter(),
        short(&entry.oid),
        x,
        x + 85.,
        y - 9.,
        (&FontId::monospace(12.), cx.c.link_text),
    );
    let font = FontId::proportional(13.);
    line_text::paint(
        ui.painter(),
        subject,
        x + 89.,
        right,
        y - 9.,
        (&font, cx.c.strong),
    );
    line_text::paint(
        ui.painter(),
        source,
        if rect.width() < 460. { x } else { x + 89. },
        right,
        y + 10.,
        (&font, cx.c.dim),
    );
    r.hover_ui(|ui| {
        ui.monospace(entry.oid.as_str());
        ui.label(entry.label.as_str());
    })
    .clicked()
}
impl State {
    fn sources(&mut self, ui: &mut Ui) -> Option<Intent> {
        ui.horizontal_wrapped(|ui| {
            for (lost, title, request) in [
                (false, "Reflog and saved tips", Request::Log),
                (true, "Find lost commits", Request::Lost),
            ] {
                if ui
                    .add(egui::Button::new(title).selected(self.lost == lost))
                    .clicked()
                {
                    self.lost = lost;
                    self.answer = None;
                    self.log_row = None;
                    return Some(Intent::Recovery(request));
                }
            }
            None
        })
        .inner
    }
}
