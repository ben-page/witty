//! The re-check of the texts and environments the loader refused, for settings
//! another edit has changed.

use jetty_config::{Profile, Settings};

use super::{ProfileFields, ProfileText, apply_text, profile_text, stands};
use crate::settings_dialog::profiles::RowId;

impl ProfileFields {
    /// Checks again each text and environment with a problem, for settings
    /// another edit has changed: the rows of `order` (profile `i` of `s`, in
    /// the list's order), each row's Name, Icon, Command, Folder, then its
    /// environment. An accepted text or map is written into `s` before the
    /// next check, so two texts that clash settle in list order. The pass
    /// repeats until one accepts nothing: an acceptance can clear a refusal
    /// earlier in the order, and each accepting pass removes a problem, so it
    /// ends. Passes are capped at one more than the most problems there can be
    /// (a row's four texts and its environment), so a re-check that wrongly
    /// kept accepting ends there, not never. Returns each acceptance, in order, as the row's profile with it
    /// applied. A text still refused keeps the newer message.
    pub(crate) fn recheck(
        &mut self,
        s: &mut Settings,
        order: &[(RowId, usize)],
    ) -> Vec<(RowId, Profile)> {
        let mut accepted = Vec::new();
        for _ in 0..=order.len() * 5 {
            let before = accepted.len();
            self.recheck_pass(s, order, &mut accepted);
            if accepted.len() == before {
                break;
            }
        }
        accepted
    }

    /// One pass over `order`, pushing each acceptance onto `accepted`.
    fn recheck_pass(
        &mut self,
        s: &mut Settings,
        order: &[(RowId, usize)],
        accepted: &mut Vec<(RowId, Profile)>,
    ) {
        const TEXTS: [ProfileText; 4] = [
            ProfileText::Name,
            ProfileText::Icon,
            ProfileText::Command,
            ProfileText::Folder,
        ];
        for &(id, i) in order {
            for which in TEXTS {
                let Some(f) = self.texts.get_mut(&(id, which)) else {
                    continue;
                };
                let mut applied = None;
                f.recheck(|t| {
                    let p = apply_text(which, t, s, i)?;
                    let value = stands(&profile_text(which, &p));
                    applied = Some(p);
                    Ok(value)
                });
                if let Some(p) = applied {
                    if let Some(slot) = s.profiles.get_mut(i) {
                        slot.clone_from(&p);
                    }
                    accepted.push((id, p));
                }
            }
            if let Some(e) = self.envs.get_mut(&id)
                && e.problem().is_some()
                && let Some(map) = e.revalidate(s, i)
                && let Some(slot) = s.profiles.get_mut(i)
            {
                slot.env = map;
                accepted.push((id, slot.clone()));
            }
        }
    }
}
