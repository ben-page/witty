//! The modal dialogs: showing the open one (the command palette, a
//! confirmation, the re-run dialog, renaming a tab or a workspace, naming a
//! new workspace, the paste dialog) and
//! carrying out its choice; building the Quit and End Everything
//! confirmation, the re-run dialog for Reopen and for a restored
//! terminal's held command, and the paste dialog.

use std::collections::HashSet;
use std::sync::Arc;

use egui::{Color32, Context, FontId, Galley, Id, Key, Ui};
use jetty_config::Action;
use jetty_protocol::{
    ClientMsg, LaunchSpec, LayoutNode, MAX_PASTE, SessionId, SessionView, TerminalId, WireName,
    WireText, WorkspaceView,
};

use super::activity_view::{AtlasState, atlas_was_reset};
use super::dialog_frame::{self, NARROW, WIDE};
use super::{ClientApp, Confirmed, Dialog, PasteFrom, help};
use crate::consent::{self, ConsentPick};
use crate::menus::session_label;
use crate::palette::{self, PaletteOutcome, PaletteTarget};
use crate::paste_check::{self, PasteKind, PasteReason, visible_controls};
use crate::workspaces::cut_name;
use crate::workspaces::{new_workspace_name, rename_message};

/// The tallest the re-run dialog's command box (and the paste dialog's text)
/// and the consent dialog's addition get, in points (a longer text scrolls).
const RERUN_HEIGHT: f32 = 240.0;

