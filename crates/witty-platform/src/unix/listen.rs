//! Crash recovery shared by the server stream socket and the keeper packet socket.

use crate::PlatformError;
use std::io;
use std::path::Path;

/// The caller serializes competing starts and owns the resulting listener.
/// Probe an occupied path once. Only a stale path permits removal and one more bind.
pub(super) fn bind_or_replace_stale<L, S>(
    path: &Path,
    mut bind: impl FnMut(&Path) -> io::Result<L>,
    probe: impl FnOnce(&Path) -> io::Result<S>,
) -> Result<L, PlatformError> {
    match bind(path) {
        Ok(listener) => Ok(listener),
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            match probe(path) {
                Ok(_) => {
                    return Err(PlatformError::AlreadyRunning {
                        path: path.to_path_buf(),
                    });
                }
                Err(e) if is_stale(&e) => {}
                Err(e) => return Err(PlatformError::io("probe", path, e)),
            }
            std::fs::remove_file(path).map_err(|e| PlatformError::io("remove stale", path, e))?;
            bind(path).map_err(|e| PlatformError::io("bind", path, e))
        }
        Err(e) => Err(PlatformError::io("bind", path, e)),
    }
}

fn is_stale(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
    )
}

#[cfg(test)]
mod tests;
