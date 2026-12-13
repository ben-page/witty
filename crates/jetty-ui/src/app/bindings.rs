//! What the window derives from its settings' key bindings and profiles: [`ProfileState`] and the loaders for the
//! configured bindings.

use jetty_config::{Action, Chord, Settings};
use jetty_protocol::{CapError, LaunchSpec};

use crate::profiles::{ProfileLabel, launch_spec, profile_labels};

/// The configured bindings, or the defaults if the configuration is bad.
pub(super) fn load_bindings(s: &Settings) -> Vec<(Chord, Action)> {
    jetty_config::bindings(&s.keys).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "bad key bindings; using the defaults");
        jetty_config::default_bindings()
    })
}

/// The bindings that still work while Jetty mode is off: the toggle's
/// own ([`Action::ToggleJettyMode`]), however it is bound. Built where
/// `bindings` is, so the key path never filters per frame.
pub(super) fn toggle_only(bindings: &[(Chord, Action)]) -> Vec<(Chord, Action)> {
    bindings
        .iter()
        .filter(|(_, a)| *a == Action::ToggleJettyMode)
        .cloned()
        .collect()
}

/// A window's shortcuts as slices: the actions' bindings, and the profiles'
/// (chord, profile index).
pub(super) type Shortcuts<'a> = (&'a [(Chord, Action)], &'a [(Chord, usize)]);

/// The shortcuts a key that would reach a terminal is matched against: all
/// of `bindings` and the `profiles`' shortcuts while Jetty mode is on, only
/// `toggle_only` (and no profile) while it is off. A function of the fields,
/// so a caller can lend them beside a mutable borrow of another field.
pub(super) fn key_bindings<'a>(
    jetty_mode: bool,
    bindings: &'a [(Chord, Action)],
    toggle_only: &'a [(Chord, Action)],
    profiles: &'a [(Chord, usize)],
) -> Shortcuts<'a> {
    if jetty_mode {
        (bindings, profiles)
    } else {
        (toggle_only, &[])
    }
}

impl super::ClientApp {
    /// The shortcuts a key that would reach a terminal is matched against
    /// (see [`key_bindings`]). Surfaces that own the keyboard (dialogs, the
    /// search bar, select mode, the Overview's list and box) match the full
    /// `bindings` instead.
    pub(super) fn key_bindings(&self) -> Shortcuts<'_> {
        key_bindings(
            self.jetty_mode,
            &self.bindings,
            &self.toggle_only,
            &self.profiles.bindings,
        )
    }
}

/// The profiles' shortcuts, or none if they are bad (the settings loader
/// rejects bad ones, so this only guards against a mismatch).
fn load_profile_bindings(s: &Settings) -> Vec<(Chord, usize)> {
    jetty_config::profile_bindings(&s.profiles, &load_bindings(s)).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "bad profile shortcuts; profiles have none");
        Vec::new()
    })
}

/// What a window derives from the profiles: their shortcuts and tab bar
/// rows (rebuilt when the settings reload), and the home folder the composition root gave, for their folders.
pub(super) struct ProfileState {
    /// The profiles' shortcuts (chord, profile index).
    pub(super) bindings: Vec<(Chord, usize)>,
    /// The tab bar's profile list.
    pub(super) labels: Vec<ProfileLabel>,
    /// The home folder given at start (`None` when unset or not UTF-8): for
    /// profiles that start in `~` or `~/…`, and the paths the notices and the
    /// Overview show with `~`.
    pub(super) home: Option<String>,
}

impl ProfileState {
    /// The state for `s`, with the user's `home` folder (read by the composition root).
    pub(super) fn load(s: &Settings, home: Option<String>) -> Self {
        let bindings = load_profile_bindings(s);
        Self {
            labels: profile_labels(&s.profiles, &bindings),
            bindings,
            home,
        }
    }

    /// Rebuilds the shortcuts and rows from reloaded settings.
    pub(super) fn reload(&mut self, s: &Settings) {
        self.bindings = load_profile_bindings(s);
        self.labels = profile_labels(&s.profiles, &self.bindings);
    }

    /// The default profile's launch for a workspace this window's attach
    /// creates. No focused terminal: a `Current` folder is left to the
    /// attach's `cwd_from` (New Window) or the server's default.
    pub(super) fn default_launch(&self, s: &Settings) -> Result<Option<LaunchSpec>, CapError> {
        self.first_launch(s, None)
    }

    /// The launch for this window's first workspace: the profile named
    /// `first` if there is one, else the default's (an unknown name is
    /// logged at `warn`); `Ok(None)` with no profile at all.
    ///
    /// # Errors
    /// The profile's launch is over a wire cap ([`launch_spec`]); the caller says so.
    pub(super) fn first_launch(
        &self,
        s: &Settings,
        first: Option<&str>,
    ) -> Result<Option<LaunchSpec>, CapError> {
        let named = first.and_then(|name| {
            let found = s.profiles.iter().find(|p| p.name == name);
            if found.is_none() {
                tracing::warn!(profile = name, "unknown profile; using the default");
            }
            found
        });
        named
            .or_else(|| s.profiles.get(s.default_profile_index()))
            .map(|p| launch_spec(p, None, self.home.as_deref(), s.shell_integration.enabled))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_profile_selects_the_launch() {
        let s = Settings::default();
        let state = ProfileState::load(&s, None);
        let default = state
            .default_launch(&s)
            .expect("within the caps")
            .expect("a default profile");
        let named = state
            .first_launch(&s, Some("Claude Code here"))
            .expect("within the caps")
            .expect("a launch");
        assert_eq!(named.profile, "Claude Code here");
        assert_ne!(named.profile, default.profile);
        assert_eq!(
            state.first_launch(&s, Some("No such profile")),
            Ok(Some(default.clone()))
        );
        assert_eq!(state.first_launch(&s, None), Ok(Some(default)));
    }
}
