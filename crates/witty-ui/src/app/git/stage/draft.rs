//! Local, unsent editor state. Conversions to bounded wire fields always keep the entire
//! input or return a visible error.

use super::{Context, Details};
use crate::chrome;
use crate::hover::Hover as _;
use egui::{ScrollArea, TextEdit, Ui};
use witty_core::git::{
    label_control,
    stage::{MAX_IDENT, MAX_MESSAGE},
};
use witty_protocol::{
    WireText,
    review::Oid,
    write::stage::{Author, Commit},
};

#[derive(Default)]
pub(super) struct Draft {
    summary: String,
    body: String,
    custom: bool,
    name: String,
    email: String,
    sign: Option<bool>,
    sign_off: bool,
    amend: Option<Oid>,
    replacement: Option<String>,
}

impl Draft {
    pub(super) fn dirty(&self) -> bool {
        !self.summary.is_empty() || !self.body.is_empty()
    }

    pub(super) fn amending(&self) -> bool {
        self.amend.is_some()
    }

    pub(super) fn defaults(&mut self, data: &Details) {
        self.sign.get_or_insert(data.sign);
        if let Some(text) = &data.loaded {
            self.offer(text);
        }
    }

    pub(super) fn reset(&mut self) {
        self.replacement = None;
        if !self.dirty() {
            *self = Self::default();
        }
    }

    fn load(&mut self, text: &str) {
        let (summary, body) = text.split_once('\n').unwrap_or((text, ""));
        summary.clone_into(&mut self.summary);
        body.strip_prefix('\n')
            .unwrap_or(body)
            .clone_into(&mut self.body);
    }

    pub(super) fn offer(&mut self, text: &str) {
        if self.dirty() {
            self.replacement = Some(text.into());
        } else {
            self.load(text);
        }
    }

