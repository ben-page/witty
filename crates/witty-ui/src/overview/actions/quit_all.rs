//! The list the "Quit and End Everything" confirmation shows.

use witty_protocol::{OverviewTerminal, OverviewView};

use crate::elide::short_name;
use crate::overview::model::{SCRATCH_TITLE, ordered_workspaces, terminal_title};

/// The list the "Quit and End Everything" confirmation shows: every
/// terminal of every workspace, shown and detached, grouped by workspace.
/// Names and titles are cut to `NAME_COLUMNS`.
#[must_use]
pub fn quit_all_text(view: &OverviewView) -> String {
    let mut out =
        String::from("This ends every terminal in every workspace, including detached ones.\n");
    let mut any = false;
    for ws in ordered_workspaces(view) {
        let titles: Vec<String> = ws
            .tabs
            .iter()
            .flat_map(|tab| {
                tab.terminals
                    .iter()
                    .map(|t| line(t, &short_name(&terminal_title(t, &tab.title)).text))
            })
            .chain(ws.scratch_terminal.iter().map(|t| line(t, SCRATCH_TITLE)))
            .collect();
        if titles.is_empty() {
            continue;
        }
        any = true;
        out.push('\n');
        out.push_str(&short_name(&ws.name).text);
        if ws.window.is_none() {
            out.push_str(" (detached)");
        }
        out.push('\n');
        for t in titles {
            out.push_str("  ");
            out.push_str(&t);
            out.push('\n');
        }
    }
    if !any {
        out.push_str("\nThere are no terminals.\n");
    }
    out
}

fn line(t: &OverviewTerminal, title: &str) -> String {
    if t.busy {
        format!("{title} (running)")
    } else {
        title.to_owned()
    }
}
