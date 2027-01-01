//! The global workspace manager. `rows` joins the saved folders to the server's current
//! workspace list. Only an explicit add or rescan asks the background worker to walk a tree.
//! `view` draws shared list controls and `picker` lays out the two add forms.

mod picker;
mod rows;
#[cfg(test)]
mod tests;
mod view;

use crossbeam_channel::{Receiver, TryRecvError, bounded};
use egui::{Align, Context, Layout, ScrollArea, Ui, vec2};
use std::sync::Arc;
use witty_config::Action;
use witty_core::{CatalogPort, CatalogRequest, WorkspaceCatalog};
use witty_preview::FileReader;
use witty_protocol::{WirePath, WorkspaceId, WorkspaceSummary};

use super::dialog_frame;
use super::name_dialog::FolderPicker;
use super::{ClientApp, Dialog};
use crate::chrome::ChromeColors;
use crate::command::Command;
use crate::hover::Hover as _;
use crate::overview::toolbar::{Picked, Tab};
use crate::overview::{GroupBy, frame};
use crate::shortcuts::shortcut_pressed;

#[derive(Clone, Copy)]
enum Add {
    Folder,
    Root,
}

enum Pick {
    Stay,
    Close,
    List(GroupBy),
    /// The Messages page, with the keyboard on its tab or not.
    Messages(bool),
    Add(Add),
    Edit(CatalogRequest),
    Open(String),
    Create(WirePath),
    Switch(WorkspaceId),
}

#[derive(Default)]
pub(super) struct Manager {
    snapshot: WorkspaceCatalog,
    rows: rows::Rows,
    adding: Option<Add>,
    picker: FolderPicker,
    pending: Option<Receiver<Result<WorkspaceCatalog, String>>>,
    message: Option<String>,
    /// The first frame gives the tabs the keyboard.
    on_tabs: bool,
}

impl Manager {
    pub(super) fn refresh(&mut self, live: &[WorkspaceSummary], home: Option<&str>) {
        self.rows.refresh(live, &self.snapshot, home);
    }

    fn busy(&self) -> bool {
        self.pending.is_some() || self.picker.busy()
    }

    fn request(&mut self, ctx: &Context, port: &CatalogPort, request: CatalogRequest) {
        let (tx, rx) = bounded(1);
        let port = Arc::clone(port);
        let wake = ctx.clone();
        self.message = None;
        let started = std::thread::Builder::new()
            .name("witty-workspaces".into())
            .spawn(move || {
                let _ = tx.send(port(request).map_err(|error| error.to_string()));
                wake.request_repaint();
            });
        ctx.request_repaint();
        match started {
            Ok(_) => self.pending = Some(rx),
            Err(error) => self.message = Some(error.to_string()),
        }
    }

