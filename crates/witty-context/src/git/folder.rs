//! Which path a lookup uses for a terminal's folder: where the reported path leads now, with every symlink resolved, so
//! a stuck call on it refuses its whole mount.
//!
//! The shell's canonical folder never decides this. It may be another folder than the reported one: a nested shell
//! reports its own, and a symlink can be pointed elsewhere under a shell that stays. Nor would one device and inode
//! for both make them one place: a bind mount shares them with the folder it shows, but has other parents, and git
//! finds a repo through the parents. (No test pins that: a bind mount needs a user namespace.) The canonical folder is
//! only looked at first, so that a dead mount is met under the path that names it. A known context is therefore always
//! that of the reported path. But while the canonical folder does not answer, the context is unknown, also when the
//! reported path leads to a healthy folder elsewhere.

use std::path::Path;

use witty_core::{ContextFolder, ContextRetry};
use witty_platform::probe::PathKind;

use super::GitProvider;

impl GitProvider {
    /// The path to look `folder` up under, and its kind: the path the logical one leads to now, which is canonical; or
    /// the logical one as given when it leads nowhere or to a path that is not UTF-8.
    ///
    /// A canonical path equal to the logical one as text is taken without a call. Another one is looked at before the
    /// logical path, in a call of its own: when it hangs, its mount is refused, and the logical path, which may lead to
    /// the same mount, is not tried. A logical path that hangs refuses only itself. A relative canonical path counts as
    /// none.
    ///
    /// # Errors
    /// Unknown: one of the paths did not answer.
    pub(super) fn settle(
        &mut self,
        folder: &ContextFolder,
    ) -> Result<(String, PathKind), ContextRetry> {
        let logical = &folder.logical;
        match &folder.canonical {
            Some(canonical) if canonical == logical => {
                return Ok((canonical.clone(), PathKind::Canonical));
            }
            Some(canonical) if Path::new(canonical).is_absolute() => {
                let at = canonical.clone();
                // Only whether it answers matters.
                self.probe_canonical(&check_key(canonical), canonical, move || {
                    let _ = std::fs::metadata(at);
                })?;
            }
            _ => {}
        }
        let at = logical.clone();
        let resolved =
            self.probe_as(&check_key(logical), logical, PathKind::AsGiven, move || {
                std::fs::canonicalize(at)
                    .ok()?
                    .into_os_string()
                    .into_string()
                    .ok()
            })?;
        Ok(match resolved {
            Some(path) => (path, PathKind::Canonical),
            None => (logical.clone(), PathKind::AsGiven),
        })
    }
}

/// The back-off key of the checks on `path`, apart from the key of a lookup under `path`, which is the path itself:
/// this one is relative, and a lookup's path never is. So any answer on `path` can end this run of failures, and none
/// of those ends a back-off that `git` is owed.
pub(super) fn check_key(path: &str) -> String {
    format!("check:{path}")
}

#[cfg(test)]
mod tests;
