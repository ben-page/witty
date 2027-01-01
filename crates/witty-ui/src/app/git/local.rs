//! Local action dialogs. The `preferences` form owns profiles, links and programs.
//! The `tests` cover input validation and drafts surviving dismissal.
mod preferences;
#[cfg(test)]
mod tests;
use super::write::{self, Context, Intent};
use crate::hover::Hover as _;
use egui::{Button, TextEdit, Ui};
use witty_core::git::local::{EDGE, MAX_TEXT, Scope, Settings};
use witty_protocol::{
    GitQuery, WirePath,
    review::Oid,
    write::local::{Details, Document, Image, Request, Target, Text},
};

#[derive(Default)]
pub(super) struct State {
    open: bool,
    doc: Option<Document>,
    before: Option<Text>,
    body: String,
    settings: Settings,
    section: preferences::Section,
    issue: String,
    archive: Option<Oid>,
    destination: String,
    images: Option<[Option<Picture>; 2]>,
}
struct Picture {
    image: Image,
    texture: Option<egui::TextureHandle>,
}
fn title(doc: Document) -> &'static str {
    match doc {
        Document::Settings => "Repository settings",
        Document::Ignore => "Edit .gitignore",
        Document::Attributes => "Edit .gitattributes",
    }
}
fn target(cx: &Context<'_>, scope: Scope) -> Option<Target> {
    match scope {
        Scope::Repository => Some(Target::Repository),
        Scope::Commit => cx
            .commit
            .or(cx.data.head.as_ref())
            .cloned()
            .map(Target::Commit),
        Scope::Diff | Scope::File => match cx.selected.as_ref()? {
            GitQuery::File { row, staged } | GitQuery::Working { row, staged, .. } => {
                Some(Target::Working {
                    row: *row,
                    staged: *staged,
                })
            }
            GitQuery::Compare(p) if scope == Scope::Diff => Some(Target::History {
                range: p.range.clone(),
                path: p.path?,
                original: p.original,
            }),
            _ => None,
        },
    }
}
impl State {
    pub(super) fn button(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        ui.separator();
        if self.dirty() {
            if ui.button("Resume unsaved edits…").clicked() {
                ui.close();
                self.open = true;
            }
            return None;
        }
        for doc in [Document::Settings, Document::Ignore, Document::Attributes] {
            if cx.data.bare && doc != Document::Settings {
                continue;
            }
            if ui.button(format!("{}…", title(doc))).clicked() {
                ui.close();
                return Some(Intent::Local(Request::Read(doc)));
            }
        }
        if ui.button("Actions and external diff…").clicked() {
            ui.close();
            self.section = preferences::Section::Actions;
            return Some(Intent::Local(Request::Read(Document::Settings)));
        }
        if ui.button("Issue links…").clicked() {
            ui.close();
            self.section = preferences::Section::Issues;
            return Some(Intent::Local(Request::Read(Document::Settings)));
        }
        let selected = target(cx, Scope::Diff);
        if ui
            .add_enabled(selected.is_some(), Button::new("Compare images…"))
            .disabled_hover_text("Select a changed file in Working Copy or History.")
            .clicked()
        {
            ui.close();
            return Some(Intent::Local(Request::Images(selected?)));
        }
        None
    }

