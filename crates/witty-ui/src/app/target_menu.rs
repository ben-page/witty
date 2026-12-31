//! The rows a pane's right-click menu starts with over a file path or an image:
//! preview it, open it, copy it. The right press decides what they are about, so
//! nothing that changes under the open menu can swap it. Over a path or an image
//! the menu is Witty's even where the program reads the mouse.
//!
//! An image goes to the clipboard as pixels, decoded on a short-lived thread.

use crossbeam_channel::{Receiver, TryRecvError, bounded};
use egui::{Button, ColorImage, Event, LayerId, PointerButton, Pos2, Ui};
use witty_preview::FileKind;
use witty_protocol::{LinkTargetView, TerminalId};

use super::ClientApp;
use super::graphics::Snapshot;
use crate::links::{Hover, has_hidden, push_shown};

#[derive(Default)]
pub(super) struct TargetMenu {
    /// What the last right press was on.
    aimed: Option<Target>,
    /// The image on its way to the clipboard. A newer copy replaces it.
    copying: Option<Receiver<Option<ColorImage>>>,
}

#[derive(Clone)]
enum Target {
    File(Box<Hover>),
    Image(TerminalId, Snapshot),
}

impl Target {
    fn term(&self) -> TerminalId {
        match self {
            Self::File(hover) => hover.term,
            Self::Image(term, _) => *term,
        }
    }
}

/// A row picked from the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pick {
    Preview,
    Open,
    Copy,
}

impl ClientApp {
    /// Takes the target of a right press in this frame. Runs before the pane menus: a tap can
    /// press and release in one frame.
    pub(super) fn aim_target_menu(&mut self, layer: LayerId) {
        let press = self.events.iter().rev().find_map(|e| match e {
            Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed: true,
                ..
            } => Some(*pos),
            _ => None,
        });
        if let Some(pos) = press
            && self.on_panes(pos, layer)
        {
            self.target_menu.aimed = self.target_at(pos);
        }
    }

    fn target_at(&self, pos: Pos2) -> Option<Target> {
        let (term, shown) = self.pane_at(pos)?;
        if !shown.contains(pos) {
            return None;
        }
        if let Some(image) = self.image_at(term, pos) {
            return Some(Target::Image(term, image));
        }
        let cell = self.cell(term, pos)?;
        let cols = self.mirror.term(term)?.grid.cols();
        self.links
            .hover()
            .filter(|h| {
                h.term == term
                    && h.facts.is_some()
                    && matches!(h.link.target, LinkTargetView::File { .. })
                    && h.covers(cell, cols)
            })
            .map(|h| Target::File(Box::new(h.clone())))
    }

    /// Whether the last right press was on a path or an image of `term`.
    pub(super) fn target_menu_in(&self, term: TerminalId) -> bool {
        self.target_menu
            .aimed
            .as_ref()
            .is_some_and(|t| t.term() == term)
    }

    /// Draws the rows for `term`'s menu, with a line below. Returns the row picked.
    pub(super) fn target_rows(&self, ui: &mut Ui, term: TerminalId) -> Option<Pick> {
        let target = self
            .target_menu
            .aimed
            .as_ref()
            .filter(|t| t.term() == term)?;
        let mut picked = None;
        let mut row = |ui: &mut Ui, enabled: bool, text: &str, pick: Pick| {
            if ui.add_enabled(enabled, Button::new(text)).clicked() {
                picked = Some(pick);
            }
        };
        match target {
            Target::File(hover) => {
                if self.previews_file(hover) {
                    row(ui, true, "Open Preview", Pick::Preview);
                }
                let opens = self.refused_for_desktop(hover).is_none()
                    && hover
                        .facts
                        .as_ref()
                        .is_some_and(|f| f.kind != FileKind::Other);
                row(ui, opens, &self.open_row(hover), Pick::Open);
                row(ui, true, "Copy Path", Pick::Copy);
            }
            Target::Image(..) => {
                row(ui, true, "Open Preview", Pick::Preview);
                row(ui, true, "Copy Image", Pick::Copy);
            }
        }
        ui.separator();
        picked
    }

    /// The external action's label: a text file's editor, else the desktop's app for the file.
    fn open_row(&self, hover: &Hover) -> String {
        match (hover.facts.as_ref().map(|f| f.kind), &hover.app) {
            (Some(FileKind::Text), _) => self.editor_label(hover),
            (Some(FileKind::Folder), _) => "Open Folder".into(),
            (_, Some(app)) => {
                let mut label = String::from("Open in ");
                push_shown(&mut label, &app.name);
                label
            }
            _ => "Open Externally".into(),
        }
    }

    pub(super) fn run_target_pick(&mut self, pick: Pick) {
        let Some(target) = self.target_menu.aimed.clone() else {
            return;
        };
        match (pick, target) {
            (Pick::Preview, Target::File(hover)) => self.preview_file(*hover),
            (Pick::Preview, Target::Image(term, image)) => self.preview_image(term, image),
            (Pick::Open, Target::File(hover)) => self.open_link(&hover),
            (Pick::Copy, Target::File(hover)) => self.copy_path(&hover),
            (Pick::Copy, Target::Image(_, image)) => self.copy_image(image),
            (Pick::Open, Target::Image(..)) => {}
        }
    }

    /// Copies the whole path of `hover`'s file, never the shortened one shown. A program's output
    /// names the file, so a path with hidden characters is refused: a pasted line break could run
    /// the rest of the name.
    pub(super) fn copy_path(&mut self, hover: &Hover) {
        if let LinkTargetView::File { path, .. } = &hover.link.target {
            if has_hidden(path) {
                self.show_notice("Not copied: this path has hidden characters or line breaks.");
            } else {
                self.ctx.copy_text(path.to_string());
            }
        }
    }

    pub(super) fn copy_image(&mut self, image: Snapshot) {
        let (done, ready) = bounded(1);
        let ctx = self.ctx.clone();
        // If the thread cannot start or panics, its sender is dropped and the poll says so.
        let started = std::thread::Builder::new()
            .name("witty-copy-image".into())
            .spawn(move || {
                let _ = done.send(image.decode());
                ctx.request_repaint();
            });
        if let Err(e) = started {
            tracing::warn!(error = %e, "image copy unavailable");
        }
        self.target_menu.copying = Some(ready);
        self.ctx.request_repaint();
    }

    /// Puts a decoded image on the clipboard once it is ready.
    pub(super) fn poll_image_copy(&mut self) {
        let Some(ready) = &self.target_menu.copying else {
            return;
        };
        let image = match ready.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(image) => image,
            Err(TryRecvError::Disconnected) => None,
        };
        self.target_menu.copying = None;
        match image {
            Some(image) => self.ctx.copy_image(image),
            None => self.show_notice("Couldn’t copy this image."),
        }
    }
}

#[cfg(test)]
mod tests;
