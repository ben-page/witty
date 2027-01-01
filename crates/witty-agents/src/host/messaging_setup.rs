//! Turning messages on and off in an agent's configuration (ADR-0022): the agent's own commands for Witty's MCP server,
//! and the change to its settings file. One [`Setup`] is carried out from its start to its end on a thread of its own.
//!
//! Only an entry of Witty's own is ever removed or replaced ([`SetupEntry`]). A step that fails undoes the ones before
//! it, and what may be left all the same is told to the user with the command that removes it.

use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use witty_core::{
    AfterSetup, AgentMessaging, GlobalIntegration, IntegrationError, MCP_SERVER_NAME,
    MessagingSettings, MessagingSetup, SetupEntry, shell_line,
};
use witty_platform::FileStamp;

use super::Registered;
use super::command::{CommandRunner, why_failed};
use crate::codex::reload::Reload;
use crate::guard::guarded;
use crate::settings_write::{self, Change};

/// How long the agent's shared server has to take its new configuration.
const RELOAD_LIMIT: Duration = Duration::from_secs(10);

/// What the user was shown, or what they once allowed, with all that it takes to do it.
#[derive(Clone)]
pub(super) struct Setup {
    pub(super) agent: Registered,
    pub(super) plan: MessagingSetup,
    /// The environment of the commands.
    pub(super) env: Vec<(String, String)>,
    /// Those of its variables that say whose configuration the commands change.
    pub(super) named: &'static [&'static str],
    pub(super) runner: Arc<dyn CommandRunner>,
    /// How long each command may take.
    pub(super) limit: Duration,
    /// Set once the user turned messages off again.
    pub(super) cancelled: Arc<AtomicBool>,
}

/// What a thread does with a [`Setup`].
pub(super) enum Work {
    /// Turns messages on. The settings file has to be the one of the stamp until the first command runs; `known` are
    /// the user's own rules as they were found last time.
    On {
        shown: Option<FileStamp>,
        known: Vec<String>,
    },
    /// Takes away all of Witty's but the user's own rules, `keep`.
    Off { keep: Vec<String> },
    /// What follows once messages are on.
    After,
}

/// How it ended. An error is for the user to read.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Ended {
    /// With the rules that are the user's own.
    On(Result<Vec<String>, Failure>),
    /// With what may be left.
    Off(Result<(), String>),
    After(Result<(), String>),
}

/// Why messages were not turned on.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Failure {
    pub(super) why: String,
    /// What may be left in the agent's configuration, if it is not all as it was.
    pub(super) left: Option<String>,
}

impl Failure {
    /// Nothing is left.
    pub(super) fn clean(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            left: None,
        }
    }
}

/// What turning messages on did to the agent's entry so far.
#[derive(Clone, Copy, Default)]
struct Did {
    /// It ran the command that adds it, whatever came of that.
    added: bool,
    /// It began to remove an older one of Witty's.
    replaced: bool,
}

impl Setup {
    pub(super) fn carry_out(&self, work: Work) -> Ended {
        match work {
            Work::On { shown, known } => Ended::On(self.turn_on(shown, &known)),
            Work::Off { keep } => Ended::Off(self.turn_off(&keep)),
            Work::After => Ended::After(self.after()),
        }
    }

    fn turn_on(&self, shown: Option<FileStamp>, known: &[String]) -> Result<Vec<String>, Failure> {
        // Before anything is changed: what the user was shown has to be what they would get.
        if let (Some(settings), Some(shown)) = (&self.plan.settings, shown) {
            settings_write::check(Path::new(&settings.path), shown)
                .map_err(|e| Failure::clean(e.to_string()))?;
        }
        let mut did = Did::default();
        match self.entry() {
            Ok(SetupEntry::Current) => {}
            Ok(SetupEntry::Absent) => self.add(&mut did)?,
            Ok(SetupEntry::Stale) => {
                did.replaced = true;
                self.run(&self.plan.commands.remove)
                    .map_err(|e| self.undone(e, did))?;
                self.add(&mut did)?;
            }
            Ok(SetupEntry::SwitchedOff) => return Err(Failure::clean(self.switched_off())),
            Ok(_) => return Err(Failure::clean(self.not_ours())),
            Err(e) => {
                return Err(Failure::clean(format!(
                    "Witty cannot tell whether {} already has an MCP server named {MCP_SERVER_NAME} ({e})",
                    self.agent.name
                )));
            }
        }
        self.go_on().map_err(|e| self.undone(e, did))?;
        let Some(settings) = &self.plan.settings else {
            return Ok(Vec::new());
        };
        let change = Added::new(self, known);
        // The file as the agent's own commands left it: each start of an agent can move old settings of its own into
        // it. Witty adds what the user was shown to whatever is there, so that is no reason to ask again.
        settings_write::change(Path::new(&settings.path), &change, None).map_err(|e| {
            let mut failure = self.undone(e.to_string(), did);
            if e.may_have_left_it() {
                let file = settings_left(settings);
                failure.left = Some(match failure.left {
                    Some(entry) => format!("{file}. {entry}"),
                    None => file,
                });
            }
            failure
        })?;
        Ok(change.users.into_inner())
    }

