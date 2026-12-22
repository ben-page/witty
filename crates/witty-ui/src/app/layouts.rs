//! Reusable terminal layouts. The `tests` check capture, review and launch isolation.
use super::{ClientApp, Dialog, dialog_frame};
use crossbeam_channel::{Receiver, TryRecvError, bounded};
use witty_core::{CatalogRequest, TemplateNode, WorkspaceCatalog};
use witty_protocol::{
    ClientMsg, LaunchCwd, LaunchSpec, LayoutLaunch, LayoutNode, WireName, WirePath, WireVec,
};

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Picker {
    save: bool,
    name: String,
    nodes: Vec<TemplateNode>,
    catalog: WorkspaceCatalog,
    pending: Option<Receiver<Result<WorkspaceCatalog, String>>>,
    reviewed: Option<ClientMsg>,
    problem: Option<String>,
}

impl ClientApp {
    fn capture_layout(&self) -> Result<Vec<TemplateNode>, String> {
        let mut nodes = Vec::new();
        for tab in &self.mirror.workspace().ok_or("No active workspace.")?.tabs {
            for node in tab.nodes() {
                nodes.push(match node {
                    LayoutNode::Split { dir, ratio } => TemplateNode::Split {
                        dir: (*dir).into(),
                        ratio: *ratio,
                    },
                    LayoutNode::Leaf(t) => {
                        let pane = self.mirror.statuses().get(t);
                        TemplateNode::Pane {
                            layer: tab.layer(*t).map(Into::into),
                            profile: pane
                                .and_then(|v| v.profile.as_ref())
                                .map(ToString::to_string),
                            folder: pane.and_then(|v| v.cwd.as_ref()).map(ToString::to_string),
                            activity: self.activity_panel_open(*t),
                        }
                    }
                });
            }
        }
        if nodes.is_empty() {
            return Err("There are no terminal tabs to save.".into());
        }
        Ok(nodes)
    }

    fn resolve_layout(&self, name: &str, template: &[TemplateNode]) -> Result<ClientMsg, String> {
        let workspace = self.mirror.workspace().ok_or("No active workspace.")?.id;
        let settings = self.settings.get();
        let mut nodes = WireVec::default();
        for node in template {
            let step = match node {
                TemplateNode::Split { dir, ratio } => LayoutLaunch::Split {
                    dir: (*dir).into(),
                    ratio: *ratio,
                },
                TemplateNode::Pane {
                    layer,
                    profile,
                    folder,
                    activity,
                } => {
                    let mut spec = if let Some(name) = profile {
                        let Some(profile) = settings.profiles.iter().find(|p| &p.name == name)
                        else {
                            return Err(format!(
                                "Missing profile: {name}. Restore it before opening this layout."
                            ));
                        };
                        crate::profiles::launch_spec(
                            profile,
                            None,
                            self.profiles.home.as_deref(),
                            settings.shell_integration.enabled,
                        )
                        .map_err(|e| e.to_string())?
                    } else {
                        LaunchSpec {
                            shell_integration: settings.shell_integration.enabled,
                            ..LaunchSpec::default()
                        }
                    };
                    if let Some(folder) = folder {
                        spec.cwd = LaunchCwd::Path(
                            WirePath::new(folder.as_str()).ok_or("Invalid layout folder.")?,
                        );
                    }
                    LayoutLaunch::Pane {
                        layer: layer.map(Into::into),
                        spec: Box::new(spec),
                        activity: *activity,
                    }
                }
            };
            nodes.try_push(step).map_err(|e| e.to_string())?;
        }
        let msg = ClientMsg::OpenLayout {
            workspace,
            name: WireName::try_new(name).map_err(|e| e.to_string())?,
            nodes,
        };
        witty_protocol::validate_client_msg(&msg).map_err(|e| e.to_string())?;
        witty_protocol::write_client_msg(&mut std::io::sink(), &msg).map_err(|e| e.to_string())?;
        Ok(msg)
    }

    pub(super) fn layout_picker(&mut self, save: bool) {
        let mut picker = Picker {
            save,
            ..Picker::default()
        };
        if save {
            match self.capture_layout() {
                Ok(nodes) => picker.nodes = nodes,
                Err(e) => {
                    self.show_notice(e);
                    return;
                }
            }
        } else {
            picker.request(self, CatalogRequest::Load);
        }
        self.open_dialog(Dialog::Layout(Box::new(picker)));
    }

    pub(super) fn show_layout(&mut self, focus_safe: bool) {
        let Some(Dialog::Layout(slot)) = self.dialog.as_mut() else {
            return;
        };
        let mut picker = std::mem::take(slot.as_mut());
        let done = picker.poll() || picker.draw(self, focus_safe);
        if done {
            self.close_answered_dialog();
        } else if let Some(Dialog::Layout(slot)) = self.dialog.as_mut() {
            **slot = picker;
        }
    }
}

impl Picker {
    fn request(&mut self, app: &ClientApp, request: CatalogRequest) {
        let (tx, rx) = bounded(1);
        let port = app.catalog.clone();
        let ctx = app.ctx.clone();
        self.problem = None;
        match std::thread::Builder::new()
            .name("witty-layout".into())
            .spawn(move || {
                let _ = tx.send(port(request).map_err(|e| e.to_string()));
                ctx.request_repaint();
            }) {
            Ok(_) => self.pending = Some(rx),
            Err(e) => self.problem = Some(e.to_string()),
        }
    }

    fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        match rx.try_recv() {
            Ok(Ok(_)) if self.save => return true,
            Ok(Ok(catalog)) => {
                self.catalog = catalog;
                if self.catalog.layouts.is_empty() {
                    self.problem = Some("No layouts saved yet.".into());
                }
            }
            Ok(Err(e)) => self.problem = Some(e),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => self.problem = Some("Layout worker stopped.".into()),
        }
        self.pending = None;
        false
    }

    fn draw(&mut self, app: &mut ClientApp, focus_safe: bool) -> bool {
        let ready = self.pending.is_none();
        let ok = if self.save {
            "Save layout"
        } else if self.reviewed.is_some() {
            "Start workspace"
        } else {
            "Review…"
        };
        let (submit, cancel) = dialog_frame::dialog(
            &app.ctx,
            dialog_frame::WIDE,
            |ui| {
                ui.heading(if self.save {
                    "Save Layout"
                } else {
                    "Open Layout"
                });
                ui.label("Terminal tabs only. Profiles use current settings. Saved folders apply to this launch.");
                if !ready {
                    ui.spinner();
                } else if self.save {
                    ui.label("Layout name");
                    ui.text_edit_singleline(&mut self.name);
                } else {
                    self.select(ui);
                }
                if let Some(problem) = &self.problem {
                    ui.label(problem);
                }
                if self.reviewed.is_some() {
                    ui.label("Start these programs in a new workspace in this window?");
                }
                egui::ScrollArea::vertical()
                    .max_height(dialog_frame::TEXT_HEIGHT)
                    .show(ui, |ui| {
                        preview(ui, &self.nodes, self.reviewed.as_ref());
                    });
            },
            |ui| {
                let submit = ui.add_enabled(ready, egui::Button::new(ok)).clicked();
                (
                    submit,
                    dialog_frame::safe_button(ui, "Cancel", focus_safe).clicked(),
                )
            },
        );
        if cancel || dialog_frame::escape_pressed(&app.ctx) {
            return true;
        }
        if !submit {
            return false;
        }
        if self.save {
            self.request(
                app,
                CatalogRequest::SaveLayout(self.name.trim().into(), self.nodes.clone()),
            );
        } else {
            match app.resolve_layout(&self.name, &self.nodes) {
                Ok(msg) if self.reviewed.as_ref() == Some(&msg) => {
                    app.stop_broadcast();
                    if app.try_send(msg) {
                        return true;
                    }
                    self.problem = Some("Workspace could not start.".into());
                }
                Ok(msg) => {
                    self.problem = self
                        .reviewed
                        .is_some()
                        .then(|| "Profiles or workspace changed. Review again.".into());
                    self.reviewed = Some(msg);
                }
                Err(problem) => {
                    self.problem = Some(problem);
                    self.reviewed = None;
                }
            }
        }
        false
    }

    fn select(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        egui::ComboBox::from_label("Layout")
            .selected_text(if self.name.is_empty() {
                "Choose a layout"
            } else {
                &self.name
            })
            .show_ui(ui, |ui| {
                for name in self.catalog.layouts.keys() {
                    if ui.selectable_label(*name == self.name, name).clicked() {
                        self.name.clone_from(name);
                        changed = true;
                    }
                }
            });
        if changed {
            self.reviewed = None;
            self.problem = None;
            self.nodes = self
                .catalog
                .layouts
                .get(&self.name)
                .cloned()
                .unwrap_or_default();
        }
    }
}

fn preview(ui: &mut egui::Ui, template: &[TemplateNode], reviewed: Option<&ClientMsg>) {
    let mut depths: Vec<u16> = Vec::new();
    let mut tab = 0;
    for (i, node) in template.iter().enumerate() {
        if depths.is_empty() {
            tab += 1;
            ui.strong(format!("Tab {tab}"));
        }
        let depth = depths.pop().unwrap_or(0);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(12. * f32::from(depth));
            match node {
                TemplateNode::Split { dir, ratio } => {
                    depths.extend([depth + 1; 2]);
                    let direction = if *dir == witty_core::SplitDir::Down {
                        "Down"
                    } else {
                        "Right"
                    };
                    ui.label(format!("Split {direction} · {:.1}%", ratio * 100.));
                }
                TemplateNode::Pane {
                    layer,
                    profile,
                    folder,
                    activity,
                } => {
                    let profile = profile.as_deref().unwrap_or("Shell (no profile)");
                    let resolved = match reviewed {
                        Some(ClientMsg::OpenLayout { nodes, .. }) => match nodes.get(i) {
                            Some(LayoutLaunch::Pane { spec, .. }) => match &spec.cwd {
                                LaunchCwd::Path(p) => Some(p.as_str()),
                                _ => Some("Default folder"),
                            },
                            _ => None,
                        },
                        _ => None,
                    };
                    let folder = resolved
                        .or(folder.as_deref())
                        .unwrap_or("Profile or default folder");
                    let panel = if *activity { "on" } else { "off" };
                    let prefix = match layer {
                        Some(witty_core::PaneLayer::Stack { group, active }) => format!(
                            "Stack {}{} · ",
                            u32::from(*group) + 1,
                            if *active { " (active)" } else { "" }
                        ),
                        Some(witty_core::PaneLayer::Float { pinned, .. }) => {
                            if *pinned {
                                "Pinned · ".into()
                            } else {
                                "Floating · ".into()
                            }
                        }
                        None => String::new(),
                    };
                    ui.label(format!("{prefix}{profile} · {folder} · Activity {panel}"));
                }
            }
        });
    }
}
