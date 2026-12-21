//! Use only information already returned to this window. History never initiates a hosting call.
use std::sync::Arc;
use witty_core::{
    git::manage::valid_name,
    hosting::{ParsedRemote, parse_remote_url},
};
use witty_protocol::{
    GitSnapshot, WireName,
    hosting::{HostedRepoView, HostingAnswer},
};

use super::HostingState;

#[derive(Clone, Copy)]
pub(in crate::app::git) struct DefaultBranch<'a> {
    remote: &'a str,
    pub name: &'a str,
}

impl DefaultBranch<'_> {
    pub fn matches(self, label: &str) -> bool {
        label == self.name
            || label
                .strip_prefix(self.remote)
                .and_then(|s| s.strip_prefix('/'))
                == Some(self.name)
    }
}

/// Keep just the coordinates and branch of recently listed or created repositories.
#[derive(Clone, Default)]
pub(in crate::app::git) struct Defaults(Arc<Vec<(ParsedRemote, WireName)>>);

impl Defaults {
    pub fn update(&mut self, answer: &HostingAnswer) {
        match answer {
            HostingAnswer::Repos { items, .. } => {
                for repo in items {
                    self.remember(repo);
                }
            }
            HostingAnswer::RepoCreated(repo) => self.remember(repo),
            HostingAnswer::RepoDeleted {
                host,
                owner_path,
                repo_name,
            } => {
                Arc::make_mut(&mut self.0).retain(|(r, _)| {
                    r.host.as_str() != host.as_str()
                        || r.owner_path != owner_path.as_str()
                        || r.repo_name != repo_name.as_str()
                });
            }
            _ => {}
        }
    }

    fn remember(&mut self, repo: &HostedRepoView) {
        let Some(key) = parse_remote_url(&repo.web_url) else {
            return;
        };
        if key.owner_path != repo.owner_path.as_str() || key.repo_name != repo.name.as_str() {
            return;
        }
        let entries = Arc::make_mut(&mut self.0);
        entries.retain(|(r, _)| r != &key);
        if valid_name(&repo.default_branch) {
            entries.insert(0, (key, repo.default_branch.clone()));
            entries.truncate(128);
        }
    }
}

impl HostingState {
    pub(in crate::app::git) fn default_branch<'a>(
        &'a self,
        data: &'a GitSnapshot,
    ) -> Option<DefaultBranch<'a>> {
        let selected = self.active_remote();
        if let Some(remote) = selected
            && let Some((_, name)) = self.defaults.0.iter().find(|(key, _)| {
                key.host.as_str() == remote.host.as_str()
                    && key.owner_path == remote.owner_path.as_str()
                    && key.repo_name == remote.repo_name.as_str()
            })
        {
            return Some(DefaultBranch {
                remote: &remote.remote_name,
                name,
            });
        }
        let heads = &data.remote_heads;
        let (remote, name) = if let Some(remote) = selected {
            heads
                .iter()
                .find(|(r, _)| r.as_str() == remote.remote_name.as_str())?
        } else if heads.len() == 1 {
            heads.first()?
        } else {
            heads.iter().find(|(r, _)| r.as_str() == "origin")?
        };
        Some(DefaultBranch { remote, name })
    }
}
