//! A profile's typed fields: the text each text field holds, the rows of its
//! environment, and the unlisted agents its drop-down has shown. A text reaches
//! the draft only when the settings with it have no `[[profiles]]` problem, by
//! the loader's own rules ([`profile_problems`]); otherwise the first message
//! shows under the field and the text stays as typed. A check runs when a text
//! changes, and again for each text with a problem when another edit may have
//! made it valid ([`ProfileFields::recheck`]); never every frame. Pure.

use std::collections::{BTreeMap, HashMap};

use jetty_config::{
    KNOWN_AGENTS, Profile, ProfileCwd, SettingValue, Settings, join_command, parse_profile_cwd,
    profile_problems, split_command,
};

use super::field_text::FieldText;
use super::profiles::RowId;

/// A profile key edited as one line of text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ProfileText {
    Name,
    Icon,
    Command,
    Folder,
}

/// The text that shows `which` of `p`: a command's words joined and quoted;
/// nothing set (no icon, no command, the terminal's folder) is blank.
pub(crate) fn profile_text(which: ProfileText, p: &Profile) -> String {
    match which {
        ProfileText::Name => p.name.clone(),
        ProfileText::Icon => p.icon.clone().unwrap_or_default(),
        ProfileText::Command => p.command.as_deref().map_or_else(String::new, join_command),
        ProfileText::Folder => match &p.cwd {
            ProfileCwd::Fixed(path) => path.clone(),
            _ => String::new(),
        },
    }
}

/// The first problem the loader finds in `s`'s `[[profiles]]`, if any.
fn first_problem_of(s: &Settings) -> Option<String> {
    profile_problems(s).into_iter().next().map(|p| p.message)
}

/// Profile `i` of `s` with `text` applied to `which`, accepted only when `s`
/// with it has no profile problem (whichever profile it lands on).
///
/// A blank icon or command is unset. The folder field holds paths only, so
/// `current` is refused.
///
/// # Errors
/// The first message: the loader's, or the command's quoting error.
pub(crate) fn apply_text(
    which: ProfileText,
    text: &str,
    s: &Settings,
    i: usize,
) -> Result<Profile, String> {
    let mut p = s.profiles.get(i).cloned().unwrap_or_default();
    match which {
        ProfileText::Name => text.clone_into(&mut p.name),
        ProfileText::Icon => p.icon = (!text.trim().is_empty()).then(|| text.to_owned()),
        ProfileText::Command => {
            let words = split_command(text).map_err(|e| e.to_string())?;
            p.command = (!words.is_empty()).then_some(words);
        }
        ProfileText::Folder => match parse_profile_cwd(text).map_err(|e| e.to_string())? {
            ProfileCwd::Fixed(path) => p.cwd = ProfileCwd::Fixed(path),
            _ => {
                return Err(format!(
                    "invalid cwd {text:?}: a folder needs a path: \"~\", \"~/…\" or an absolute path"
                ));
            }
        },
    }
    let mut candidate = s.clone();
    match candidate.profiles.get_mut(i) {
        Some(slot) => *slot = p.clone(),
        None => return Err(format!("no profile {i}")),
    }
    first_problem_of(&candidate).map_or(Ok(p), Err)
}

/// A profile's environment as rows, in the order the user gave them. The map
/// is built from the rows, so a row does not jump on a key press. Each row
/// has an id no other row of these rows has had, for its fields' widget ids:
/// a removed row's state never passes to the row after it.
pub(crate) struct EnvRows {
    rows: Vec<(String, String)>,
    /// Each row's id, parallel to `rows`.
    ids: Vec<u32>,
    /// The id the next new row gets.
    next_id: u32,
    problem: Option<String>,
    bad: Vec<usize>,
    /// The map the rows stand for, while no row has a problem.
    stands_for: BTreeMap<String, String>,
}

impl EnvRows {
    /// Rows for `env`, in name order.
    pub(crate) fn new(env: &BTreeMap<String, String>) -> Self {
        Self::numbered_from(env, 0)
    }

    /// Rows for `env`, in name order, their ids counting from `first`.
    fn numbered_from(env: &BTreeMap<String, String>, first: u32) -> Self {
        let rows: Vec<_> = env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut ids = Vec::with_capacity(rows.len());
        let mut next_id = first;
        for _ in &rows {
            ids.push(next_id);
            next_id = next_id.wrapping_add(1);
        }
        Self {
            rows,
            ids,
            next_id,
            problem: None,
            bad: Vec::new(),
            stands_for: env.clone(),
        }
    }

