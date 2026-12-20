//! Profiles in the UI: resolving a configured [`Profile`] into the
//! [`LaunchSpec`] the server runs, the labels the tab bar's profile list and
//! the Tab menu show, the command palette's "New Tab: `<name>`" entries, and the
//! launch a command starts ([`Launch`], [`launch_of`]).

use witty_config::{Chord, Profile, ProfileCwd, ProfileSplit, profile_bindings};
use witty_protocol::{
    CapError, LaunchCwd, LaunchPlace, LaunchSpec, MAX_ARG, MAX_ARGS, SessionView, SplitDir,
    TerminalId, WireName, WirePath, WireText, WireVec, WorkspaceView,
};

use crate::chords::profile_chord_label;
use crate::command::{Command, CommandKind, LaunchCommand, WindowFacts};
use crate::elide::short_name;
use crate::palette::{PaletteEntry, PaletteRow, PaletteSource, PaletteTarget};
use crate::uncut::Uncut;

/// The launch for `profile`: its command (empty for the user's shell), its
/// environment as pairs sorted by name, its agent id and name, and where it
/// starts. A `Current` folder is `focused`'s folder (the server's default
/// with no focused terminal); a fixed `~` or `~/…` is expanded against
/// `home` (the server's default when `home` is unknown); an absolute path
/// is sent as given.
///
/// # Errors
/// A value over its wire cap, refused, never cut: a loaded profile is within every cap (the config checks it), so
/// only a fixed folder expanded against a long `home` can be.
pub fn launch_spec(
    profile: &Profile,
    focused: Option<TerminalId>,
    home: Option<&str>,
    shell_integration: bool,
) -> Result<LaunchSpec, CapError> {
    Ok(LaunchSpec {
        profile: WireName::try_new(profile.name.as_str())?,
        command: wire_args(profile.command.as_deref().unwrap_or_default())?,
        cwd: match &profile.cwd {
            ProfileCwd::Fixed(path) => fixed_cwd(path, home)?,
            // `Current` and any future kind: the focused terminal's folder.
            _ => focused.map_or(LaunchCwd::Default, LaunchCwd::FromTerminal),
        },
        // A `BTreeMap` iterates in key order.
        env: WireVec::try_new(
            profile
                .env
                .iter()
                .map(|(k, v)| {
                    Ok((
                        WireText::try_new(k.as_str())?,
                        WireText::try_new(v.as_str())?,
                    ))
                })
                .collect::<Result<_, CapError>>()?,
        )?,
        shell_integration,
        agent: profile
            .agent
            .as_deref()
            .map(WireText::try_new)
            .transpose()?,
    })
}

/// A program and its arguments for a launch, each refused over its cap.
///
/// # Errors
/// More than [`MAX_ARGS`] arguments, or one over [`MAX_ARG`] bytes.
pub(crate) fn wire_args<S: AsRef<str>>(
    args: &[S],
) -> Result<WireVec<WireText<MAX_ARG>, MAX_ARGS>, CapError> {
    WireVec::try_new(
        args.iter()
            .map(|a| WireText::try_new(a.as_ref()))
            .collect::<Result<_, _>>()?,
    )
}

/// The launch a split starts: a shell in the same place. `from` names the profile the split
/// terminal was launched from.
///
/// - That profile again, when its `split` says `duplicate`, or says nothing and the profile runs
///   a shell (no `command`, no `agent`).
/// - Otherwise the default profile (`default` indexes `profiles`), unless it hosts an agent: a
///   split never starts a second agent, so that gives the user's shell, with no profile.
///
/// It starts in `cwd_from`'s folder whatever the profile's `cwd` says.
///
/// # Errors
/// As [`launch_spec`].
pub fn split_launch(
    profiles: &[Profile],
    from: Option<&str>,
    default: usize,
    cwd_from: Option<TerminalId>,
    home: Option<&str>,
    shell_integration: bool,
) -> Result<LaunchSpec, CapError> {
    let duplicate = from
        .and_then(|name| profiles.iter().find(|p| p.name == name))
        .filter(|p| splits_into_itself(p));
    let profile = duplicate.or_else(|| profiles.get(default).filter(|p| p.agent.is_none()));
    let mut spec = if let Some(p) = profile {
        launch_spec(p, cwd_from, home, shell_integration)?
    } else {
        LaunchSpec {
            profile: WireName::default(),
            command: WireVec::default(),
            cwd: LaunchCwd::Default,
            env: WireVec::default(),
            shell_integration,
            agent: None,
        }
    };
    spec.cwd = cwd_from.map_or(LaunchCwd::Default, LaunchCwd::FromTerminal);
    Ok(spec)
}

