//! A program's clipboard write (OSC 52): applied at once when the settings
//! allow it, else a question and the short wait for its one authorized reply.
//! Only the terminal's originating window can apply either. When it asks, no
//! text is sent to the window until the user approves.

use super::{ClientApp, Dialog, dialog_frame};
use crate::selection::CopyTarget;
use std::time::Duration;
use witty_protocol::{ClientMsg, MAX_CLIPBOARD_BYTES, TerminalId};

#[cfg(test)]
mod tests;

const LIMIT: Duration = Duration::from_secs(15);

pub(super) struct Question {
    term: TerminalId,
    request: u64,
    bytes: usize,
    name: String,
    until: f64,
    allowed: bool,
}

impl Question {
    pub(super) fn answer(&self, allow: bool) -> ClientMsg {
        ClientMsg::ClipboardAnswer {
            request: self.request,
            allow,
        }
    }
}

impl ClientApp {
    /// Whether `term` has the keyboard in this focused window.
    fn clipboard_focus(&self, term: TerminalId) -> bool {
        !self.upgrade.holds_input()
            && self.overview.is_none()
            && self.key_target() == Some(term)
            && self.ctx.input(|i| {
                i.focused
                    && !i
                        .events
                        .iter()
                        .any(|e| matches!(e, egui::Event::WindowFocused(false)))
            })
    }

    pub(super) fn ask_clipboard(&mut self, term: TerminalId, request: u64, bytes: u32) {
        // The next question can arrive as the previous one times out,
        // before this frame's usual expiry check.
        self.expire_clipboard();
        let bytes = usize::try_from(bytes).unwrap_or(usize::MAX);
        if bytes <= MAX_CLIPBOARD_BYTES
            && self.clipboard_focus(term)
            && !self.mode.is_on()
            && !self.dialog.is_open()
        {
            // Clipboard authority is local to this pane. Do not resume group input
            // automatically when the user dismisses the question.
            self.stop_broadcast();
            // A program can set its title. Keep it apart from the question,
            // strip directional controls and always show the terminal id.
            let title = if self.scratch_has_keyboard() {
                "Scratch"
            } else {
                self.mirror
                    .active_tab()
                    .map_or("", |tab| tab.title.as_str())
            };
            let title: String = title
                .chars()
                .filter(|&c| !witty_core::git::label_control(c))
                .take(80)
                .collect();
            let name = if title.is_empty() {
                format!("Terminal {}", term.0)
            } else {
                format!("Terminal {} · {title}", term.0)
            };
            let until = self.ctx.input(|i| i.time) + LIMIT.as_secs_f64();
            if self.open_dialog(Dialog::Clipboard(Question {
                term,
                request,
                bytes,
                name,
                until,
                allowed: false,
            })) {
                self.ctx.request_repaint_after(LIMIT);
                return;
            }
        }
        self.send(ClientMsg::ClipboardAnswer {
            request,
            allow: false,
        });
    }

    /// Also called during logic-only frames so hiding a window cannot
    /// keep a pending answer alive.
    pub(super) fn expire_clipboard(&mut self) {
        let Some(Dialog::Clipboard(q)) = self.dialog.as_ref() else {
            return;
        };
        let remaining = q.until - self.ctx.input(|i| i.time);
        if remaining <= 0.0 || !self.clipboard_focus(q.term) {
            self.close_dialog();
        } else {
            // An earlier repaint (for example when the buttons arm)
            // takes the place of our wakeup. Renew it on each pass.
            self.ctx
                .request_repaint_after(Duration::from_secs_f64(remaining));
        }
    }

    /// Puts a program's text on the clipboard: the answer to `request`, or,
    /// with none, a write the settings allow. That leaves any open question be.
    pub(super) fn apply_clipboard(&mut self, term: TerminalId, request: Option<u64>, text: String) {
        let Some(request) = request else {
            if !text.contains('\0') && self.clipboard_focus(term) {
                self.set_clipboard(CopyTarget::Clipboard, text);
            }
            return;
        };
        let Some(Dialog::Clipboard(q)) = self.dialog.as_ref() else {
            return;
        };
        if !q.allowed || q.term != term || q.request != request {
            return;
        }
        let valid = q.bytes == text.len()
            && !text.contains('\0')
            && self.clipboard_focus(term)
            && self.ctx.input(|i| i.time) < q.until;
        self.close_answered_dialog();
        if valid {
            self.set_clipboard(CopyTarget::Clipboard, text);
        }
    }

    pub(super) fn show_clipboard(&mut self, armed: bool, focus_safe: bool) {
        let Some(Dialog::Clipboard(q)) = self.dialog.as_mut() else {
            return;
        };
        let (deny, allow) = dialog_frame::dialog(
            &self.ctx,
            dialog_frame::NARROW,
            |ui| {
                ui.heading(if q.bytes == 0 {
                    "Clear the clipboard?"
                } else {
                    "Replace clipboard text?"
                });
                ui.label(&q.name);
                ui.label(format!(
                    "{} {} · Denied after 15 seconds or on focus loss.",
                    q.bytes,
                    if q.bytes == 1 { "byte" } else { "bytes" }
                ));
            },
            |ui| {
                if !armed {
                    ui.disable();
                }
                let deny = dialog_frame::safe_button(ui, "Deny", focus_safe).clicked();
                let allow = ui
                    .add_enabled(!q.allowed, egui::Button::new("Allow once"))
                    .clicked();
                (deny, allow)
            },
        );
        if deny || (armed && dialog_frame::escape_pressed(&self.ctx)) {
            self.close_dialog();
        } else if allow && armed && !q.allowed {
            q.allowed = true;
            let answer = q.answer(true);
            self.send(answer);
        }
    }
}