    /// Each row's id, in the rows' order.
    pub(crate) fn ids(&self) -> &[u32] {
        &self.ids
    }

    /// The rows, as (name, value).
    pub(crate) fn rows(&self) -> &[(String, String)] {
        &self.rows
    }

    /// Adds an empty row, which has no name yet and so a problem.
    pub(crate) fn add(&mut self) {
        self.rows.push((String::new(), String::new()));
        self.ids.push(self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        self.own_check();
    }

    /// Removes row `n`; the new map when the rows are then valid.
    pub(crate) fn remove(
        &mut self,
        n: usize,
        s: &Settings,
        i: usize,
    ) -> Option<BTreeMap<String, String>> {
        if n < self.rows.len() {
            self.rows.remove(n);
            self.ids.remove(n);
        }
        self.revalidate(s, i)
    }

    /// Sets row `n`'s name (`name`) or value to `text`; the new map when every
    /// row is valid and the candidate has no problem.
    pub(crate) fn edit(
        &mut self,
        n: usize,
        name: bool,
        text: String,
        s: &Settings,
        i: usize,
    ) -> Option<BTreeMap<String, String>> {
        let row = self.rows.get_mut(n)?;
        if name {
            row.0 = text;
        } else {
            row.1 = text;
        }
        self.revalidate(s, i)
    }

    /// Why the rows are not an environment, if they are not.
    pub(crate) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// The rows the problem is about.
    pub(crate) fn bad_rows(&self) -> &[usize] {
        &self.bad
    }

    /// Follows a change of the profile's `env` made elsewhere: while no row
    /// has a problem and the map differs from the one the rows stand for, the
    /// rows are rebuilt from it.
    pub(crate) fn follow(&mut self, env: &BTreeMap<String, String>) {
        if self.problem.is_none() && *env != self.stands_for {
            *self = Self::numbered_from(env, self.next_id);
        }
    }

    /// The rows' own rules: a name is non-empty, has no `=`, and is not a
    /// repeat. Sets the problem and bad rows; whether the rows pass.
    fn own_check(&mut self) -> bool {
        self.bad.clear();
        self.problem = None;
        for (n, (name, _)) in self.rows.iter().enumerate() {
            let why = if name.is_empty() || name.contains('=') {
                Some(format!(
                    "env name {name:?} must be non-empty and contain no '='"
                ))
            } else if self.rows[..n].iter().any(|(earlier, _)| earlier == name) {
                Some(format!("env name {name:?} is set twice"))
            } else {
                None
            };
            if let Some(why) = why {
                self.problem.get_or_insert(why);
                self.bad.push(n);
            }
        }
        self.problem.is_none()
    }

    /// Checks the rows, then the candidate with their map; the map if both pass.
    fn revalidate(&mut self, s: &Settings, i: usize) -> Option<BTreeMap<String, String>> {
        if !self.own_check() {
            return None;
        }
        let map: BTreeMap<_, _> = self.rows.iter().cloned().collect();
        let mut candidate = s.clone();
        if let Some(p) = candidate.profiles.get_mut(i) {
            p.env.clone_from(&map);
        }
        let problems = profile_problems(&candidate);
        if let Some(first) = problems.first() {
            // Rows are marked by the variable the loader placed a problem at,
            // never by what its message quotes.
            self.bad = self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, (name, _))| {
                    problems
                        .iter()
                        .any(|p| p.index == Some(i) && p.env_name.as_deref() == Some(name))
                })
                .map(|(n, _)| n)
                .collect();
            self.problem = Some(first.message.clone());
            return None;
        }
        self.stands_for.clone_from(&map);
        Some(map)
    }
}

/// The typed state of every profile's fields, by row.
#[derive(Default)]
pub(crate) struct ProfileFields {
    texts: HashMap<(RowId, ProfileText), FieldText>,
    envs: HashMap<RowId, EnvRows>,
    /// The agent ids not in [`KNOWN_AGENTS`] each row's Agent drop-down
    /// has shown, in the order it showed them.
    agents: HashMap<RowId, Vec<String>>,
}

/// What a text field stands for: its shown text.
fn stands(text: &str) -> SettingValue {
    SettingValue::Str(text.to_owned())
}

