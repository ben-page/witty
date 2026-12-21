//! New repositories and remote editing. Reject pasted credentials before storing an address.

use super::super::write::Footer;
use super::{ChromeColors, Intent, Name, Request, field};
use crate::chrome;
use crate::home_path::expand;
use egui::{Button, TextBuffer, TextEdit, Ui, text::CharIndex};
use std::{collections::BTreeMap, ops::Range};
use witty_core::git::{label_control, manage::valid_name, remote::valid_url, valid_folder};
use witty_protocol::{WirePath, write::remote::Url};

/// A typed, incomplete address can be edited. Reject obvious secrets at insertion time,
/// including a paste that would otherwise be retained by the text widget's undo history.
struct Address {
    value: String,
    rejected: bool,
}

fn private(value: &str) -> bool {
    if value.contains(['?', '#']) || value.chars().any(label_control) {
        return true;
    }
    if value.starts_with('/') {
        return false;
    }
    let (scheme, rest) = value.split_once("://").unwrap_or(("ssh", value));
    let host = rest.split('/').next().unwrap_or_default();
    let Some((user, tail)) = host.split_once('@') else {
        return false;
    };
    scheme != "ssh" || user.contains([':', '%']) || tail.contains('@')
}

impl TextBuffer for Address {
    fn type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<Self>()
    }
    fn is_mutable(&self) -> bool {
        true
    }
    fn as_str(&self) -> &str {
        &self.value
    }
    fn insert_text(&mut self, text: &str, index: CharIndex) -> usize {
        let mut next = self.value.clone();
        let n = TextBuffer::insert_text(&mut next, text, index);
        if private(&next) {
            self.rejected = true;
            return 0;
        }
        self.value = next;
        n
    }
    fn delete_char_range(&mut self, range: Range<CharIndex>) {
        self.value.delete_char_range(range);
    }
}

fn address(ui: &mut Ui, c: &ChromeColors, input: &mut String, hint: &str, home: Option<&str>) {
    let mut value = Address {
        value: std::mem::take(input),
        rejected: false,
    };
    let edit = TextEdit::singleline(&mut value)
        .desired_width(ui.available_width())
        .char_limit(4097)
        .hint_text(hint);
    chrome::text_field(ui, c, edit);
    *input = value.value;
    if value.rejected {
        ui.colored_label(
            c.warn_text,
            "Use a credential helper or SSH agent. Remove credentials, queries and fragments from the address.",
        );
    } else if !input.is_empty() && !valid_url(&expand(input, home)) {
        ui.colored_label(
            c.warn_text,
            "Use a Git address without credentials or a local path starting with / or ~.",
        );
    }
}

#[derive(Default)]
pub(super) struct New {
    pub source: String,
    pub path: String,
    pub branch: String,
}

impl New {
    pub fn dirty(&self) -> bool {
        !(self.path.is_empty() && self.source.is_empty() && self.branch.is_empty())
    }

    pub fn request(&self, clone: bool, home: Option<&str>) -> Option<Request> {
        let path = expand(&self.path, home);
        if !valid_folder(&path)
            || path.ends_with('/')
            || path.contains("//")
            || path.split('/').any(|part| part == ".git")
            || !self.branch.is_empty() && !valid_name(&self.branch)
        {
            return None;
        }
        let source = if clone {
            let source = expand(&self.source, home);
            if !valid_url(&source) {
                return None;
            }
            Some(Url::try_new(source).ok()?)
        } else {
            None
        };
        Some(Request::New {
            path: WirePath::new(path)?,
            source,
            branch: Name::try_new(&self.branch).ok()?,
        })
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        c: &ChromeColors,
        clone: bool,
        footer: &mut Footer<'_>,
        home: Option<&str>,
    ) -> Option<Intent> {
        if clone {
            ui.label("Clone only from a trusted source. Use Git's credential helper or SSH agent.");
            address(
                ui,
                c,
                &mut self.source,
                "Repository URL or local path",
                home,
            );
        }
        ui.label("Git will create a new folder inside an existing parent.");
        field(ui, c, &mut self.path, "Destination path", 4096);
        field(
            ui,
            c,
            &mut self.branch,
            if clone {
                "Optional branch to check out"
            } else {
                "Initial branch, or leave blank for Git's default"
            },
            1024,
        );
        if !self.branch.is_empty() && !valid_name(&self.branch) {
            ui.colored_label(c.warn_text, "Enter a short branch name.");
        }
        let request = self.request(clone, home);
        let label = if clone {
            "Review clone"
        } else {
            "Review initialization"
        };
        footer.review(label, request.map(Intent::Remote));
        None
    }
}

