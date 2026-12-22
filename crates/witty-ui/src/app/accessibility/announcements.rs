//! Polite updates for live output. Navigating history changes the text tree, without
//! replaying old output as speech.

use std::time::Duration;

use egui::accesskit::{Live, Role};
use witty_protocol::{Pos, TerminalId};

const PAUSE: Duration = Duration::from_millis(500);
const MESSAGE_CHARS: usize = 256;

pub(super) struct Screen {
    pub term: TerminalId,
    pub cols: u16,
    pub rows: Vec<(Pos, String)>,
}

#[derive(Default)]
pub(in crate::app) struct Announcer {
    last: Option<Screen>,
    next: f64,
}

impl Announcer {
    pub(super) fn update(&mut self, ctx: &egui::Context, screen: Screen) {
        let now = ctx.input(|input| input.time);
        if let Some(previous) = &self.last
            && previous.term == screen.term
            && previous.cols == screen.cols
            && previous.rows.len() == screen.rows.len()
            && previous.rows.first().map(|(p, _)| p.screen)
                == screen.rows.first().map(|(p, _)| p.screen)
            && previous
                .rows
                .iter()
                .zip(&screen.rows)
                .any(|(a, b)| a.1 != b.1)
        {
            if now < self.next {
                // Compare against the last announced screen again when the burst settles.
                ctx.request_repaint_after(Duration::from_secs_f64(self.next - now));
                return;
            }
            let changed = changes(previous, &screen);
            if !changed.is_empty() {
                let id = egui::Id::unique("witty-terminal-announcement");
                ctx.accesskit_node_builder(id, |node| {
                    node.set_role(Role::Status);
                    node.set_label(changed);
                    node.set_live(Live::Polite);
                });
                self.next = now + PAUSE.as_secs_f64();
            }
        }
        self.last = Some(screen);
    }
}

fn changes(old: &Screen, new: &Screen) -> String {
    // Match cells by logical position so scrolling doesn't read back the retained rows.
    let mut latest = Vec::new();
    for (pos, row) in new.rows.iter().rev() {
        let previous = old
            .rows
            .binary_search_by_key(pos, |(p, _)| *p)
            .ok()
            .map_or("", |index| old.rows[index].1.as_str());
        let added = changed_part(previous, row).trim();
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
    let trailing = old[start..]
        .bytes()
        .rev()
        .zip(new[start..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    &new[start..new.ceil_char_boundary(new.len() - trailing)]
}