    pub(super) fn archive(&mut self, at: &Oid) {
        self.archive = Some(at.clone());
        self.open = true;
    }
    pub(super) fn active(&self) -> bool {
        self.open
    }
    pub(super) fn dirty(&self) -> bool {
        let original = self.before.as_deref().unwrap_or_default();
        match self.doc {
            None => false,
            Some(Document::Settings) => self.settings.encode().as_deref() != Ok(original),
            Some(_) => self.body != original,
        }
    }
    pub(super) fn reset(&mut self) {
        if self.dirty() {
            self.open = false;
        } else {
            *self = Self::default();
        }
    }
    pub(super) fn details(&mut self, _: u64, d: &Details) {
        self.open = true;
        match d {
            Details::Folder(_) => self.open = false,
            Details::Ignore(before, after) => {
                self.doc = Some(Document::Ignore);
                self.before.clone_from(before);
                self.body = after.to_string();
            }
            Details::Document(doc, body) => {
                self.doc = Some(*doc);
                self.before.clone_from(body);
                body.as_deref()
                    .unwrap_or_default()
                    .clone_into(&mut self.body);
                if *doc == Document::Settings {
                    self.settings = Settings::parse(&self.body).unwrap_or_default();
                }
            }
            Details::Images(pair) => {
                self.images = Some(pair.each_ref().map(|side| {
                    side.clone().map(|image| Picture {
                        image,
                        texture: None,
                    })
                }));
            }
        }
    }
    pub(super) fn finished(&mut self, _: &Request, success: bool) {
        if success {
            *self = Self::default();
        }
    }
    fn save(&self, doc: Document) -> Result<Request, &'static str> {
        let text = if doc == Document::Settings {
            self.settings.encode()?
        } else {
            self.body.clone()
        };
        if text.contains('\0') {
            return Err("Remove NUL bytes before saving.");
        }
        let after = Text::try_new(text).map_err(|_| "Reduce the text to 128 KiB before saving.")?;
        Ok(Request::Save {
            doc,
            before: self.before.clone(),
            after,
        })
    }
    pub(super) fn draw(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        let mut discard = false;
        let cap = if self.archive.is_some() { 520. } else { 800. };
        let (intent, dismiss) = ui
            .push_id(("local", cx.tab), |ui| {
                write::modal(ui, "local", cx.c, cap, |ui, footer| {
                    let fallback = if self.images.is_some() {
                        "Compare images"
                    } else {
                        "Export ZIP"
                    };
                    ui.horizontal_wrapped(|ui| {
                        cx.heading(ui, self.doc.map_or(fallback, title));
                        if self.dirty() {
                            discard = ui.button("Discard edits").clicked();
                        }
                    });
                    cx.show_root(ui);
                    ui.add_space(8.);
                    self.form(ui, cx, footer)
                })
            })
            .inner;
        if discard {
            *self = Self::default();
        } else if dismiss {
            self.reset();
        }
        intent
    }

    fn form(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        footer: &mut write::Footer<'_>,
    ) -> Option<Intent> {
        if let Some(images) = &mut self.images {
            compare(ui, images);
            return None;
        }
        if let Some(commit) = &self.archive {
            ui.monospace(commit.as_str());
            ui.label("Export the tracked contents of this commit to a new ZIP file, up to 15 MiB.");
            ui.label("Destination ZIP file");
            crate::chrome::text_field(
                ui,
                cx.c,
                TextEdit::singleline(&mut self.destination)
                    .hint_text("/absolute/path/archive.zip")
                    .desired_width(f32::INFINITY)
                    .char_limit(4097),
            );
            let path = WirePath::new(crate::home_path::expand(&self.destination, cx.home))
                .filter(|p| witty_core::git::valid_folder(p));
            footer.review(
                "Review export",
                path.map(|path| {
                    Intent::Local(Request::Archive {
                        commit: commit.clone(),
                        path,
                    })
                }),
            );
            return None;
        }
        let doc = self.doc?;
        if doc == Document::Settings {
            if let Some(intent) = self.preferences(ui, cx) {
                return Some(intent);
            }
        } else {
            ui.label("Working file at the repository root. Save leaves the changes unstaged.");
            if doc == Document::Ignore {
                ui.weak("Ignore rules only affect untracked files. Tracked files stay tracked.");
            }
            let edit = TextEdit::multiline(&mut self.body)
                .code_editor()
                .desired_rows(15)
                .desired_width(ui.available_width())
                .char_limit(MAX_TEXT + 1);
            crate::chrome::text_field(ui, cx.c, edit);
        }
        if self.dirty() {
            ui.add_space(8.);
            match self.save(doc) {
                Ok(r) => footer.review("Review changes", Some(Intent::Local(r))),
                Err(e) => {
                    ui.colored_label(cx.c.warn_text, e);
                }
            }
        }
        None
    }
}

fn field(ui: &mut Ui, cx: &Context<'_>, s: &mut String, hint: &str) {
    ui.label(hint);
    crate::chrome::text_field(
        ui,
        cx.c,
        TextEdit::singleline(s)
            .desired_width(ui.available_width())
            .char_limit(4097),
    );
}

fn pixels(image: &Image) -> Option<egui::ColorImage> {
    let [w, h] = image.thumb;
    if w == 0 || h == 0 || w.max(h) > EDGE || image.rgba.len() != (4 * w * h) as usize {
        return None;
    }
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        &image.rgba,
    ))
}
fn compare(ui: &mut Ui, images: &mut [Option<Picture>; 2]) {
    ui.columns(2, |cols| {
        for ((ui, side), name) in cols.iter_mut().zip(images).zip(["Before", "After"]) {
            ui.strong(name);
            if let Some(pic) = side {
                let [w, h] = pic.image.size;
                ui.label(format!("{w} × {h}"));
                if pic.texture.is_none()
                    && let Some(color) = pixels(&pic.image)
                {
                    pic.texture = Some(ui.ctx().load_texture(
                        name,
                        color,
                        egui::TextureOptions::LINEAR,
                    ));
                }
                if let Some(tex) = &pic.texture {
                    ui.add(
                        egui::Image::new(tex)
                            .max_width(ui.available_width())
                            .shrink_to_fit(),
                    );
                } else {
                    ui.label("Invalid preview");
                }
            } else {
                ui.weak("File absent");
            }
        }
    });
}
