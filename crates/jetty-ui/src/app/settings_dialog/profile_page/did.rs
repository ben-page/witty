//! What the user did on a profile's page in a frame ([`Did`]), and
//! carrying it out once the page is drawn ([`carry_out`]): the Shortcut
//! row's goes to [`super::shortcut`]; typed text goes through
//! [`ProfileFields`](crate::settings_dialog::profile_fields::ProfileFields),
//! and each valid change is one
//! [`Draft::set_profile`](crate::settings_dialog::draft::Draft::set_profile).

use egui::Ui;
use jetty_config::{Profile, Settings};

use super::super::SettingsDialog;
use super::super::editors::problem_moved;
use super::shortcut;
use crate::settings_dialog::profile_fields::ProfileText;
use crate::settings_dialog::profiles::RowId;

/// What the user did on the page in a frame.
#[derive(Default)]
pub(super) struct Did {
    /// Text typed into a field, and whether that field had a problem.
    pub(super) typed: Option<(ProfileText, String, bool)>,
    /// A choice picked (Starts in, Agent, A split starts): the profile with
    /// it.
    pub(super) picked: Option<Profile>,
    /// Text typed into a variable's name (`true`) or value field, by row.
    pub(super) env_typed: Option<(usize, bool, String)>,
    /// × on a variable's row.
    pub(super) env_remove: Option<usize>,
    /// `+ Add variable`.
    pub(super) env_add: bool,
    /// A click on the Shortcut row's chord started recording.
    pub(super) started: bool,
    /// The Shortcut row's question's answer (Replace: `true`).
    pub(super) answer: Option<bool>,
}

/// Carries out `did` on the profile at `i` (the row `id`), checking typed
/// text against `candidate`. A Starts in pick forgets the path field's
/// text, so a refused path under "This terminal's folder" holds nothing
/// back. Whether the draft changed.
pub(super) fn carry_out(
    ui: &Ui,
    d: &mut SettingsDialog,
    (id, i): (RowId, usize),
    candidate: &Settings,
    did: Did,
) -> bool {
    if did.started || did.answer.is_some() {
        return shortcut::carry_out(d, &did);
    }
    let Some(mut p) = d.draft.profiles().list().get(i).cloned() else {
        return false;
    };
    let fields = &mut d.profile_fields;
    let next = if let Some((which, text, had)) = did.typed {
        let next = fields.edit(id, which, text, candidate, i);
        // Refused text is what keeps a problem.
        problem_moved(ui, had, next.is_none());
        next
    } else if let Some(picked) = did.picked {
        if picked.cwd != p.cwd {
            fields.reset(id, ProfileText::Folder);
        }
        Some(picked)
    } else if let Some((n, is_name, text)) = did.env_typed {
        let env = fields.env(id, &p);
        let had = env.problem().is_some();
        let map = env.edit(n, is_name, text, candidate, i);
        problem_moved(ui, had, env.problem().is_some());
        map.map(|map| {
            p.env = map;
            p
        })
    } else if let Some(n) = did.env_remove {
        fields.env(id, &p).remove(n, candidate, i).map(|map| {
            p.env = map;
            p
        })
    } else {
        if did.env_add {
            fields.env(id, &p).add();
        }
        None
    };
    next.is_some_and(|p| d.draft.set_profile(id, p))
}
