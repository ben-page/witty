/// Programs whose output names another machine's or a container's files: in their foreground, plain-text paths
/// are not links. Each comes with the subcommands that enter the other side; with none listed, any run does. A
/// name with subcommands counts only when one is among its arguments (before a `--`), so `docker build` and
/// `kubectl apply`, which work on this machine's files, still link their paths.
const ELSEWHERE: &[(&str, &[&str])] = &[
    ("ssh", &[]),
    ("sftp", &[]),
    ("mosh-client", &[]),
    ("mosh", &[]),
    ("et", &[]),
    ("docker", &["exec", "run", "attach"]),
    ("podman", &["exec", "run", "attach"]),
    ("nerdctl", &["exec", "run", "attach"]),
    ("kubectl", &["exec", "attach", "run", "debug"]),
    ("oc", &["exec", "attach", "run", "debug", "rsh"]),
    ("toolbox", &["enter", "run"]),
    ("distrobox", &["enter"]),
    ("distrobox-enter", &[]),
    ("lxc", &["exec", "shell"]),
    ("incus", &["exec", "shell"]),
    ("machinectl", &["shell", "login"]),
    ("vagrant", &["ssh"]),
];

/// Whether the process name alone warrants checking for work on another machine or in a container.
#[must_use]
pub fn may_run_elsewhere(name: &str) -> bool {
    ELSEWHERE.iter().any(|(program, _)| *program == name)
}

/// Whether the program named `name` (`/proc/<pid>/comm`) run as `argv` works on another machine's or a
/// container's files. `argv[0]` is skipped; a script's path after an interpreter never equals a
/// subcommand.
#[must_use]
pub fn runs_elsewhere(name: &str, argv: impl IntoIterator<Item = impl AsRef<str>>) -> bool {
    let Some((_, subcommands)) = ELSEWHERE.iter().find(|(program, _)| *program == name) else {
        return false;
    };
    subcommands.is_empty()
        || argv
            .into_iter()
            .skip(1)
            .take_while(|arg| arg.as_ref() != "--")
            .any(|arg| subcommands.contains(&arg.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_into_another_machine_or_a_container_is_elsewhere() {
        let empty: &[String] = &[];
        let argv = |args: &[&str]| args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        // Another machine, whatever the arguments.
        assert!(runs_elsewhere("ssh", argv(&["ssh", "box"])));
        assert!(runs_elsewhere("mosh-client", empty));
        // A container's shell or command: its paths are the container's.
        assert!(runs_elsewhere(
            "docker",
            argv(&["docker", "exec", "-it", "c", "bash"])
        ));
        assert!(runs_elsewhere(
            "docker",
            argv(&["docker", "compose", "run", "web", "sh"])
        ));
        assert!(runs_elsewhere(
            "podman",
            argv(&["podman", "run", "--rm", "-it", "f", "sh"])
        ));
        assert!(runs_elsewhere(
            "kubectl",
            argv(&["kubectl", "exec", "-it", "pod", "--", "sh"])
        ));
        assert!(runs_elsewhere("toolbox", argv(&["toolbox", "enter"])));
        assert!(runs_elsewhere(
            "distrobox-enter",
            argv(&["/bin/sh", "/usr/bin/distrobox-enter", "box"])
        ));
        assert!(runs_elsewhere("incus", argv(&["incus", "shell", "c1"])));
        assert!(runs_elsewhere(
            "machinectl",
            argv(&["machinectl", "shell", "c1"])
        ));
        assert!(runs_elsewhere(
            "vagrant",
            argv(&["/usr/bin/ruby", "/usr/bin/vagrant", "ssh"])
        ));
        // The same programs working on this machine's files still link their paths.
        assert!(!runs_elsewhere(
            "docker",
            argv(&["docker", "build", "-t", "x", "."])
        ));
        assert!(!runs_elsewhere(
            "kubectl",
            argv(&["kubectl", "apply", "-f", "k8s/app.yaml"])
        ));
        assert!(!runs_elsewhere("toolbox", argv(&["toolbox", "list"])));
        // A word after `--` is the command's, not the program's.
        assert!(!runs_elsewhere(
            "docker",
            argv(&["docker", "build", "--", "exec"])
        ));
        // No arguments read: a program that needs a subcommand doesn't count.
        assert!(!runs_elsewhere("docker", empty));
        assert!(may_run_elsewhere("sftp"));
        assert!(runs_elsewhere("sftp", empty));
        for local in ["scp", "rsync", "ssh-keygen"] {
            assert!(!may_run_elsewhere(local));
            assert!(!runs_elsewhere(local, empty));
        }
        // Anything else.
        assert!(!runs_elsewhere("cargo", argv(&["cargo", "run"])));
        assert!(!runs_elsewhere("bash", argv(&["bash"])));
    }
}
