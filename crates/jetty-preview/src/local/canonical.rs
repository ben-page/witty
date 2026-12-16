//! The canonical path of a local file, found one name at a time.
//!
//! `std::fs::canonicalize` gives the same answer, but a call that hangs in it says nothing about where. Here each path
//! is announced before it is touched, so the caller knows the one that hangs. It reads like the kernel's own walk: a
//! link's target takes the link's place, `..` leaves the folder a link led to, and a regular file followed by anything,
//! a trailing `/` or `/.` included, is not there.
//!
//! A link under `/proc` is not read. Its text is not where it leads (`/proc/<pid>/root` reads `/` and may lead into
//! another mount namespace), so it stays in the path as a name, with the rest as written. Only `/proc` itself is known
//! so: a proc filesystem mounted elsewhere (a chroot's) has its links read like any other.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::PreviewError;

/// The most links followed for one path, as the kernel's limit.
const MAX_LINKS: usize = 40;

/// What [`FileReader::canonical`](crate::FileReader::canonical) gives for a local `path`.
pub(super) fn canonical(
    path: &Path,
    step: &mut dyn FnMut(&Path) -> bool,
) -> Result<Option<PathBuf>, PreviewError> {
    let walk = Walk {
        step,
        at: PathBuf::new(),
        announced: false,
        ends_in_folder: names_a_folder(path),
        links: 0,
    };
    walk.resolve(path).map_err(|source| PreviewError::Io {
        path: path.display().to_string(),
        source,
    })
}

/// One path being resolved.
struct Walk<'a> {
    /// Is told each path before it is touched, and says whether to go on.
    step: &'a mut dyn FnMut(&Path) -> bool,
    /// The canonical path so far.
    at: PathBuf,
    /// `at` is the last path announced.
    announced: bool,
    /// The whole path must end in a folder.
    ends_in_folder: bool,
    /// How many links were followed.
    links: usize,
}

impl Walk<'_> {
    /// The canonical path of `path`, which must be absolute; `None` when it is not there or `step` said stop.
    fn resolve(mut self, path: &Path) -> io::Result<Option<PathBuf>> {
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an absolute path",
            ));
        }
        let mut rest = path.to_path_buf();
        loop {
            let mut names = rest.components();
            let Some(name) = names.next() else { break };
            let left = names.as_path().to_path_buf();
            match name {
                Component::CurDir => {}
                // The parent of the root is the root.
                Component::ParentDir => {
                    if self.at.pop() {
                        self.announced = false;
                    }
                }
                // The root replaces all of `at`: the path's own, or an absolute target's.
                Component::RootDir | Component::Prefix(_) => {
                    self.at.push(name);
                    self.announced = false;
                }
                Component::Normal(name) => {
                    self.at.push(name);
                    let Some(meta) = self.look()? else {
                        return Ok(None);
                    };
                    if meta.is_symlink() {
                        if is_under_proc(&self.at) {
                            self.append(&left);
                            break;
                        }
                        let Some(target) = self.follow(&left)? else {
                            return Ok(None);
                        };
                        rest = target;
                        continue;
                    }
                    let needs_folder = self.ends_in_folder || !left.as_os_str().is_empty();
                    if needs_folder && !meta.is_dir() {
                        return Ok(None);
                    }
                }
            }
            rest = left;
        }
        // A path that ends in `..`, the root, and a link's unread rest are not announced yet.
        Ok((self.announced || (self.step)(&self.at)).then_some(self.at))
    }

    /// Announces `at`, then looks at what is there, without following a link; `None` when nothing is, or `step` said
    /// stop.
    fn look(&mut self) -> io::Result<Option<fs::Metadata>> {
        if !(self.step)(&self.at) {
            return Ok(None);
        }
        self.announced = true;
        there(fs::symlink_metadata(&self.at))
    }

    /// Follows the link at `at`: leaves `at` at the link's folder and gives what is now to resolve, the link's target
    /// and then `left`. `None` when the link is gone.
    fn follow(&mut self, left: &Path) -> io::Result<Option<PathBuf>> {
        self.links += 1;
        if self.links > MAX_LINKS {
            return Err(io::Error::other("more than 40 symbolic links"));
        }
        let Some(target) = there(fs::read_link(&self.at))? else {
            return Ok(None);
        };
        self.at.pop();
        self.announced = false;
        if left.as_os_str().is_empty() {
            self.ends_in_folder |= names_a_folder(&target);
            // Joining an empty path would add a `/`.
            return Ok(Some(target));
        }
        Ok(Some(target.join(left)))
    }

    /// Appends `left` to `at` as written, unresolved, with the `/` it must end in if a folder is meant.
    fn append(&mut self, left: &Path) {
        if !left.as_os_str().is_empty() {
            self.at.push(left);
            self.announced = false;
        }
        if self.ends_in_folder {
            self.at.push("");
        }
    }
}

/// `found`, or `None` when the path is not there: it is missing, or it goes through a file.
fn there<T>(found: io::Result<T>) -> io::Result<Option<T>> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// Whether `path` ends in `/` or `/.`, so only a folder can be there. [`Path::components`] drops both.
fn names_a_folder(path: &Path) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    bytes.ends_with(b"/") || bytes.ends_with(b"/.")
}

/// Whether `path` lies under `/proc`, where a link's text need not be where it leads.
fn is_under_proc(path: &Path) -> bool {
    path.parent().is_some_and(|p| p.starts_with("/proc"))
}

#[cfg(test)]
mod tests;
