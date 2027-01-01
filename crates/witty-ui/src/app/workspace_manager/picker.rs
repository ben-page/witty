//! The two manager forms browse a single level at a time in the space the table occupied.

use egui::{Label, ScrollArea, Ui};
use std::path::Path;
use std::sync::Arc;
use witty_preview::FileReader;

use super::{Add, ChromeColors, FolderPicker, view};
use crate::hover::Hover as _;

impl Add {
    pub(super) fn submit(self) -> &'static str {
        match self {
            Self::Folder => "Add",
            Self::Root => "Add and scan",
        }
    }

    pub(super) fn show(
        self,
        ui: &mut Ui,
        c: &ChromeColors,
        picker: &mut FolderPicker,
        files: &Arc<dyn FileReader>,
        home: Option<&str>,
    ) -> bool {
        let (title, hint) = match self {
            Self::Folder => (
                "Add workspace",
                "Save a folder with or without Git. You can open it from any window.",
            ),
            Self::Root => (
                "Add scan root",
                "Search this folder and its subfolders for Git workspaces once. Rescan from the manager whenever you choose.",
            ),
        };
        ui.horizontal(|ui| view::title(ui, c, title, matches!(self, Self::Root)));
        ui.label(hint);
        ui.add_space(8.);
        let field = picker.path_field(ui, c, files, home, "Type a path or choose a folder below");
        ui.add_space(10.);
        if let Some((path, children)) = picker.listing() {
            let mut next = None;
            egui::Frame::new()
                .fill(c.hint_lit)
                .corner_radius(8.)
                .inner_margin(7.)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if let Some(home) = home
                            && ui.button("Home").clicked()
                        {
                            next = Some(Path::new(home).to_owned());
                        }
                        if ui
                            .add_enabled(path.parent().is_some(), egui::Button::new("↑ Up"))
                            .clicked()
                        {
                            next = path.parent().map(Path::to_owned);
                        }
                        let path_text = path.to_string_lossy();
                        let location = crate::home_path::shorten(&path_text, home);
                        ui.add(
                            Label::new(egui::RichText::new(location.as_ref()).color(c.strong))
                                .truncate(),
                        )
                        .hover_text(location.as_ref());
                    });
                });
            view::well(ui, c, |ui| {
                ScrollArea::vertical()
                    .id_salt(path)
                    .auto_shrink(false)
                    .min_scrolled_height(0.)
                    .show_rows(ui, view::HEIGHT, children.len().max(1), |ui, range| {
                        if children.is_empty() {
                            ui.weak("No subfolders here.");
                            return;
                        }
                        for name in &children[range] {
                            if view::folder(ui, c, name, false).clicked() {
                                next = Some(path.join(name));
                            }
                        }
                    });
            });
            if let Some(next) = next {
                picker.list(ui.ctx(), files, &next, false, home);
            }
        }
        field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
    }
}
