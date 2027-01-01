//! Keep the server row alongside a filtered view so duplicate folder names cannot retarget actions.

use super::{Context, GitRefKind, Page};
use crate::chrome;
use crate::hover::Hover as _;
use egui::{Button, ScrollArea, TextEdit, Ui, vec2};

#[derive(Default)]
pub(super) struct Picker {
    pub selected: Option<u32>,
    filter: String,
    visible: Option<Vec<u32>>,
    reveal: bool,
}

impl Picker {
    pub fn new(selected: Option<u32>) -> Self {
        Self {
            selected,
            reveal: true,
            ..Self::default()
        }
    }
    fn rows(&self, cx: &Context<'_>, page: Page) -> Vec<u32> {
        let data = cx.data;
        let needle = self.filter.trim().to_lowercase();
        let matches = |s: &str| needle.is_empty() || s.to_lowercase().contains(&needle);
        if page == Page::Worktrees {
            return (0u32..)
                .zip(&data.worktrees)
                .filter(|(_, w)| {
                    matches(&w.path)
                        || matches(&w.branch)
                        || matches(&crate::home_path::shorten(&w.path, cx.home))
                })
                .map(|(i, _)| i)
                .collect();
        }
        (0u32..)
            .zip(&data.references)
            .filter(|(_, r)| {
                let include = if page == Page::Add {
                    matches!(r.kind, GitRefKind::Branch | GitRefKind::RemoteBranch)
                } else {
                    Page::reference(r.kind) == Some(page)
                };
                include && matches(&r.name)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn draw(&mut self, ui: &mut Ui, cx: &Context<'_>, page: Page) -> Option<u32> {
        let hint = if page == Page::Worktrees {
            "Find path or branch"
        } else {
            "Filter names"
        };
        let field = TextEdit::singleline(&mut self.filter)
            .hint_text(hint)
            .char_limit(256)
            .desired_width(ui.available_width());
        if chrome::text_field(ui, cx.c, field).changed() {
            self.visible = None;
            self.reveal = true;
        }
        if self.visible.is_none() {
            self.visible = Some(self.rows(cx, page));
        }
        let rows = self.visible.as_deref()?;
        if rows.is_empty() {
            ui.weak("No matching entries");
            return None;
        }
        if !self.selected.is_some_and(|i| rows.contains(&i)) {
            self.selected = rows.first().copied();
        }
        let height = (ui.ctx().content_rect().height() * 0.20).clamp(62.0, 160.0);
        let mut list = ScrollArea::vertical()
            .id_salt(("management", page))
            .max_height(height);
        if std::mem::take(&mut self.reveal)
            && let Some(pos) = rows.iter().position(|&row| Some(row) == self.selected)
        {
            let offset = f32::from(u16::try_from(pos).unwrap_or_default())
                * (24.0 + ui.spacing().item_spacing.y);
            list = list.vertical_scroll_offset((offset - height * 0.5).max(0.0));
        }
        list.show_rows(ui, 24.0, rows.len(), |ui, visible| {
            for &row in &rows[visible] {
                let text = label(cx, page, row);
                let button = Button::selectable(self.selected == Some(row), &text).truncate();
                if ui
                    .add_sized(vec2(ui.available_width(), 24.0), button)
                    .hover_text(text)
                    .clicked()
                {
                    self.selected = Some(row);
                }
            }
        });
        self.selected
    }
}

fn label(cx: &Context<'_>, page: Page, row: u32) -> String {
    let data = cx.data;
    if page == Page::Worktrees {
        let w = &data.worktrees[row as usize];
        let state = if w.prunable {
            "Missing · "
        } else if w.locked {
            "Locked · "
        } else {
            ""
        };
        return format!(
            "{state}{} · {}",
            w.branch,
            crate::home_path::shorten(&w.path, cx.home)
        );
    }
    let r = &data.references[row as usize];
    if page == Page::Add {
        let kind = if r.kind == GitRefKind::Branch {
            "Local"
        } else {
            "Remote"
        };
        return format!("{kind} · {}", r.name);
    }
    r.name.to_string()
}
