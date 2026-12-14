//! A profile's page's fields, under the heading
//! [`super::profiles_page`] draws: Name, Icon, Command, Starts in,
//! Environment, Shortcut, Agent and A split starts, each a row as the
//! catalogue's are: the changed dot (the field differs from what the file
//! has for the profile; a new profile has none), the label with its hint
//! under it, and the control at the right. A split starts' choices are too
//! wide to sit beside its label, so they go under it.
//!
//! Typed text goes through
//! [`ProfileFields::edit`](crate::settings_dialog::profile_fields::ProfileFields::edit),
//! which keeps it as typed and hands back the profile only when the loader
//! takes it; a refused text shows the loader's message under its row, in
//! a space reserved whether or not there is one, so nothing moves on a key
//! press. Every valid change is one
//! [`Draft::set_profile`](crate::settings_dialog::draft::Draft::set_profile).
//! The Shortcut row shows the shortcut, disabled, over the space its
//! question will take. Every widget that keeps state (a text field, the
//! drop-down, the scroll) has its id salted by the row's [`RowId`], so none
//! follows another profile. While the page is read-only every control is
//! disabled, still drawn.
//!
//! The modules: `rows`, the rows' look; `did`, what the user did in a
//! frame and carrying it out.

use egui::{Align, Button, Layout, ScrollArea, Sense, TextStyle, Ui, vec2};
use jetty_config::{KNOWN_AGENTS, Profile, ProfileCwd, ProfileSplit};

use super::SettingsDialog;
use super::controls::segmented;
use super::drop_down::drop_down;
use super::editors::{LIST_BUTTON_W, list_button, text_input};
use super::page::ROW_PAD;
use crate::chrome::ChromeColors;
use crate::settings_dialog::profile_fields::{ProfileFields, ProfileText};
use crate::settings_dialog::profiles::{RowId, shortcut_texts};
use did::{Did, carry_out};
use rows::{line, message, row, wide_label};

mod did;
mod rows;

/// The space between an environment row's fields and its ×, in points.
const ENV_GAP: f32 = 4.0;
/// The name field's share of an environment row's two fields.
const ENV_NAME_SHARE: f32 = 0.4;

/// The Icon row's hint.
const ICON_HINT: &str = "Up to 4 characters, shown in menus";
/// The Command row's hint.
const COMMAND_HINT: &str = "Program and arguments; blank runs your shell";
/// The Command field's placeholder.
const YOUR_SHELL: &str = "Your shell";
/// The Starts in choices: the file's value and what it shows.
const STARTS_IN: [(&str, &str); 2] = [("current", "This terminal's folder"), ("fixed", "A folder")];
/// The path field's placeholder.
const FOLDER_HINT: &str = "~, ~/… or an absolute path";
/// The folder "A folder" sets: no path is typed under "This terminal's
/// folder".
const HOME: &str = "~";
/// The Environment row's hint.
const ENV_HINT: &str = "Set for this profile's terminals";
/// The control under the environment's rows.
const ADD_VARIABLE: &str = "+ Add variable";
/// A variable's name field's placeholder.
const ENV_NAME: &str = "NAME";
/// A variable's value field's placeholder.
const ENV_VALUE: &str = "value";
/// A variable row's × and what it does.
const REMOVE: (&str, &str) = ("×", "Remove");
/// The Shortcut row's hint.
const SHORTCUT_HINT: &str = "Backspace sets Automatic";
/// The Agent drop-down's entry for no agent.
const NO_AGENT: &str = "None";
/// Why an agent is not offered while a split starts the same profile.
const AGENT_WITH_SAME: &str = "A split starts this profile again, which can't run an agent";
/// The A split starts hint.
const SPLIT_HINT: &str =
    "Automatic: the same profile when it runs your shell, else the default profile";
/// The A split starts choices: the file's value (`auto`: no key) and what
/// it shows.
const SPLITS: [(&str, &str); 3] = [
    ("auto", "Automatic"),
    ("duplicate", "The same profile"),
    ("default", "The default profile"),
];
/// Why "The same profile" is disabled while an agent is set.
const SAME_WITH_AGENT: &str = "A split never starts a second agent";

/// The fields of the profile at `i` (the row `id`), scrolling under the
/// heading; every control disabled unless `editable`. Whether the draft
/// changed.
pub(super) fn fields(
    ui: &mut Ui,
    d: &mut SettingsDialog,
    id: RowId,
    i: usize,
    editable: bool,
    chrome: &ChromeColors,
) -> bool {
    // The shortcut each place gives depends on the shortcut edits too; the
    // fields check against the same settings.
    let candidate = d.draft.candidate();
    let Some(p) = candidate.profiles.get(i) else {
        return false;
    };
    let was = d.draft.profiles().was(id);
    let shortcut = shortcut_texts(&candidate)
        .into_iter()
        .nth(i)
        .unwrap_or_default();
    let mut did = Did::default();
    ScrollArea::vertical()
        .id_salt(("jetty-settings-profile", id))
        .auto_shrink(false)
        .show(ui, |ui| {
            // Clear of the scroll bar.
            ui.set_max_width((ui.available_width() - 12.0).max(0.0));
            ui.add_enabled_ui(editable, |ui| {
                let page = Page { id, p, was, chrome };
                page.draw(ui, &mut d.profile_fields, &shortcut, &mut did);
            });
        });
    editable && carry_out(ui, d, (id, i), &candidate, did)
}

