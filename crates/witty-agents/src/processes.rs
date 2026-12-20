//! The agent host's foreground processes, read from the OS.

use std::collections::HashMap;
use std::path::PathBuf;

use witty_core::{ForegroundProcess, ProcessLookup};

/// [`ProcessLookup`] from the OS: `/proc`, through `witty_platform::ProcFs`. The composition root builds it and
/// passes it to [`AgentHost::start`](crate::AgentHost::start).
#[derive(Debug)]
pub struct SystemProcesses {
    proc: witty_platform::ProcFs,
}

impl Default for SystemProcesses {
    fn default() -> Self {
        Self {
            proc: witty_platform::ProcFs::system(),
        }
    }
}

impl ProcessLookup for SystemProcesses {
    fn foreground(&self, pid: u32) -> Option<ForegroundProcess> {
        self.proc.identity(pid).map(|p| ForegroundProcess {
            pid,
            name: p.name,
            argv: p.argv,
            start_ticks: p.start_ticks,
            exe: p.exe,
            env: Vec::new(),
            open_files: Vec::new(),
        })
    }

    fn groups(&self) -> HashMap<u32, Vec<u32>> {
        self.proc.groups()
    }

    fn children(&self, pid: u32) -> Vec<u32> {
        self.proc.children(pid)
    }

    fn open_files(&self, pid: u32, dirs: &[String]) -> Vec<String> {
        let dirs: Vec<_> = dirs.iter().map(PathBuf::from).collect();
        self.proc.open_files(pid, &dirs)
    }

    fn env_var(&self, pid: u32, name: &str) -> Option<String> {
        self.proc.env_var(pid, name)
    }
}
