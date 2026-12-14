//! Launch profiles: named commands, working directories and environments.
//! `write` writes the whole list into the config file's text, from one edit.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer};

use crate::ConfigError;
use crate::schema::keys::{self, Action, Chord};
use crate::schema::menu_chords;
use crate::schema::settings::{MenuSettings, Problem};

mod write;

pub use write::ProfileWrite;
pub(in crate::schema) use write::{profiles_value, write_profiles};

/// Where a profile's terminal starts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProfileCwd {
    /// The focused terminal's directory (default).
    #[default]
    Current,
    /// A fixed directory: `"~"`, `"~/…"` or an absolute path, unexpanded.
    Fixed(String),
}

impl<'de> Deserialize<'de> for ProfileCwd {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        parse_profile_cwd(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// The loader's rule for a `cwd` text: `"current"` is [`ProfileCwd::Current`]; `"~"`, `"~/…"` or
/// an absolute path is [`ProfileCwd::Fixed`].
///
/// # Errors
/// The loader's message for any other text.
pub fn parse_profile_cwd(text: &str) -> Result<ProfileCwd, String> {
    if text == "current" {
        Ok(ProfileCwd::Current)
    } else if text == "~" || text.starts_with("~/") || std::path::Path::new(text).is_absolute() {
        Ok(ProfileCwd::Fixed(text.to_owned()))
    } else {
        Err(format!(
            "invalid cwd {text:?}: expected \"current\", \"~\", \"~/…\" or an absolute path"
        ))
    }
}

/// The agents the settings dialog offers, as (adapter id, display name).
pub const KNOWN_AGENTS: &[(&str, &str)] = &[("claude-code", "Claude Code")];

/// What a split of a terminal started from a profile starts (`split` in `[[profiles]]`). Either
/// way it starts in the focused terminal's folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ProfileSplit {
    /// The same profile again (an ssh profile connects again). Not allowed with an `agent`: a
    /// split never starts a second agent.
    Duplicate,
    /// The default profile.
    Default,
}

/// A launchable profile (`[[profiles]]` in the config file).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct Profile {
    /// Unique display name, 1 to 64 characters.
    pub name: String,
    /// Program and arguments; `None` runs the user's shell.
    pub command: Option<Vec<String>>,
    /// Starting directory.
    pub cwd: ProfileCwd,
    /// Extra environment variables, applied before Jetty's own.
    pub env: BTreeMap<String, String>,
    /// Short glyph shown in menus, at most 4 characters.
    pub icon: Option<String>,
    /// Chord that launches this profile; without one, the Nth of the first nine profiles
    /// launches with Ctrl+Shift+N ([`profile_bindings`]).
    pub shortcut: Option<String>,
    /// Opaque agent adapter id, `[a-z0-9_-]{1,64}`.
    pub agent: Option<String>,
    /// What a split of its terminal starts; `None` duplicates a profile that runs a shell (no
    /// `command`, no `agent`) and starts the default profile for any other.
    pub split: Option<ProfileSplit>,
}

/// The built-in profiles: `Shell` and `Claude Code here`.
#[must_use]
pub fn default_profiles() -> Vec<Profile> {
    vec![
        Profile {
            name: "Shell".to_owned(),
            icon: Some(">_".to_owned()),
            ..Profile::default()
        },
        Profile {
            name: "Claude Code here".to_owned(),
            command: Some(vec!["claude".to_owned()]),
            // Not "✳": egui's default fonts (the window chrome) lack it.
            icon: Some("*".to_owned()),
            agent: Some("claude-code".to_owned()),
            ..Profile::default()
        },
    ]
}

/// How many of the first profiles get a shortcut by place: Ctrl+Shift+1 to Ctrl+Shift+9.
const PLACED_PROFILE_SHORTCUTS: usize = 9;

/// Resolves the profiles' shortcuts to (chord, profile index): first each profile's own
/// `shortcut`, then Ctrl+Shift+N for the Nth of the first nine profiles that has none, unless
/// an own shortcut or one of `actions` already uses that chord (a chord taken that way is no
/// error: the profile in that place just has no shortcut).
///
/// # Errors
/// [`ConfigError::Binding`] for an unparsable chord, a bare Ctrl+letter chord,
/// or two profiles on the same chord.
pub fn profile_bindings(
    profiles: &[Profile],
    actions: &[(Chord, Action)],
) -> Result<Vec<(Chord, usize)>, ConfigError> {
    let mut out = own_profile_bindings(profiles)?;
    for (i, p) in profiles.iter().enumerate().take(PLACED_PROFILE_SHORTCUTS) {
        if p.shortcut.is_some() {
            continue;
        }
        let chord = Chord {
            ctrl: true,
            shift: true,
            alt: false,
            key: (i + 1).to_string(),
        };
        let taken =
            out.iter().any(|(c, _)| *c == chord) || actions.iter().any(|(c, _)| *c == chord);
        if !taken {
            out.push((chord, i));
        }
    }
    Ok(out)
}

