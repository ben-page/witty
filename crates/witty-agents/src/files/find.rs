//! The host's answer to a monitor's [`AgentOutput::Find`](witty_core::AgentOutput::Find): the
//! regular files of one name in a folder's child folders.

use std::io;
use std::path::Path;

use witty_core::AgentInput;
use witty_platform::{child_folders_holding, open_read_no_follow};

/// Most entries one find reads, across every folder it visits.
pub(crate) const MAX_FIND_ENTRIES: usize = 16_384;
/// Most files one find names.
pub(crate) const MAX_FOUND: usize = 8;

/// Answers a Find of `file_name` in the child folders of `root`, opened at `open_root` (its
/// normalised form, inside the file roots): `Found` naming each regular file found as
/// `<open_root>/<child>/<file_name>`, sorted by child, at most [`MAX_FOUND`] of them from at
/// most [`MAX_FIND_ENTRIES`] entries. The root is opened once, without following a symlink and
/// without waiting on a FIFO, and must be a folder. A root that cannot be searched (missing, a
/// symlink, not a folder) or a `file_name` that is not one component finds nothing. The answer
/// echoes `root` and `file_name` as the monitor asked, and says whether the search looked everywhere, which it did
/// also for a root that is missing.
pub(crate) fn find_at(open_root: &Path, root: &str, file_name: &str) -> AgentInput {
    let found = open_read_no_follow(open_root).and_then(|dir| {
        if !dir.metadata()?.is_dir() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        child_folders_holding(dir, file_name, MAX_FIND_ENTRIES, MAX_FOUND)
    });
    let (paths, complete) = match found {
        Ok(found) => {
            if found.cut {
                tracing::debug!(
                    root = %root.escape_debug(),
                    file_name = %file_name.escape_debug(),
                    found = found.names.len(),
                    "agent find reached its cap; files past it are not named"
                );
            }
            let paths: Vec<String> = found
                .names
                .iter()
                .filter_map(|child| {
                    let path = open_root.join(child).join(file_name);
                    path.to_str().map(str::to_owned)
                })
                .collect();
            let all_named = paths.len() == found.names.len();
            (paths, all_named && !found.cut && !found.unsure)
        }
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                tracing::debug!(
                    root = %root.escape_debug(),
                    file_name = %file_name.escape_debug(),
                    error = %e,
                    "agent find failed"
                );
            }
            // A folder that is not there holds nothing.
            (Vec::new(), e.kind() == io::ErrorKind::NotFound)
        }
    };
    AgentInput::Found {
        root: root.to_owned(),
        file_name: file_name.to_owned(),
        paths,
        complete,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn found(open_root: &Path, file_name: &str) -> Vec<String> {
        answer(open_root, file_name).0
    }

    /// The files found, and whether the search looked everywhere.
    fn answer(open_root: &Path, file_name: &str) -> (Vec<String>, bool) {
        match find_at(open_root, "asked", file_name) {
            AgentInput::Found {
                root,
                file_name: asked,
                paths,
                complete,
            } => {
                assert_eq!((root.as_str(), asked.as_str()), ("asked", file_name));
                (paths, complete)
            }
            other => panic!("not a Found: {other:?}"),
        }
    }

    /// "It is nowhere" is only said after a look at everything. A root that is not there holds nothing.
    #[test]
    fn a_search_says_whether_it_looked_everywhere() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(root.join("a")).unwrap();
        fs::write(root.join("notes.txt"), "x").unwrap();
        fs::write(dir.path().join("file"), "x").unwrap();
        std::os::unix::fs::symlink(&root, dir.path().join("link")).unwrap();
        let none = Vec::new;
        assert_eq!(answer(&root, "f"), (none(), true));
        assert_eq!(answer(&dir.path().join("missing"), "f"), (none(), true));
        for unsearched in ["file", "link"] {
            let root = dir.path().join(unsearched);
            assert_eq!(answer(&root, "f"), (none(), false), "{unsearched}");
        }
        assert_eq!(answer(&root, "a/f"), (none(), false));

        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("f"), "x").unwrap();
        std::os::unix::fs::symlink(&project, root.join("linked")).unwrap();
        assert_eq!(answer(&root, "f"), (none(), false), "a linked folder");
    }

    /// The cap counts only with an entry left.
    #[test]
    fn a_search_that_reached_its_cap_did_not_look_everywhere() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..=MAX_FOUND {
            fs::create_dir(dir.path().join(i.to_string())).unwrap();
            fs::write(dir.path().join(format!("{i}/f")), "x").unwrap();
        }
        let (paths, complete) = answer(dir.path(), "f");
        assert_eq!((paths.len(), complete), (MAX_FOUND, false));
    }

    /// A root that is missing, a file or a symlink to a folder finds nothing; a folder finds its
    /// children's files, built on the root it was opened at.
    #[test]
    fn only_a_folder_root_is_searched() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(root.join("b")).unwrap();
        fs::create_dir_all(root.join("a")).unwrap();
        fs::write(root.join("b/f"), "x").unwrap();
        fs::write(root.join("a/f"), "x").unwrap();
        fs::write(dir.path().join("file"), "x").unwrap();
        std::os::unix::fs::symlink(&root, dir.path().join("link")).unwrap();

        let none: [String; 0] = [];
        assert_eq!(found(&dir.path().join("missing"), "f"), none);
        assert_eq!(found(&dir.path().join("file"), "f"), none);
        assert_eq!(found(&dir.path().join("link"), "f"), none);
        assert_eq!(found(&root, "a/f"), none);
        let want: Vec<String> = ["a/f", "b/f"]
            .iter()
            .map(|p| root.join(p).to_str().unwrap().to_owned())
            .collect();
        assert_eq!(found(&root, "f"), want);
    }
}