    fn poll(&mut self, live: &[WorkspaceSummary], home: Option<&str>) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.message = Some("Workspace manager stopped.".into());
            }
            Ok(Err(error)) => self.message = Some(error),
            Ok(Ok(mut snapshot)) => {
                self.message = snapshot.warning.take();
                self.snapshot = snapshot;
                if self.adding.take().is_some() {
                    self.rows.refocus();
                }
                self.picker = FolderPicker::default();
                self.refresh(live, home);
            }
        }
        self.pending = None;
    }

    fn show(
        &mut self,
        ctx: &Context,
        chrome: &ChromeColors,
        files: &Arc<dyn FileReader>,
        home: Option<&str>,
        current: Option<WorkspaceId>,
        sheet: frame::Sheet<'_>,
    ) -> Pick {
        let escape = dialog_frame::escape_pressed(ctx) && !egui::Popup::is_any_open(ctx);
        let mut pick = match self.picker.poll() {
            Some(path) if !escape => match self.adding {
                Some(Add::Folder) => Pick::Edit(CatalogRequest::AddFolder(path.into_string())),
                Some(Add::Root) => Pick::Edit(CatalogRequest::AddRoot(path.into_string())),
                None => Pick::Create(path),
            },
            _ => Pick::Stay,
        };
        let busy = self.busy() || !matches!(pick, Pick::Stay);
        let adding = self.adding;
        let problem = self
            .picker
            .problem()
            .or(self.message.as_deref())
            .map(str::to_owned);
        let mut enter = false;
        let empty = self.picker.empty();
        let body = |typed: bool, filter: &mut Ui, show: &mut Ui, ui: &mut Ui| {
            if adding.is_none() {
                if busy {
                    filter.disable();
                    show.disable();
                }
                self.rows.search(filter, show, typed, chrome, &mut pick);
            }
            ui.add_enabled_ui(!busy, |ui| {
                let height = ui.available_height();
                ScrollArea::vertical()
                    .id_salt("manager-body")
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.set_max_height(height.max(232.));
                        if let Some(kind) = adding {
                            enter = kind.show(ui, chrome, &mut self.picker, files, home);
                        } else {
                            list(
                                ui,
                                chrome,
                                &mut self.rows,
                                &self.snapshot.roots,
                                home,
                                current,
                                &mut pick,
                            );
                        }
                    });
            });
        };
        let on_tabs = std::mem::take(&mut self.on_tabs);
        let (tab, close, (back, submit)) = frame::sheet_page(
            ctx,
            dialog_frame::modal_id(),
            (Tab::Manage, on_tabs),
            sheet,
            chrome,
            body,
            |ui| {
                let submit = adding.is_some_and(|kind| {
                    ui.add_enabled_ui(!busy && !empty, |ui| {
                        dialog_frame::primary_button(ui, kind.submit(), chrome).clicked()
                    })
                    .inner
                });
                let back = adding.is_some() && ui.button("Back").clicked();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    footer(ui, chrome, adding, busy, problem.as_deref());
                });
                (back, submit)
            },
        );
        if let Some(Picked { tab, by_key }) = tab {
            match tab {
                Tab::List(group) => return Pick::List(group),
                Tab::Messages => return Pick::Messages(by_key),
                Tab::Manage => {}
            }
        }
        if close {
            return Pick::Close;
        }
        if back || escape {
            if adding.is_some() {
                self.adding = None;
                self.picker = FolderPicker::default();
                self.message = None;
                self.rows.refocus();
                return Pick::Stay;
            }
            return Pick::Close;
        }
        if (enter || submit) && !busy && !self.picker.busy() {
            self.picker.check(ctx, files, None, home);
        }
        pick
    }
}

fn footer(ui: &mut Ui, c: &ChromeColors, adding: Option<Add>, busy: bool, problem: Option<&str>) {
    if busy {
        ui.spinner();
        if ui.available_width() > 380. {
            ui.label("Updating…");
        }
    } else if let Some(problem) = problem {
        let space = (ui.available_width() - 200.).max(0.);
        ui.add_sized(
            [space, ui.spacing().interact_size.y],
            egui::Label::new(egui::RichText::new(problem).color(c.error_text)).truncate(),
        )
        .hover_text(problem);
    } else if ui.available_width() > 540. {
        ui.weak(if adding.is_some() {
            "Browse… lists the folders at the entered path."
        } else {
            "↑ ↓  Navigate     Enter  Open     Right-click for actions"
        });
    }
}

fn list(
    ui: &mut Ui,
    c: &ChromeColors,
    rows: &mut rows::Rows,
    roots: &[String],
    home: Option<&str>,
    current: Option<WorkspaceId>,
    pick: &mut Pick,
) {
    ui.horizontal_wrapped(|ui| {
        view::title(ui, c, "Workspace Manager", false);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if dialog_frame::primary_button(ui, "Add workspace…", c).clicked() {
                *pick = Pick::Add(Add::Folder);
            }
        });
    });
    ui.add_space(8.);
    let space = ui.available_height();
    let reserve = if space >= 410. { 120. } else { 96. };
    ui.allocate_ui(
        vec2(ui.available_width(), (space - reserve).max(96.)),
        |ui| {
            rows.show(ui, c, current, pick);
        },
    );
    ui.add_space(10.);
    ui.horizontal_wrapped(|ui| {
        view::title(ui, c, "Scan roots", true);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("Add scan root…").clicked() {
                *pick = Pick::Add(Add::Root);
            }
            if !roots.is_empty() && ui.button("Rescan all").clicked() {
                *pick = Pick::Edit(CatalogRequest::Rescan(None));
            }
        });
    });
    view::well(ui, c, |ui| {
        ScrollArea::vertical()
            .id_salt("roots")
            .auto_shrink(false)
            .min_scrolled_height(0.)
            .show_rows(ui, view::HEIGHT, roots.len().max(1), |ui, range| {
                if roots.is_empty() {
                    ui.weak("Add a scan root to find Git workspaces in its subfolders.");
                    return;
                }
                for path in &roots[range] {
                    ui.push_id(path, |ui| ui.horizontal(|ui| root(ui, c, path, home, pick)));
                }
            });
    });
}

