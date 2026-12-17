//! The questions a close asks when a program is running ([`close_question`]). Pure.

/// Asked when a program runs in the pane that closes.
pub(crate) const PANE_RUNS: &str = "A program is still running in this pane. Close it?";
/// Asked when a program runs in the tab that closes.
pub(crate) const TAB_RUNS: &str = "A program is still running in this tab. Close it?";
/// Asked when a program runs in a tab that Close Other Tabs closes.
pub(crate) const OTHER_TABS_RUN: &str =
    "A program is still running in another tab. Close the other tabs?";

/// Asked when a close would end a busy scratch terminal.
const SCRATCH_BUSY: &str =
    "A program is still running in the Scratch Terminal. Close the window's last tab and end it?";
/// Asked when both the closed terminals and the scratch terminal are busy.
const BOTH_BUSY: &str = "Programs are still running in this tab and in the Scratch Terminal. \
     Close the window's last tab and end them?";

/// The question for a close that would end a running program: in what it closes (`own`, asked with the command's own
/// `question`), in the scratch terminal that ends with the last tab (`scratch`), or in both.
pub(crate) fn close_question(own: bool, scratch: bool, question: &str) -> &str {
    match (own, scratch) {
        (_, false) => question,
        (false, true) => SCRATCH_BUSY,
        (true, true) => BOTH_BUSY,
    }
}
