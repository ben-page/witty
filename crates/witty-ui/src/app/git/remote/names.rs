//! Index a board once, including remotes whose names contain a slash.
//! Each chooser filters the cached names and paints only visible results.

use super::{ChromeColors, Name};
use crate::chrome;
use crate::hover::Hover as _;
use crate::menus::opens_at_top;
use egui::{Button, Popup, PopupCloseBehavior, ScrollArea, TextEdit, Ui, vec2};
use std::collections::BTreeMap;
use witty_core::git::manage::valid_name;
use witty_protocol::{GitRefKind, GitSnapshot};

#[derive(Default)]
pub(super) struct Index {
    pub peers: Vec<Name>,
    pub branches: Vec<Name>,
    pub tags: Vec<Name>,
    pub current: Option<Name>,
    upstream: Option<(Name, Name)>,
    tracking: BTreeMap<String, Vec<Name>>,
}

impl Index {
    pub fn new(data: &GitSnapshot) -> Self {
        let mut list = Self::default();
        for r in &data.references {
            if !valid_name(&r.name) {
                continue;
            }
            match r.kind {
                GitRefKind::Remote => {
                    list.peers.push(r.name.clone());
                    list.tracking.insert(r.name.to_string(), Vec::new());
                }
                GitRefKind::Branch => {
                    if r.name == data.branch && r.oid == data.head {
                        list.current = Some(r.name.clone());
                    }
                    list.branches.push(r.name.clone());
                }
                GitRefKind::Tag => list.tags.push(r.name.clone()),
                _ => {}
            }
        }
        for r in &data.references {
            if r.kind == GitRefKind::RemoteBranch
                && let Some((peer, name)) = list.split(&r.name)
                && let Some(rows) = list.tracking.get_mut(peer.as_str())
            {
                rows.push(name);
            }
        }
        list.upstream = data
            .upstream
            .as_ref()
            .map(|(name, _, _)| name)
            .or(data.gone.as_ref())
            .and_then(|name| list.split(name));
        list
    }

    fn split(&self, full: &str) -> Option<(Name, Name)> {
        let (i, _) = full
            .rmatch_indices('/')
            .find(|(i, _)| self.tracking.contains_key(&full[..*i]))?;
        let short = &full[i + 1..];
        if !valid_name(short) {
            return None;
        }
        Some((Name::try_new(&full[..i]).ok()?, Name::try_new(short).ok()?))
    }

    pub fn preferred(&self) -> Option<Name> {
        self.upstream
            .as_ref()
            .map(|(peer, _)| peer)
            .or(match self.peers.as_slice() {
                [sole] => Some(sole),
                _ => None,
            })
            .cloned()
    }

    pub fn targets(&self, peer: &str) -> &[Name] {
        self.tracking.get(peer).map_or(&[], Vec::as_slice)
    }

    pub fn destination(&self, peer: &Name, source: &Name) -> String {
        if let Some((upstream, branch)) = &self.upstream
            && upstream == peer
            && self.current.as_ref() == Some(source)
        {
            return branch.to_string();
        }
        source.to_string()
    }
}

#[derive(Default)]
pub(super) struct Picker {
    query: String,
    visible: Option<Vec<usize>>,
}

impl Picker {
    pub fn select(
        &mut self,
        ui: &mut Ui,
        c: &ChromeColors,
        title: &str,
        current: &str,
        values: &[Name],
    ) -> Option<Name> {
        if values.is_empty() {
            return None;
        }
        let caption = if current.is_empty() {
            title.to_owned()
        } else {
            format!("{title} · {current}")
        };
        let response = ui.add(Button::new(&caption).truncate()).hover_text(caption);
        let mut result = None;
        Popup::from_toggle_button_response(&response)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                let window = ui.ctx().content_rect();
                ui.set_width((window.width() - 56.0).clamp(132.0, 410.0));
                // Else its room is its size last frame, and what is in it cannot grow.
                ui.set_max_height(window.height());
                let field = TextEdit::singleline(&mut self.query)
                    .char_limit(256)
                    .hint_text("Filter names")
                    .desired_width(ui.available_width());
                if chrome::text_field(ui, c, field).changed() {
                    self.visible = None;
                }
                let rows = self.visible.get_or_insert_with(|| {
                    let needle = self.query.trim().to_lowercase();
                    values
                        .iter()
                        .enumerate()
                        .filter(|(_, s)| needle.is_empty() || s.to_lowercase().contains(&needle))
                        .map(|(i, _)| i)
                        .collect()
                });
                if rows.is_empty() {
                    ui.weak("No matching names");
                }
                let height = (window.height() * 0.4).clamp(72.0, 300.0);
                let area = ScrollArea::vertical().max_height(height);
                opens_at_top(ui, area).show_rows(ui, 24.0, rows.len(), |ui, range| {
                    for &i in &rows[range] {
                        let Some(name) = values.get(i) else { continue };
                        let item =
                            Button::selectable(current == name.as_str(), name.as_str()).truncate();
                        if ui
                            .add_sized(vec2(ui.available_width(), 24.0), item)
                            .hover_text(name.as_str())
                            .clicked()
                        {
                            result = Some(name.clone());
                            ui.close();
                        }
                    }
                });
            });
        if result.is_some() {
            *self = Self::default();
        }
        result
    }
}
