//! Polite updates for live output. Navigating history changes the text tree, without
//! replaying old output as speech.

use std::rc::Rc;
use std::time::Duration;

use egui::accesskit::{Live, Role};

use super::rows::Row;

const PAUSE: Duration = Duration::from_millis(500);
const MESSAGE_CHARS: usize = 256;

#[derive(Default)]
pub(super) struct Announcer {
    /// The rows when something was last announced, or nothing was left to.
    last: Option<Vec<Rc<Row>>>,
    next: f64,
}

impl Announcer {
    /// Takes the live screen's rows and returns what to announce.
    pub(super) fn update(&mut self, ctx: &egui::Context, rows: &[Rc<Row>]) -> Option<String> {
        let now = ctx.input(|input| input.time);
        let mut message = None;
        if let Some(previous) = &self.last {
            let moved = previous.len() != rows.len()
                || previous.iter().zip(rows).any(|(a, b)| !a.reads_as(b));
            if moved {
                if now < self.next {
                    // Compare against the last announced screen again when the burst settles.
                    ctx.request_repaint_after(Duration::from_secs_f64(self.next - now));
                    return None;
                }
                let changed = changes(previous, rows);
                if !changed.is_empty() {
                    message = Some(changed);
                    self.next = now + PAUSE.as_secs_f64();
                }
            }
        }
        self.last = Some(rows.to_vec());
        message
    }
}

/// Adds `message` to this frame's tree. A reader says it as the node appears.
pub(super) fn announce(ctx: &egui::Context, message: &str) {
    let id = egui::Id::unique("witty-terminal-announcement");
    ctx.accesskit_node_builder(id, |node| {
        node.set_role(Role::Status);
        node.set_label(message);
        node.set_live(Live::Polite);
    });
}

/// What `new` has that `old` has not, its end when it is long.
fn changes(old: &[Rc<Row>], new: &[Rc<Row>]) -> String {
    // Match cells by logical position so scrolling doesn't read back the retained rows.
    let mut latest = Vec::new();
    for row in new.iter().rev() {
        let previous = old
            .binary_search_by_key(&row.pos, |r| r.pos)
            .map_or("", |i| old[i].text.as_str());
        let added = changed_part(previous, &row.text).trim();
        if added.is_empty() {
            continue;
        }
        if !latest.is_empty() {
            latest.push('\n');
        }
        latest.extend(added.chars().rev().take(MESSAGE_CHARS - latest.len()));
        if latest.len() == MESSAGE_CHARS {
            break;
        }
    }
    latest.into_iter().rev().collect()
}

fn changed_part<'a>(old: &str, new: &'a str) -> &'a str {
    let common = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let start = new.floor_char_boundary(common);
    let trailing = old.as_bytes()[start..]
        .iter()
        .rev()
        .zip(new.as_bytes()[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    &new[start..new.ceil_char_boundary(new.len() - trailing)]
}
