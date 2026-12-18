//! Don't switch away under the second click. Bind a gesture to its path, even across refreshes.

use super::{Action, Navigation, Ui, row};
use crate::pointer::MULTI_CLICK_SECS;
use egui::{PointerButton, Response};
use std::time::Duration;
use witty_protocol::{GitOpen, GitWorktree, WirePath};

pub(super) struct Click {
    path: WirePath,
    until: f64,
}

impl Navigation<'_> {
    fn open(&self, path: WirePath, another: bool) -> Action {
        Action::Open(
            GitOpen::Worktree {
                tab: self.tab,
                path,
            },
            another,
        )
    }

    pub(super) fn worktrees(&self, ui: &mut Ui, pending: &mut Option<Click>) -> Option<Action> {
        let now = ui.input(|i| i.time);
        let mut keep = false;
        let mut action = None;
        for wt in &self.data.worktrees {
            let active = wt.path == self.data.root;
            let armed = pending.as_ref().is_some_and(|p| p.path == wt.path);
            let response = self.checkout(ui, wt, active, armed);
            if wt.prunable {
                continue;
            }
            if response.clicked_by(PointerButton::Primary) {
                if armed {
                    action = Some(self.open(wt.path.clone(), true));
                } else {
                    *pending = Some(Click {
                        path: wt.path.clone(),
                        until: now + MULTI_CLICK_SECS,
                    });
                    keep = true;
                    ui.ctx().request_repaint();
                }
            } else if response.clicked() && !active {
                // Keyboard activation doesn't need to wait for a second pointer click.
                action = Some(self.open(wt.path.clone(), false));
            } else if armed {
                keep = ui.input(|i| {
                    !i.pointer.any_pressed()
                        || (i.pointer.primary_pressed()
                            && response.contains_pointer()
                            && pending.as_ref().is_some_and(|p| now <= p.until))
                });
            }
            response.context_menu(|ui| {
                if ui.button("Open in Next Tab").clicked() {
                    action = Some(self.open(wt.path.clone(), true));
                    ui.close();
                }
            });
        }
        if !keep || action.is_some() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            *pending = None;
        }
        if let Some(click) = pending {
            let left = click.until - now;
            if left >= 0.0 {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64(left + 0.001));
            } else if !ui.input(|i| i.pointer.primary_down()) {
                if click.path != self.data.root {
                    action = Some(self.open(click.path.clone(), false));
                }
                *pending = None;
            }
        }
        action
    }

    fn checkout(&self, ui: &mut Ui, wt: &GitWorktree, active: bool, armed: bool) -> Response {
        let name = wt
            .path
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&wt.path);
        let title = if wt.prunable {
            format!("{name} · Missing")
        } else if wt.locked {
            format!("{name} · Locked")
        } else {
            name.to_owned()
        };
        let id = ui.scope_id().with(("worktree", wt.path.as_str()));
        let r = ui
            .add_enabled_ui(!wt.prunable, |ui| {
                row::navigation(ui, id, &title, &wt.branch, active || armed, self.c)
            })
            .inner;
        if wt.prunable {
            return r.on_disabled_hover_text(wt.path.as_str());
        }
        r.on_hover_text(format!(
            "{}\n{}\nDouble-click to open in the next tab.",
            wt.path, wt.branch
        ))
    }
}