impl ClientApp {
    /// Quit and End Everything, once confirmed.
    fn quit_all(&mut self) {
        if matches!(self.conn_state(), Some(crate::ConnState::Ready)) {
            self.quitting = true;
            self.send(ClientMsg::QuitAll);
        } else {
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Carries out the palette entry the user chose: a row resolves now,
    /// against the window as it is (a built-in as its chord would, a profile,
    /// split or move row as the menus would).
    fn run_palette_target(&mut self, target: &PaletteTarget) {
        let command = target.resolve(&self.window_facts());
        match (command, target) {
            (Some(c), _) => self.run(c),
            // A built-in that cannot act may say why.
            (None, PaletteTarget::Builtin(id)) => self.run_builtin(*id),
            (None, _) => {}
        }
    }

    /// Shows the open command palette and carries out its outcome.
    fn show_palette(&mut self) {
        let Some(Dialog::Palette(slot)) = self.dialog.as_mut() else {
            return;
        };
        // Out of the slot while it is drawn: the facts borrow the whole app.
        let mut p = std::mem::take(slot);
        let chord = self
            .bindings
            .iter()
            .find(|(_, a)| *a == Action::CommandPalette)
            .map(|(c, _)| c);
        let outcome = palette::show(&self.ctx, &mut p, &self.window_facts(), chord);
        if let Some(Dialog::Palette(slot)) = self.dialog.as_mut() {
            *slot = p;
        }
        match outcome {
            PaletteOutcome::Open => {}
            PaletteOutcome::Close => self.close_dialog(),
            PaletteOutcome::Run(target) => {
                // Closed first, so a target that opens a dialog shows it.
                self.close_answered_dialog();
                self.run_palette_target(&target);
            }
        }
    }

    /// Opens the consent request that waited for the open dialog to close.
    fn open_waiting_consent(&mut self) {
        if let Some(v) = self.consent_queue.next(!self.dialog.is_open()) {
            self.open_dialog(Dialog::Consent(ConsentDialog::new(v)));
        }
    }

    /// With no dialog open, asks about the next held command of this window's workspace (see [`held_dialog`]),
    /// once per terminal.
    fn open_held_dialog(&mut self) {
        if self.dialog.is_open() {
            return;
        }
        let busy = |t| self.is_busy(t);
        let Some(d) = self
            .mirror
            .workspace()
            .and_then(|ws| held_dialog(ws, self.mirror.focused(), &self.held_asked, &busy))
        else {
            return;
        };
        if let Dialog::Held { term, .. } = &d {
            self.held_asked.insert(*term);
        }
        self.open_dialog(d);
    }

    /// Shows the open held-command dialog and sends its answer: Run or Don't Run; Cancel leaves the command held. After
    /// Run the terminal may be asked about again: the server keeps the command when a program started meanwhile, and
    /// the prompt comes back once the terminal is idle.
    fn show_held_dialog(&mut self, armed: bool, focus_safe: bool) {
        let Some(Dialog::Held {
            term,
            command,
            label,
        }) = self.dialog.as_ref()
        else {
            return;
        };
        let term = *term;
        match show_rerun(&self.ctx, command, label, HELD_BUTTONS, armed, focus_safe) {
            RerunPick::Open => {}
            RerunPick::Cancel => self.close_dialog(),
            RerunPick::Reopen { run } => {
                if run {
                    self.held_asked.remove(&term);
                }
                self.send(ClientMsg::AnswerHeld { term, run });
                self.close_answered_dialog();
            }
        }
    }

    /// Shows the open paste dialog: Paste (or Paste Raw) confirms ([`Self::confirm_paste`]); Cancel and Escape send
    /// nothing. The user opened it, so it is armed at once.
    fn show_paste_dialog(&mut self, focus_safe: bool) {
        let Some(Dialog::Paste {
            kind,
            question,
            preview,
            ..
        }) = self.dialog.as_ref()
        else {
            return;
        };
        let ok = match kind {
            PasteKind::Plain => "Paste",
            PasteKind::Raw => "Paste Raw",
        };
        match show_paste(&self.ctx, question, preview, ok, focus_safe) {
            PastePick::Open => {}
            PastePick::Cancel => self.close_dialog(),
            PastePick::Paste => self.confirm_paste(),
        }
    }

    /// Paste in the open paste dialog. The held text is checked again (not trimmed again) with its terminal's paste
    /// mode and `[paste]` as they are now, since the program may have changed while the dialog was open. A reason the
    /// question did not show rebuilds the question in place and sends nothing; otherwise the text goes to its
    /// terminal, which returns to its live screen.
    fn confirm_paste(&mut self) {
        let Some(&Dialog::Paste {
            term, kind, from, ..
        }) = self.dialog.as_ref()
        else {
            return;
        };
        let bracketed = self.paste_mode(term, from);
        let Some(Dialog::Paste {
            text,
            reasons,
            question,
            ..
        }) = self.dialog.as_mut()
        else {
            return;
        };
        let now = paste_check::reasons(text.as_str(), kind, bracketed, &self.settings.get().paste);
        if now.iter().any(|r| !reasons.contains(r)) {
            *question = paste_question(kind, &now);
            *reasons = now;
            return;
        }
        let text = text.clone();
        self.send_paste(term, kind, text);
        self.close_answered_dialog();
    }

    /// Opens a dialog that waited for none to be open: a consent request, else a held command's question.
    fn open_waiting_dialog(&mut self) {
        self.open_waiting_consent();
        self.open_held_dialog();
    }

    /// Shows the open dialog if it draws its own frame and carries out its own outcome (the palette, the settings
    /// dialog, a held command's question, the paste dialog); `false` for any other.
    fn show_own_frame_dialog(&mut self, armed: bool, focus_safe: bool) -> bool {
        match self.dialog.as_ref() {
            Some(Dialog::Palette(_)) => self.show_palette(),
            Some(Dialog::Settings(_)) => self.show_settings_dialog(),
            Some(Dialog::Held { .. }) => self.show_held_dialog(armed, focus_safe),
            Some(Dialog::Paste { .. }) => self.show_paste_dialog(focus_safe),
            _ => return false,
        }
        true
    }

    /// Shows the open dialog, if any.
    pub(super) fn dialogs(&mut self) {
        self.open_waiting_dialog();
        // False only for a dialog the user did not open, inside its arming.
        let armed = self.arm_dialog();
        // The first Tab goes to the safe button.
        let focus_safe = self.dialog.is_open() && self.dialog_keyboard_start(armed);
        if self.show_own_frame_dialog(armed, focus_safe) {
            return;
        }
        let Some(dialog) = self.dialog.as_mut() else {
            return;
        };
        let mut close = false;
        // Closed by its own answer (`close` need not be set too): the
        // unanswered duty must not run.
        let mut answered = false;
        let mut send = Vec::new();
        let mut notice = None;
        let mut quit_all = false;
        let mut restart_server = false;
        // New Workspace's Create: the name (`None`: a generated one).
        let mut create_workspace = None;
        let ctx = self.ctx.clone();
        match dialog {
            Dialog::Confirm { text, ok, then } => {
                // A long question (the Overview's Quit and End Everything
                // list) scrolls in the frame, keeping the buttons on screen.
                let body = |ui: &mut Ui| {
                    ui.label(text.as_str());
                };
                let (confirmed, cancel) = dialog_frame::dialog(&ctx, NARROW, body, |ui| {
                    let confirmed = ui.button(*ok).clicked();
                    (confirmed, safe_button(ui, "Cancel", focus_safe).clicked())
                });
                if confirmed {
                    match then {
                        Confirmed::Send(msgs) => send.append(msgs),
                        Confirmed::QuitAll => quit_all = true,
                        Confirmed::RestartServer => restart_server = true,
                    }
                    answered = true;
                } else if cancel || ctx.input(|i| i.key_pressed(Key::Escape)) {
                    close = true;
                }
            }
            // Shown above.
            Dialog::Palette(_)
            | Dialog::Settings(_)
            | Dialog::Held { .. }
            | Dialog::Paste { .. } => {}
            Dialog::Shortcuts(rows) => close = help::show_shortcuts(&ctx, rows),
            Dialog::About => {
                close = help::show_about(&ctx, &mut self.about_icon);
            }
            Dialog::Consent(c) => {
                let p = show_consent(&ctx, c, armed, focus_safe);
                send.extend(consent::reply(&c.view.adapter, p));
                answered = p != ConsentPick::Open;
            }
            Dialog::Rerun {
                session,
                command,
                label,
                launch,
                missing,
            } => match show_rerun(&ctx, command, label, REOPEN_BUTTONS, true, focus_safe) {
                RerunPick::Open => {}
                RerunPick::Cancel => close = true,
                RerunPick::Reopen { run } => {
                    send.push(rerun_choice(*session, run, launch.clone()));
                    notice = missing.as_deref().map(missing_profile_notice);
                    answered = true;
                }
            },
            Dialog::Rename { .. }
            | Dialog::RenameWorkspace { .. }
            | Dialog::NewWorkspace { .. } => {
                if let Some(named) = name_dialog(&ctx, dialog, &mut close) {
                    match named {
                        Named::Send(msg) => send.extend(msg),
                        Named::CreateWorkspace(name) => create_workspace = Some(name),
                    }
                    answered = true;
                }
            }
        }
        for m in send {
            self.send(m);
        }
        if let Some(text) = notice {
            self.show_notice(text);
        }
        if answered {
            self.close_answered_dialog();
        } else if close {
            self.close_dialog();
        }
        if quit_all {
            self.quit_all();
        }
        if restart_server {
            self.restart_server();
        }
        if let Some(name) = create_workspace {
            self.start_new_workspace(name);
        }
    }
}

/// A dialog's safe button, labelled `label`, taking the keyboard focus when
/// `focus` (the dialog's first Tab, see `dialog_slot`).
fn safe_button(ui: &mut Ui, label: &str, focus: bool) -> egui::Response {
    let button = ui.button(label);
    if focus {
        button.request_focus();
    }
    button
}

/// What a confirmed name dialog does.
enum Named {
    /// Send this, if anything (an unchanged workspace name sends nothing).
    Send(Option<ClientMsg>),
    /// Start a new workspace with this name (`None`: a generated one).
    CreateWorkspace(Option<WireName>),
}

/// The open rename or New Workspace dialog for one frame: its answer once
/// confirmed; `None` while it is open or when it closed unanswered (`close`
/// set). Any other dialog: `None`.
fn name_dialog(ctx: &Context, dialog: &mut Dialog, close: &mut bool) -> Option<Named> {
    match dialog {
        Dialog::Rename { tab, text } => {
            let prompt = "Rename tab (leave empty to use the program's title)";
            let title = rename_dialog(ctx, prompt, "Rename", text, close)?;
            Some(Named::Send(Some(ClientMsg::RenameTab {
                tab: *tab,
                title: (!title.is_empty()).then_some(title),
            })))
        }
        Dialog::RenameWorkspace {
            workspace,
            current,
            text,
        } => {
            let name = rename_dialog(ctx, "Rename workspace", "Rename", text, close)?;
            Some(Named::Send(rename_message(*workspace, current, &name)))
        }
        Dialog::NewWorkspace { text } => {
            let prompt = "Name the new workspace (leave empty for a generated name)";
            let name = rename_dialog(ctx, prompt, "Create", text, close)?;
            Some(Named::CreateWorkspace(new_workspace_name(&name)))
        }
        _ => None,
    }
}

/// A name dialog for one frame: `prompt`, the text field (focused), then
/// the `ok` button (Rename, Create; or Enter in the field) and Cancel (or
/// Escape). Sets `close` when the user is done; returns the confirmed name,
/// cut by [`cut_name`] (empty when the field was left empty).
fn rename_dialog(
    ctx: &Context,
    prompt: &str,
    ok: &str,
    text: &mut String,
    close: &mut bool,
) -> Option<WireName> {
    let mut enter = false;
    let body = |ui: &mut Ui| {
        ui.label(prompt);
        let edit = ui.text_edit_singleline(text);
        // Once, when the dialog opens: Tab must be able to leave the field.
        let opening = super::dialog_slot::opening(ui.ctx());
        let focused = Id::unique("jetty-rename-focused");
        if ui.data(|d| d.get_temp::<u64>(focused)) != Some(opening) {
            edit.request_focus();
            ui.data_mut(|d| d.insert_temp(focused, opening));
        }
        enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    };
    let (rename, cancel) = dialog_frame::dialog(ctx, NARROW, body, |ui| {
        let rename = ui.button(ok).clicked();
        (rename, ui.button("Cancel").clicked())
    });
    if rename || enter {
        *close = true;
        Some(cut_name(text))
    } else {
        *close |= cancel || ctx.input(|i| i.key_pressed(Key::Escape));
        None
    }
}

/// The consent dialog: a request, its fixed text, and its addition laid out
/// once (so the up to 16 KiB text is not copied or laid out every frame).
pub(super) struct ConsentDialog {
    /// The request.
    pub(super) view: jetty_protocol::ConsentView,
    heading: String,
    intro: String,
    laid_out: Option<LaidOut>,
}

/// What a galley depends on besides the atlas.
#[derive(PartialEq)]
struct LayoutKey {
    wrap_width: f32,
    ppp: f32,
    font: FontId,
    color: Color32,
}

/// The addition's galley and what it was laid out for.
struct LaidOut {
    key: LayoutKey,
    atlas: AtlasState,
    galley: Arc<Galley>,
}

impl ConsentDialog {
    pub(super) fn new(view: jetty_protocol::ConsentView) -> Self {
        Self {
            heading: consent::heading(&view),
            intro: consent::intro(&view),
            view,
            laid_out: None,
        }
    }

    /// The addition's galley for `ui`'s width, scale, font and color: the
    /// cached one unless one of those changed or egui rebuilt its atlas.
    fn galley(&mut self, ui: &Ui) -> Arc<Galley> {
        let key = LayoutKey {
            font: egui::TextStyle::Monospace.resolve(ui.style()),
            wrap_width: ui.available_width(),
            ppp: ui.pixels_per_point(),
            color: ui.visuals().text_color(),
        };
        if let Some(l) = &self.laid_out
            && l.key == key
            && !atlas_was_reset(Some(l.atlas), AtlasState::of(ui))
        {
            return Arc::clone(&l.galley);
        }
        let galley = ui.painter().layout(
            self.view.addition.as_str().to_owned(),
            key.font.clone(),
            key.color,
            key.wrap_width,
        );
        // Read after the layout: a later fall of the fill ratio means a rebuild.
        self.laid_out = Some(LaidOut {
            key,
            atlas: AtlasState::of(ui),
            galley: Arc::clone(&galley),
        });
        galley
    }
}

/// Shows the consent dialog: the exact path and addition (monospace,
/// selectable, scrolling), then Add, Not now and Never (Escape is Not now).
/// Until `armed` the buttons are drawn disabled and Escape answers nothing.
/// Not now is the safe button, focused when `focus_safe`.
fn show_consent(
    ctx: &Context,
    c: &mut ConsentDialog,
    armed: bool,
    focus_safe: bool,
) -> ConsentPick {
    let body = |ui: &mut Ui| {
        ui.heading(c.heading.as_str());
        ui.add_space(6.0);
        ui.add(egui::Label::new(c.intro.as_str()).wrap());
        ui.add_space(6.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(RERUN_HEIGHT)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let galley = c.galley(ui);
                    ui.add(egui::Label::new(galley).selectable(true));
                });
        });
        ui.add_space(6.0);
        ui.add(egui::Label::new(consent::outro()).wrap());
    };
    let button = dialog_frame::dialog(ctx, WIDE, body, |ui| {
        if !armed {
            ui.disable();
        }
        let mut button = None;
        for (label, p) in [
            ("Add", ConsentPick::Add),
            ("Not now", ConsentPick::NotNow),
            ("Never", ConsentPick::Never),
        ] {
            let safe = focus_safe && p == ConsentPick::NotNow;
            if safe_button(ui, label, safe).clicked() {
                button = Some(p);
            }
        }
        button
    });
    let escape = armed && ctx.input(|i| i.key_pressed(Key::Escape));
    consent::pick(button, escape)
}

