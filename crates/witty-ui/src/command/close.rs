//! The questions a close asks when a program is running ([`CloseQuestion`]). Pure.

/// Asked when a program runs in the pane that closes.
const PANE_RUNS: &str = "A program is still running in this pane. Close it?";
/// Asked when a program runs in the tab that closes.
const TAB_RUNS: &str = "A program is still running in this tab. Close it?";
/// Asked when a program runs in a tab that Close Other Tabs closes.
const OTHER_TABS_RUN: &str = "A program is still running in another tab. Close the other tabs?";

/// Asked when a close would end a busy scratch terminal.
const SCRATCH_BUSY: &str =
    "A program is still running in the Scratch Terminal. Close the window's last tab and end it?";
/// Asked when both the closed terminals and the scratch terminal are busy.
const BOTH_BUSY: &str = "Programs are still running in this tab and in the Scratch Terminal. \
     Close the window's last tab and end them?";

/// What the user chose to close, saved until the server tells us which
/// programs would end. An Overview row may change or vanish in the meantime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CloseQuestion {
    Pane,
    Tab,
    OtherTabs,
    Overview {
        title: String,
        /// The workspace name for a terminal outside this window.
        other_workspace: Option<String>,
    },
}

impl CloseQuestion {
    /// A program runs in the target (`own`), in the scratch terminal
    /// that ends with the last tab (`scratch`), or in both.
    pub(crate) fn text(&self, own: bool, scratch: bool) -> String {
        match (self, scratch) {
            (
                Self::Overview {
                    title,
                    other_workspace: Some(workspace),
                },
                true,
            ) => {
                if own {
                    format!(
                        "\"{title}\" is still running, and so is the Scratch Terminal of {workspace}. Close both?"
                    )
                } else {
                    format!(
                        "\"{title}\" is the last terminal of {workspace}. Closing it also ends the program in its Scratch Terminal. Close it?"
                    )
                }
            }
            (_, true) => if own { BOTH_BUSY } else { SCRATCH_BUSY }.to_owned(),
            (Self::Pane, false) => PANE_RUNS.to_owned(),
            (Self::Tab, false) => TAB_RUNS.to_owned(),
            (Self::OtherTabs, false) => OTHER_TABS_RUN.to_owned(),
            (Self::Overview { title, .. }, false) => {
                format!("\"{title}\" is still running. Close it?")
            }
        }
    }
}
