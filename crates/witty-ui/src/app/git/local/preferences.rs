//! Fields belong to the editor draft. Run actions only from saved definitions.
use super::{Context, Intent, Request, Scope, State, field, target};
use crate::hover::Hover as _;
use egui::{Button, TextEdit, Ui};
use witty_core::git::{local::Tool, stage::Author};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    Profiles,
    Actions,
    Issues,
}

impl State {
    pub(super) fn preferences(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        ui.horizontal_wrapped(|ui| {
            super::super::write::mode(
                ui,
                &mut self.section,
                Section::Profiles,
                "Identity profiles",
            );
            super::super::write::mode(ui, &mut self.section, Section::Actions, "Actions and diff");
            super::super::write::mode(ui, &mut self.section, Section::Issues, "Issue links");
        });
        ui.add_space(8.);
        ui.weak("Saved in Witty for this repository and all its worktrees.");
        match self.section {
            Section::Profiles => {
                self.profiles(ui, cx);
                None
            }
            Section::Actions => self.tools(ui, cx),
            Section::Issues => self.links(ui, cx),
        }
    }
    fn profiles(&mut self, ui: &mut Ui, cx: &Context<'_>) {
        ui.label("Use this identity for new commits in Witty. Amend keeps the original author unless you override it in the editor.");
        let selected = &mut self.settings.active;
        ui.radio_value(selected, None, "Use Git defaults");
        let mut remove = None;
        for (i, p) in self.settings.profiles.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.radio_value(selected, Some(i), format!("Profile {}", i + 1));
                    if ui.button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
                field(ui, cx, &mut p.name, "Name");
                field(ui, cx, &mut p.email, "Email address");
            });
        }
        if let Some(index) = remove {
            self.settings.profiles.remove(index);
            *selected = selected
                .filter(|i| *i != index)
                .map(|i| if i > index { i - 1 } else { i });
        }
        if self.settings.profiles.len() < 32 && ui.button("Add profile").clicked() {
            self.settings.profiles.push(Author {
                name: String::new(),
                email: String::new(),
            });
        }
    }
    fn links(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        ui.label("Issue URL · replace the issue number with {id}");
        field(
            ui,
            cx,
            &mut self.settings.issues,
            "https://example.org/issues/{id}",
        );
        if self.settings.issues.is_empty() {
            return None;
        }
        if let Some(commit) = cx
            .commit
            .or(cx.data.head.as_ref())
            .and_then(|id| cx.data.commits.iter().find(|c| &c.oid == id))
        {
            ui.label(commit.subject.as_str());
            ui.horizontal_wrapped(|ui| {
                for item in commit.subject.split('#').skip(1).take(12) {
                    let number = &item[..item.bytes().take_while(u8::is_ascii_digit).count()];
                    if self.settings.issue(number).is_some()
                        && ui.button(format!("#{number}")).clicked()
                    {
                        number.clone_into(&mut self.issue);
                    }
                }
            });
        }
        field(ui, cx, &mut self.issue, "Issue number");
        let url = self.settings.issue(&self.issue)?;
        ui.monospace(&url);
        ui.button("Open issue in browser")
            .clicked()
            .then_some(Intent::Issue(url))
    }
    fn tools(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        ui.weak("Choose installed programs you trust. Do not store credentials in arguments. Save changes before running.");
        let saved = (!self.dirty()).then_some(self.before.as_ref()).flatten();
        let mut remove = None;
        let mut intent = None;
        for (index, t) in (0u32..).zip(&mut self.settings.tools) {
            ui.push_id(index, |ui| {
                ui.add_space(8.);
                ui.horizontal_wrapped(|ui| {
                    ui.strong(if t.name.is_empty() {
                        "New action"
                    } else {
                        &t.name
                    });
                    ui.weak(t.scope.name());
                    let selection = target(cx, t.scope);
                    if ui
                        .add_enabled(
                            saved.is_some() && selection.is_some(),
                            Button::new("Review and run"),
                        )
                        .disabled_hover_text(
                            "Save the action, then select its required file or commit.",
                        )
                        .clicked()
                        && let (Some(settings), Some(target)) = (saved, selection)
                    {
                        intent = Some(Intent::Local(Request::Run {
                            settings: settings.clone(),
                            index,
                            target,
                        }));
                    }
                    if ui.button("Remove").clicked() {
                        remove = Some(index as usize);
                    }
                });
                egui::CollapsingHeader::new("Edit action")
                    .default_open(t.name.is_empty())
                    .show(ui, |ui| edit(ui, cx, t));
            });
        }
        if let Some(i) = remove {
            self.settings.tools.remove(i);
        }
        if self.settings.tools.len() < 32 {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Add action").clicked() {
                    self.settings.tools.push(Tool::default());
                }
                if ui.button("Add external diff").clicked() {
                    self.settings.tools.push(Tool {
                        scope: Scope::Diff,
                        arguments: "{old}\n{new}".into(),
                        ..Default::default()
                    });
                }
            });
        }
        intent
    }
}
fn edit(ui: &mut Ui, cx: &Context<'_>, tool: &mut Tool) {
    field(ui, cx, &mut tool.name, "Action name");
    field(ui, cx, &mut tool.program, "Absolute executable path");
    ui.horizontal_wrapped(|ui| {
        for scope in Scope::ALL {
            ui.selectable_value(&mut tool.scope, scope, scope.name());
        }
    });
    ui.label("One argument per line. Use {root} for the checkout directory. No shell expansion or quoting.");
    ui.weak(match tool.scope{
        Scope::Repository=>"Runs in this checkout.",
        Scope::Commit=>"Include {commit} for the selected commit or HEAD.",
        Scope::File=>"Include {path} for the absolute path of a working file.",
        Scope::Diff=>"Include {old} and {new} for private copies. An absent side is empty. Use a program that waits until its window closes.",
    });
    ui.add(
        TextEdit::multiline(&mut tool.arguments)
            .code_editor()
            .desired_rows(3)
            .desired_width(ui.available_width())
            .char_limit(131_073),
    );
}
