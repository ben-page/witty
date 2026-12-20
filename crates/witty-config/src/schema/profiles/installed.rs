//! The server supplies both lists in menu order. The config crate knows no wire types.

use super::Profile;

/// Programs the server found for this user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Installed {
    /// Registered adapters with a launch command on PATH.
    pub agents: Vec<InstalledAgent>,
    /// Interactive shells other than the user's login shell.
    pub shells: Vec<InstalledShell>,
}

/// One installed agent.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct InstalledAgent {
    /// Adapter id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Program and arguments.
    pub command: Vec<String>,
}

impl InstalledAgent {
    /// One registered adapter and its launch command.
    #[must_use]
    pub fn new(id: &str, name: &str, command: Vec<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            command,
        }
    }
}

/// One installed interactive shell.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct InstalledShell {
    /// Program name, stable across moves.
    pub name: String,
    /// Display name.
    pub display: String,
    /// Absolute executable path.
    pub path: String,
}

impl InstalledShell {
    /// An interactive shell found by the server.
    #[must_use]
    pub fn new(name: &str, display: &str, path: &str) -> Self {
        Self {
            name: name.into(),
            display: display.into(),
            path: path.into(),
        }
    }
}

impl Installed {
    /// Programs in menu order, keyed independently of the profile's editable name.
    pub(crate) fn profiles(&self) -> impl Iterator<Item = (String, Profile)> {
        let agents = self.agents.iter().map(|a| {
            (
                format!("agent:{}", a.id),
                Profile {
                    name: format!("{} here", a.name),
                    command: Some(a.command.clone()),
                    agent: Some(a.id.clone()),
                    icon: Some("*".into()),
                    ..Profile::default()
                },
            )
        });
        let shells = self.shells.iter().map(|s| {
            (
                format!("shell:{}", s.name),
                Profile {
                    name: s.display.clone(),
                    command: Some(vec![s.path.clone()]),
                    icon: Some(">_".into()),
                    ..Profile::default()
                },
            )
        });
        agents.chain(shells)
    }
}

/// Without configured profiles, offer the default shell, installed agents and other shells.
#[must_use]
pub fn builtin_profiles(installed: &Installed) -> Vec<Profile> {
    let shell = Profile {
        name: "Shell".into(),
        icon: Some(">_".into()),
        ..Profile::default()
    };
    std::iter::once(shell)
        .chain(installed.profiles().map(|(_, p)| p))
        .collect()
}

/// Sample profiles for tests and benchmarks that exercise a second launch command.
#[must_use]
pub fn default_profiles() -> Vec<Profile> {
    builtin_profiles(&Installed {
        agents: vec![InstalledAgent::new(
            "claude-code",
            "Claude Code",
            vec!["claude".into()],
        )],
        shells: vec![],
    })
}
