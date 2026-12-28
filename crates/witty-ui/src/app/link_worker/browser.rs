//! The explicit browser action is separate from normal text dispatch.
//! Both the preview and the click require the HTML handler to be the web browser.
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use witty_platform::{DesktopApp, DesktopQueries, FileStamp};

use super::WorkerCore;
use super::desktop_check::METADATA_TIMEOUT;
use super::worker_core::disk_error;

pub(in crate::app) fn html_browser(
    queries: &mut DesktopQueries,
    path: &Path,
    deadline: Instant,
) -> io::Result<Option<DesktopApp>> {
    let deadline = deadline.min(Instant::now() + METADATA_TIMEOUT);
    if queries.file_type(path, deadline)?.as_deref() != Some("text/html") {
        return Ok(None);
    }
    let Some(app) = queries.default_app("text/html", deadline)? else {
        return Ok(None);
    };
    Ok(queries
        .default_app("x-scheme-handler/https", deadline)?
        .filter(|browser| browser.id == app.id && !browser.id.is_empty()))
}

impl WorkerCore {
    pub(super) fn check_browser(
        &mut self,
        path: &str,
        stamp: FileStamp,
        handler: &str,
        deadline: Instant,
    ) -> io::Result<()> {
        let changed =
            || io::Error::other("the document or its browser changed. Preview the file again");
        let target = Path::new(path);
        if html_browser(&mut self.queries, target, deadline)?.is_none_or(|app| app.id != handler) {
            return Err(changed());
        }

        let files = Arc::clone(&self.files);
        let at = target.to_owned();
        let check = move || {
            files
                .html_preview(&at)
                .ok()
                .flatten()
                .is_some_and(|(_, current)| current == stamp)
        };
        let matches = match &mut self.clicks {
            Some(prober) => prober
                .run_canonical_until(path, deadline, check)
                .map_err(disk_error)?,
            None => check(),
        };
        if !matches {
            return Err(changed());
        }
        Ok(())
    }
}