    fn replacement(&mut self, ui: &mut Ui, cx: &Context<'_>) {
        if self.replacement.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(cx.c.warn_text, "Replace the current draft?");
                if ui.button("Replace").clicked()
                    && let Some(text) = self.replacement.take()
                {
                    self.load(&text);
                }
                if ui.button("Keep draft").clicked() {
                    self.replacement = None;
                }
            });
        }
    }

    pub(super) fn summary(&mut self, ui: &mut Ui, cx: &Context<'_>) {
        let summary = TextEdit::singleline(&mut self.summary)
            .hint_text("Summary")
            .desired_width(f32::INFINITY)
            .char_limit(MAX_MESSAGE + 1);
        chrome::text_field(ui, cx.c, summary);
    }

    pub(super) fn editor(&mut self, ui: &mut Ui, cx: &Context<'_>) {
        self.replacement(ui, cx);
        self.summary(ui, cx);
        self.body(ui, cx, 170., true);
        if self.summary.len() + self.body.len() + 2 > MAX_MESSAGE {
            ui.colored_label(cx.c.warn_text, "Keep the message within 64 KiB.");
        }
    }
    pub(super) fn body(&mut self, ui: &mut Ui, cx: &Context<'_>, height: f32, modal: bool) {
        ScrollArea::vertical()
            .max_height(height)
            .auto_shrink([false, modal])
            .id_salt("body")
            .show(ui, |ui| {
                let body = TextEdit::multiline(&mut self.body)
                    .hint_text("Description")
                    .desired_rows(if modal { 5 } else { 3 })
                    .desired_width(f32::INFINITY)
                    .char_limit(MAX_MESSAGE + 1);
                chrome::text_field(ui, cx.c, body);
            });
    }

    pub(super) fn amend(&mut self, ui: &mut Ui, cx: &Context<'_>, info: Option<&Details>) {
        let mut amend = self.amending();
        let enabled = amend || (cx.data.head.is_some() && info.is_none_or(|i| !i.protected));
        if ui
            .add_enabled(enabled, egui::Checkbox::new(&mut amend, "Amend"))
            .changed()
        {
            self.amend = if amend { cx.data.head.clone() } else { None };
            if amend
                && !self.dirty()
                && let Some(message) = info.and_then(|i| i.previous_message.as_ref())
            {
                self.load(message);
            }
        }
    }

    pub(super) fn options(&mut self, ui: &mut Ui, cx: &Context<'_>, info: &Details) {
        ui.horizontal_wrapped(|ui| {
            self.amend(ui, cx, Some(info));
            ui.checkbox(&mut self.sign_off, "Sign off")
                .hover_text("Add a Signed-off-by trailer.");
            ui.checkbox(self.sign.get_or_insert(info.sign), "Sign commit")
                .hover_text("Sign using Git’s configured signing key.");
        });
        if info.protected {
            ui.colored_label(
                cx.c.dim,
                "This branch is protected. Change protection in its branch menu to amend.",
            );
        }
        if let Some(head) = &self.amend {
            if Some(head) == cx.data.head.as_ref() {
                ui.label(format!("Replacing {head}"));
            } else {
                ui.colored_label(
                    cx.c.warn_text,
                    "HEAD changed. Turn off Amend and review the new commit.",
                );
            }
        }
    }

    pub(super) fn identity(&mut self, ui: &mut Ui, cx: &Context<'_>, info: &Details) {
        let author = if self.amending() {
            info.previous_author.as_deref().unwrap_or("")
        } else {
            &info.author
        };
        if author.is_empty() || info.committer.is_empty() {
            ui.colored_label(cx.c.warn_text, "Choose a name and email for this commit.");
        } else if !self.custom {
            ui.label(format!("Author   {author}"));
            if author != info.committer.as_str() {
                ui.label(format!("Committer   {}", info.committer));
            }
        }
        ui.checkbox(&mut self.custom, "Use another identity for this commit");
        if self.custom {
            for (value, hint) in [(&mut self.name, "Name"), (&mut self.email, "Email address")] {
                let edit = TextEdit::singleline(value)
                    .hint_text(hint)
                    .char_limit(MAX_IDENT + 1)
                    .desired_width(f32::INFINITY);
                chrome::text_field(ui, cx.c, edit);
            }
            ui.colored_label(
                cx.c.dim,
                "Applies to both author and committer. Git settings stay unchanged.",
            );
        }
    }

    pub(super) fn allowed(&self, cx: &Context<'_>, info: &Details, staged: usize) -> bool {
        let amend = self.amending();
        let author = if amend {
            info.previous_author.as_deref().unwrap_or("")
        } else {
            &info.author
        };
        (if amend {
            !info.protected && self.amend == cx.data.head
        } else {
            staged > 0
        }) && self.replacement.is_none()
            && !self.summary.trim().is_empty()
            && (self.custom || (!author.is_empty() && !info.committer.is_empty()))
            && (self.summary.len() + self.body.len() + usize::from(!self.body.is_empty()) * 2)
                <= MAX_MESSAGE
    }

    pub(super) fn wire(&self) -> Result<Commit, &'static str> {
        let identity = if self.custom {
            let invalid = "Enter a valid name and email address.";
            if self.name.trim().is_empty()
                || !self.email.contains('@')
                || self.email.chars().any(char::is_whitespace)
            {
                return Err(invalid);
            }
            Some(Author {
                name: WireText::try_new(self.name.trim()).map_err(|_| invalid)?,
                email: WireText::try_new(self.email.trim()).map_err(|_| invalid)?,
            })
        } else {
            None
        };
        if self.summary.trim().is_empty() || self.summary.chars().any(label_control) {
            return Err("Enter a single-line summary.");
        }
        let mut message = self.summary.clone();
        if !self.body.is_empty() {
            message.push_str("\n\n");
            message.push_str(&self.body);
        }
        Ok(Commit {
            message: WireText::try_new(message).map_err(|_| "Keep the message within 64 KiB.")?,
            sign: self.sign.unwrap_or(false),
            sign_off: self.sign_off,
            amend: self.amending(),
            identity,
        })
    }
}
