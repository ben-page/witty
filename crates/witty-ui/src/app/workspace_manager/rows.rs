//! Join live workspaces to saved folders by starting directory or adopted repository.
//! Cache the sorted names and filtered indices between changes, drawing only visible rows.

use std::collections::HashSet;
use std::path::Path;

use egui::{Id, Key, ScrollArea, TextEdit, Ui};
use witty_core::{CatalogRequest, WorkspaceCatalog};
use witty_protocol::{WorkspaceId, WorkspaceSummary};

use super::Pick;
use super::view::{self, HEIGHT, Status};
use crate::chrome::{ChromeColors, text_field};
use crate::hover::Hover as _;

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
    shown: String,
    hidden: bool,
    search: String,
}

impl Row {
    fn new(name: &str, target: Target, saved: &WorkspaceCatalog, home: Option<&str>) -> Self {
        let hidden = match &target {
            Target::Live(id, None) => saved.hidden_ids.contains(&(*id).into()),
            Target::Live(_, Some(path)) | Target::Saved(path) => saved.hidden.contains(path),
        };
        let path = target.path().unwrap_or_default();
        let shown = crate::home_path::shorten(path, home).into_owned();
        let search = format!("{name}\n{path}\n{shown}").to_lowercase();
        Self {
            name: name.to_owned(),
            target,
            shown,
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

    fn open(&self) -> Pick {
        match &self.target {
            Target::Live(id, _) => Pick::Switch(*id),
            Target::Saved(path) => Pick::Open(path.clone()),
        }
    }

    fn show(
        &self,
        ui: &mut Ui,
        c: &ChromeColors,
        current: Option<WorkspaceId>,
        selected: bool,
        pick: &mut Pick,
    ) {
        let status = match self.target {
            _ if self.hidden => Status::Hidden,
            Target::Live(id, _) if Some(id) == current => Status::Current,
            Target::Live(..) => Status::Running,
            Target::Saved(_) => Status::Saved,
        };
        let row = view::item(ui, c, &self.name, selected, true);
        status.draw(ui, c, &row, &self.name, &self.shown, selected);
        if row.clicked() {
            *pick = self.open();
        }
        let mut menu = |ui: &mut Ui| {
            if ui.button("Open").clicked() {
                *pick = self.open();
                ui.close();
            }
            let action = if self.hidden {
                "Restore"
            } else {
                "Remove from manager"
            };
            if ui
                .button(action)
                .hover_text(if self.hidden {
                    "Show in the manager"
                } else {
                    "Hide this entry. Files and running terminals stay in place."
                })
                .clicked()
            {
                *pick = self.toggle();
                ui.close();
            }
        };
        row.context_menu(&mut menu);
        view::actions(ui, "Workspace actions", None, menu);
    }
}

#[derive(Default)]
pub(super) struct Rows {
    all: Vec<Row>,
    visible: Vec<usize>,
    filter: String,
    hidden: bool,
    focused: bool,
    cursor: usize,
    offset: f32,
    reveal: bool,
}

/// A chosen folder distinguishes linked worktrees. For an automatically
/// adopted repository, use its folder only when it is in the manager.
pub(super) fn live_folder<'a>(
    workspace: &'a WorkspaceSummary,
    saved: &'a WorkspaceCatalog,
) -> Option<&'a str> {
    workspace.directory.as_deref().or_else(|| {
        let folder = crate::context::repo_folder(workspace.repo.as_deref()?);
        saved.folders.get(folder.as_ref()).map(String::as_str)
    })
}

impl Rows {
    pub(super) fn refresh(
        &mut self,
        live: &[WorkspaceSummary],
        saved: &WorkspaceCatalog,
        home: Option<&str>,
    ) {
        self.all.clear();
        let mut running = HashSet::new();
        for workspace in live {
            let path = live_folder(workspace, saved);
            running.extend(path);
            self.all.push(Row::new(
                &workspace.name,
                Target::Live(workspace.id, path.map(str::to_owned)),
                saved,
                home,
            ));
        }
        for path in &saved.folders {
            if !running.contains(path.as_str()) {
                let name = Path::new(path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(path);
                self.all
                    .push(Row::new(name, Target::Saved(path.clone()), saved, home));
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
        self.cursor = self.cursor.min(self.visible.len().saturating_sub(1));
    }

    /// Whether the filter leaves the keyboard where it is when the page opens.
    pub(super) fn wait_for_focus(&mut self, waits: bool) {
        self.focused = waits;
    }

    pub(super) fn refocus(&mut self) {
        self.focused = false;
    }

    /// Draws the filter in `ui` and what belongs beside it in `show`. `typed`: text was typed on the tabs, which goes
    /// to the filter.
    pub(super) fn search(
        &mut self,
        ui: &mut Ui,
        show: &mut Ui,
        typed: bool,
        chrome: &ChromeColors,
        pick: &mut Pick,
    ) {
        let id = Id::unique("witty-manager-filter");
        if typed {
            // As soon as it is enabled.
            self.focused = false;
            if ui.is_enabled() {
                // Before the field is drawn, which takes the text then.
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        let field = text_field(
            ui,
            chrome,
            TextEdit::singleline(&mut self.filter)
                .id(id)
                .hint_text("Filter by name or path")
                .desired_width(f32::INFINITY),
        );
        if !self.focused && ui.is_enabled() {
            field.request_focus();
            self.focused = true;
        }
        if show.checkbox(&mut self.hidden, "Show hidden").changed() || field.changed() {
            self.filter();
            self.cursor = 0;
            self.offset = 0.;
        }
        if self.visible.is_empty() || !ui.is_enabled() || egui::Popup::is_any_open(ui.ctx()) {
            return;
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            *pick = self.all[self.visible[self.cursor]].open();
            field.request_focus();
        }
        if !field.has_focus() {
            return;
        }
        let key = |key| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
        if key(Key::ArrowDown) {
            self.cursor = (self.cursor + 1).min(self.visible.len() - 1);
        } else if key(Key::ArrowUp) {
            self.cursor = self.cursor.saturating_sub(1);
        } else {
            return;
        }
        self.reveal = true;
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        chrome: &ChromeColors,
        current: Option<WorkspaceId>,
        pick: &mut Pick,
    ) {
        let moved = std::mem::take(&mut self.reveal);
        view::well(ui, chrome, |ui| {
            if ui.available_height() >= 125. {
                view::header(ui, chrome);
                ui.add_space(3.);
            }
            if moved {
                // A virtual list does not build the target row until it scrolls into view.
                #[allow(clippy::cast_precision_loss)] // Visible row coordinates use egui points.
                let top = self.cursor as f32 * HEIGHT;
                self.offset = self
                    .offset
                    .min(top)
                    .max(top + HEIGHT - ui.available_height());
            }
            let out = ScrollArea::vertical()
                .id_salt("workspaces")
                .auto_shrink(false)
                .min_scrolled_height(0.)
                .vertical_scroll_offset(self.offset)
                .show_rows(ui, HEIGHT, self.visible.len().max(1), |ui, range| {
                    if self.visible.is_empty() {
                        ui.add_space(6.);
                        ui.weak(if self.all.is_empty() {
                            "Add a workspace or scan a folder to get started."
                        } else {
                            "No matching workspaces."
                        });
                        return;
                    }
                    for pos in range {
                        let row = &self.all[self.visible[pos]];
                        ui.push_id(&row.target, |ui| {
                            ui.horizontal(|ui| {
                                row.show(ui, chrome, current, pos == self.cursor, pick);
                            });
                        });
                    }
                });
            self.offset = out.state.clamped_offset().y;
        });
    }
}
