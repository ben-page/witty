//! The systemd units a test starts Witty in, limits and stops, on the real user manager, and what the journal says of
//! them. A test may itself run in a terminal of the user's own Witty, so every change to a unit goes through
//! [`TestUnit`], which refuses all but the test's own.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::keeper::poll;

/// systemd's ids for two of its log messages: a unit has started, and a unit lost a process to the kernel's memory
/// killer.
const STARTED: &str = "MESSAGE_ID=39f53479d3a045ac8e11786248231fbf";
const MEMORY_KILL: &str = "MESSAGE_ID=fe6faa94e7774663a0da52717891d8ef";

/// Process `pid`'s cgroup, the path on the `0::` line of `/proc/<pid>/cgroup`; `None` once it has gone.
fn cgroup_of(pid: u32) -> Option<String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    let path = text.lines().find_map(|l| l.strip_prefix("0::"))?;
    Some(path.to_owned())
}

/// The systemd unit process `pid` runs in: the last component of its cgroup.
pub fn unit_of(pid: u32) -> String {
    let cgroup = cgroup_of(pid).expect("the process's cgroup");
    cgroup.rsplit('/').next().unwrap_or_default().to_owned()
}

/// What `program` prints, or why it failed.
fn output_of(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("run {program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_owned())
    } else {
        Err(format!(
            "{program} {}: {}: {}",
            args.join(" "),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim_end()
        ))
    }
}

/// The property `name` of `unit`. A unit systemd no longer has is `inactive`, its other properties empty.
fn property(unit: &str, name: &str) -> String {
    let name = format!("--property={name}");
    output_of("systemctl", &["--user", "show", "--value", &name, unit]).expect("ask systemd")
}

/// The folder of `cgroup` in the cgroup file system.
fn cgroup_dir(cgroup: &str) -> PathBuf {
    Path::new("/sys/fs/cgroup").join(cgroup.trim_start_matches('/'))
}

/// Fails, naming what is missing, unless `systemd-run --user` can start a unit whose memory can be limited. Returns the
/// socket of the user's bus. Whether the journal can be read shows only once a unit has started: [`require_journal`].
pub fn require_user_manager() -> PathBuf {
    let runtime =
        std::env::var_os("XDG_RUNTIME_DIR").expect("no XDG_RUNTIME_DIR in the environment");
    let bus = Path::new(&runtime).join("bus");
    assert!(bus.exists(), "no user bus at {}", bus.display());
    output_of("systemd-run", &["--version"]).unwrap_or_else(|e| panic!("no systemd-run: {e}"));
    let show = ["--user", "show", "--value", "--property=ControlGroup"];
    let cgroup =
        output_of("systemctl", &show).unwrap_or_else(|e| panic!("no systemd user manager: {e}"));
    let controllers = cgroup_dir(&cgroup).join("cgroup.controllers");
    let controllers = std::fs::read_to_string(&controllers)
        .unwrap_or_else(|e| panic!("no cgroup v2: read {}: {e}", controllers.display()));
    assert!(
        controllers.split_whitespace().any(|c| c == "memory"),
        "the systemd user manager has no memory controller, only: {controllers}"
    );
    bus
}

/// Fails unless the journal shows the start of `unit`, which is running: [`wait_for_memory_kill`] would otherwise wait
/// for a message it can never see. `journalctl` succeeds and prints nothing when it may read no journal.
pub fn require_journal(unit: &TestUnit) {
    let what = format!(
        "the user's journal cannot be read: it does not show the start of {}",
        unit.name
    );
    poll(&what, || logged(&unit.name, STARTED).then_some(()));
}

/// The user service a test's starter runs in, and with it every process that is placed nowhere else. Dropped, it stops
/// the service and each scope that holds a process of the same sandbox.
pub struct TestUnit {
    name: String,
    /// The sandbox's runtime directory: the processes with it in their environment are the test's.
    runtime: PathBuf,
}