impl ProfileFields {
    /// The field for `which` of the row `id`, to draw: made from `p` on first
    /// use, and following `p` afterwards (a text with a problem is kept). Typed
    /// text goes through [`Self::edit`], never into this field directly.
    pub(crate) fn text(&mut self, id: RowId, which: ProfileText, p: &Profile) -> &FieldText {
        self.field(id, which, p)
    }

    fn field(&mut self, id: RowId, which: ProfileText, p: &Profile) -> &mut FieldText {
        let shown = profile_text(which, p);
        let f = self
            .texts
            .entry((id, which))
            .or_insert_with(|| FieldText::new(shown.clone(), stands(&shown)));
        f.follow(&stands(&shown), |_| shown.clone());
        f
    }

    /// Takes `text` typed into `which` of the row `id` (profile `i` of `s`):
    /// the text is kept as typed, and the profile with it applied is returned
    /// when the loader accepts it. The field stands for what the profile then
    /// shows, so the next frame's follow leaves the typed text alone.
    pub(crate) fn edit(
        &mut self,
        id: RowId,
        which: ProfileText,
        text: String,
        s: &Settings,
        i: usize,
    ) -> Option<Profile> {
        let current = s.profiles.get(i).cloned().unwrap_or_default();
        let mut applied = None;
        self.field(id, which, &current).edit(text, |t| {
            let p = apply_text(which, t, s, i)?;
            let value = stands(&profile_text(which, &p));
            applied = Some(p);
            Ok(value)
        });
        applied
    }

    /// Forgets the text of `which` of the row `id`, problem and all: the
    /// field shows the profile's value again (a folder field the folder
    /// choice has just disabled).
    pub(crate) fn reset(&mut self, id: RowId, which: ProfileText) {
        self.texts.remove(&(id, which));
    }

    /// The environment rows of the row `id`, following `p`.
    pub(crate) fn env(&mut self, id: RowId, p: &Profile) -> &mut EnvRows {
        let e = self.envs.entry(id).or_insert_with(|| EnvRows::new(&p.env));
        e.follow(&p.env);
        e
    }

    /// The agent ids not in [`KNOWN_AGENTS`] the Agent drop-down of the row
    /// `id` offers: each it has shown while the dialog is open, the row's
    /// (`now`) or the file's (`was`) included, so one the user picks away
    /// from, or a reload changes, stays offered.
    pub(crate) fn agents(&mut self, id: RowId, now: Option<&str>, was: Option<&str>) -> &[String] {
        let seen = self.agents.entry(id).or_default();
        for a in [now, was].into_iter().flatten() {
            let known = KNOWN_AGENTS.iter().any(|(k, _)| *k == a);
            if !known && !seen.iter().any(|s| s == a) {
                seen.push(a.to_owned());
            }
        }
        seen
    }

    /// Drops the fields of every row `keep` refuses.
    pub(crate) fn retain(&mut self, keep: impl Fn(RowId) -> bool) {
        self.texts.retain(|(id, _), _| keep(*id));
        self.envs.retain(|id, _| keep(*id));
        self.agents.retain(|id, _| keep(*id));
    }

    /// Checks again each text and environment with a problem, for settings
    /// another edit has changed: the rows of `order` (profile `i` of `s`, in
    /// the list's order), each row's Name, Icon, Command, Folder, then its
    /// environment. An accepted text or map is written into `s` before the
    /// next check, so two texts that clash settle in list order. Returns each
    /// acceptance, in order, as the row's profile with it applied. A text still
    /// refused keeps the newer message.
    pub(crate) fn recheck(
        &mut self,
        s: &mut Settings,
        order: &[(RowId, usize)],
    ) -> Vec<(RowId, Profile)> {
        const TEXTS: [ProfileText; 4] = [
            ProfileText::Name,
            ProfileText::Icon,
            ProfileText::Command,
            ProfileText::Folder,
        ];
        let mut accepted = Vec::new();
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
        accepted
    }

    /// The first row of `order` (the list's order) with a field problem.
    pub(crate) fn first_problem(&self, order: impl IntoIterator<Item = RowId>) -> Option<RowId> {
        order.into_iter().find(|id| {
            self.texts
                .iter()
                .any(|((row, _), f)| row == id && f.problem().is_some())
                || self.envs.get(id).is_some_and(|e| e.problem().is_some())
        })
    }
}

#[cfg(test)]
mod tests;
