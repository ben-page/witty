//! What the Messages page calls a conversation: its two agents' names, and what tells it from another of the same names.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use egui::{FontId, Galley, Ui};
use witty_protocol::{OverviewView, PartyView};

use super::list::Entry;
use crate::kept_text;
use crate::messages::{Conversation, MessageFeed};
use crate::overview::SCRATCH_TITLE;
use crate::tabs::char_width;

/// What stands between two agents' names.
const BETWEEN: &str = " ↔ ";

/// For each conversation what tells it from the others of the same names: nothing where no other has them, else the
/// first that differs among them all of the programs, the places and the ids.
pub(super) fn details(all: &[Conversation<'_>], view: Option<&OverviewView>) -> Vec<String> {
    let mut same: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for (i, c) in all.iter().enumerate() {
        let (a, b) = (c.a.name.as_str(), c.b.name.as_str());
        same.entry((a.min(b), a.max(b))).or_default().push(i);
    }
    let mut details = vec![String::new(); all.len()];
    let both = |a: &str, b: &str| format!("{a}{BETWEEN}{b}");
    let program = |p: &PartyView| p.agent.to_string();
    let place = |p: &PartyView| place(p, view);
    let id = |p: &PartyView| format!("agent {}", p.id);
    let kinds: [&dyn Fn(&PartyView) -> String; 3] = [&program, &place, &id];
    for rows in same.into_values().filter(|rows| rows.len() > 1) {
        for kind in kinds {
            let mut different = HashSet::new();
            for &i in &rows {
                let [a, b] = [all[i].a, all[i].b].map(|p| (p.name.as_str(), kind(p)));
                details[i] = both(&a.1, &b.1);
                // By name: the two can be the other way round in the next one.
                different.insert(if a <= b { (a, b) } else { (b, a) });
            }
            if different.len() == rows.len() {
                break;
            }
        }
    }
    details
}

/// Where `party`'s terminal is: its workspace, and the number of its tab or that it is the scratch terminal.
fn place(party: &PartyView, view: Option<&OverviewView>) -> String {
    let Some(term) = party.term else {
        return "closed".to_owned();
    };
    for ws in view.iter().flat_map(|v| &v.workspaces) {
        let holds = |t: &witty_protocol::OverviewTab| t.terminals.iter().any(|t| t.view.id == term);
        if let Some(tab) = ws.tabs.iter().position(holds) {
            return format!("{}, tab {}", ws.name, tab + 1);
        }
        if ws.scratch_terminal.iter().any(|t| t.view.id == term) {
            return format!("{}, {SCRATCH_TITLE}", ws.name);
        }
    }
    "elsewhere".to_owned()
}

/// The names of `entry`'s two agents in one line, each cut to its share of `room`; whether anything was cut.
pub(super) fn names(
    ui: &Ui,
    feed: &MessageFeed,
    entry: &Entry,
    font: &FontId,
    room: f32,
) -> (Arc<Galley>, bool) {
    let name = |id| feed.party(id).map_or("", |p| p.name.as_str());
    let (a, b) = (name(entry.a), name(entry.b));
    let key = ("conversation names", a, b, room.to_bits());
    let galley = kept_text::keyed(ui.ctx(), key, font, || {
        let glyph = |c| char_width(ui, c, font);
        let width = |text: &str| text.chars().map(glyph).sum::<f32>();
        let both = room - width(BETWEEN);
        let mut line = String::new();
        crate::elide::elide_into(a, (both - width(b)).max(both / 2.0), glyph, &mut line);
        line.push_str(BETWEEN);
        crate::elide::elide_into(b, (both - width(a)).max(both / 2.0), glyph, &mut line);
        line
    });
    let rest = galley.text().strip_prefix(a);
    let whole = rest.and_then(|r| r.strip_prefix(BETWEEN)) == Some(b);
    (galley, !whole)
}

/// Both names in full.
pub(super) fn whole_names(feed: &MessageFeed, entry: &Entry) -> String {
    let name = |id| feed.party(id).map_or("", |p| p.name.as_str());
    format!("{}{BETWEEN}{}", name(entry.a), name(entry.b))
}
