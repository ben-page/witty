//! Locating the session's transcript: one `Find` of `<id>.jsonl` in the `projects/*` folders.

use std::path::Path;

use witty_core::AgentOutput;

use super::super::encode_project_dir;
use super::ClaudeMonitor;
use super::paths::{inside, path_str};

/// Pidfile reads to wait before looking for an unfound transcript again (about 30 s).
const RETRY_READS: u32 = 15;

impl ClaudeMonitor {
    /// The encoded cwd's folder under `projects/`; `None` when the cwd cannot be encoded.
    fn encoded_dir(&self) -> Option<String> {
        let enc = encode_project_dir(self.cwd.as_deref()?)?;
        path_str(&self.paths.as_ref()?.projects.join(enc))
    }

    /// Asks the host for the session's transcript in every `projects/*` folder.
    pub(super) fn start_search(&mut self, out: &mut Vec<AgentOutput>) {
        if !self.reads_allowed() {
            return;
        }
        let (Some(paths), Some(id)) = (&self.paths, &self.session) else {
            return;
        };
        let file_name = format!("{id}.jsonl");
        out.push(AgentOutput::Find {
            root: paths.projects_str.clone(),
            file_name: file_name.clone(),
        });
        self.finding = Some(file_name);
    }

    /// Whether a `Find` for the session's transcript would come upon the watched file.
    pub(super) fn finds_watched(&self) -> bool {
        let (Some(paths), Some(id), Some(watched)) = (&self.paths, &self.session, &self.watched)
        else {
            return false;
        };
        let watched = Path::new(watched);
        watched.parent().and_then(Path::parent) == Some(&paths.projects)
            && watched.file_name() == Some(format!("{id}.jsonl").as_ref())
    }

    /// The answer to a `Find`, acted on only if it answers the pending one: whether the session has a
    /// transcript, and which file to watch if none is. Of the paths inside
    /// the projects folder, the encoded folder's is watched, else the first; with none, the
    /// encoded target is watched until it appears, or, when the cwd cannot be encoded, the Find
    /// is asked again after [`RETRY_READS`] pidfile reads.
    pub(super) fn on_found(
        &mut self,
        root: &str,
        file_name: &str,
        (paths, complete): (&[String], bool),
        out: &mut Vec<AgentOutput>,
    ) {
        let Some(projects) = self.paths.as_ref() else {
            return;
        };
        if root != projects.projects_str || self.finding.as_deref() != Some(file_name) {
            return;
        }
        self.finding = None;
        let found: Vec<String> = paths
            .iter()
            .filter_map(|p| inside(&projects.projects, p))
            .collect();
        let nowhere = paths.is_empty() && complete && !self.out_of_reach;
        self.set_transcript(!nowhere, out);
        if self.watched.is_some() {
            return;
        }
        let target = self.encoded_dir().map(|dir| format!("{dir}/{file_name}"));
        let pick = match target {
            Some(t) if found.is_empty() || found.contains(&t) => Some(t),
            _ => found.into_iter().next(),
        };
        match pick {
            Some(t) => self.watch_transcript(&t, out),
            None => self.retry_in = RETRY_READS,
        }
    }
}
