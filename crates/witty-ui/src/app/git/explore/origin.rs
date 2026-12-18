//! Parent navigation and actions for the selected line's introducing revision.

use super::{ChromeColors, Intent};
use egui::{Button, Ui};
use witty_protocol::review::explore::{Anchor, Content, Origin, Request};

pub(super) fn mapping(ui: &mut Ui, anchor: Anchor, c: &ChromeColors) {
    match anchor {
        Anchor::Requested => {}
        Anchor::Matched => {
            ui.colored_label(c.link_text, "Matched parent line");
        }
        Anchor::Nearest => {
            ui.colored_label(c.warn_text, "Nearest parent line")
                .on_hover_text("An insertion or replacement has no exact match in the parent.");
        }
        Anchor::Limited => {
            ui.colored_label(c.warn_text, "Approximate parent line")
                .on_hover_text("The file or comparison exceeded the preview limit.");
        }
    }
}

pub(super) fn provenance(ui: &mut Ui, file: &Content, origin: &Origin) -> Option<Intent> {
    let mut action = None;
    if ui
        .button("Commit")
        .on_hover_text(origin.at.as_str())
        .clicked()
    {
        action = Some(Intent::Inspect(origin.at.clone()));
    }
    if let Some(previous) = &origin.previous {
        if ui
            .button("Parent")
            .on_hover_ui(|ui| {
                ui.monospace(previous.at.as_str());
                ui.label(previous.path.label.as_str());
                ui.label(format!(
                    "Follow line {}. Replacements use the nearest parent position.",
                    origin.line
                ));
            })
            .clicked()
        {
            action = Some(Intent::Explore(Request::Parent {
                at: previous.at.clone(),
                path: previous.path.key,
                source: origin.at.clone(),
                source_path: origin.path.key,
                line: origin.line,
                expanded: file.expanded,
            }));
        }
    } else {
        ui.add_enabled(false, Button::new("Parent"))
            .on_disabled_hover_text("New file or history boundary");
    }
    ui.menu_button("Origin", |ui| {
        describe(ui, origin);
        ui.separator();
        if ui.button("View original line").clicked() {
            action = Some(Intent::Explore(Request::Content {
                at: origin.at.clone(),
                path: origin.path.key,
                line: origin.line,
                blame: false,
                expanded: file.expanded,
            }));
            ui.close();
        }
        if ui.button("History at origin").clicked() {
            action = Some(Intent::Trace {
                at: origin.at.clone(),
                path: origin.path.clone(),
                follow: true,
            });
            ui.close();
        }
        if ui.button("Copy commit ID").clicked() {
            ui.ctx().copy_text(origin.at.to_string());
            ui.close();
        }
    });
    action
}

pub(super) fn describe(ui: &mut Ui, origin: &Origin) {
    ui.set_max_width(400.0);
    ui.strong(origin.summary.as_str());
    ui.label(origin.author.as_str());
    ui.monospace(origin.at.as_str());
    ui.label(format!("{}  ·  line {}", origin.path.label, origin.line));
}