/// Whether a split of a terminal started from `p` starts `p` again.
fn splits_into_itself(p: &Profile) -> bool {
    match p.split {
        Some(ProfileSplit::Duplicate) => p.agent.is_none(),
        None => p.command.is_none() && p.agent.is_none(),
        // `Default` and any future kind.
        _ => false,
    }
}

/// Why a closed session cannot be reopened through its profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReopenError {
    /// `profiles` has no profile of this name any more.
    Missing(String),
    /// The profile's launch is over a wire cap ([`launch_spec`]).
    Refused(CapError),
}

/// The launch that reopens the closed session `s`: `Ok(None)` when it ran no
/// profile, else the profile of that name resolved as for any launch (the
/// server keeps no profile table; it uses the record's folder, not the
/// profile's).
///
/// # Errors
/// [`ReopenError::Missing`] with the profile's name, when `profiles` has no profile of that name;
/// [`ReopenError::Refused`] when its launch is over a wire cap.
pub fn reopen_launch(
    s: &SessionView,
    profiles: &[Profile],
    home: Option<&str>,
    shell_integration: bool,
) -> Result<Option<LaunchSpec>, ReopenError> {
    let Some(name) = s.profile.as_deref() else {
        return Ok(None);
    };
    let p = profiles
        .iter()
        .find(|p| p.name == name)
        .ok_or_else(|| ReopenError::Missing(name.to_owned()))?;
    launch_spec(p, None, home, shell_integration)
        .map(Some)
        .map_err(ReopenError::Refused)
}

/// A fixed folder: `~` and `~/…` expanded against `home`, else as given.
fn fixed_cwd(path: &str, home: Option<&str>) -> Result<LaunchCwd, CapError> {
    let rest = if path == "~" {
        ""
    } else if let Some(rest) = path.strip_prefix("~/") {
        rest
    } else {
        return WirePath::try_new(path).map(LaunchCwd::Path);
    };
    let Some(home) = home.filter(|h| !h.is_empty()) else {
        return Ok(LaunchCwd::Default);
    };
    let home = home.trim_end_matches('/');
    WirePath::try_new(match (home.is_empty(), rest.is_empty()) {
        (true, true) => "/".to_owned(),
        (_, true) => home.to_owned(),
        (_, false) => format!("{home}/{rest}"),
    })
    .map(LaunchCwd::Path)
}

/// What a profile's row shows: its icon, if any, then its name.
#[must_use]
pub fn item_text(profile: &Profile) -> String {
    match profile.icon.as_deref() {
        Some(icon) if !icon.is_empty() => format!("{icon}  {}", profile.name),
        _ => profile.name.clone(),
    }
}

/// One row of the tab bar's profile list, built when the settings load (not
/// every frame).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileLabel {
    /// The icon and name ([`item_text`]).
    pub text: String,
    /// The profile's shortcut, as "Ctrl+Shift+K".
    pub shortcut: Option<String>,
}

/// The rows of the profile list, one per profile, in order.
#[must_use]
pub fn profile_labels(profiles: &[Profile], bindings: &[(Chord, usize)]) -> Vec<ProfileLabel> {
    profiles
        .iter()
        .enumerate()
        .map(|(i, p)| ProfileLabel {
            text: item_text(p),
            shortcut: profile_chord_label(bindings, i),
        })
        .collect()
}

/// Command palette entries "New Tab: `<name>`", one per configured profile,
/// with the profile's shortcut, then (while a pane has focus in a workspace) "Split with
/// Profile: `<name>`", splitting it right; a name is cut to
/// `NAME_COLUMNS` (the keywords keep it
/// whole). Registered by the composition root after the built-in actions.
pub struct ProfileSource;

