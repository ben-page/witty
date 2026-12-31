//! The systemd units a test starts Witty in, limits and stops, on the real user manager, and what the journal says of
//! them. A test may itself run in a terminal of the user's own Witty, so every change to a unit goes through
//! [`TestUnit`], which refuses all but the test's own.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::keeper::poll;

/// The property that counts the processes of a unit the kernel killed for memory.
const MEMORY_KILLS: &str = "OOMKills";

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
pub fn output_of(program: &str, args: &[&str]) -> Result<String, String> {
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

/// The property `name` of `unit`. For a unit it does not have, systemd gives each property its default: `ActiveState`
/// is `inactive`, a list is empty, a count that needs a cgroup is `u64::MAX`.
pub fn property(unit: &str, name: &str) -> String {
    let name = format!("--property={name}");
    output_of("systemctl", &["--user", "show", "--value", &name, unit]).expect("ask systemd")
}

/// A name no unit of the type `suffix` has.
pub fn unused_name(suffix: &str) -> String {
    let nonce = std::fs::read_to_string("/proc/sys/kernel/random/uuid").expect("a random name");
    format!("witty-test-{}.{suffix}", nonce.trim_end())
}

/// The folder of `cgroup` in the cgroup file system.
fn cgroup_dir(cgroup: &str) -> PathBuf {
    Path::new("/sys/fs/cgroup").join(cgroup.trim_start_matches('/'))
}

/// Fails, naming what is missing, unless `systemd-run --user` can start a unit, in cgroup v2. Starts nothing. Returns
/// the socket of the user's bus.
pub fn require_user_manager() -> PathBuf {
    let runtime =
        std::env::var_os("XDG_RUNTIME_DIR").expect("no XDG_RUNTIME_DIR in the environment");
    let bus = Path::new(&runtime).join("bus");
    assert!(bus.exists(), "no user bus at {}", bus.display());
    output_of("systemd-run", &["--version"]).unwrap_or_else(|e| panic!("no systemd-run: {e}"));
    manager_controllers();
    bus
}

/// Fails, naming what is missing, unless the memory of a user unit can be limited and systemd counts its memory kills,
/// beside what [`require_user_manager`] asks for. Starts nothing.
pub fn require_memory_kills() {
    require_user_manager();
    let controllers = manager_controllers();
    assert!(
        controllers.split_whitespace().any(|c| c == "memory"),
        "the systemd user manager has no memory controller, only: {controllers}"
    );
    // A property systemd does not know is empty. The user manager always runs in this unit.
    assert!(
        !property("init.scope", MEMORY_KILLS).is_empty(),
        "this systemd does not count memory kills: no unit property {MEMORY_KILLS} (systemd 259 has it)"
    );
}

/// The cgroup controllers the user manager has, separated by spaces.
fn manager_controllers() -> String {
    let show = ["--user", "show", "--value", "--property=ControlGroup"];
    let cgroup =
        output_of("systemctl", &show).unwrap_or_else(|e| panic!("no systemd user manager: {e}"));
    let file = cgroup_dir(&cgroup).join("cgroup.controllers");
    std::fs::read_to_string(&file)
        .unwrap_or_else(|e| panic!("no cgroup v2: read {}: {e}", file.display()))
}

/// A property for [`start_in_unit`](super::keeper::start_in_unit): the service stays when no process is left in it, as
/// the unit of a window that runs on does. Without it the service goes once its starter has exited, if the server and
/// the keeper run elsewhere.
pub const STAYS: &str = "RemainAfterExit=yes";

/// The user service a test's starter runs in, and with it every process that is placed nowhere else. Dropped, it stops
/// the service and each scope that holds a process of the same sandbox.
pub struct TestUnit {
    name: String,
    /// The sandbox's runtime directory: the processes with it in their environment are the test's.
    runtime: PathBuf,
    /// Runs `systemctl` with these arguments. A field, so that a test of the check reaches no systemd.
    systemctl: fn(&[&str]) -> Result<(), String>,
}

impl TestUnit {
    /// A new name for the service of the sandbox whose runtime directory is `runtime`; the caller starts it. `runtime`
    /// must be the test's own: with the user's, the user's scopes would count as the test's.
    pub(super) fn new(runtime: &Path) -> Self {
        Self {
            name: unused_name("service"),
            runtime: runtime.to_owned(),
            systemctl: |args| output_of("systemctl", args).map(drop),
        }
    }

    /// Starts a service that does nothing and stays, for another unit to be bound to: systemd starts no unit that is
    /// bound to one it does not have. No scope counts as this one's, as no process has its runtime directory.
    pub fn idle() -> Self {
        let unit = Self::new(Path::new(&unused_name("none")));
        let name = format!("--unit={}", unit.name());
        let args = ["--user", "--collect", "--quiet", &name, "-p", STAYS, "true"];
        output_of("systemd-run", &args).expect("start an idle service");
        unit
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Runs `systemctl --user <verb> <unit> <args>`, only on a unit [`check_ours`] allows. Every change a test makes to
    /// a unit goes through here.
    fn change(&self, verb: &str, unit: &str, args: &[&str]) -> Result<(), String> {
        let own = cgroup_of(std::process::id()).ok_or("the test's own unit is unknown")?;
        check_ours(unit, &own, &self.name, &self.scopes())?;
        (self.systemctl)(&[&["--user", verb, unit], args].concat())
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
    let made = ["witty-terminal-", "witty-server-", "witty-window-"];
    if !made.iter().any(|prefix| name.starts_with(prefix)) {
        return None;
    }
    let ours = [b"XDG_RUNTIME_DIR=", runtime.as_os_str().as_encoded_bytes()].concat();
    environ()?
        .split(|&b| b == 0)
        .any(|var| var == ours)
        .then_some(unit)
}

/// How many memory kills in `unit` systemd has dealt with; `None` for a unit that has gone.
fn memory_kills(unit: &str) -> Option<u64> {
    let kills = property(unit, MEMORY_KILLS);
    let kills = kills
        .parse()
        .unwrap_or_else(|e| panic!("{MEMORY_KILLS} of {unit} is {kills:?}: {e}"));
    // What systemd answers when it has no cgroup to count in.
    (kills != u64::MAX).then_some(kills)
}

/// Waits until systemd has dealt with a memory kill in `unit`: the unit runs on, or has stopped whole.
pub fn wait_for_memory_kill(unit: &str) {
    poll(&format!("systemd handles a memory kill in {unit}"), || {
        // The count first: systemd raises it and decides whether the unit stops in one step, so a unit that is still
        // active after that runs on.
        let killed = memory_kills(unit).is_some_and(|kills| kills > 0);
        match property(unit, "ActiveState").as_str() {
            "active" => killed,
            state => state == "inactive" || state == "failed",
        }
        .then_some(())
    });
}

/// What systemd logged about `unit`, for failure messages. Best effort: the journal may be unreadable, or have dropped
/// lines when it was flooded.
pub fn unit_log(unit: &str) -> String {
    let matches = format!("USER_UNIT={unit}");
    let args = ["--quiet", "--no-pager", "--output=short-iso", &matches];
    let lines = output_of("journalctl", &args)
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
    fn each_kind_of_scope_is_recognised_and_no_other() {
        let environ = || Some(b"XDG_RUNTIME_DIR=/tmp/ours/run\0".to_vec());
        let known = |unit| sandbox_scope(unit, environ, Path::new("/tmp/ours/run")).is_some();
        for unit in [
            SCOPE,
            "witty-server-1-abc.scope",
            "witty-window-1-abc.scope",
        ] {
            assert!(known(unit), "{unit}");
        }
        assert!(!known("other-1-abc.scope"));
        assert!(!known("witty-window-1-abc.service"));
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

    /// `systemctl` as a unit that may be changed reaches it here: nothing runs, and what was asked comes back.
    fn asked(args: &[&str]) -> Result<(), String> {
        Err(format!("asked: {}", args.join(" ")))
    }

    #[test]
    fn a_change_is_checked_against_the_unit_this_process_really_runs_in() {
        let own = unit_of(std::process::id());
        // Each unit is the test's service by name, so only where this process runs can refuse one.
        let stop = |name: &str| {
            let unit = TestUnit {
                name: name.to_owned(),
                runtime: PathBuf::from("/tmp/ours/run"),
                systemctl: asked,
            };
            unit.change("stop", name, &[])
        };

        assert_eq!(stop(SERVICE), Err(format!("asked: --user stop {SERVICE}")));
        assert_eq!(stop(&own), Err(format!("{own} holds the test itself")));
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