/// What the user did in the re-run dialog this frame.
enum RerunPick {
    /// Nothing yet.
    Open,
    /// Cancel or Escape.
    Cancel,
    /// The run button (`run`) or the other one ("Just Reopen", "Don't Run").
    Reopen {
        /// Run the last command again.
        run: bool,
    },
}

/// The re-run dialog's buttons besides Cancel: the one that runs, the other
/// one, and which of them all is safe (takes the first Tab).
#[derive(Clone, Copy)]
struct RerunButtons {
    run: &'static str,
    other: &'static str,
    safe: SafeButton,
}

/// The re-run dialog's safe button.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SafeButton {
    /// The other one: it runs nothing.
    Other,
    /// Cancel: the other one changes something too.
    Cancel,
}

/// The re-run dialog's buttons for Reopen: run, then reopen without running
/// (safe: it runs nothing).
const REOPEN_BUTTONS: RerunButtons = RerunButtons {
    run: "Reopen and Run",
    other: "Just Reopen",
    safe: SafeButton::Other,
};
/// The re-run dialog's buttons for a restored terminal's held command: run it, or drop it (Cancel, which leaves it
/// held, is safe).
const HELD_BUTTONS: RerunButtons = RerunButtons {
    run: "Run",
    other: "Don't Run",
    safe: SafeButton::Cancel,
};