fn root(ui: &mut Ui, c: &ChromeColors, path: &str, home: Option<&str>, pick: &mut Pick) {
    let mut menu = |ui: &mut Ui| {
        if ui.button("Rescan directory").clicked() {
            *pick = Pick::Edit(CatalogRequest::Rescan(Some(path.to_owned())));
            ui.close();
        }
        if ui
            .button("Remove scan root")
            .hover_text("Forget this scan. Direct entries and other roots stay.")
            .clicked()
        {
            *pick = Pick::Edit(CatalogRequest::RemoveRoot(path.to_owned()));
            ui.close();
        }
    };
    let row = view::folder(ui, c, &crate::home_path::shorten(path, home), true);
    row.context_menu(&mut menu);
    view::actions(ui, "Scan root actions", Some(row), menu);
}

impl ClientApp {
    /// Opens Manage; not while a dialog is open. `on_tabs`: the tabs have the keyboard, not the filter.
    pub(super) fn open_workspace_manager(&mut self, on_tabs: bool) {
        if self.dialog.is_open() {
            return;
        }
        let mut manager = Manager {
            on_tabs,
            ..Manager::default()
        };
        manager.rows.wait_for_focus(on_tabs);
        manager.refresh(&self.workspaces.list, self.profiles.home.as_deref());
        manager.request(&self.ctx, &self.catalog, CatalogRequest::Load);
        if self.open_dialog(Dialog::WorkspaceManager(Box::new(manager))) {
            if let Some(ov) = &mut self.overview {
                ov.set_preview_drawn(false);
            }
            self.ctx.request_repaint();
        }
    }

    pub(super) fn show_workspace_manager(&mut self) {
        let rects = frame::layout(
            self.ctx.content_rect(),
            self.mirror.area(),
            self.has_workspace(),
        );
        let Some(Dialog::WorkspaceManager(manager)) = self.dialog.as_mut() else {
            return;
        };
        let pressed = |action| shortcut_pressed(&self.ctx, &self.bindings, action);
        if manager.adding.is_none() && pressed(Action::OpenOverview) {
            self.close_sheet();
            return;
        }
        if manager.adding.is_none() && pressed(Action::AgentMessages) {
            self.sheet_to_messages(false);
            return;
        }
        let home = self.profiles.home.as_deref();
        manager.poll(&self.workspaces.list, home);
        let current = self.mirror.workspace().map(|w| w.id);
        let sheet = frame::Sheet {
            rects: &rects,
            ime: self.settings.get().keyboard.ime,
        };
        match manager.show(&self.ctx, &self.chrome, &self.files, home, current, sheet) {
            Pick::Stay => {}
            Pick::Close => self.close_sheet(),
            Pick::List(group) => self.sheet_to_list(group),
            Pick::Messages(on_tabs) => self.sheet_to_messages(on_tabs),
            Pick::Add(kind) => {
                manager.adding = Some(kind);
                manager.picker = FolderPicker::default();
                manager.picker.list(
                    &self.ctx,
                    &self.files,
                    std::path::Path::new(home.unwrap_or("/")),
                    true,
                    home,
                );
                manager.message = None;
            }
            Pick::Edit(request) => manager.request(&self.ctx, &self.catalog, request),
            Pick::Open(path) => manager
                .picker
                .check(&self.ctx, &self.files, Some(path), home),
            Pick::Create(path) => {
                // A workspace may have appeared while the folder was being checked.
                let running = self
                    .workspaces
                    .list
                    .iter()
                    .find(|ws| rows::live_folder(ws, &manager.snapshot) == Some(path.as_str()))
                    .map(|ws| ws.id);
                self.close_answered_dialog();
                self.close_overlay(true);
                if let Some(id) = running {
                    self.open_managed_workspace(id);
                } else {
                    self.create_in_folder(None, path);
                }
            }
            Pick::Switch(id) => {
                self.close_answered_dialog();
                self.close_overlay(true);
                self.open_managed_workspace(id);
            }
        }
    }

    fn open_managed_workspace(&mut self, id: WorkspaceId) {
        if !self.has_workspace()
            && self
                .workspaces
                .switcher
                .iter()
                .any(|ws| ws.id == id && !ws.elsewhere)
        {
            self.attach_here(witty_protocol::AttachTo::Workspace(id));
        } else {
            self.run(Command::OpenWorkspace(id));
        }
    }
}
