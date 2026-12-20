//! Join live workspaces to saved folders by their explicit starting directory.
//! Cache the sorted names and filtered indices between changes, drawing only visible rows.

use std::collections::HashSet;
use std::path::Path;

use egui::{Button, RichText, ScrollArea, TextEdit, Ui};
use witty_core::{CatalogRequest, WorkspaceCatalog};
use witty_protocol::{WorkspaceId, WorkspaceSummary};

use super::Pick;
use crate::chrome::{ChromeColors, text_field};

#[derive(Debug, Hash)]
enum Target {
    Saved(String),
    Live(WorkspaceId, Option<String>),
}

impl Target {
    fn path(&self) -> Option<&str> {
        match self {
            Self::Saved(path) => Some(path),
            Self::Live(_, path) => path.as_deref(),
        }
    }
}

struct Row {
    name: String,
    target: Target,
    hidden: bool,
    search: String,
}

impl Row {
    fn new(name: &str, target: Target, saved: &WorkspaceCatalog) -> Self {
        let hidden = match &target {
            Target::Live(id, None) => saved.hidden_ids.contains(&(*id).into()),
            Target::Live(_, Some(path)) | Target::Saved(path) => saved.hidden.contains(path),
        };
        let search = format!("{name}\n{}", target.path().unwrap_or_default()).to_lowercase();
        Self {
            name: name.to_owned(),
            target,
            hidden,
            search,
        }
    }

    fn toggle(&self) -> Pick {
        use CatalogRequest as Request;
        Pick::Edit(match &self.target {
            Target::Live(id, None) if self.hidden => Request::RestoreWorkspace((*id).into()),
            Target::Live(id, None) => Request::HideWorkspace((*id).into()),
            Target::Live(_, Some(path)) | Target::Saved(path) if self.hidden => {
                Request::RestoreFolder(path.clone())
            }
            Target::Live(_, Some(path)) | Target::Saved(path) => Request::HideFolder(path.clone()),
        })
    }

    fn show(&self, ui: &mut Ui, current: Option<WorkspaceId>, pick: &mut Pick) {
        let status = match self.target {
            Target::Live(id, _) if Some(id) == current => "Current",
            Target::Live(..) => "Running",
            Target::Saved(_) => "",
        };
        // egui truncates the left label first. Reserve room for the name before
        // adding the path, even on a narrow screen.
        let width = (ui.available_width() - 155.).max(70.);
        let font = egui::TextStyle::Button.resolve(ui.style());
        let path = crate::kept_text::cut(
            ui.ctx(),
            self.target.path().unwrap_or_default(),
            &font,
            width * 0.60,
            |c| crate::tabs::char_width(ui, c, &font),
        );
        let button = Button::selectable(false, RichText::new(&self.name).strong())
            .right_text(RichText::new(path.galley.text()).weak());
        let row = ui.add_sized([width, HEIGHT], button.truncate());
        let action = if self.hidden {
            "Restore"
        } else {
            "Remove from manager"
        };
        row.context_menu(|ui| {
            if ui.button(action).clicked() {
                *pick = self.toggle();
                ui.close();
            }
        });
        if row.clicked() {
            *pick = match &self.target {
                Target::Live(id, _) => Pick::Switch(*id),
                Target::Saved(path) => Pick::Open(path.clone()),
            };
        }
        if path.cut
            && let Some(full) = self.target.path()
        {
            row.on_hover_text(full);
        }
        ui.add_sized([65., HEIGHT], egui::Label::new(status));
        if ui
            .small_button(if self.hidden { "Restore" } else { "Remove" })
            .on_hover_text(if self.hidden {
                "Show in the manager"
            } else {
                "Only hide this entry. Files and running terminals stay in place."
            })
            .clicked()
        {
            *pick = self.toggle();
        }
    }
}

const HEIGHT: f32 = 28.;

#[derive(Default)]
pub(super) struct Rows {
    all: Vec<Row>,
    visible: Vec<usize>,
    filter: String,
    hidden: bool,
}

impl Rows {
    pub(super) fn refresh(&mut self, live: &[WorkspaceSummary], saved: &WorkspaceCatalog) {
        self.all.clear();
        let mut running = HashSet::new();
        for workspace in live {
            let path = workspace.directory.as_deref();
            running.extend(path);
            self.all.push(Row::new(
                &workspace.name,
                Target::Live(workspace.id, path.map(str::to_owned)),
                saved,
            ));
        }
        for path in &saved.folders {
            if !running.contains(path.as_str()) {
                let name = Path::new(path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(path);
                self.all
                    .push(Row::new(name, Target::Saved(path.clone()), saved));
            }
        }
        self.all.sort_by(|a, b| a.search.cmp(&b.search));
        self.filter();
    }

    fn filter(&mut self) {
        let query = self.filter.trim().to_lowercase();
        self.visible.clear();
        self.visible
            .extend(self.all.iter().enumerate().filter_map(|(i, row)| {
                ((self.hidden || !row.hidden) && row.search.contains(&query)).then_some(i)
            }));
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        chrome: &ChromeColors,
        current: Option<WorkspaceId>,
        pick: &mut Pick,
    ) {
        ui.horizontal_wrapped(|ui| {
            let width = (ui.available_width() - 145.).max(120.);
            let changed = text_field(
                ui,
                chrome,
                TextEdit::singleline(&mut self.filter)
                    .hint_text("Filter by name or path")
                    .desired_width(width),
            )
            .changed();
            if ui.checkbox(&mut self.hidden, "Show hidden").changed() || changed {
                self.filter();
            }
        });
        // Reserve the same space while typing, including when the last match disappears.
        let rows = u8::try_from(self.all.len()).unwrap_or(7).clamp(3, 7);
        let height =
            (HEIGHT + ui.spacing().item_spacing.y) * f32::from(rows) - ui.spacing().item_spacing.y;
        ScrollArea::vertical()
            .id_salt("workspaces")
            .auto_shrink([false, false])
            .max_height(height)
            .show_rows(ui, HEIGHT, self.visible.len().max(1), |ui, range| {
                if self.visible.is_empty() {
                    ui.weak("No matching workspaces.");
                    return;
                }
                for &index in &self.visible[range] {
                    let row = &self.all[index];
                    ui.push_id(&row.target, |ui| {
                        ui.horizontal(|ui| row.show(ui, current, pick));
                    });
                }
            });
    }
}