/// Shows the re-run dialog: the question, the whole command in a
/// monospace, wrapped, scrollable box, and its buttons, `run` and `other`
/// then Cancel (Escape is Cancel). Until it is `armed` (a dialog the user did
/// not open, see `dialog_slot`) its buttons are disabled and Escape counts for
/// nothing. The safe button takes the focus when `focus_safe`.
fn show_rerun(
    ctx: &Context,
    command: &str,
    label: &str,
    buttons: RerunButtons,
    armed: bool,
    focus_safe: bool,
) -> RerunPick {
    let body = |ui: &mut Ui| question_and_text(ui, label, command);
    let (run, reopen, cancel) = dialog_frame::dialog(ctx, WIDE, body, |ui| {
        if !armed {
            ui.disable();
        }
        let run = ui.button(buttons.run).clicked();
        let other_safe = focus_safe && buttons.safe == SafeButton::Other;
        let reopen = safe_button(ui, buttons.other, other_safe).clicked();
        let cancel_safe = focus_safe && buttons.safe == SafeButton::Cancel;
        (
            run,
            reopen,
            safe_button(ui, "Cancel", cancel_safe).clicked(),
        )
    });
    if !armed {
        RerunPick::Open
    } else if run || reopen {
        RerunPick::Reopen { run }
    } else if cancel || ctx.input(|i| i.key_pressed(Key::Escape)) {
        RerunPick::Cancel
    } else {
        RerunPick::Open
    }
}

