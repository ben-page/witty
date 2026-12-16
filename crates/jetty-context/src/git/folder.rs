//! Which path a lookup uses for a terminal's folder: the canonical one, whose stuck calls refuse their whole mount, or
//! the one the folder was reported under.
//!
//! The canonical path is the folder of the shell, and the reported one may be another folder: a nested shell reports
//! its own, and a symlink can be pointed elsewhere under a shell that stays. So the canonical path is used only after
//! both were seen to name one folder. It can save time, never change the answer.

use std::path::Path;

use jetty_core::{ContextFolder, ContextRetry};
use jetty_platform::file_identity;
use jetty_platform::probe::PathKind;

use super::GitProvider;

impl GitProvider {
    /// The path to look `folder` up under, and its kind: the canonical one when it equals the logical one as text (no
    /// call is made) or has its device and inode; else the logical one, also when either is not there. A relative
    /// canonical path counts as none.
    ///
    /// The canonical path is looked at first, in a call of its own: when it hangs, its mount is refused, and the
    /// logical path, which may lead to the same mount, is not tried. A logical path that hangs refuses only itself.
    ///
    /// # Errors
    /// Unknown: one of the paths did not answer, so whether they name one folder is not known.
    pub(super) fn settle(
        &mut self,
        folder: &ContextFolder,
    ) -> Result<(String, PathKind), ContextRetry> {
        let logical = &folder.logical;
        let canonical = match &folder.canonical {
            Some(path) if Path::new(path).is_absolute() => path,
            _ => return Ok((logical.clone(), PathKind::AsGiven)),
        };
        let same = canonical == logical
            || match self.identity(canonical, PathKind::Canonical)? {
                Some(id) => self.identity(logical, PathKind::AsGiven)? == Some(id),
                None => false,
            };
        Ok(if same {
            (canonical.clone(), PathKind::Canonical)
        } else {
            (logical.clone(), PathKind::AsGiven)
        })
    }

    /// The device and inode `path` leads to; `None` when nothing is there. An answer ends the run of failures of this
    /// check, and no other: it does not show that `git`, or a later call of the lookup, answers there.
    fn identity(&mut self, path: &str, kind: PathKind) -> Result<Option<(u64, u64)>, ContextRetry> {
        let key = check_key(path);
        let at = path.to_owned();
        let found = self.probe_as(&key, path, kind, move || {
            std::fs::metadata(at).ok().map(|meta| file_identity(&meta))
        })?;
        self.runner.succeeded(&key);
        Ok(found)
    }
}

/// The back-off key of the check on `path`, apart from the key of a lookup under `path`, which is the path itself:
/// this one is relative, and a lookup's path never is.
fn check_key(path: &str) -> String {
    format!("check:{path}")
}

#[cfg(test)]
mod tests;
