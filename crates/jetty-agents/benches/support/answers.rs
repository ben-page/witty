//! The replay driver's answers to a monitor's `Read` and `Find`, through `std::fs`, as the
//! host's `act` gives them.

use std::fs;
use std::path::Path;

use jetty_core::AgentInput;

/// Most files the host's answer to a `Find` names (`MAX_FOUND` in `src/files/find.rs`).
const MAX_FOUND: usize = 8;

/// A `Read`'s answer: a file's bytes (`FileMissing` past `max_bytes`) or a folder's sorted entry
/// names, one per line.
pub(crate) fn read(path: &str, max_bytes: usize) -> AgentInput {
    let p = Path::new(path);
    let missing = || AgentInput::FileMissing {
        path: path.to_owned(),
    };
    let Ok(meta) = fs::metadata(p) else {
        return missing();
    };
    let bytes = if meta.is_dir() {
        let mut names: Vec<String> = fs::read_dir(p)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        names.sort_unstable();
        names.join("\n").into_bytes()
    } else {
        let Ok(bytes) = fs::read(p) else {
            return missing();
        };
        if bytes.len() > max_bytes {
            return missing();
        }
        bytes
    };
    AgentInput::FileRead {
        path: path.to_owned(),
        bytes,
    }
}

/// A `Find`'s answer: the regular files `file_name` in `root`'s child folders, sorted by child
/// folder, at most [`MAX_FOUND`] (the host's cap).
pub(crate) fn find(root: &str, file_name: &str) -> AgentInput {
    let mut paths: Vec<String> = fs::read_dir(root).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .filter_map(|e| {
                    let e = e.ok()?;
                    if !e.file_type().ok()?.is_dir() {
                        return None;
                    }
                    let file = e.path().join(file_name);
                    if !fs::symlink_metadata(&file).ok()?.is_file() {
                        return None;
                    }
                    file.into_os_string().into_string().ok()
                })
                .collect()
        },
    );
    paths.sort_unstable();
    paths.truncate(MAX_FOUND);
    AgentInput::Found {
        root: root.to_owned(),
        file_name: file_name.to_owned(),
        paths,
    }
}
