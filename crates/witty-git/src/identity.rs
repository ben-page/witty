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
        || !still_points_to(pin)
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

/// Resolve one Git administrative path without invoking Git in the target.
/// Git writes relative paths relative to the file's containing directory.
fn pointer(path: &Path, prefix: &str) -> Option<Location> {
    use std::io::Read as _;
    let file = witty_platform::open_read_no_follow(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = String::new();
    file.take((MAX_PATH + 32) as u64)
        .read_to_string(&mut buf)
        .ok()?;
    let raw = buf.strip_prefix(prefix)?.trim_end_matches(['\n', '\r']);
    if raw.is_empty() || raw.len() > MAX_PATH || raw.chars().any(witty_core::git::label_control) {
        return None;
    }
    location(&path.parent()?.join(raw))
}

/// Follow only the normal reciprocal Git worktree links. A folder mentioned by a stale
/// worktree record, another repository, a symlink alias or a nested clone needs approval.
pub(super) fn sibling(common: &Location, folder: &str) -> Option<Identity> {
    let path = Path::new(folder);
    let root = location(path)?;
    if root.path != folder || !path.is_dir() {
        return None;
    }
    let dot = path.join(".git");
    let marker = location(&dot);
    let git_dir = if root == *common && marker.is_none() {
        common.clone()
    } else {
        let file = marker.as_ref()?;
        if Path::new(&file.path) != dot {
            return None;
        }
        if file == common {
            common.clone()
        } else {
            let target = pointer(&dot, "gitdir: ")?;
            let admin = Path::new(&target.path);
            if admin.parent()? != Path::new(&common.path).join("worktrees")
                || pointer(&admin.join("commondir"), "").as_ref() != Some(common)
                || pointer(&admin.join("gitdir"), "").as_ref() != Some(file)
            {
                return None;
            }
            target
        }
    };
    Some(Identity {
        root,
        git_dir,
        common: common.clone(),
        marker,
    })
}

// Check file contents too. Gitfiles can be edited without replacing their inode.
fn still_points_to(pin: &Identity) -> bool {
    let admin = Path::new(&pin.git_dir.path);
    let shared = Path::new(&pin.common.path);
    if !admin.join("HEAD").is_file()
        || !shared.join("objects").is_dir()
        || !shared.join("refs").is_dir()
    {
        return false;
    }
    if let Some(file) = &pin.marker
        && file != &pin.git_dir
        && pointer(Path::new(&file.path), "gitdir: ").as_ref() != Some(&pin.git_dir)
    {
        return false;
    }
    if pin.common == pin.git_dir {
        return matches!(admin.join("commondir").symlink_metadata(), Err(e) if e.kind()==std::io::ErrorKind::NotFound);
    }
    pointer(&admin.join("commondir"), "").as_ref() == Some(&pin.common)
        && pointer(&admin.join("gitdir"), "") == pin.marker
}

/// Identify a possible registration from the filesystem only. The caller compares this
/// to a stored repository and checks both directions before starting any command.
pub(super) fn registered(folder: &str) -> Option<Location> {
    let root = Path::new(folder);
    let marker = root.join(".git");
    if marker.is_dir() {
        return location(&marker);
    }
    if !marker.exists() {
        return location(root);
    }
    let admin = pointer(&marker, "gitdir: ")?;
    pointer(&Path::new(&admin.path).join("commondir"), "")
}
