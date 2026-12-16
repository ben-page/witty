//! The window's side of its toasts (`crate::toast`): taking what they say
//! from the server, drawing them at the panes' bottom right corner, the
//! older nearest the corner, and carrying out their buttons.

use std::time::Instant;

use egui::{
    Align, Align2, Area, Context, Frame, Id, LayerId, Layout, Order, Pos2, Rect, TextStyle,
    TextWrapMode, Ui, WidgetText, vec2,
};
use jetty_protocol::{ClientMsg, PlacedView, TerminalId, WireName, WorkspaceId, WorkspaceTarget};

use super::ClientApp;
use crate::raise::Bring;
use crate::toast::{About, Toast};

/// Space between the toasts and the corner, in points.
const MARGIN: f32 = 12.0;

/// Space between two toasts, in points.
const GAP: f32 = 8.0;

/// What the pointer or the keyboard did to a toast.
#[derive(Clone, Copy)]
enum Click {
    /// Pressed its button.
    Act,
    /// Closed it.
    Close,
}

/// The area a toast of `about`'s kind is drawn in.
fn area_id(about: About) -> Id {
    match about {
        About::Offer(_) => Id::unique("jetty-repo-toast"),
        About::Placed(_) => Id::unique("jetty-placed-toast"),
    }
}

/// Where the toasts were drawn in the last frame: what else draws at the
/// panes' bottom keeps clear of them. `None` when none was.
pub(super) fn drawn_at(ctx: &Context) -> Option<Rect> {
    let kinds = [
        About::Offer(TerminalId::default()),
        About::Placed(WorkspaceId::default()),
    ];
    ctx.memory(|m| {
        kinds
            .map(area_id)
            .into_iter()
            .filter(|&id| {
                m.areas()
                    .visible_last_frame(&LayerId::new(Order::Foreground, id))
            })
            .filter_map(|id| m.area_rect(id))
            .reduce(Rect::union)
    })
}

/// Draws `toast` with its bottom right corner at `corner`, at most `width`
/// wide: on one line when that fits, else the button under the message.
/// Returns where it is and what was done to it.
fn show(ctx: &Context, toast: &Toast, corner: Pos2, width: f32) -> (Rect, Option<Click>) {
    let mut click = None;
    let id = area_id(toast.about);
    let shown = Area::new(id)
        .pivot(Align2::RIGHT_BOTTOM)
        .fixed_pos(corner)
        .order(Order::Foreground)
        .show(ctx, |ui| {
            let frame = Frame::popup(ui.style());
            let room = width - frame.total_margin().sum().x;
            frame.show(ui, |ui| click = contents(ui, toast, room));
        });
    // As the next frame's `drawn_at` reads it.
    let rect = ctx.memory(|m| m.area_rect(id));
    (rect.unwrap_or(shown.response.rect), click)
}

/// The toast's message, button and ×, at most `room` wide.
fn contents(ui: &mut Ui, toast: &Toast, room: f32) -> Option<Click> {
    let one_line = |ui: &Ui, text: &str, style: TextStyle| {
        WidgetText::from(text).into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, style)
    };
    let text = one_line(ui, &toast.text, TextStyle::Body);
    let button = one_line(ui, &toast.button, TextStyle::Button);
    let close = one_line(ui, "\u{d7}", TextStyle::Button);
    let space = ui.spacing();
    let gap = space.item_spacing.x;
    let pad = space.button_padding * 2.0;
    let close_width = close.size().x + pad.x;
    let in_a_row = text.size().x + gap + button.size().x + pad.x + gap + close_width;
    let mut click = None;
    if in_a_row <= room {
        // As tall as the button from the start, so the text is level with its label.
        let row = vec2(in_a_row.ceil(), button.size().y + pad.y);
        ui.set_max_width(row.x);
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            ui.label(text);
            if ui.button(button).clicked() {
                click = Some(Click::Act);
            }
            if ui.small_button(close).clicked() {
                click = Some(Click::Close);
            }
        });
    } else {
        let wide = (text.size().x + gap + close_width).max(button.size().x + pad.x);
        ui.set_width(wide.ceil().min(room));
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            if ui.small_button(close).clicked() {
                click = Some(Click::Close);
            }
            ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                ui.label(toast.text.as_str());
            });
        });
        if ui.button(toast.button.as_str()).clicked() {
            click = Some(Click::Act);
        }
    }
    click
}

