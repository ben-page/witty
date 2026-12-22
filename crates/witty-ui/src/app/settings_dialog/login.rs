//! Desktop login is a separate, immediate action. Saving or reverting a
//! config draft must never install or remove a desktop file.
use crate::{LoginReply, SettingsPort};

#[derive(Default)]
pub(super) struct Login {
    pending: Option<LoginReply>,
    value: Option<Result<bool, String>>,
    pub(super) change: Option<bool>,
}

impl Login {
    pub(super) fn request(&mut self, port: Option<&dyn SettingsPort>, want: Option<bool>) {
        self.pending = port.and_then(|p| p.login_start(want));
        if self.pending.is_none() && want.is_some() {
            self.value = Some(Err("Settings are unavailable".into()));
        }
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        let Some(rx) = &self.pending else { return };
        self.value = Some(match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(TryRecvError::Disconnected) => Err("Could not check desktop startup".into()),
        });
        self.pending = None;
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui) {
        let Some(value) = &self.value else { return };
        let mut enabled = matches!(value, Ok(true));
        if ui
            .add_enabled(
                self.pending.is_none() && value.is_ok(),
                egui::Checkbox::new(&mut enabled, "Start Witty server at login"),
            )
            .changed()
        {
            self.change = Some(enabled);
        }
        if let Err(message) = value {
            ui.label(message);
        } else {
            ui.small("Applies immediately. Restores workspaces in the background and holds commands for review.");
        }
        ui.separator();
    }
}
