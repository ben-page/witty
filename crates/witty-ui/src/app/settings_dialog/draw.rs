//! Drawing the settings dialog: the frame, and a sidebar of categories under
//! the search box. The right pane listing the selected category's settings (or
//! the search's matches from every category) is [`super::page`], and each
//! row's control is [`super::controls`].
//!
//! Showing a frame never edits the draft: a control's value reaches the
//! draft only when the user changed it.

use std::cell::Cell;

use egui::{
    Align, Color32, Context, Frame, Id, Key, Layout, Modifiers, Popup, Response, Role, ScrollArea,
    Sense, Stroke, StrokeKind, TextEdit, Ui, WidgetInfo, pos2, vec2,
};
use witty_config::{Category, ShortcutOwner};

use super::page::{PaneOutcome, pane};
use super::profile_page::on_shortcut_press;
use super::shortcuts_page::on_press;
use super::{SettingsDialog, prompt};
use crate::app::dialog_frame;
use crate::chrome::{ChromeColors, EDGE_W, text_field};
use crate::hover::Hover as _;
use crate::settings_state::SettingsFileError;

/// What the user did in the settings dialog this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum SettingsOutcome {
    /// Nothing that needs the window: still open.
    Open,
    /// An edit to the draft: the window previews it.
    Changed,
    /// Save.
    Save,
    /// Cancel, or Escape.
    Cancel,
    /// Discard on the "Discard changes?" prompt.
    Discard,
    /// Open config.toml.
    OpenConfig,
}

/// The dialog's size cap, in points (never more than 90% of the window).
const CAP: egui::Vec2 = egui::vec2(760.0, 520.0);
/// The sidebar's width, in points.
pub(super) const SIDEBAR_W: f32 = 190.0;
/// The space between the sidebar's pills and the right pane, in points.
pub(super) const SIDEBAR_GAP: f32 = 16.0;
/// A category pill's height, in points.
const PILL_H: f32 = 28.0;
/// The corner radius of pills and the well, in points.
pub(super) const RADIUS: u8 = 6;
/// The well's padding around the page, in points: the rows keep it from the
/// well's edge, and the scroll bar sits inside it.
pub(super) const WELL_PAD: i8 = 12;
/// A page title's size, in points.
pub(super) const TITLE_PT: f32 = 17.0;

/// Shows the settings dialog for one frame and says what the user did.
/// While a shortcut row records, the frame's key press is its, and nothing
/// else sees it. Escape is Cancel, unless it closes an open drop-down or a
/// row's open question, or a text field had the focus as the frame began:
/// the field lets go of it (egui's own; a number being typed is abandoned),
/// and the search box also clears. On the "Discard changes?" prompt Escape
/// is Keep editing.
/// `save_pending` disables Save (any Save of the window's, this dialog's or
/// an earlier one's), as does a text field whose text has a problem, on any
/// page or profile's page ([`SettingsDialog::field_problem`], which its
/// hover says); the pages are read-only while this dialog's own Save is
/// pending.
/// `reload_errors` are the config file's errors at the last load, listed
/// above the pages.
pub(in crate::app) fn show_settings(
    ctx: &Context,
    d: &mut SettingsDialog,
    save_pending: bool,
    chrome: &ChromeColors,
    reload_errors: &[SettingsFileError],
) -> SettingsOutcome {
    // A recording row takes the press before anything draws: no widget,
    // focus move or Escape-to-close sees it.
    let mut changed = d
        .recorder
        .take_press(ctx)
        .is_some_and(|(owner, press)| match owner {
            ShortcutOwner::Profile(i) => on_shortcut_press(d, i, press),
            _ => on_press(d, owner, press),
        });
    // A profile field's text another edit made valid reaches the draft first.
    changed |= d.recheck_profile_fields();
    // Escape that closes a drop-down is the drop-down's.
    let popup_open = Popup::is_any_open(ctx);
    let asking = d.confirm_discard;
    // Escape under a row's open question is its Cancel: the dialog stays.
    if !asking && !popup_open && d.open_question().is_some() && dialog_frame::escape_pressed(ctx) {
        d.take_question();
        ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    }
    // A text field focused as the frame began takes Escape. egui lets go
    // of the focus for Escape before anything is drawn, so the field is the
    // text field focused when the last frame was drawn, if egui still held
    // its focus as this frame began (it drops a field no longer drawn). The
    // key is not consumed: a number being typed reads it to abandon the
    // text.
    let field_took = !asking
        && !popup_open
        && dialog_frame::plain_escape_pressed(ctx)
        && d.text_focus
            .is_some_and(|id| ctx.memory(|m| m.had_focus_last_frame(id)));
    if field_took && d.text_focus == Some(search_id()) {
        d.query.clear();
    }
    let mut open_config = false;
    let mut page_open_config = false;
    // Why a field holds Save back, as the body leaves it: the buttons are
    // drawn after it, in the same frame.
    let problem = Cell::new(d.field_problem());
    let body = |ui: &mut Ui| {
        if asking {
            prompt::discard_question(ui, chrome);
        } else {
            let did = body(ui, d, chrome, reload_errors);
            changed |= did.changed;
            page_open_config = did.open_config;
            problem.set(d.field_problem());
        }
    };
    let left = |ui: &mut Ui| {
        if !asking {
            open_config = ui.button("Open config.toml").clicked();
        }
    };
    let (first, second) = dialog_frame::sized(ctx, CAP, body, left, |ui| {
        if asking {
            let keep = ui.button("Keep editing").clicked();
            (keep, ui.button("Discard").clicked())
        } else {
            let cancel = ui.button("Cancel").clicked();
            let problem = problem.take();
            let save = ui
                .add_enabled_ui(!save_pending && problem.is_none(), |ui| {
                    dialog_frame::primary_button(ui, "Save", chrome)
                })
                .inner;
            let save = match problem {
                Some(why) => save.disabled_hover_text(why),
                None => save,
            };
            (cancel, save.clicked())
        }
    });
    // A recording row no longer drawn (another page, the search) ends.
    d.recorder.end_frame();
    d.text_focus = ctx
        .memory(egui::Memory::focused)
        .filter(|_| ctx.text_edit_focused());
    let escape = !popup_open && !field_took && dialog_frame::escape_pressed(ctx);
    if asking {
        if second {
            return SettingsOutcome::Discard;
        }
        if first || escape {
            d.confirm_discard = false;
        }
        return SettingsOutcome::Open;
    }
    if second {
        SettingsOutcome::Save
    } else if first || escape {
        SettingsOutcome::Cancel
    } else if open_config || page_open_config {
        SettingsOutcome::OpenConfig
    } else if changed {
        SettingsOutcome::Changed
    } else {
        SettingsOutcome::Open
    }
}

