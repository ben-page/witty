//! Review and dispatch for a current-tab broadcast. The `tests` exercise the checklist,
//! the visible stop control and ordinary input after cancellation.
use super::{ClientApp, Dialog, dialog_frame};
use witty_protocol::{
    BroadcastChoice, BroadcastInput, ClientMsg, MAX_WORKSPACE_TERMINALS, StatusView, TabId,
    TerminalId, WireVec, WorkspaceId,
};

#[cfg(test)]
mod tests;

#[derive(Clone)]
pub(super) struct Review {
    workspace: WorkspaceId,
    tab: TabId,
    focused: TerminalId,
    members: WireVec<(TerminalId, BroadcastChoice), MAX_WORKSPACE_TERMINALS>,
    labels: Vec<String>,
    summary: String,
}

impl Review {
    fn recipients(&self) -> impl Iterator<Item = TerminalId> + '_ {
        self.members
            .iter()
            .filter_map(|&(t, choice)| (choice == BroadcastChoice::Selected).then_some(t))
    }

    fn selected(&self) -> usize {
        self.recipients().count()
    }

    fn current(&self, app: &ClientApp) -> bool {
        if app
            .mirror
            .workspace()
            .is_none_or(|w| w.id != self.workspace)
            || app.mirror.active_tab_id() != Some(self.tab)
            || app.key_target() != Some(self.focused)
            || app.overview.is_some()
            || app.mirror.zoomed().is_some()
            || app.upgrade.holds_input()
            || app.conn_state() != Some(crate::ConnState::Ready)
        {
            return false;
        }
        let Some(tab) = app.mirror.active_tab() else {
            return false;
        };
        crate::command::tab_terms(tab).eq(self.members.iter().map(|&(t, _)| t))
            && self.members.iter().all(|&(id, choice)| {
                app.mirror.statuses().get(&id).is_some_and(|v| {
                    (choice == BroadcastChoice::Excluded) == (tab.hidden_member(id) || blocked(v))
                })
            })
    }
}

fn blocked(v: &witty_protocol::TerminalView) -> bool {
    v.status == StatusView::NeedsYou || v.held_command.is_some()
}

impl ClientApp {
    fn review(&self) -> Option<Review> {
        let mut review = Review {
            workspace: self.mirror.workspace()?.id,
            tab: self.mirror.active_tab_id()?,
            focused: self.mirror.focused()?,
            members: WireVec::default(),
            labels: Vec::new(),
            summary: String::new(),
        };
        for (index, id) in crate::command::tab_terms(self.mirror.active_tab()?).enumerate() {
            let info = self.mirror.statuses().get(&id)?;
            let hidden = self.mirror.active_tab()?.hidden_member(id);
            let choice = if hidden || blocked(info) {
                BroadcastChoice::Excluded
            } else {
                BroadcastChoice::Unchecked
            };
            review.members.try_push((id, choice)).ok()?;
            let mut label = format!("Pane {} · Terminal {}", index + 1, id.0);
            if let Some(profile) = &info.profile {
                label.push_str(" · ");
                label.push_str(profile.as_str());
            }
            if hidden {
                label.push_str(" · Hidden stack member");
            } else if info.held_command.is_some() {
                label.push_str(" · Held command");
            } else if blocked(info) {
                label.push_str(" · Needs you");
            }
            review.labels.push(label);
        }
        (review.members.len() >= 2 && review.current(self)).then_some(review)
    }

    pub(super) fn toggle_broadcast(&mut self) {
        if self.broadcast.is_some() {
            self.stop_broadcast();
        } else if let Some(review) = self.review() {
            self.open_dialog(Dialog::Broadcast(review));
        } else {
            self.show_notice(
                "Broadcast needs a visible split tab. Restore panes first.".to_owned(),
            );
        }
    }