/// The re-run dialog's body, which the paste dialog shares: the question
/// `label`, then `text` in a monospace, wrapped box that scrolls past
/// [`RERUN_HEIGHT`].
fn question_and_text(ui: &mut Ui, label: &str, text: &str) {
    ui.label(label);
    ui.add_space(6.0);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .max_height(RERUN_HEIGHT)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(text).monospace()).wrap());
            });
    });
}

/// What the user did in the paste dialog this frame.
enum PastePick {
    /// Nothing yet.
    Open,
    /// Paste (or Paste Raw).
    Paste,
    /// Cancel or Escape.
    Cancel,
}

/// Shows the paste dialog in the re-run dialog's frame: the `question`, the
/// `preview` in its scroll box, then `ok` (Paste or Paste Raw) and Cancel.
/// Enter presses only a focused button; the first Tab focuses Cancel
/// (`focus_safe`); Escape is Cancel.
fn show_paste(
    ctx: &Context,
    question: &str,
    preview: &str,
    ok: &str,
    focus_safe: bool,
) -> PastePick {
    let body = |ui: &mut Ui| question_and_text(ui, question, preview);
    let (paste, cancel) = dialog_frame::dialog(ctx, WIDE, body, |ui| {
        let paste = ui.button(ok).clicked();
        (paste, safe_button(ui, "Cancel", focus_safe).clicked())
    });
    if paste {
        PastePick::Paste
    } else if cancel || ctx.input(|i| i.key_pressed(Key::Escape)) {
        PastePick::Cancel
    } else {
        PastePick::Open
    }
}