/// Each profile's own `shortcut` as (chord, profile index).
pub(crate) fn own_profile_bindings(
    profiles: &[Profile],
) -> Result<Vec<(Chord, usize)>, ConfigError> {
    let mut out: Vec<(Chord, usize)> = Vec::new();
    for (i, p) in profiles.iter().enumerate() {
        let Some(text) = &p.shortcut else { continue };
        let chord = shortcut_chord(p, text)?;
        if let Some((_, j)) = out.iter().find(|(c, _)| *c == chord) {
            return Err(ConfigError::Binding(format!(
                "profiles {:?} and {:?} have the same shortcut",
                profiles[*j].name, p.name
            )));
        }
        out.push((chord, i));
    }
    Ok(out)
}

/// `p`'s shortcut `text` as a chord, unless it does not parse or is a bare
/// Ctrl+letter.
pub(crate) fn shortcut_chord(p: &Profile, text: &str) -> Result<Chord, ConfigError> {
    let what = shortcut_line(p, text);
    let chord =
        keys::parse_chord(text).map_err(|e| ConfigError::Binding(format!("{what}: {e}")))?;
    keys::check_bindable(&chord, &what)?;
    Ok(chord)
}

/// The profile `p`'s line `shortcut = text`, as [`shortcut_chord`]'s error
/// names it.
pub(crate) fn shortcut_line(p: &Profile, text: &str) -> String {
    format!("profile {:?} shortcut = {text:?}", p.name)
}

/// Gives the profile at `index` the shortcut `chord`; `None` is Automatic
/// (no `shortcut`: the profile's place gives it one, [`profile_bindings`]).
/// An `index` past the list changes nothing.
pub fn set_profile_shortcut(profiles: &mut [Profile], index: usize, chord: Option<&Chord>) {
    if let Some(p) = profiles.get_mut(index) {
        p.shortcut = chord.map(keys::chord_spelling);
    }
}

/// Most arguments in a profile's `command`: the wire's cap on a launch
/// (`jetty_protocol::MAX_ARGS`), so a profile that loads always launches.
pub const MAX_PROFILE_ARGS: usize = 256;
/// Longest argument, env name or value, or `cwd`, in bytes
/// (`jetty_protocol::MAX_ARG`).
pub const MAX_PROFILE_TEXT: usize = 4096;
/// Most `env` pairs (`jetty_protocol::MAX_ENV`).
pub const MAX_PROFILE_ENV: usize = 256;
/// Longest agent id, in bytes (`jetty_core::MAX_ADAPTER_ID`; a `jetty-ui` test pins the two).
pub const MAX_PROFILE_AGENT: usize = 64;