/// What every row of one profile's page draws from.
struct Page<'a> {
    /// The profile's row.
    id: RowId,
    /// The profile, as the draft has it.
    p: &'a Profile,
    /// The profile as the file has it; `None` for a new one.
    was: Option<&'a Profile>,
    /// The dialog's colours.
    chrome: &'a ChromeColors,
}

impl Page<'_> {
    /// Whether the field `differs` from the file's profile: a new profile
    /// has no dots.
    fn dot(&self, differs: impl Fn(&Profile) -> bool) -> bool {
        self.was.is_some_and(differs)
    }

    /// Every row, in order.
    fn draw(&self, ui: &mut Ui, fields: &mut ProfileFields, shortcut: &str, did: &mut Did) {
        let p = self.p;
        for (which, label, hint, placeholder) in [
            (ProfileText::Name, "Name", None, ""),
            (ProfileText::Icon, "Icon", Some(ICON_HINT), ""),
            (
                ProfileText::Command,
                "Command",
                Some(COMMAND_HINT),
                YOUR_SHELL,
            ),
        ] {
            let dot = match which {
                ProfileText::Name => self.dot(|w| w.name != p.name),
                ProfileText::Icon => self.dot(|w| w.icon != p.icon),
                _ => self.dot(|w| w.command != p.command),
            };
            let problem = row(ui, label, hint, dot, self.chrome, |ui| {
                line(ui, |ui| {
                    self.text(ui, fields, which, placeholder, true, did)
                })
            });
            message(ui, problem.as_deref(), self.chrome);
        }
        self.starts_in(ui, fields, did);
        self.environment(ui, fields, did);
        let dot = self.dot(|w| w.shortcut != p.shortcut);
        row(
            ui,
            "Shortcut",
            Some(SHORTCUT_HINT),
            dot,
            self.chrome,
            |ui| {
                line(ui, |ui| ui.add_enabled(false, Button::new(shortcut)));
            },
        );
        // The space the shortcut's question or refusal will take: a line
        // with buttons.
        let h = ui.text_style_height(&TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
        let h = h.max(ui.spacing().interact_size.y);
        ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        ui.add_space(ROW_PAD);
        let dot = self.dot(|w| w.agent != p.agent);
        row(ui, "Agent", None, dot, self.chrome, |ui| {
            line(ui, |ui| self.agent(ui, did));
        });
        ui.add_space(ROW_PAD);
        self.split(ui, did);
    }

    /// The text field of `which`, drawn from `fields`; enabled only while
    /// `enabled`. Records typed text in `did`; the field's problem.
    fn text(
        &self,
        ui: &mut Ui,
        fields: &mut ProfileFields,
        which: ProfileText,
        placeholder: &str,
        enabled: bool,
        did: &mut Did,
    ) -> Option<String> {
        let f = fields.text(self.id, which, self.p);
        let problem = f.problem().is_some();
        let salt = ("jetty-profile-field", self.id, which);
        let typed = ui
            .add_enabled_ui(enabled, |ui| {
                text_input(ui, salt, f.text(), problem, placeholder, self.chrome)
            })
            .inner;
        if let Some(text) = typed {
            did.typed = Some((which, text, problem));
        }
        f.problem().map(str::to_owned)
    }

    /// Starts in: the choice, and under it the path field, disabled under
    /// "This terminal's folder", then the path's message.
    fn starts_in(&self, ui: &mut Ui, fields: &mut ProfileFields, did: &mut Did) {
        let fixed = matches!(self.p.cwd, ProfileCwd::Fixed(_));
        let now = if fixed {
            STARTS_IN[1].0
        } else {
            STARTS_IN[0].0
        };
        let dot = self.dot(|w| w.cwd != self.p.cwd);
        let problem = row(ui, "Starts in", None, dot, self.chrome, |ui| {
            line(ui, |ui| {
                let picked = segmented(ui, &STARTS_IN, now, None, self.chrome);
                if let Some(choice) = picked.filter(|c| *c != now) {
                    let mut p = self.p.clone();
                    p.cwd = if choice == STARTS_IN[0].0 {
                        ProfileCwd::Current
                    } else {
                        ProfileCwd::Fixed(HOME.to_owned())
                    };
                    did.picked = Some(p);
                }
            });
            line(ui, |ui| {
                self.text(ui, fields, ProfileText::Folder, FOLDER_HINT, fixed, did)
            })
        });
        message(ui, problem.as_deref(), self.chrome);
    }

    /// Environment: a row per variable (its name, its value and ×), a bad
    /// row's fields bordered in the error colour, then `+ Add variable`,
    /// then the block's message.
    fn environment(&self, ui: &mut Ui, fields: &mut ProfileFields, did: &mut Did) {
        let env = fields.env(self.id, self.p);
        let dot = self.dot(|w| w.env != self.p.env);
        row(ui, "Environment", Some(ENV_HINT), dot, self.chrome, |ui| {
            for (n, (name, value)) in env.rows().iter().enumerate() {
                let bad = env.bad_rows().contains(&n);
                line(ui, |ui| self.variable(ui, n, (name, value), bad, did));
            }
            if ui.button(ADD_VARIABLE).clicked() {
                did.env_add = true;
            }
        });
        message(ui, env.problem(), self.chrome);
    }

    /// The variable row `n`, right to left: ×, the value field, the name
    /// field.
    fn variable(
        &self,
        ui: &mut Ui,
        n: usize,
        (name, value): (&str, &str),
        bad: bool,
        did: &mut Did,
    ) {
        ui.spacing_mut().item_spacing.x = ENV_GAP;
        let fields_w = (ui.available_width() - LIST_BUTTON_W - 2.0 * ENV_GAP).max(0.0);
        let name_w = fields_w * ENV_NAME_SHARE;
        ui.scope(|ui| {
            ui.spacing_mut().button_padding.x = 4.0;
            let (glyph, says) = REMOVE;
            if list_button(ui, glyph, says, says, true, name).clicked() {
                did.env_remove = Some(n);
            }
        });
        let h = ui.spacing().interact_size.y;
        for (is_name, text, placeholder, w) in [
            (false, value, ENV_VALUE, fields_w - name_w),
            (true, name, ENV_NAME, name_w),
        ] {
            let salt = ("jetty-profile-env", self.id, n, is_name);
            let typed = ui
                .allocate_ui_with_layout(vec2(w, h), Layout::left_to_right(Align::Center), |ui| {
                    text_input(ui, salt, text, bad, placeholder, self.chrome)
                })
                .inner;
            if let Some(text) = typed {
                did.env_typed = Some((n, is_name, text));
            }
        }
    }

    /// The Agent drop-down: None, then each agent Jetty knows, then an id
    /// it does not (the profile's, or the file's while it is another),
    /// shown as is. While a split starts the same profile, only None is
    /// enabled.
    fn agent(&self, ui: &mut Ui, did: &mut Did) {
        let now = self.p.agent.as_deref();
        let shown = now.map_or(NO_AGENT, |a| {
            KNOWN_AGENTS
                .iter()
                .find(|(id, _)| *id == a)
                .map_or(a, |(_, name)| name)
        });
        let same = self.p.split == Some(ProfileSplit::Duplicate);
        let salt = ("profile-agent", self.id);
        let picked = drop_down(ui, salt, shown, self.chrome, |ui| {
            let mut picked = None;
            if ui.selectable_label(now.is_none(), NO_AGENT).clicked() {
                picked = Some(None);
            }
            // Built only while the list is open.
            let unknown = |a: &&str| !KNOWN_AGENTS.iter().any(|(id, _)| id == a);
            let was = self.was.and_then(|w| w.agent.as_deref()).filter(unknown);
            let mut entries: Vec<(&str, &str)> = KNOWN_AGENTS.to_vec();
            for other in now.filter(unknown).into_iter().chain(was) {
                if !entries.iter().any(|(id, _)| *id == other) {
                    entries.push((other, other));
                }
            }
            for (id, name) in entries {
                let entry = Button::selectable(now == Some(id), name);
                let resp = ui
                    .add_enabled(!same, entry)
                    .on_disabled_hover_text(AGENT_WITH_SAME);
                if resp.clicked() {
                    picked = Some(Some(id));
                }
            }
            picked
        });
        if let Some(agent) = picked.filter(|a| *a != now) {
            let mut p = self.p.clone();
            p.agent = agent.map(str::to_owned);
            did.picked = Some(p);
        }
    }

    /// A split starts, its choices under its label: "The same profile" is
    /// disabled while an agent is set.
    fn split(&self, ui: &mut Ui, did: &mut Did) {
        let now = match self.p.split {
            None => SPLITS[0].0,
            Some(ProfileSplit::Duplicate) => SPLITS[1].0,
            Some(_) => SPLITS[2].0,
        };
        let disabled = self
            .p
            .agent
            .is_some()
            .then_some((SPLITS[1].0, SAME_WITH_AGENT));
        let dot = self.dot(|w| w.split != self.p.split);
        let width = ui.available_width();
        wide_label(ui, "A split starts", SPLIT_HINT, dot, self.chrome);
        ui.add_space(4.0);
        // Under the label, ending where the other controls end.
        ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Max), |ui| {
            line(ui, |ui| {
                let picked = segmented(ui, &SPLITS, now, disabled, self.chrome);
                if let Some(choice) = picked.filter(|c| *c != now) {
                    let mut p = self.p.clone();
                    p.split = match choice {
                        "duplicate" => Some(ProfileSplit::Duplicate),
                        "default" => Some(ProfileSplit::Default),
                        _ => None,
                    };
                    did.picked = Some(p);
                }
            });
        });
        ui.add_space(ROW_PAD);
    }
}