/// The paste dialog for `text` bound for `term`: the question (`Paste this
/// text?`, or for Paste Raw `Paste this text with its control characters?`,
/// then one line per reason) and the preview, built once here.
pub(super) fn paste_dialog(
    term: TerminalId,
    kind: PasteKind,
    from: PasteFrom,
    text: WireText<MAX_PASTE>,
    reasons: Vec<PasteReason>,
) -> Dialog {
    let question = paste_question(kind, &reasons);
    let preview = paste_check::preview(text.as_str());
    Dialog::Paste {
        term,
        kind,
        from,
        text,
        reasons,
        question,
        preview,
    }
}

/// The paste dialog's question for a `kind` paste asked about for `reasons`.
fn paste_question(kind: PasteKind, reasons: &[PasteReason]) -> String {
    let mut question = match kind {
        PasteKind::Plain => "Paste this text?",
        PasteKind::Raw => "Paste this text with its control characters?",
    }
    .to_owned();
    for r in reasons {
        question.push('\n');
        question.push_str(&paste_check::reason_line(r));
    }
    question
}

/// The confirmation Quit and End Everything always shows.
pub(super) fn quit_all_dialog() -> Dialog {
    Dialog::Confirm {
        text: "This ends every terminal in every workspace, including detached ones.".to_owned(),
        ok: "Quit and End Everything",
        then: Confirmed::QuitAll,
    }
}

