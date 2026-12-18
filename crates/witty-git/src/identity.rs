//! Trust is scoped to a directory, its .git entry and the specific Git directories it names.
//! Only a root may be approved. Never fall back to a repository higher in the tree.

use std::fs;
use std::path::Path;
use witty_core::git::{Failure, Identity, Location, MAX_PATH};
use witty_platform::file_identity;

use crate::runner::Run;

fn location(path: &Path) -> Option<Location> {
    let real = path.canonicalize().ok()?;
    let meta = fs::metadata(&real).ok()?;
    let path = real.to_str()?.to_owned();
    if !witty_core::git::valid_folder(&path) {
        return None;
    }
    Some(Location {
        path,
        key: file_identity(&meta),
    })
}

pub(super) fn check(folder: &str, pin: &Identity) -> Result<(), Failure> {
    let root = Path::new(folder);
    if location(root).as_ref() != Some(&pin.root)
        || location(&root.join(".git")) != pin.marker
        || location(Path::new(&pin.git_dir.path)).as_ref() != Some(&pin.git_dir)
        || location(Path::new(&pin.common.path)).as_ref() != Some(&pin.common)
    {
        return Err(Failure::Replaced);
    }
    Ok(())
}

impl Run<'_> {
    pub fn identify(&self, pin: Option<&Identity>) -> Result<(Identity, bool), Failure> {
        let path = Path::new(self.folder);
        if !witty_core::git::valid_folder(self.folder) {
            return Err(Failure::Invalid);
        }
        if let Some(id) = pin {
            check(self.folder, id)?;
        }
        let root = location(path).ok_or(Failure::Repository)?;
        let marker = location(&path.join(".git"));
        if marker.is_none() && !(path.join("HEAD").is_file() && path.join("objects").is_dir()) {
            return Err(Failure::Repository);
        }
        let out = self
            .run(
                &[
                    "rev-parse",
                    "--path-format=absolute",
                    "--absolute-git-dir",
                    "--git-common-dir",
                    "--is-bare-repository",
                    "--show-prefix",
                ],
                3 * MAX_PATH,
            )
            .map_err(|e| {
                if e == Failure::Read {
                    Failure::Repository
                } else {
                    e
                }
            })?;
        let text = std::str::from_utf8(&out.bytes).map_err(|_| Failure::Repository)?;
        let lines: Vec<_> = text.lines().collect();
        let [git, common, bare, ""] = lines.as_slice() else {
            return Err(Failure::Repository);
        };
        let bare = match *bare {
            "true" => true,
            "false" => false,
            _ => return Err(Failure::Repository),
        };
        let git_dir = location(Path::new(git)).ok_or(Failure::Repository)?;
        let common = location(Path::new(common)).ok_or(Failure::Repository)?;
        if out.cut || (bare && root != git_dir) || (!bare && marker.is_none()) {
            return Err(Failure::Repository);
        }
        if !bare {
            let top = self.run(&["rev-parse", "--show-toplevel"], MAX_PATH + 1)?;
            if top.cut || top.bytes.strip_suffix(b"\n") != Some(root.path.as_bytes()) {
                return Err(Failure::Repository);
            }
        }
        let identity = Identity {
            root,
            git_dir,
            common,
            marker,
        };
        if pin.is_some_and(|id| *id != identity) {
            return Err(Failure::Replaced);
        }
        Ok((identity, bare))
    }
}
