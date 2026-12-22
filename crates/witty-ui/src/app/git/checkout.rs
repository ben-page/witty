//! A reviewed worktree launch. Git owns creation. A fresh snapshot of the same
//! repository and checkout is required before each launch, including retry.

use egui::Ui;
use witty_config::{Profile, ProfileCwd};
use witty_protocol::{
    GitRefKind, GitSnapshot, LaunchCwd, LaunchSpec, WirePath,
    review::Oid,
    write::{Outcome, manage::Request},
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub(super) struct Inputs<'a> {
    pub home: Option<&'a str>,
    pub settings: &'a witty_config::Settings,
}

#[derive(Default)]
pub(super) struct Draft {
    profile: Option<Profile>,
    consent: Option<WirePath>,
    home: Option<String>,
}

impl Draft {
    pub(super) fn choose(&mut self, profile: &Profile, home: Option<&str>) {
        self.home = home.map(str::to_owned);
        self.profile = Some(profile.clone());
        self.consent = None;
    }

    fn conflict(&self, path: &WirePath, home: Option<&str>) -> Option<&str> {
        let ProfileCwd::Fixed(fixed) = &self.profile.as_ref()?.cwd else {
            return None;
        };
        (crate::home_path::expand(fixed, home) != path.as_str()).then_some(fixed)
    }

    fn allowed(&self, path: &WirePath, home: Option<&str>) -> bool {
        self.conflict(path, home).is_none() || self.consent.as_ref() == Some(path)
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        profiles: &[Profile],
        path: Option<&WirePath>,
        home: Option<&str>,
    ) -> bool {
        ui.label("After creation");
        egui::ComboBox::from_id_salt("worktree-profile")
            .selected_text(
                self.profile
                    .as_ref()
                    .map_or("Create only", |p| p.name.as_str()),
            )
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(self.profile.is_none(), "Create only")
                    .clicked()
                {
                    *self = Self::default();
                }
                for p in profiles {
                    if ui
                        .selectable_label(
                            self.profile.as_ref() == Some(p),
                            format!("Start {}", p.name),
                        )
                        .clicked()
                    {
                        self.choose(p, home);
                    }
                }
            });
        let Some(profile) = &self.profile else {
            return true;
        };
        if !profiles.contains(profile) {
            ui.label("This profile changed. Select it again.");
            return false;
        }
        if self.consent.as_ref() != path {
            self.consent = None;
        }
        let Some(path) = path else { return false };
        if let Some(fixed) = self.conflict(path, home) {
            ui.label(format!("{} normally starts in {fixed}.", profile.name));
            let mut consent = self.consent.is_some();
            if ui
                .checkbox(&mut consent, format!("Use {path} for this launch only"))
                .changed()
            {
                self.consent = consent.then(|| path.clone());
            }
        }
        self.allowed(path, home)
    }

    pub(super) fn prepare(&self, snapshot: &GitSnapshot, request: &Request) -> Option<Launch> {
        let Request::Add { row, path, local } = request else {
            return None;
        };
        // Check the destination again when the form becomes a review request.
        if !self.allowed(path, self.home.as_deref()) {
            return None;
        }
        let source = snapshot.references.get(*row as usize)?;
        Some(Launch {
            profile: self.profile.clone()?,
            path: path.clone(),
            root: snapshot.root.clone(),
            repo: snapshot.repo.clone(),
            branch: local.as_deref().unwrap_or(&source.name).to_owned(),
            commit: source.oid.clone()?,
            phase: Phase::Review,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Review,
    Confirmed,
    Checking,
    Ready,
    Sent,
    Blocked,
}

pub(super) struct Launch {
    profile: Profile,
    path: WirePath,
    root: WirePath,
    repo: WirePath,
    branch: String,
    commit: Oid,
    phase: Phase,
}

impl Launch {
    pub(super) fn confirm(&mut self) {
        if self.phase == Phase::Review {
            self.phase = Phase::Confirmed;
        }
    }

    pub(super) fn finish(&mut self, out: &Outcome) -> bool {
        if !out.success
            || out.uncertain
            || out.open.as_ref() != Some(&self.path)
            || self.phase != Phase::Confirmed
        {
            return false;
        }
        self.phase = if out.refresh {
            Phase::Checking
        } else {
            Phase::Blocked
        };
        true
    }

    pub(super) fn checked(&mut self, board: &GitSnapshot) {
        if !matches!(self.phase, Phase::Checking | Phase::Ready) {
            return;
        }
        let linked = board
            .worktrees
            .iter()
            .any(|w| !w.prunable && w.path == self.path && w.branch.as_str() == self.branch);
        let unchanged = board.references.iter().any(|r| {
            r.kind == GitRefKind::Branch
                && r.name.as_str() == self.branch
                && r.oid.as_ref() == Some(&self.commit)
        });
        self.phase = if board.root == self.root && board.repo == self.repo && linked && unchanged {
            Phase::Ready
        } else {
            Phase::Blocked
        };
    }

    pub(super) fn take(&mut self, profiles: &[Profile], shell: bool) -> Option<LaunchSpec> {
        if self.phase != Phase::Ready {
            return None;
        }
        self.phase = Phase::Blocked;
        let profile = profiles.iter().find(|p| *p == &self.profile)?;
        // Resolve the reviewed command with the worktree as its single-use directory.
        // The saved profile retains its configured folder.
        let mut spec = crate::profiles::launch_spec(profile, None, None, shell).ok()?;
        spec.cwd = LaunchCwd::Path(self.path.clone());
        self.phase = Phase::Sent;
        Some(spec)
    }

    pub(super) fn leave(&mut self) {
        if self.phase != Phase::Sent {
            self.phase = Phase::Blocked;
        }
    }

    pub(super) fn retry(&mut self) {
        if matches!(self.phase, Phase::Blocked | Phase::Sent) {
            self.phase = Phase::Checking;
        }
    }

    pub(super) fn review(&self, ui: &mut Ui) {
        ui.label(format!(
            "After creation, start {} in {}.",
            self.profile.name, self.path
        ));
    }

    pub(super) fn result(&mut self, ui: &mut Ui, ready: bool) -> bool {
        ui.label(self.path.as_str());
        match self.phase {
            Phase::Checking | Phase::Ready => {
                ui.label("Checking the new worktree…");
                return false;
            }
            Phase::Blocked => {
                ui.label(format!(
                    "{} could not start. Check the selected profile, branch and folder. Your checkout is still available.",
                    self.profile.name
                ));
            }
            Phase::Sent => {
                ui.label(format!(
                    "Start requested for {}. If the program failed to start, retry here.",
                    self.profile.name
                ));
            }
            _ => return false,
        }
        if ui
            .add_enabled(
                ready,
                egui::Button::new(format!("Retry {}", self.profile.name)),
            )
            .clicked()
        {
            self.retry();
            return true;
        }
        false
    }
}
