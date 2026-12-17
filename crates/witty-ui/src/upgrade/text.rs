//! What an upgrade says: the banners of the new build's window, the overlay and the warnings of an older server's
//! window, and the questions both ask.

/// The banner while this window's upgrade runs.
pub(crate) const UPGRADING: &str =
    "Upgrading Witty to this version: the running server hands its terminals over…";
/// The banner after another upgrade was in progress.
pub(crate) const BUSY: &str =
    "Another window is upgrading Witty now. Try again once it has finished.";

/// How the new server's own report of a failed takeover begins (its `TakeOverResult` text, which the starter
/// prints): the banner says it once.
const NEW_SERVER_SAID: &str = "The new build's server did not take over: ";

/// The banner when the new build could not take over (`line`: the starter's) and the older server still serves.
pub(crate) fn failed_text(line: &str) -> String {
    let why = line.strip_prefix(NEW_SERVER_SAID).unwrap_or(line);
    format!(
        "The new build couldn't take over: {}. The old build keeps running its terminals.",
        why.trim_end_matches('.')
    )
}

/// The question "End Old Terminals…" asks, listing `held`.
pub(crate) fn end_old_question(held: &[String]) -> String {
    let mut q = "End every terminal of the old build and start this version's server?".to_owned();
    if held.is_empty() {
        return q;
    }
    q.push_str(" This ends:\n");
    for command in held {
        q.push_str("  ");
        q.push_str(command);
        q.push('\n');
    }
    q
}

/// The question "Upgrade…" asks.
pub(crate) const UPGRADE_QUESTION: &str = "Upgrade the running Witty to this version? Every terminal \
     keeps running, and every open window reopens as this version.";

/// The text the overlay shows over an older server's window while the upgrade runs.
pub(crate) const OVERLAY_TITLE: &str = "Upgrading Witty…";
/// The overlay's second line.
pub(crate) const OVERLAY_TEXT: &str =
    "This window reopens as the new version. Its terminals keep running.";
/// Said when New Window (or a window the server opens) is asked for after an aborted upgrade.
pub(crate) const NO_NEW_WINDOW: &str =
    "New windows are off: this window's terminals could not move to the new version.";
/// What an aborted upgrade's warning adds to the server's text.
pub(crate) const ABORTED_TAIL: &str =
    "Closing this window ends its terminals, and New Window is off.";
/// The first line of every close's question after an aborted upgrade.
pub(crate) const ABORTED_CLOSE: &str =
    "This window's terminals could not move to the new version, so closing ends them.";
/// Said when the window leaves the overlay because the bound passed.
pub(crate) const UPGRADE_SILENT: &str =
    "The upgrade did not finish in time. This window serves on with the build it runs on.";
/// Said when a message that would leave this window's terminals unseen is held back after an aborted upgrade.
pub(crate) const NO_DETACH: &str = "Moving terminals out of this window is off: they could not move to the new \
     version.";

/// A close's question after an aborted upgrade, listing the tabs (`titles`) that end.
pub(crate) fn close_list(titles: &[String]) -> String {
    let mut q = format!("{ABORTED_CLOSE} This ends:\n");
    for title in titles {
        q.push_str("  ");
        q.push_str(if title.is_empty() {
            "(untitled)"
        } else {
            title
        });
        q.push('\n');
    }
    q
}
