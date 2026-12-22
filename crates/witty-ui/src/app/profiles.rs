//! Starting a launch: a new tab, a split or a window from a profile, through
//! the launch [`crate::profiles`] builds.

use witty_protocol::{ClientMsg, LaunchPlace, TerminalId};

use super::ClientApp;
use crate::profiles::{Launch, launch_spec, profile_of, split_launch};

impl ClientApp {
    /// Starts what a launch command asked for.
    pub(super) fn start(&mut self, l: Launch) {
        if matches!(
            l,
            Launch::Split { .. }
                | Launch::Terminal {
                    place: LaunchPlace::Split { .. },
                    ..
                }
        ) {
            self.mirror.restore_panes();
        }
        match l {
            Launch::Terminal {
                profile,
                place,
                cwd_from,
            } => {
                let index = profile.unwrap_or_else(|| self.settings.get().default_profile_index());
                self.launch(index, cwd_from, place);
            }
            Launch::Split {
                term,
                dir,
                cwd_from,
            } => {
                let spec = split_launch(
                    &self.settings.get().profiles,
                    profile_of(self.mirror.workspace(), term),
                    self.settings.get().default_profile_index(),
                    cwd_from,
                    self.profiles.home.as_deref(),
                    self.settings.get().shell_integration.enabled,
                );
                let place = LaunchPlace::Split { term, dir };
                match spec {
                    Ok(spec) => self.send(ClientMsg::Launch { spec, place }),
                    Err(e) => self.show_notice(format!("Not launched: {e}")),
                }
            }
            // Commands run in `ui`, after this frame's `logic`: the next
            // frame asks for the activation token.
            Launch::Window { cwd_from } => self.new_window(cwd_from, None),
        }
    }

    /// Starts the profile at `index` at `place`; a `Current` folder is
    /// `cwd_from`'s. An index the settings no longer have does nothing.
    fn launch(&mut self, index: usize, cwd_from: Option<TerminalId>, place: LaunchPlace) {
        let Some(profile) = self.settings.get().profiles.get(index) else {
            return;
        };
        match launch_spec(
            profile,
            cwd_from,
            self.profiles.home.as_deref(),
            self.settings.get().shell_integration.enabled,
        ) {
            Ok(spec) => self.send(ClientMsg::Launch { spec, place }),
            Err(e) => self.show_notice(format!("Not launched: {e}")),
        }
    }
}