fn valid_agent_id(s: &str) -> bool {
    (1..=MAX_PROFILE_AGENT).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Why one text of a launch breaks the wire's caps: over
/// [`MAX_PROFILE_TEXT`] bytes, or a NUL; `field` names it.
fn text_problem(field: &str, s: &str) -> Option<String> {
    if s.len() > MAX_PROFILE_TEXT {
        Some(format!(
            "{field} is {} bytes, over the limit of {MAX_PROFILE_TEXT}",
            s.len()
        ))
    } else if s.contains('\0') {
        Some(format!("{field} holds a NUL character"))
    } else {
        None
    }
}

/// What a command (a program and its arguments) breaks of the wire's caps:
/// more than [`MAX_PROFILE_ARGS`] entries, or one over [`MAX_PROFILE_TEXT`]
/// bytes or holding a NUL. `field` names the list (`command`, `shell`); an
/// argument's problem is placed at its index in the list.
pub(crate) fn command_cap_problems(field: &str, args: &[String]) -> Vec<Problem> {
    let mut out = Vec::new();
    if args.len() > MAX_PROFILE_ARGS {
        out.push(Problem::new(format!(
            "{field} has {} arguments, over the limit of {MAX_PROFILE_ARGS}",
            args.len()
        )));
    }
    for (j, arg) in args.iter().enumerate() {
        if let Some(why) = text_problem(&format!("a {field} argument"), arg) {
            out.push(Problem::new(why).at(j));
        }
    }
    out
}

/// What a profile sends in a launch that breaks the wire's caps: the counts
/// and byte lengths, and a NUL in any text. Each problem is placed below the
/// profile.
fn launch_cap_problems(p: &Profile) -> Vec<Problem> {
    let args = p.command.as_deref().unwrap_or_default();
    let mut out: Vec<Problem> = command_cap_problems("command", args)
        .into_iter()
        .map(|c| c.under("command"))
        .collect();
    if let ProfileCwd::Fixed(cwd) = &p.cwd
        && let Some(why) = text_problem("cwd", cwd)
    {
        out.push(Problem::new(why).at("cwd"));
    }
    if p.env.len() > MAX_PROFILE_ENV {
        out.push(
            Problem::new(format!(
                "env has {} variables, over the limit of {MAX_PROFILE_ENV}",
                p.env.len()
            ))
            .at("env"),
        );
    }
    for (key, value) in &p.env {
        let why = text_problem("an env name", key)
            .or_else(|| text_problem(&format!("env {key:.64?}"), value));
        if let Some(why) = why {
            out.push(Problem::new(why).at("env").at(key.as_str()));
        }
    }
    if p.icon.as_deref().is_some_and(|i| i.contains('\0')) {
        out.push(Problem::new("icon holds a NUL character").at("icon"));
    }
    out
}

/// Every rule the profile list breaks by itself: it is empty, or a profile's
/// name, command, env, icon, agent or shortcut is bad, or two profiles share
/// a name or a shortcut. Each problem is placed at its profile's field.
pub(crate) fn problems(profiles: &[Profile]) -> Vec<Problem> {
    if profiles.is_empty() {
        return vec![Problem::new("profiles must contain at least one profile")];
    }
    let mut out = Vec::new();
    let mut chords: Vec<(Chord, usize)> = Vec::new();
    for (i, p) in profiles.iter().enumerate() {
        let what = format!("profile {:?}", p.name);
        let mut bad = |field: &str, why: String| out.push(Problem::new(why).under(i).at(field));
        let n = p.name.chars().count();
        if !(1..=64).contains(&n) {
            bad(
                "name",
                format!("{what}: name must be 1 to 64 characters, not {n}"),
            );
        }
        if profiles[..i].iter().any(|o| o.name == p.name) {
            bad("name", format!("duplicate profile name {:?}", p.name));
        }
        if p.name.contains('\0') {
            bad("name", format!("{what}: name holds a NUL character"));
        }
        if let Some(cmd) = &p.command
            && cmd.first().is_none_or(String::is_empty)
        {
            bad("command", format!("{what}: command must name a program"));
        }
        if let Some(key) = p.env.keys().find(|k| k.is_empty() || k.contains('=')) {
            bad(
                "env",
                format!("{what}: env name {key:?} must be non-empty and contain no '='"),
            );
        }
        if let Some(icon) = &p.icon
            && icon.chars().count() > 4
        {
            bad(
                "icon",
                format!("{what}: icon {icon:?} is longer than 4 characters"),
            );
        }
        if let Some(agent) = &p.agent
            && !valid_agent_id(agent)
        {
            bad(
                "agent",
                format!("{what}: agent {agent:?} must match [a-z0-9_-]{{1,64}}"),
            );
        }
        if p.agent.is_some() && p.split == Some(ProfileSplit::Duplicate) {
            bad(
                "split",
                format!("{what}: split = \"duplicate\" with an agent would start a second agent"),
            );
        }
        if let Some(text) = &p.shortcut {
            match shortcut_chord(p, text) {
                Err(e) => bad("shortcut", e.to_string()),
                Ok(chord) => match chords.iter().find(|(c, _)| *c == chord) {
                    Some((_, j)) => bad(
                        "shortcut",
                        format!(
                            "profiles {:?} and {:?} have the same shortcut",
                            profiles[*j].name, p.name
                        ),
                    ),
                    None => chords.push((chord, i)),
                },
            }
        }
        out.extend(
            launch_cap_problems(p)
                .into_iter()
                .map(|c| c.about(&what).under(i)),
        );
    }
    out
}

/// Every profile whose shortcut is a menu chord (a whole-file rule: `[menus]`
/// and `[[profiles]]`), each placed at its own profile's `shortcut`.
pub(crate) fn menu_clash(profiles: &[Profile], menus: &MenuSettings) -> Vec<Problem> {
    profiles
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let message = shortcut_menu_clash(p, menus)?;
            Some(Problem::new(message).under(i).at("shortcut"))
        })
        .collect()
}

/// The problem when `p`'s shortcut is a menu chord under `menus`.
pub(crate) fn shortcut_menu_clash(p: &Profile, menus: &MenuSettings) -> Option<String> {
    let message = menu_chords::menu_clash_for(p.shortcut.as_deref()?, menus)?;
    Some(format!("profile {:?}: {message}", p.name))
}

/// Every profile whose shortcut is the chord of an action in
/// `action_bindings` (a whole-file rule: `[keys]` and `[[profiles]]`), each
/// placed at its own profile's `shortcut`.
pub(crate) fn clash(profiles: &[Profile], action_bindings: &[(Chord, Action)]) -> Vec<Problem> {
    profiles
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let chord = shortcut_chord(p, p.shortcut.as_deref()?).ok()?;
            let (_, action) = action_bindings.iter().find(|(c, _)| *c == chord)?;
            Some(
                Problem::new(format!(
                    "profile {:?}: shortcut clashes with the {} action",
                    p.name,
                    action.name()
                ))
                .under(i)
                .at("shortcut"),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_profile_shortcut_sets_or_clears_one_profile() {
        let mut p = default_profiles();
        let k = keys::parse_chord("alt+shift+k").unwrap();
        set_profile_shortcut(&mut p, 1, Some(&k));
        assert_eq!(p[1].shortcut.as_deref(), Some("alt+shift+k"));
        assert_eq!(p[0], default_profiles()[0]);
        set_profile_shortcut(&mut p, 1, None);
        assert_eq!(p, default_profiles());
        // An index past the list changes nothing.
        set_profile_shortcut(&mut p, 2, Some(&k));
        assert_eq!(p, default_profiles());
    }
}