impl ClientApp {
    /// Shows the offer to move `term` to its new repo's workspace (ignored
    /// when auto workspace per repo is off here).
    pub(super) fn offer_repo_move(&mut self, term: TerminalId, repo: &str, repo_name: &str) {
        let auto_on = self.settings.get().workspaces.auto_per_repo;
        let list = &self.workspaces.list;
        self.toasts
            .offer(term, repo, repo_name, list, Instant::now(), auto_on);
    }

    /// `Placed`: says that a tab is in `workspace`, called `name`, with a
    /// button that goes there. Nothing when this window shows it by now.
    pub(super) fn tab_placed(
        &mut self,
        workspace: WorkspaceId,
        name: &WireName,
        what: PlacedView,
        elsewhere: bool,
    ) {
        if self.mirror.workspace().is_some_and(|ws| ws.id == workspace) {
            return;
        }
        let list = &self.workspaces.list;
        let now = Instant::now();
        self.toasts
            .placed(workspace, name, what, elsewhere, list, now);
    }

    /// Draws the toasts at `now` over the panes' bottom right corner (they
    /// never reflow the panes, and never cover a bar at the window's bottom),
    /// and asks for a repaint when the next one runs out. While a dialog or
    /// an upgrade's overlay is open they are not drawn and their time stands
    /// still.
    pub(super) fn draw_toasts(&mut self, now: Instant) {
        let before = drawn_at(&self.ctx);
        let mut at: Option<Rect> = None;
        let mut clicked = None;
        if self.dialog.is_open() || self.upgrade.holds_input() {
            self.toasts.cover(now);
        } else {
            self.toasts.uncover(now);
            let panes = self.mirror.overlay_area(self.ctx.content_rect());
            let mut corner = panes.right_bottom() - vec2(MARGIN, MARGIN);
            for toast in self.toasts.visible(now) {
                let (rect, click) = show(&self.ctx, toast, corner, panes.width() - 2.0 * MARGIN);
                corner.y = rect.top() - GAP;
                at = Some(at.map_or(rect, |r| r.union(rect)));
                if let Some(click) = click {
                    clicked = Some((toast.about, click));
                }
            }
            if let Some(left) = self.toasts.remaining(now) {
                self.ctx.request_repaint_after(left);
            }
        }
        if let Some((about, click)) = clicked {
            self.toasts.dismiss(about);
            if matches!(click, Click::Act) {
                self.toast_accepted(about);
            }
            // Without a repaint the dismissed toast stays drawn until the
            // next event.
            self.ctx.request_repaint();
        }
        if at != before {
            // The notice, drawn before them, keeps clear of them from the next frame.
            self.ctx.request_repaint();
        }
    }

    /// Carries out the button of the toast about `about`.
    fn toast_accepted(&mut self, about: About) {
        match about {
            About::Offer(term) => self.send(ClientMsg::MoveTerminalToWorkspace {
                term,
                to: WorkspaceTarget::Repo,
            }),
            // The window is already taking a workspace in (see `empty_window`).
            About::Placed(_) if self.empty.attaching() => {}
            About::Placed(workspace) => {
                self.reveal_with_token(Bring::Workspace(workspace));
                if self.has_workspace() {
                    self.close_overview();
                } else if self
                    .workspace_list()
                    .iter()
                    .any(|w| w.id == workspace && w.shown)
                {
                    // As the Overview's Open: its window goes with it.
                    self.close_after_reveal();
                }
                // Otherwise the workspace comes to this window, and its view
                // closes the Overview.
            }
        }
    }
}

#[cfg(test)]
mod tests;