/// The sidebar and the right pane, side by side: the sidebar on the dialog's
/// fill, the pane's page in a rounded well under the notices. What the user
/// did in the pane.
fn body(
    ui: &mut Ui,
    d: &mut SettingsDialog,
    chrome: &ChromeColors,
    reload_errors: &[SettingsFileError],
) -> PaneOutcome {
    let height = ui.available_height();
    let mut did = PaneOutcome::default();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let side = vec2(SIDEBAR_W, height);
        ui.allocate_ui_with_layout(side, Layout::top_down(Align::Min), |ui| {
            ui.set_min_size(vec2(SIDEBAR_W - SIDEBAR_GAP, height));
            ui.set_max_width(SIDEBAR_W - SIDEBAR_GAP);
            sidebar(ui, d, chrome);
        });
        ui.add_space(SIDEBAR_GAP);
        let rest = vec2(ui.available_width(), height);
        ui.allocate_ui_with_layout(rest, Layout::top_down(Align::Min), |ui| {
            ui.set_min_size(rest);
            prompt::notices(ui, reload_errors, d.error.as_deref(), chrome);
            // The well is drawn outside the pages' disabled scope, so a
            // pending Save does not fade it.
            Frame::new()
                .fill(chrome.well)
                .corner_radius(RADIUS)
                .inner_margin(WELL_PAD)
                .show(ui, |ui| {
                    // The pages are read-only while a Save is pending.
                    ui.add_enabled_ui(!d.saving, |ui| {
                        did = pane(ui, d, chrome, reload_errors);
                    });
                });
        });
    });
    did
}

/// The search box, then a pill per category, scrolling in a window too
/// short for them all. While the search has text, a category with no match
/// is dimmed and none is filled; picking one clears the search and leaves a
/// profile's page.
fn sidebar(ui: &mut Ui, d: &mut SettingsDialog, chrome: &ChromeColors) {
    text_field(
        ui,
        chrome,
        TextEdit::singleline(&mut d.query)
            .id(search_id())
            .hint_text("Search settings")
            .desired_width(f32::INFINITY),
    );
    ui.add_space(12.0);
    ScrollArea::vertical()
        .id_salt("witty-settings-sidebar")
        .auto_shrink(false)
        .show(ui, |ui| pills(ui, d, chrome));
}

/// The search box's id: Escape in it clears it.
fn search_id() -> Id {
    Id::unique("witty-settings-search")
}

/// A pill per category.
fn pills(ui: &mut Ui, d: &mut SettingsDialog, chrome: &ChromeColors) {
    ui.spacing_mut().item_spacing.y = 2.0;
    let searching = !d.query.trim().is_empty();
    for &c in Category::ALL {
        let look = if !searching {
            if c == d.category {
                PillLook::Selected
            } else {
                PillLook::Quiet
            }
        } else if d.results().iter().any(|(m, _)| *m == c) {
            PillLook::Match
        } else {
            PillLook::NoMatch
        };
        if pill(ui, c.label(), look, chrome).clicked() {
            d.show_page(c);
        }
    }
}

/// How a category pill is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PillLook {
    /// The page shown: filled and bordered.
    Selected,
    /// Another page: dim text.
    Quiet,
    /// Searching, and the category has a match.
    Match,
    /// Searching, and the category has none: dimmer still.
    NoMatch,
}

/// A category pill: the sidebar's width, its label left-aligned.
fn pill(ui: &mut Ui, label: &str, look: PillLook, chrome: &ChromeColors) -> Response {
    let size = vec2(ui.available_width(), PILL_H);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let selected = look == PillLook::Selected;
    resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, label));
    if ui.is_rect_visible(rect) {
        let lit = resp.hovered() || resp.has_focus();
        let fill = if selected {
            chrome.button
        } else if lit {
            chrome.popup_hover
        } else {
            Color32::TRANSPARENT
        };
        let edge = if selected {
            Stroke::new(EDGE_W, chrome.button_edge)
        } else {
            Stroke::NONE
        };
        ui.painter()
            .rect(rect, RADIUS, fill, edge, StrokeKind::Inside);
        // `dim` reads on the dialog only, not on a hover fill.
        let color = match look {
            PillLook::Selected => chrome.strong,
            _ if lit => chrome.text,
            PillLook::Match => chrome.text,
            PillLook::Quiet => chrome.dim,
            PillLook::NoMatch => chrome.dim.gamma_multiply(0.55),
        };
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.painter().text(
            pos2(rect.left() + 10.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            font,
            color,
        );
    }
    resp
}