impl PaletteSource for ProfileSource {
    fn entries(&self, facts: &WindowFacts<'_>, out: &mut Vec<PaletteEntry>) {
        // The settings loader rejects bad shortcuts; a mismatch shows none.
        let bindings = profile_bindings(facts.profiles, facts.bindings).unwrap_or_default();
        out.extend(facts.profiles.iter().enumerate().map(|(i, p)| {
            let name = short_name(&p.name);
            PaletteEntry {
                label: format!("New Tab: {}", name.text),
                keywords: format!("profile {}", p.name),
                shortcut: profile_chord_label(&bindings, i),
                target: PaletteTarget::Command(Command::NewTabWith(i)),
                uncut: name.cut.then_some(Uncut::Profile(i)),
            }
        }));
        if facts.split_target().is_some() {
            out.extend(facts.profiles.iter().enumerate().map(|(i, p)| {
                let name = short_name(&p.name);
                PaletteEntry {
                    label: format!("Split with Profile: {}", name.text),
                    keywords: format!("split pane profile {}", p.name),
                    shortcut: None,
                    target: PaletteTarget::Deferred(PaletteRow::SplitWithProfile(i)),
                    uncut: name.cut.then_some(Uncut::Profile(i)),
                }
            }));
        }
    }
}

/// What a launch command starts.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Launch {
    /// The profile at `profile` (`None`: the default) at `place`; a
    /// `Current` folder is `cwd_from`'s.
    Terminal {
        profile: Option<usize>,
        place: LaunchPlace,
        cwd_from: Option<TerminalId>,
    },
    /// A split of `term` that starts what [`split_launch`] picks for its
    /// profile, in `cwd_from`'s folder.
    Split {
        term: TerminalId,
        dir: SplitDir,
        cwd_from: Option<TerminalId>,
    },
    /// A window on a new workspace whose tab starts in `cwd_from`'s folder.
    Window { cwd_from: Option<TerminalId> },
}

/// The name of the profile terminal `t` of `ws` was launched from, if any.
pub(crate) fn profile_of(ws: Option<&WorkspaceView>, t: TerminalId) -> Option<&str> {
    ws?.terminals
        .iter()
        .find(|v| v.id == t)
        .and_then(|v| v.profile.as_deref())
}