    pub(super) fn show_broadcast(&mut self, focus_safe: bool) {
        let Some(Dialog::Broadcast(review)) = self.dialog.as_mut() else {
            return;
        };
        let count = review.selected();
        let (start, cancel) = dialog_frame::dialog(
            &self.ctx,
            dialog_frame::WIDE,
            |ui| {
                ui.heading("Broadcast input · Current tab");
                ui.label("Choose at least two visible panes. Typing and pastes will go to every selected pane.");
                egui::ScrollArea::vertical()
                    .max_height(dialog_frame::TEXT_HEIGHT)
                    .show(ui, |ui| {
                        for ((_, choice), label) in review.members.iter_mut().zip(&review.labels) {
                            let mut selected = *choice == BroadcastChoice::Selected;
                            if ui
                                .add_enabled(
                                    *choice != BroadcastChoice::Excluded,
                                    egui::Checkbox::new(&mut selected, label.as_str()),
                                )
                                .changed()
                            {
                                *choice = if selected {
                                    BroadcastChoice::Selected
                                } else {
                                    BroadcastChoice::Unchecked
                                };
                            }
                        }
                    });
                ui.label(format!("{count} selected"));
            },
            |ui| {
                let start = ui
                    .add_enabled(count >= 2, egui::Button::new("Start broadcast"))
                    .clicked();
                (
                    start,
                    dialog_frame::safe_button(ui, "Cancel", focus_safe).clicked(),
                )
            },
        );
        if cancel || dialog_frame::escape_pressed(&self.ctx) {
            self.close_dialog();
        } else if start {
            let reviewed = review.clone();
            self.close_answered_dialog();
            self.begin_broadcast(reviewed);
        }
    }

    fn begin_broadcast(&mut self, mut review: Review) {
        if review.selected() >= 2 && review.current(self) {
            let labels = review
                .members
                .iter()
                .zip(&review.labels)
                .filter_map(|((_, c), label)| {
                    (*c == BroadcastChoice::Selected).then_some(label.as_str())
                })
                .collect::<Vec<_>>();
            review.summary = format!(
                "Broadcasting to {} panes · {}",
                labels.len(),
                labels.join(", ")
            );
            self.selection.queued_paste_due();
            self.broadcast = Some(review);
            self.ctx.request_repaint();
        }
    }

    pub(super) fn check_broadcast(&mut self) {
        let review = match self.dialog.as_ref() {
            Some(Dialog::Broadcast(r)) => Some(r),
            _ => self.broadcast.as_ref(),
        };
        if review.is_some_and(|r| !r.current(self)) {
            self.stop_broadcast();
        }
    }

    pub(super) fn stop_broadcast(&mut self) {
        let active = self.broadcast.take().is_some();
        if active {
            self.selection.queued_paste_due();
            self.ctx.request_repaint();
        }
        if matches!(self.dialog.as_ref(), Some(Dialog::Broadcast(_)))
            || (active && matches!(self.dialog.as_ref(), Some(Dialog::Paste { .. })))
        {
            self.close_dialog();
        }
    }

    pub(super) fn broadcast_banner(&mut self, ui: &mut egui::Ui) {
        let Some(review) = &self.broadcast else {
            return;
        };
        let mut stop = false;
        egui::Panel::top("broadcast-input").show(ui, |ui| {
            ui.horizontal(|ui| {
                stop = ui.button("Stop broadcast").clicked();
                ui.add(egui::Label::new(review.summary.as_str()).truncate());
            });
        });
        if stop {
            self.stop_broadcast();
        }
    }

    pub(super) fn broadcast_bracketed(&self) -> bool {
        self.broadcast.as_ref().is_some_and(|r| {
            r.recipients()
                .all(|t| self.mirror.term(t).is_some_and(|v| v.modes.bracketed_paste))
        })
    }

    pub(super) fn send_broadcast(&mut self, term: TerminalId, input: BroadcastInput) {
        let Some(review) = &self.broadcast else {
            return;
        };
        if term != review.focused || !review.current(self) {
            self.stop_broadcast();
            return;
        }
        let msg = ClientMsg::Broadcast {
            tab: review.tab,
            focused: term,
            members: review.members.clone(),
            input,
        };
        self.send(msg);
    }
}
