//! Recording a shortcut from the keyboard: the [`ChordRecorder`], which
//! takes the frame's key press before anything else sees it, the
//! [`chord_button`] that starts it and holds the focus while it records, and
//! the [`question_line`] asked under a row before a change that takes a
//! chord from its holder. Owner-based, so any row holding a shortcut (an
//! action's, a profile's) records the same way.

use egui::{
    Align, Button, Context, Event, EventFilter, Label, Layout, Response, RichText, Ui, vec2,
};
use jetty_config::{Action, ShortcutOwner};

use crate::chrome::ChromeColors;
use crate::settings_dialog::recorder::{RecordPress, read_press};

/// What a recording row's chord button says.
pub(super) const PRESS_A_KEY: &str = "Press a key…";

/// The space between a question line's text and its buttons, in points.
const BUTTON_GAP: f32 = 12.0;

/// The keys that move egui's focus, locked to the recording button: Tab,
/// the arrows and Escape act on it, and never move the focus away.
const LOCK_ALL: EventFilter = EventFilter {
    tab: true,
    horizontal_arrows: true,
    vertical_arrows: true,
    escape: true,
};

/// Which shortcut row, if any, is recording, and what it says under it.
#[derive(Debug, Default)]
pub(in crate::app) struct ChordRecorder {
    /// The owner whose row records the next press.
    owner: Option<ShortcutOwner>,
    /// Why the last press could not be the owner's: shown under its row
    /// while it keeps recording.
    refusal: Option<String>,
    /// Whether the recording row's button was drawn, enabled, this frame.
    drawn: bool,
}

impl ChordRecorder {
    /// Starts recording for `owner`'s row; another row's recording ends.
    pub(super) fn start(&mut self, owner: ShortcutOwner) {
        self.owner = Some(owner);
        self.refusal = None;
        self.drawn = true;
    }

    /// Ends recording with no change.
    pub(super) fn cancel(&mut self) {
        self.owner = None;
        self.refusal = None;
    }

    /// The owner whose row is recording.
    pub(super) fn recording(&self) -> Option<ShortcutOwner> {
        self.owner
    }

    /// Keeps recording, saying `why` the last press could not be the
    /// owner's under its row.
    pub(super) fn refuse(&mut self, why: String) {
        if self.owner.is_some() {
            self.refusal = Some(why);
        }
    }

    /// Why the last press could not be the recording owner's.
    pub(super) fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    /// While recording: removes every key, text, copy, cut and paste event
    /// (and the input method's) from this frame's input, so no widget, no
    /// focus move and no Escape-to-close sees them, and returns the first
    /// press, read as a chord. Call it before anything in the dialog draws.
    /// A key held from before (a repeat) records nothing.
    pub(super) fn take_press(&mut self, ctx: &Context) -> Option<(ShortcutOwner, RecordPress)> {
        self.drawn = false;
        let owner = self.owner?;
        let mut press = None;
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                if let Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                } = e
                    && press.is_none()
                {
                    press = Some(read_press(*key, *physical_key, *modifiers));
                }
                !matches!(
                    e,
                    Event::Key { .. }
                        | Event::Text(_)
                        | Event::Copy
                        | Event::Cut
                        | Event::Paste(_)
                        | Event::PasteImage(_)
                        | Event::MiddleClickPaste { .. }
                        | Event::Ime(_)
                )
            });
        });
        press.map(|p| (owner, p))
    }

    /// Ends a recording whose row was not drawn, enabled, since
    /// [`Self::take_press`]: its page was left, the search took the pane,
    /// the filter hid it, or the page became read-only. Call it after the
    /// dialog drew.
    pub(super) fn end_frame(&mut self) {
        if !self.drawn {
            self.cancel();
        }
    }
}

/// The id salt of `owner`'s chord button.
fn owner_salt(owner: ShortcutOwner) -> (u8, usize) {
    match owner {
        ShortcutOwner::Action(a) => (
            0,
            Action::ALL
                .iter()
                .position(|x| *x == a)
                .unwrap_or(usize::MAX),
        ),
        ShortcutOwner::Profile(i) => (1, i),
        // `ShortcutOwner` is `#[non_exhaustive]`: an owner added later
        // shares one salt until it gets its own.
        _ => (2, 0),
    }
}

/// `owner`'s chord button: shows `text`, or [`PRESS_A_KEY`] while it
/// records. A click starts recording (when `enabled`); while it records it
/// holds the focus with Tab, the arrows and Escape locked to it, and a click
/// anywhere else ends it. Disabled, it never records.
pub(super) fn chord_button(
    ui: &mut Ui,
    recorder: &mut ChordRecorder,
    owner: ShortcutOwner,
    text: &str,
    enabled: bool,
) -> Response {
    // A disabled page (a pending Save) disables the button too; an
    // invisible one (egui's sizing pass, which also disables) does not end
    // a recording.
    let enabled = enabled && (ui.is_enabled() || !ui.is_visible());
    let recording = enabled && recorder.recording() == Some(owner);
    let label = if recording { PRESS_A_KEY } else { text };
    let resp = ui
        .push_id(("jetty-settings-chord", owner_salt(owner)), |ui| {
            ui.add_enabled(enabled, Button::new(label).selected(recording))
        })
        .inner;
    if !enabled {
        return resp;
    }
    if recording {
        if resp.clicked_elsewhere() {
            recorder.cancel();
            return resp;
        }
        recorder.drawn = true;
        if !resp.has_focus() {
            resp.request_focus();
        }
        // A no-op until the button had the focus last frame too: asserted
        // every frame it records.
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, LOCK_ALL));
    } else if resp.clicked() {
        recorder.start(owner);
        resp.request_focus();
        ui.ctx().request_repaint();
    } else if resp.has_focus() {
        // Done recording: Tab and the arrows move the focus on again.
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, EventFilter::default()));
    }
    resp
}

/// A question under a row: `text`, wrapped, with the `yes` button and
/// Cancel at its right. `Some(true)` for `yes`, `Some(false)` for Cancel.
pub(super) fn question_line(
    ui: &mut Ui,
    text: &str,
    yes: &str,
    chrome: &ChromeColors,
) -> Option<bool> {
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        let yes = ui.button(yes).clicked();
        let cancel = ui.button("Cancel").clicked();
        let text_w = (ui.available_width() - BUTTON_GAP).max(0.0);
        ui.add_space(BUTTON_GAP);
        ui.allocate_ui_with_layout(vec2(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(text_w);
            ui.add(Label::new(RichText::new(text).color(chrome.text)).wrap());
        });
        if yes {
            Some(true)
        } else if cancel {
            Some(false)
        } else {
            None
        }
    })
    .inner
}