/// What Reopen does with a recently closed session.
#[derive(Debug, PartialEq)]
pub(super) enum Reopen {
    /// The session has a last command: ask whether to run it again.
    Ask {
        /// The command, as the server reported it.
        command: String,
        /// The session's profile resolved, for starting it again.
        launch: Option<LaunchSpec>,
        /// The profile that no longer exists, if so: the notice waits until
        /// the reopen is sent.
        missing: Option<String>,
    },
    /// Reopen at once with this message.
    Send {
        /// The reopen message.
        msg: ClientMsg,
        /// The profile that no longer exists, if so.
        missing: Option<String>,
    },
}

/// The notice for a reopen whose profile `name` no longer exists.
pub(super) fn missing_profile_notice(name: &str) -> String {
    format!("Profile \"{name}\" no longer exists; reopened a shell instead.")
}

/// What reopening `s` does with its resolved profile `launch`: ask first
/// when it has a last command, else reopen it without running anything.
pub(super) fn reopen_request(
    s: &SessionView,
    launch: Option<LaunchSpec>,
    missing: Option<String>,
) -> Reopen {
    match s.last_command.as_deref() {
        Some(command) if !command.is_empty() => Reopen::Ask {
            command: command.to_owned(),
            launch,
            missing,
        },
        _ => Reopen::Send {
            msg: rerun_choice(s.id, false, launch),
            missing,
        },
    }
}

/// The message for the re-run dialog's choice: "Reopen and Run" (`run`) or
/// "Just Reopen", starting `launch` (the session's profile) when given.
pub(super) fn rerun_choice(session: SessionId, run: bool, launch: Option<LaunchSpec>) -> ClientMsg {
    ClientMsg::ReopenClosed {
        session,
        rerun: run,
        launch,
    }
}

/// The re-run dialog for `s`, showing `command` in full: never cut, with
/// control characters other than newline and tab in caret notation (ESC as
/// `^[`, CR as `^M`), so nothing in it hides what follows.
pub(super) fn rerun_dialog(
    s: &SessionView,
    command: &str,
    launch: Option<LaunchSpec>,
    missing: Option<String>,
) -> Dialog {
    Dialog::Rerun {
        launch,
        missing,
        session: s.id,
        command: visible_controls(command),
        label: format!("Reopen “{}”? Its last command was:", session_label(s)),
    }
}

/// The re-run dialog for the next restored terminal of the active tab of `ws` that holds a command, is not `busy`
/// (running a program) and that this window has not asked about (`asked`): the `focused` terminal first, then the
/// tab's reading order. `None` when there is none.
pub(super) fn held_dialog(
    ws: &WorkspaceView,
    focused: Option<TerminalId>,
    asked: &HashSet<TerminalId>,
    busy: &dyn Fn(TerminalId) -> bool,
) -> Option<Dialog> {
    let tab = ws.tabs.get(usize::try_from(ws.active_tab).ok()?)?;
    let mut order: Vec<TerminalId> = tab
        .layout
        .nodes
        .iter()
        .filter_map(|n| match n {
            LayoutNode::Leaf(t) => Some(*t),
            LayoutNode::Split { .. } => None,
        })
        .collect();
    if let Some(f) = focused.filter(|f| order.contains(f)) {
        order.retain(|t| *t != f);
        order.insert(0, f);
    }
    order
        .into_iter()
        .filter(|t| !asked.contains(t) && !busy(*t))
        .find_map(|t| {
            let command = ws
                .terminals
                .iter()
                .find(|v| v.id == t)?
                .held_command
                .as_deref()
                .filter(|c| !c.is_empty())?;
            Some(Dialog::Held {
                term: t,
                command: visible_controls(command),
                label: format!(
                    "Run this again in “{}”? It was running when Jetty last stopped:",
                    tab.title
                ),
            })
        })
}

#[cfg(test)]
mod tests;