impl TestUnit {
    /// A new name for the service of the sandbox whose runtime directory is `runtime`; the caller starts it.
    pub fn new(runtime: &Path) -> Self {
        let nonce = std::fs::read_to_string("/proc/sys/kernel/random/uuid").expect("a random name");
        Self {
            name: format!("witty-test-{}.service", nonce.trim_end()),
            runtime: runtime.to_owned(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Runs `systemctl --user <verb> <unit> <args>`, only on a unit [`check_ours`] allows. Every change a test makes to
    /// a unit goes through here.
    fn change(&self, verb: &str, unit: &str, args: &[&str]) -> Result<(), String> {
        let own = cgroup_of(std::process::id()).ok_or("the test's own unit is unknown")?;
        check_ours(unit, &own, &self.name, &self.scopes())?;
        output_of("systemctl", &[&["--user", verb, unit], args].concat()).map(drop)
    }

    /// The scopes Witty made that hold a process of this sandbox.
    fn scopes(&self) -> BTreeSet<String> {
        let Ok(dir) = std::fs::read_dir("/proc") else {
            return BTreeSet::new();
        };
        dir.flatten()
            .filter_map(|e| {
                let pid: u32 = e.file_name().to_str()?.parse().ok()?;
                let cgroup = cgroup_of(pid)?;
                let environ = || std::fs::read(format!("/proc/{pid}/environ")).ok();
                let unit = sandbox_scope(&cgroup, environ, &self.runtime)?;
                // Still there, so the environment was not that of a later process with the same pid.
                (cgroup_of(pid)? == cgroup).then(|| unit.to_owned())
            })
            .collect()
    }

    /// Stops the service, and with it every process that is placed nowhere else.
    pub fn stop(&self) {
        self.change("stop", &self.name, &[])
            .unwrap_or_else(|e| panic!("stop {}: {e}", self.name));
    }

    /// Limits `unit` to 256 MiB of memory and no swap, and returns once the kernel has both limits.
    pub fn limit_memory(&self, unit: &str) {
        let limits = ["--runtime", "MemoryMax=256M", "MemorySwapMax=0"];
        self.change("set-property", unit, &limits)
            .unwrap_or_else(|e| panic!("limit the memory of {unit}: {e}"));
        let dir = cgroup_dir(&property(unit, "ControlGroup"));
        poll(&format!("the memory limits in {}", dir.display()), || {
            let limit = |file| std::fs::read_to_string(dir.join(file)).ok();
            let set = limit("memory.max")?.trim_end() == "268435456"
                && limit("memory.swap.max")?.trim_end() == "0";
            set.then_some(())
        });
    }
}

impl Drop for TestUnit {
    fn drop(&mut self) {
        // The server's scope sorts before the terminals': the shells ignore `SIGTERM`, and end with their terminals.
        for unit in self.scopes().iter().chain([&self.name]) {
            // Refused or already gone: nothing of this test's is left to stop.
            let _ = self.change("stop", unit, &[]);
        }
    }
}

/// Refuses every unit but the test's `service` and the `scopes` of its sandbox, and any unit on the path `own`, the
/// cgroup of the test process itself.
fn check_ours(
    unit: &str,
    own: &str,
    service: &str,
    scopes: &BTreeSet<String>,
) -> Result<(), String> {
    if own.split('/').any(|part| part == unit) {
        return Err(format!("{unit} holds the test itself"));
    }
    if unit == service || scopes.contains(unit) {
        return Ok(());
    }
    Err(format!("{unit} is not a unit of this test"))
}

/// The scope a process in `cgroup` runs in, if Witty made it and the process's environment names `runtime` as its
/// runtime directory. `environ` is asked only for a process in such a scope.
fn sandbox_scope<'a>(
    cgroup: &'a str,
    environ: impl FnOnce() -> Option<Vec<u8>>,
    runtime: &Path,
) -> Option<&'a str> {
    let unit = cgroup.rsplit('/').next()?;
    let name = unit.strip_suffix(".scope")?;
    if !name.starts_with("witty-terminal-") && !name.starts_with("witty-server-") {
        return None;
    }
    let ours = [b"XDG_RUNTIME_DIR=", runtime.as_os_str().as_encoded_bytes()].concat();
    environ()?
        .split(|&b| b == 0)
        .any(|var| var == ours)
        .then_some(unit)
}

/// Waits until systemd has dealt with a memory kill in `unit`: the unit runs on, or has stopped whole.
pub fn wait_for_memory_kill(unit: &str) {
    poll(&format!("systemd handles a memory kill in {unit}"), || {
        // The log first: once it has the message, systemd has also decided whether the unit stops.
        let killed = logged(unit, MEMORY_KILL);
        match property(unit, "ActiveState").as_str() {
            "active" => killed,
            state => state == "inactive" || state == "failed",
        }
        .then_some(())
    });
}

/// Whether systemd logged the message `id` about `unit`. Fails if `journalctl` does.
fn logged(unit: &str, id: &str) -> bool {
    let lines = journal(&[&format!("USER_UNIT={unit}"), id])
        .unwrap_or_else(|e| panic!("the user's journal cannot be read: {e}"));
    !lines.is_empty()
}

/// The journal's lines that match `matches`, empty if there are none, or why `journalctl` failed.
fn journal(matches: &[&str]) -> Result<String, String> {
    let args = [&["--quiet", "--no-pager", "--output=short-iso"], matches].concat();
    output_of("journalctl", &args)
}

/// What systemd logged about `unit`, or why that cannot be read, for failure messages.
pub fn unit_log(unit: &str) -> String {
    let lines = journal(&[&format!("USER_UNIT={unit}")])
        .unwrap_or_else(|e| format!("the user's journal cannot be read: {e}"));
    format!("{unit}:\n{lines}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const APPS: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice";
    const SCOPE: &str = "witty-terminal-1-abc.scope";
    const SERVICE: &str = "witty-test-ours.service";

    /// Whether the test in the sandbox `/tmp/ours/run`, itself in `terminal.service`, may change [`SCOPE`] while a
    /// process with the environment `environ` runs in it.
    fn may_change_scope_of(environ: &[u8]) -> bool {
        let cgroup = format!("{APPS}/{SCOPE}");
        let runtime = Path::new("/tmp/ours/run");
        let scopes = sandbox_scope(&cgroup, || Some(environ.to_vec()), runtime)
            .into_iter()
            .map(str::to_owned)
            .collect();
        check_ours(SCOPE, &format!("{APPS}/terminal.service"), SERVICE, &scopes).is_ok()
    }

    #[test]
    fn a_scope_of_this_sandbox_is_accepted() {
        assert!(may_change_scope_of(
            b"HOME=/tmp/ours\0XDG_RUNTIME_DIR=/tmp/ours/run\0"
        ));
    }

    #[test]
    fn another_wittys_scope_is_refused() {
        for environ in [
            &b"HOME=/home/user\0XDG_RUNTIME_DIR=/run/user/1000\0"[..],
            b"XDG_RUNTIME_DIR=/tmp/ours/run2\0",
            b"",
        ] {
            assert!(
                !may_change_scope_of(environ),
                "allowed with {}",
                String::from_utf8_lossy(environ)
            );
        }
    }

    #[test]
    fn a_service_is_accepted_by_its_whole_name_only() {
        let own = format!("{APPS}/terminal.service");
        let check = |unit| check_ours(unit, &own, SERVICE, &BTreeSet::new());

        assert_eq!(check(SERVICE), Ok(()));
        assert!(check("witty-test-other.service").is_err());
    }

    #[test]
    fn a_unit_the_test_itself_runs_in_is_refused_though_it_looks_like_the_tests_own() {
        let own = format!("{APPS}/{SCOPE}");
        for unit in ["user@1000.service", "app.slice", SCOPE] {
            let scopes = BTreeSet::from([unit.to_owned()]);
            assert!(
                check_ours(unit, &own, unit, &scopes).is_err(),
                "{unit} was allowed"
            );
        }
    }
}
