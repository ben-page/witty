//! The replay driver's answers to a monitor's `Read` and `Find`, through `std::fs`, as the
//! host's `act` gives them.

use std::fs;
use std::path::Path;

use witty_core::AgentInput;

/// Most files the host's answer to a `Find` names (`MAX_FOUND` in `src/files/find.rs`).
const MAX_FOUND: usize = 8;

/// A `Read`'s answer: a regular file's bytes, or `FileMissing` for anything else (missing, a
/// symlink, a folder, a file over `max_bytes`). Folders are never listed.
pub(crate) fn read(path: &str, max_bytes: usize) -> AgentInput {
    let bytes = fs::symlink_metadata(path)
        .ok()
        .filter(fs::Metadata::is_file)
        .and_then(|_| fs::read(path).ok())
        .filter(|bytes| bytes.len() <= max_bytes);
    match bytes {
        Some(bytes) => AgentInput::FileRead {
            path: path.to_owned(),
            bytes,
        },
        None => AgentInput::FileMissing {
            path: path.to_owned(),
        },
    }
}

/// A `Find`'s answer, as the host's `find_at` gives it: `root`'s child folders (one level, UTF-8
/// names, not symlinks) that hold a regular file `file_name` (not a symlink), read until
/// [`MAX_FOUND`] match, then sorted by name and joined as `<root>/<child>/<file_name>`. A
/// `file_name` that is not one component, or a `root` that cannot be read, finds nothing. It
/// always says that it looked everywhere. The host's cap on the entries read is not applied: the bench's folders hold a few.
pub(crate) fn find(root: &str, file_name: &str) -> AgentInput {
    let one_component = !file_name.is_empty()
        && file_name != "."
        && file_name != ".."
        && !file_name.contains(['/', '\0']);
    let mut children = Vec::new();
    if one_component && let Ok(entries) = fs::read_dir(root) {
        for e in entries.filter_map(Result::ok) {
            if children.len() >= MAX_FOUND {
                break;
            }
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            let is_folder = e.file_type().is_ok_and(|t| t.is_dir());
            let holds =
                || fs::symlink_metadata(e.path().join(file_name)).is_ok_and(|m| m.is_file());
            if is_folder && holds() {
                children.push(name);
            }
        }
    }
    children.sort_unstable();
    let paths = children
        .iter()
        .filter_map(|child| {
            Path::new(root)
                .join(child)
                .join(file_name)
                .into_os_string()
                .into_string()
                .ok()
        })
        .collect();
    AgentInput::Found {
        root: root.to_owned(),
        file_name: file_name.to_owned(),
        paths,
        complete: true,
    }
}