    /// Adds the entry and looks whether it is there. A command that failed can have added it all the same.
    fn add(&self, did: &mut Did) -> Result<(), Failure> {
        self.go_on().map_err(|e| self.undone(e, *did))?;
        did.added = true;
        self.run(&self.plan.commands.add)
            .and_then(|()| match self.entry()? {
                SetupEntry::Current => Ok(()),
                _ => Err(format!(
                    "{} has no working entry after `{}`",
                    self.agent.name,
                    self.shown(&self.plan.commands.add)
                )),
            })
            .map_err(|e| self.undone(e, *did))
    }

    /// `why` it failed, once the entry is gone again; and what is left if it is not.
    fn undone(&self, why: String, did: Did) -> Failure {
        let left = self.remove_entry(did).err();
        let why = if did.replaced && left.is_none() {
            format!("{why}. Witty's own older entry is gone")
        } else {
            why
        };
        Failure { why, left }
    }

    fn turn_off(&self, keep: &[String]) -> Result<(), String> {
        let settings = self
            .plan
            .settings
            .as_ref()
            .map_or(Ok(()), |settings| self.clean(settings, keep));
        // Whatever became of the first: the more is gone, the better.
        match (settings, self.remove_entry(Did::default())) {
            (Ok(()), done) | (done, Ok(())) => done,
            (Err(a), Err(b)) => Err(format!("{a}. {b}")),
        }
    }

    fn clean(&self, settings: &GlobalIntegration, keep: &[String]) -> Result<(), String> {
        settings_write::change(
            Path::new(&settings.path),
            &Removed { setup: self, keep },
            None,
        )
        .map_err(|e| format!("{}: {e}", settings_left(settings)))
    }

    /// Removes the entry if it is Witty's. An error says what may be left.
    fn remove_entry(&self, did: Did) -> Result<(), String> {
        match self.entry() {
            // After Witty's own command, one that is not its own need not be another's.
            Ok(SetupEntry::Other) if did.added => Err(format!(
                "{} has an MCP server named {MCP_SERVER_NAME} now that Witty does not recognise. If it is not yours, {}",
                self.agent.name,
                self.removes_it()
            )),
            Ok(SetupEntry::Absent | SetupEntry::Other) => Ok(()),
            Ok(_) => self
                .run(&self.plan.commands.remove)
                .map_err(|e| self.entry_left(&e)),
            Err(e) => Err(self.entry_left(&e)),
        }
    }

    fn entry_left(&self, why: &str) -> String {
        format!(
            "Witty's MCP server may still be set up ({why}); {}",
            self.removes_it()
        )
    }

    fn removes_it(&self) -> String {
        format!("`{}` removes it", self.shown(&self.plan.commands.remove))
    }

    /// All that can be left when nothing is known of how far it came, `why`.
    pub(super) fn all_left(&self, why: &str) -> String {
        let entry = self.entry_left(why);
        match &self.plan.settings {
            Some(s) => format!("{entry}. {}", settings_left(s)),
            None => entry,
        }
    }

    /// The command as the user reads it and can run it: with the variables that say whose configuration it changes, where
    /// they are set.
    pub(super) fn shown(&self, argv: &[String]) -> String {
        let set = self
            .env
            .iter()
            .filter(|(k, _)| self.named.contains(&k.as_str()));
        let set = set.map(|(k, v)| format!("{k}={} ", shell_line(std::slice::from_ref(v))));
        set.collect::<String>() + &shell_line(argv)
    }