/// The launch `cmd` starts (`None` for a command that launches nothing).
/// Its folder is the keyboard's terminal's, `keys`: the scratch terminal's
/// while it has the keyboard. A split still goes beside the pane the
/// command names.
pub(crate) fn launch_of(cmd: Command, keys: Option<TerminalId>) -> Option<Launch> {
    let terminal = |profile, place| Launch::Terminal {
        profile,
        place,
        cwd_from: keys,
    };
    Some(match cmd.kind() {
        CommandKind::Launch(LaunchCommand::NewTab) => terminal(None, LaunchPlace::NewTab),
        CommandKind::Launch(LaunchCommand::NewTabWith(i)) => terminal(Some(i), LaunchPlace::NewTab),
        CommandKind::Launch(LaunchCommand::Split(term, dir)) => Launch::Split {
            term,
            dir,
            cwd_from: keys,
        },
        CommandKind::Launch(LaunchCommand::SplitWith(term, dir, i)) => {
            terminal(Some(i), LaunchPlace::Split { term, dir })
        }
        CommandKind::Launch(LaunchCommand::NewWindow) => Launch::Window { cwd_from: keys },
        CommandKind::Workspace(_) | CommandKind::Other => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_config::{
        ProfileCwd, ProfileSplit, Settings, default_bindings, default_profiles, parse_chord,
    };
    use witty_protocol::{LaunchCwd, SplitDir};

    use crate::palette::{BuiltinSource, Palette};

    /// A launch's arguments as plain text.
    fn strs(args: &WireVec<WireText<MAX_ARG>, MAX_ARGS>) -> Vec<&str> {
        args.iter().map(WireText::as_str).collect()
    }

    /// A launch's environment as plain text.
    fn pairs(spec: &LaunchSpec) -> Vec<(&str, &str)> {
        spec.env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }

    /// A split is a shell in the same place, and never a second agent.
    #[test]
    fn a_split_duplicates_a_shell_profile_else_starts_the_default() {
        let focus = Some(TerminalId::from(4));
        let here = LaunchCwd::FromTerminal(TerminalId::from(4));
        let split = |profiles: &[Profile], from: Option<&str>, default: usize| {
            split_launch(profiles, from, default, focus, Some("/home/u"), true)
                .expect("within the caps")
        };
        let mut notes = Profile::default();
        notes.name = "Notes".into();
        notes.cwd = ProfileCwd::Fixed("~/notes".into());
        notes.env.insert("K".into(), "v".into());
        let mut ssh = Profile::default();
        ssh.name = "Box".into();
        ssh.command = Some(vec!["ssh".into(), "box".into()]);
        let mut profiles = default_profiles();
        profiles.extend([notes, ssh]);

        // A shell profile is duplicated, env and all, in the focused folder
        // (not its own fixed one).
        let spec = split(&profiles, Some("Notes"), 0);
        assert_eq!(spec.profile, "Notes");
        assert_eq!(pairs(&spec), [("K", "v")]);
        assert_eq!(spec.cwd, here);
        // An agent profile, a command profile, an unknown name or none: the
        // default profile.
        for from in [Some("Claude Code here"), Some("Box"), Some("Gone"), None] {
            let spec = split(&profiles, from, 0);
            assert_eq!(spec.profile, "Shell", "{from:?}");
            assert_eq!(spec.cwd, here, "{from:?}");
        }
        // `split = "duplicate"` connects again; `"default"` does not duplicate.
        profiles[3].split = Some(ProfileSplit::Duplicate);
        assert_eq!(
            strs(&split(&profiles, Some("Box"), 0).command),
            ["ssh", "box"]
        );
        profiles[2].split = Some(ProfileSplit::Default);
        assert_eq!(split(&profiles, Some("Notes"), 0).profile, "Shell");
        // An agent default profile gives the user's shell, no profile.
        let spec = split(&profiles, Some("Claude Code here"), 1);
        assert_eq!(spec.profile, "");
        assert!(spec.command.is_empty());
        assert_eq!(spec.agent, None);
        assert_eq!(spec.cwd, here);
        assert!(spec.shell_integration);
    }

    #[test]
    fn profile_limits_are_the_wire_caps() {
        // witty-config cannot depend on witty-protocol (both are leaf crates),
        // so it repeats the numbers; a profile that loads must pass the
        // server's launch validation.
        assert_eq!(witty_config::MAX_PROFILE_ARGS, witty_protocol::MAX_ARGS);
        assert_eq!(witty_config::MAX_PROFILE_TEXT, witty_protocol::MAX_ARG);
        assert_eq!(witty_config::MAX_PROFILE_ENV, witty_protocol::MAX_ENV);
    }

    #[test]
    fn a_profile_at_every_config_limit_passes_launch_validation() {
        use witty_config::{MAX_PROFILE_ARGS, MAX_PROFILE_ENV, MAX_PROFILE_TEXT};
        let x = "x".repeat(MAX_PROFILE_TEXT);
        let mut p = Profile::default();
        p.name = "n".repeat(64);
        p.command = Some(vec![x.clone(); MAX_PROFILE_ARGS]);
        p.cwd = ProfileCwd::Fixed(format!("/{}", &x[1..]));
        p.env = (0..MAX_PROFILE_ENV)
            .map(|i| (format!("K{i}"), x.clone()))
            .collect();
        p.agent = Some("a".repeat(64));
        let spec = launch_spec(&p, None, None, true).expect("within the caps");
        let msg = witty_protocol::ClientMsg::Launch {
            spec,
            place: witty_protocol::LaunchPlace::NewTab,
        };
        assert_eq!(witty_protocol::validate_client_msg(&msg), Ok(()));
    }

    #[test]
    fn reopen_launch_resolves_by_name_and_reports_a_missing_profile() {
        let mut p = Profile::default();
        p.name = "Claude Code here".into();
        p.command = Some(vec!["claude".into()]);
        let profiles = [p];
        let mut s = SessionView::default();
        assert_eq!(reopen_launch(&s, &profiles, None, true), Ok(None));

        s.profile = Some(witty_protocol::WireName::cut("Claude Code here"));
        let spec = reopen_launch(&s, &profiles, None, false)
            .unwrap()
            .expect("a launch");
        assert_eq!(spec.profile, "Claude Code here");
        assert_eq!(strs(&spec.command), ["claude"]);
        assert!(!spec.shell_integration);

        s.profile = Some(witty_protocol::WireName::cut("Gone"));
        assert_eq!(
            reopen_launch(&s, &profiles, None, true),
            Err(ReopenError::Missing("Gone".to_owned()))
        );
    }

    fn t(n: u64) -> TerminalId {
        TerminalId::from(n)
    }

    fn with_cwd(cwd: ProfileCwd) -> Profile {
        let mut p = Profile::default();
        p.name = "p".into();
        p.cwd = cwd;
        p
    }

    fn cwd_of(cwd: ProfileCwd, focused: Option<TerminalId>, home: Option<&str>) -> LaunchCwd {
        launch_spec(&with_cwd(cwd), focused, home, true)
            .expect("within the caps")
            .cwd
    }

    #[test]
    fn launch_spec_resolves_cwd_and_home() {
        let home = Some("/home/u");
        assert_eq!(
            cwd_of(ProfileCwd::Current, Some(t(4)), home),
            LaunchCwd::FromTerminal(t(4))
        );
        assert_eq!(cwd_of(ProfileCwd::Current, None, home), LaunchCwd::Default);
        assert_eq!(
            cwd_of(ProfileCwd::Fixed("~/logs".into()), Some(t(4)), home),
            LaunchCwd::Path(witty_protocol::WirePath::new("/home/u/logs").expect("within the cap"))
        );
        assert_eq!(
            cwd_of(ProfileCwd::Fixed("~".into()), None, home),
            LaunchCwd::Path(witty_protocol::WirePath::new("/home/u").expect("within the cap"))
        );
        assert_eq!(
            cwd_of(ProfileCwd::Fixed("~/x".into()), Some(t(4)), None),
            LaunchCwd::Default
        );
        assert_eq!(
            cwd_of(ProfileCwd::Fixed("/srv".into()), Some(t(4)), None),
            LaunchCwd::Path(witty_protocol::WirePath::new("/srv").expect("within the cap"))
        );
        // A trailing slash on HOME does not double up.
        assert_eq!(
            cwd_of(ProfileCwd::Fixed("~/logs".into()), None, Some("/home/u/")),
            LaunchCwd::Path(witty_protocol::WirePath::new("/home/u/logs").expect("within the cap"))
        );

        let mut p = with_cwd(ProfileCwd::Current);
        p.name = "Logs".into();
        p.env.insert("ZED".into(), "1".into());
        p.env.insert("ALPHA".into(), "2".into());
        let spec = launch_spec(&p, None, home, false).expect("within the caps");
        assert!(spec.command.is_empty());
        assert_eq!(pairs(&spec), [("ALPHA", "2"), ("ZED", "1")]);
        assert!(!spec.shell_integration);
        assert_eq!(spec.agent, None);
        assert_eq!(spec.profile, "Logs");

        let claude = &default_profiles()[1];
        let spec = launch_spec(claude, Some(t(2)), home, true).expect("within the caps");
        assert_eq!(strs(&spec.command), ["claude"]);
        assert_eq!(spec.agent.as_deref(), Some("claude-code"));
        assert_eq!(spec.profile, "Claude Code here");
        assert!(spec.shell_integration);
        assert_eq!(spec.cwd, LaunchCwd::FromTerminal(t(2)));
    }

    #[test]
    fn a_launch_over_a_wire_cap_is_refused_not_cut() {
        // A fixed folder within the config's cap, expanded against a long `home`, is over the wire's: refused.
        let home = format!("/{}", "h".repeat(MAX_ARG));
        let err = launch_spec(
            &with_cwd(ProfileCwd::Fixed("~/logs".into())),
            None,
            Some(&home),
            true,
        )
        .expect_err("refused");
        assert!(
            matches!(
                err,
                CapError::TooLarge {
                    field: "path",
                    limit: MAX_ARG,
                    ..
                }
            ),
            "{err:?}"
        );
        // A name the config would refuse (over the wire's characters) is refused too.
        let mut p = Profile::default();
        p.name = "n".repeat(witty_protocol::MAX_TITLE + 1);
        assert!(launch_spec(&p, None, None, true).is_err());
        // An argument with a NUL is the validator's to refuse (no type carries that rule); the launch builds.
        let mut nul = Profile::default();
        nul.name = "nul".into();
        nul.command = Some(vec!["a\0b".into()]);
        assert!(launch_spec(&nul, None, None, true).is_ok());
    }

    #[test]
    fn profile_source_lists_each_profile_as_new_tab() {
        let mut s = Settings::default();
        s.profiles = default_profiles();
        s.profiles[1].shortcut = Some("ctrl+shift+k".into());
        let b = default_bindings();
        let cx = WindowFacts {
            profiles: &s.profiles,
            bindings: &b,
            ..WindowFacts::empty()
        };
        let mut out = Vec::new();
        ProfileSource.entries(&cx, &mut out);
        let rows: Vec<_> = out
            .iter()
            .map(|e| (e.label.as_str(), e.shortcut.as_deref(), e.target.clone()))
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    "New Tab: Shell",
                    Some("Ctrl+Shift+1"),
                    PaletteTarget::Command(Command::NewTabWith(0))
                ),
                (
                    "New Tab: Claude Code here",
                    Some("Ctrl+Shift+K"),
                    PaletteTarget::Command(Command::NewTabWith(1))
                ),
            ]
        );
        assert_eq!(out[1].keywords, "profile Claude Code here");

        let mut all = Vec::new();
        BuiltinSource.entries(&cx, &mut all);
        ProfileSource.entries(&cx, &mut all);
        let mut p = Palette::new(all);
        p.set_query("claude", |_| true);
        assert_eq!(
            p.chosen().map(|e| e.target.clone()),
            Some(PaletteTarget::Command(Command::NewTabWith(1)))
        );
    }

    #[test]
    fn profile_source_lists_split_with_profile_when_a_pane_has_focus() {
        let profiles = default_profiles();
        let b = default_bindings();
        let mut cx = WindowFacts {
            profiles: &profiles,
            bindings: &b,
            ..WindowFacts::empty()
        };
        let splits = |cx: &WindowFacts<'_>| {
            let mut out = Vec::new();
            ProfileSource.entries(cx, &mut out);
            out.into_iter()
                .filter(|e| e.label.starts_with("Split"))
                .map(|e| (e.label, e.target))
                .collect::<Vec<_>>()
        };
        assert_eq!(splits(&cx), []);
        cx.focused = Some(t(4));
        cx.has_workspace = true;
        assert_eq!(
            splits(&cx),
            [
                (
                    "Split with Profile: Shell".to_owned(),
                    PaletteTarget::Deferred(PaletteRow::SplitWithProfile(0))
                ),
                (
                    "Split with Profile: Claude Code here".to_owned(),
                    PaletteTarget::Deferred(PaletteRow::SplitWithProfile(1))
                ),
            ]
        );
    }

    #[test]
    fn split_with_profile_rows_resolve_against_the_window_when_picked() {
        let row = PaletteTarget::Deferred(PaletteRow::SplitWithProfile(1));
        let mut cx = WindowFacts {
            focused: Some(t(9)),
            has_workspace: true,
            ..WindowFacts::empty()
        };
        // The pane focused now, not the one focused when the palette opened.
        assert_eq!(
            row.resolve(&cx),
            Some(Command::SplitWith(t(9), SplitDir::Right, 1))
        );
        // The pane went away.
        cx.focused = None;
        assert_eq!(row.resolve(&cx), None);
    }

    #[test]
    fn profile_source_lists_no_split_with_profile_without_a_workspace() {
        let s = Settings::default();
        let b = default_bindings();
        // A stale focus: the window shows no workspace (only the Overview).
        let cx = WindowFacts {
            profiles: &s.profiles,
            bindings: &b,
            focused: Some(t(4)),
            has_workspace: false,
            ..WindowFacts::empty()
        };
        let mut out = Vec::new();
        ProfileSource.entries(&cx, &mut out);
        let splits = out.iter().filter(|e| e.label.starts_with("Split")).count();
        assert_eq!(splits, 0);
    }

    #[test]
    fn profile_labels_show_icon_name_and_shortcut() {
        let mut ps = default_profiles();
        ps[1].shortcut = Some("ctrl+shift+k".into());
        let chord = parse_chord("ctrl+shift+k").unwrap();
        let labels = profile_labels(&ps, &[(chord, 1)]);
        assert_eq!(labels[0].text, ">_  Shell");
        assert_eq!(labels[0].shortcut, None);
        assert_eq!(labels[1].text, "*  Claude Code here");
        assert_eq!(labels[1].shortcut.as_deref(), Some("Ctrl+Shift+K"));
    }

    #[test]
    fn built_in_icons_render_in_the_chrome_font() {
        // The chrome uses Inter with egui's default fonts behind it: a glyph
        // they all lack is drawn as a box. Buttons and menu rows (the New
        // list's profile rows among them) use the proportional family; the
        // New button's "▾" is checked with the chrome's other glyphs in
        // `chrome`'s tests.
        let mut h = crate::test_frame::HeadlessUi::unstyled(egui::Vec2::splat(100.0));
        h.frame(Vec::new(), |_| {});
        let ctx = &h.ctx;
        let proportional = egui::FontId::proportional(14.0);
        for p in default_profiles() {
            let icon = p.icon.unwrap_or_default();
            assert!(
                ctx.fonts_mut(|f| f.has_glyphs(&proportional, &icon)),
                "{icon:?} has no glyph in the chrome font"
            );
        }
    }
}
