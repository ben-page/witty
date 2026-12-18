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

    pub(super) fn worktrees(&mut self, ui: &mut Ui, pending: &mut Option<Click>) -> Option<Action> {
        let now = ui.input(|i| i.time);
        let mut keep = false;
        let mut action = None;
        for (index, wt) in (0_u32..).zip(&self.data.worktrees) {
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
                if let Some(i) = self.state.manage.worktree(ui, self.commands, index) {
                    action = Some(i.into());
                }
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
                self.single_line(ui, id, &title, &wt.branch, active || armed)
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

    fn single_line(
        &self,
        ui: &mut Ui,
        id: egui::Id,
        name: &str,
        branch: &str,
        active: bool,
    ) -> Response {
        use crate::line_text;
        use egui::{FontId, vec2};
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 22.0));
        let response = ui.interact(rect, id, egui::Sense::click());
        if ui.is_rect_visible(rect) {
            row::background(ui, &response, active, self.c);
            let mid = rect.center().y;
            let start = rect.left() + row::CHILD;
            let end = rect.right() - 6.0;
            let color = if active {
                self.c.link_text
            } else {
                self.c.strong
            };
            let font = FontId::proportional(13.0);
            let second = FontId::proportional(12.0);
            let detail = if branch == name { "" } else { branch };
            let room = (end - start).max(0.0);
            let want = ui
                .painter()
                .layout_no_wrap(detail.into(), second.clone(), self.c.dim)
                .size()
                .x;
            let reserve = if detail.is_empty() {
                0.0
            } else {
                (want + 12.0).min(room * 0.45)
            };
            let title = line_text::paint(
                ui.painter(),
                name,
                start,
                end - reserve,
                mid,
                (&font, color),
            );
            if !detail.is_empty()
                && let Some(label) = line_text::lay_out(
                    ui.painter(),
                    detail,
                    end - title.right() - 8.0,
                    (&second, self.c.dim),
                )
            {
                line_text::place(
                    ui.painter(),
                    label.clone(),
                    end - label.size().x,
                    mid,
                    self.c.dim,
                );
            }
            let center = rect.left_center() + vec2(17.0, 0.0);
            ui.painter().rect_stroke(
                egui::Rect::from_center_size(center, vec2(10.0, 7.0)),
                1.5,
                egui::Stroke::new(1.0, color),
                egui::StrokeKind::Inside,
            );
            ui.painter().line_segment(
                [center + vec2(-4.0, -4.5), center + vec2(-1.0, -4.5)],
                egui::Stroke::new(1.5, color),
            );
        }
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                ui.is_enabled(),
                format!("{name}, {branch}"),
            )
        });
        response
    }
}