    fn after(&self) -> Result<(), String> {
        match self.plan.after {
            AfterSetup::Nothing => Ok(()),
            AfterSetup::ReloadCodex => {
                let program = self.plan.commands.add.first().cloned();
                let argv: Vec<String> = program
                    .into_iter()
                    .chain(["app-server", "proxy"].map(str::to_owned))
                    .collect();
                self.runner
                    .talk(&argv, &self.env, RELOAD_LIMIT, &mut Reload::default())
            }
        }
    }

    /// What the agent has under Witty's name now. An error says why that cannot be told: it never stands for "nothing".
    fn entry(&self) -> Result<SetupEntry, String> {
        let check = &self.plan.commands.check;
        let output = self.runner.ask(check, &self.env, self.limit)?;
        let entry = guarded("setup entry", || {
            Some(self.agent.adapter.messaging()?.setup_entry(&output))
        });
        match entry.flatten().unwrap_or(SetupEntry::Unclear) {
            SetupEntry::Hidden => Err(format!(
                "an MCP server named {MCP_SERVER_NAME} in another scope hides it"
            )),
            SetupEntry::Unclear if output.code != 0 => Err(why_failed(check, &output)),
            SetupEntry::Unclear => Err("Witty cannot read the answer".to_owned()),
            entry => Ok(entry),
        }
    }

    fn run(&self, argv: &[String]) -> Result<(), String> {
        self.runner.run(argv, &self.env, self.limit).map(drop)
    }

    fn go_on(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err("they were turned off again".to_owned());
        }
        Ok(())
    }

    fn not_ours(&self) -> String {
        format!(
            "{} already has an MCP server named {MCP_SERVER_NAME} that is not Witty's, and Witty leaves it alone",
            self.agent.name
        )
    }

    fn switched_off(&self) -> String {
        format!(
            "Witty's MCP server is switched off in {}. Switch it on there, or remove it, and try again",
            self.agent.name
        )
    }

    /// Whether the settings file, which is `current`, has all that turning messages on writes.
    pub(super) fn is_in_settings(&self, current: Option<&[u8]>) -> bool {
        let added = guarded("messages settings", || {
            self.settings(|s| s.is_added(current))
        });
        matches!(added, Some(Ok(true)))
    }

    /// `ask` of the adapter's part for the settings file.
    fn settings<R>(
        &self,
        ask: impl Fn(&dyn MessagingSettings) -> R,
    ) -> Result<R, IntegrationError> {
        let settings = self
            .agent
            .adapter
            .messaging()
            .and_then(AgentMessaging::settings);
        settings.map(ask).ok_or_else(|| {
            IntegrationError::Unsupported("the agent has no settings to change".to_owned())
        })
    }
}

fn settings_left(settings: &GlobalIntegration) -> String {
    format!(
        "{} may still have Witty's hook and permissions",
        settings.path
    )
}

/// The change that turns messages on.
struct Added<'a> {
    setup: &'a Setup,
    known: &'a [String],
    /// The user's own rules in the file that was changed.
    users: RefCell<Vec<String>>,
}

impl<'a> Added<'a> {
    fn new(setup: &'a Setup, known: &'a [String]) -> Self {
        Self {
            setup,
            known,
            users: RefCell::default(),
        }
    }
}

impl Change for Added<'_> {
    fn make(&self, current: Option<&[u8]>) -> Result<Option<Vec<u8>>, IntegrationError> {
        let users = self
            .setup
            .settings(|s| s.users_rules(current, self.known))?;
        self.users.replace(users);
        self.setup.settings(|s| s.add(current))?.map(Some)
    }

    fn is_made(&self, current: Option<&[u8]>) -> bool {
        self.setup
            .settings(|s| s.is_added(current))
            .unwrap_or(false)
    }
}

/// The change that turns them off.
struct Removed<'a> {
    setup: &'a Setup,
    keep: &'a [String],
}

impl Change for Removed<'_> {
    fn make(&self, current: Option<&[u8]>) -> Result<Option<Vec<u8>>, IntegrationError> {
        let Some(current) = current else {
            return Ok(None);
        };
        self.setup
            .settings(|s| s.remove(current, self.keep))?
            .map(Some)
    }

    fn is_made(&self, current: Option<&[u8]>) -> bool {
        current.is_none_or(|c| matches!(self.make(Some(c)), Ok(Some(new)) if new == c))
    }
}