#[derive(Default)]
pub(super) struct Settings {
    name: String,
    add: String,
    edits: BTreeMap<Name, String>,
}

impl Settings {
    pub fn changed_peer(&mut self) {
        self.edits.retain(|_, draft| !draft.is_empty());
    }

    pub fn added(&mut self) {
        self.name.clear();
        self.add.clear();
    }

    pub fn applied(&mut self, name: &Name) {
        self.edits.remove(name);
    }

    pub fn dirty(&self) -> bool {
        !self.name.is_empty() || !self.add.is_empty() || self.edits.values().any(|s| !s.is_empty())
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        c: &ChromeColors,
        peer: Option<&Name>,
        names: &[Name],
        home: Option<&str>,
    ) -> Option<Intent> {
        ui.weak(
            "Use a local path, HTTPS or SSH address. Keep credentials in a helper or SSH agent.",
        );
        if let Some(name) = peer {
            ui.strong(format!("Update {name}"));
            // Give each peer its own text buffer and widget undo history.
            let edit = self.edits.entry(name.clone()).or_default();
            ui.push_id(("replacement", name), |ui| {
                address(ui, c, edit, "Replacement remote address", home);
            });
            let edit = expand(edit, home);
            if ui
                .add_enabled(valid_url(&edit), Button::new("Review URL change"))
                .clicked()
            {
                return Some(Intent::Remote(Request::Edit {
                    name: name.clone(),
                    url: Url::try_new(edit).ok()?,
                }));
            }
            if ui.button("Remove remote…").clicked() {
                return Some(Intent::Remote(Request::Remove { name: name.clone() }));
            }
            ui.add_space(8.);
        }
        ui.strong("Add remote");
        field(ui, c, &mut self.name, "Remote name", 1024);
        address(ui, c, &mut self.add, "New remote address", home);
        let taken = names.iter().any(|name| {
            name.as_str() == self.name
                || name
                    .strip_prefix(&self.name)
                    .is_some_and(|s| s.starts_with('/'))
                || self
                    .name
                    .strip_prefix(name.as_str())
                    .is_some_and(|s| s.starts_with('/'))
        });
        if taken {
            ui.colored_label(
                c.warn_text,
                "That name conflicts with an existing remote's tracking refs.",
            );
        }
        let url = expand(&self.add, home);
        let ready = !taken && valid_name(&self.name) && valid_url(&url);
        if ui
            .add_enabled(ready, Button::new("Review new remote"))
            .clicked()
        {
            return Some(Intent::Remote(Request::Add {
                name: Name::try_new(&self.name).ok()?,
                url: Url::try_new(url).ok()?,
            }));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credentials_are_rejected_before_the_address_is_stored() {
        let mut a = Address {
            value: String::new(),
            rejected: false,
        };
        for input in [
            "https://secret@server/repo",
            "ssh://user:secret@server/project",
            "https://host/path?token=private",
            "user:password@host:dir",
        ] {
            assert_eq!(a.insert_text(input, CharIndex(0)), 0);
            assert_eq!(a.as_str(), "");
        }
        assert!(a.insert_text("git@host:project/repo", CharIndex(0)) > 0);
    }
}
