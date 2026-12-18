//! A link lane's desktop metadata queries.

use crossbeam_channel::{RecvTimeoutError, bounded};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

use super::{Desktop, DesktopApp, ShellEditor};

/// Desktop metadata for one link lane, including queries still running past their deadline.
pub struct DesktopQueries {
    desktop: Arc<dyn Desktop>,
    late: Vec<JoinHandle<()>>,
}

impl DesktopQueries {
    /// An independent pair of slots for one lane.
    #[must_use]
    pub fn new(desktop: Arc<dyn Desktop>) -> Self {
        Self {
            desktop,
            late: Vec::new(),
        }
    }

    /// Runs the login shell query through its cleanup.
    ///
    /// # Errors
    /// A timeout, unavailable slot or worker startup error. Late results are discarded.
    pub fn login_shell_editor(&mut self, deadline: Instant) -> io::Result<Option<ShellEditor>> {
        self.run(deadline, move |d| d.login_shell_editor_until(deadline))
    }

    /// Looks up both the default app and its display name.
    ///
    /// # Errors
    /// As [`Self::login_shell_editor`].
    pub fn default_app(&mut self, mime: &str, deadline: Instant) -> io::Result<Option<DesktopApp>> {
        let mime = mime.to_owned();
        self.run(deadline, move |d| d.default_app_until(&mime, deadline))
    }

    /// Queries the desktop type of an absolute path.
    ///
    /// # Errors
    /// As [`Self::login_shell_editor`].
    pub fn file_type(&mut self, path: &Path, deadline: Instant) -> io::Result<Option<String>> {
        let path = path.to_owned();
        self.run(deadline, move |d| d.file_type_until(&path, deadline))
    }

    // One caller per lane. A worker owns no opener callback, cache or window sender. It stays in
    // the count until its whole call has ended, even when exec or reaping is stuck in the kernel.
    fn run<T: Send + 'static>(
        &mut self,
        deadline: Instant,
        f: impl FnOnce(&dyn Desktop) -> Option<T> + Send + 'static,
    ) -> io::Result<Option<T>> {
        let timeout = || {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "the desktop did not answer in time",
            )
        };
        if Instant::now() >= deadline {
            return Err(timeout());
        }
        self.late.retain(|worker| !worker.is_finished());
        if self.late.len() >= 2 {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "the desktop is still busy",
            ));
        }
        let desktop = Arc::clone(&self.desktop);
        let (tx, rx) = bounded(1);
        let worker = std::thread::Builder::new()
            .name("witty-link-app".into())
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    if Instant::now() >= deadline {
                        return None;
                    }
                    f(desktop.as_ref())
                }));
                let _ = tx.send(result);
            })?;
        match rx.recv_deadline(deadline) {
            Ok(_) if Instant::now() >= deadline => Err(timeout()),
            Ok(Ok(value)) => Ok(value),
            Ok(Err(payload)) => resume_unwind(payload),
            Err(RecvTimeoutError::Disconnected) => {
                Err(io::Error::other("the desktop query stopped"))
            }
            Err(RecvTimeoutError::Timeout) => {
                self.late.push(worker);
                Err(timeout())
            }
        }
    }
}

#[cfg(test)]
mod tests;
