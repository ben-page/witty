//! Tab-local stack and float controls and their `tests`.
use super::{ClientApp, Dialog, dialog_frame};
use crate::command::{Command, tab_terms};
use witty_protocol::{ClientMsg, PaneAction, PaneLayer, TerminalId};

#[cfg(test)]
mod tests;

impl ClientApp {
    pub(super) fn arrange_pane(&mut self, term: TerminalId, action: PaneAction) {
        let Some(tab) = self.mirror.active_tab_id() else {
            return;
        };
        self.stop_broadcast();
        self.mirror.restore_panes();
        self.send(ClientMsg::ArrangePane { tab, term, action });
    }

    pub(super) fn pick_stack(&mut self, term: TerminalId) {
        if let Some(tab) = self.mirror.active_tab_id() {
            self.open_dialog(Dialog::Stack(tab, term));
        }
    }

    pub(super) fn show_stack(&mut self, focus_safe: bool) {
        let Some(&Dialog::Stack(tab, term)) = self.dialog.as_ref() else {
            return;
        };
        let Some(tab) = self
            .mirror
            .active_tab()
            .filter(|current| current.id == tab && tab_terms(current).any(|t| t == term))
        else {
            self.close_dialog();
            return;
        };
        let mut picked = None;
        let cancel = dialog_frame::dialog(
            &self.ctx,
            dialog_frame::WIDE,
            |ui| {
                ui.heading(format!("Stack Terminal {} with…", term.0));
                egui::ScrollArea::vertical()
                    .max_height(dialog_frame::TEXT_HEIGHT)
                    .show(ui, |ui| {
                        for id in tab_terms(tab).filter(|&id| id != term) {
                            ui.horizontal(|ui| {
                                let floating =
                                    matches!(tab.layer(id), Some(PaneLayer::Float { .. }));
                                if ui
                                    .add_enabled(!floating, egui::Button::new("Stack"))
                                    .clicked()
                                {
                                    picked =
                                        Some(Command::ArrangePane(term, PaneAction::StackWith(id)));
                                }
                                if ui.button("Focus").clicked() {
                                    picked = Some(Command::FocusPane(id));
                                }
                                ui.label(self.pane_label(id));
                                if floating {
                                    ui.label("Floating");
                                }
                            });
                        }
                    });
            },
            |ui| dialog_frame::safe_button(ui, "Cancel", focus_safe).clicked(),
        );
        if cancel || dialog_frame::escape_pressed(&self.ctx) {
            self.close_dialog();
        } else if let Some(cmd) = picked {
            self.close_answered_dialog();
            self.run(cmd);
        }
    }

    fn pane_label(&self, term: TerminalId) -> String {
        let mut name = format!("Terminal {}", term.0);
        if let Some(v) = self.mirror.statuses().get(&term) {
            if let Some(profile) = &v.profile {
                name.push_str(" · ");
                name.push_str(profile.as_str());
            }
            if let Some(marker) = crate::status::marker(crate::status::listed_status(v)) {
                name.push_str(" ● ");
                name.push_str(marker.label);
            }
        }
        name
    }

    pub(super) fn draw_layers(&mut self, ui: &mut egui::Ui) {
        let Some(tab) = self.mirror.active_tab() else {
            return;
        };
        let mut picked = None;
        for &(id, rect) in self.mirror.headers() {
            let Some(layer) = tab.layer(id) else { continue };
            // Two shells often share the same background. Outline the
            // float so its full input area is visible below the title bar.
            if matches!(layer, PaneLayer::Float { .. })
                && let Some(pane) = self.mirror.pane(id)
            {
                ui.painter().rect_stroke(
                    rect.union(pane.outer),
                    2.,
                    egui::Stroke::new(1., self.chrome.divider),
                    egui::StrokeKind::Outside,
                );
            }
            ui.painter().rect_filled(rect, 2., self.chrome.picker);
            let builder = egui::UiBuilder::new()
                .id_salt(("layer", id.0))
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center));
            ui.scope_builder(builder, |ui| {
                ui.shrink_clip_rect(rect);
                ui.spacing_mut().item_spacing.x = 4.;
                match layer {
                    PaneLayer::Float { pinned, .. } => {
                        if ui.button(if pinned { "Unpin" } else { "Pin" }).clicked() {
                            picked = Some(Command::ArrangePane(id, PaneAction::Pin));
                        }
                        if ui.button("Dock").clicked() {
                            picked = Some(Command::ArrangePane(id, PaneAction::Dock));
                        }
                        if ui
                            .selectable_label(
                                self.mirror.focused() == Some(id),
                                self.pane_label(id),
                            )
                            .clicked()
                        {
                            picked = Some(Command::FocusPane(id));
                        }
                    }
                    PaneLayer::Stack { group, .. } => {
                        egui::ScrollArea::horizontal()
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                            )
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    for &(t, layer) in &tab.layers {
                                        if let PaneLayer::Stack { group: g, active } = layer
                                            && g == group
                                            && ui
                                                .selectable_label(active, self.pane_label(t))
                                                .clicked()
                                        {
                                            picked = Some(Command::FocusPane(t));
                                        }
                                    }
                                });
                            });
                    }
                }
            });
        }
        if let Some(cmd) = picked {
            self.run(cmd);
        }
    }
}
