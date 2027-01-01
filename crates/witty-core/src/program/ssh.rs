//! ssh and mosh: the host a command line names, and whether it leaves an interactive prompt.

use super::{ForegroundCommand, Place, ProgramFact, ProgramProvider, Prompt};

const SSH: &str = "ssh";
const MOSH: &str = "mosh";
const MOSH_CLIENT: &str = "mosh-client";
/// The wrapper's first line runs perl through `env`, so its process has perl's name.
const PERL: &str = "perl";

/// ssh's exit code for its own errors, such as a lost connection; any other is the remote command's.
const SSH_ERROR: i32 = 255;

/// ssh's options without a value, but for those that change what [`ssh`] answers.
const SSH_FLAGS: &str = "246ACKMXYagkqsvxy";
/// ssh's options with a value, attached or in the next argument.
const SSH_VALUES: &str = "BbcDEeFIiJLlmOoPpQRSWw";

/// What follows an option of the `mosh` wrapper.
#[derive(Clone, Copy)]
enum MoshOption {
    /// Nothing.
    Flag,
    /// A value that can't hold a space.
    Word,
    /// A value that can hold spaces.
    Words,
    /// Nothing: the wrapper prints something and connects nowhere.
    Prints,
}

/// The wrapper's options (`scripts/mosh.pl`, mosh 1.3.2 to 1.4.0). A value is attached with `=` or is the next argument.
/// The ones it calls negatable also come with `--no-` or `--no` before the name.
const MOSH_OPTIONS: [(&str, MoshOption); 27] = [
    ("-a", MoshOption::Flag),
    ("-n", MoshOption::Flag),
    ("-4", MoshOption::Flag),
    ("-6", MoshOption::Flag),
    ("-o", MoshOption::Flag),
    ("--no-o", MoshOption::Flag),
    ("--noo", MoshOption::Flag),
    ("--predict-overwrite", MoshOption::Flag),
    ("--no-predict-overwrite", MoshOption::Flag),
    ("--nopredict-overwrite", MoshOption::Flag),
    ("--ssh-pty", MoshOption::Flag),
    ("--no-ssh-pty", MoshOption::Flag),
    ("--nossh-pty", MoshOption::Flag),
    ("--init", MoshOption::Flag),
    ("--no-init", MoshOption::Flag),
    ("--noinit", MoshOption::Flag),
    ("-p", MoshOption::Word),
    ("--port", MoshOption::Word),
    ("--predict", MoshOption::Word),
    ("--family", MoshOption::Word),
    ("--bind-server", MoshOption::Word),
    ("--experimental-remote-ip", MoshOption::Word),
    ("--ssh", MoshOption::Words),
    ("--server", MoshOption::Words),
    ("--client", MoshOption::Words),
    ("--help", MoshOption::Prints),
    ("--version", MoshOption::Prints),
];

/// Recognises ssh, the `mosh` wrapper while it connects, and the `mosh-client` it becomes.
pub struct SshProvider;

impl ProgramProvider for SshProvider {
    fn id(&self) -> &'static str {
        "ssh"
    }

    fn answers_for(&self, name: &str) -> bool {
        matches!(name, SSH | MOSH | MOSH_CLIENT | PERL)
    }

    fn recognise(&self, command: &ForegroundCommand) -> Option<ProgramFact> {
        let mut fact = match command.name.as_str() {
            SSH => ssh(command.args_of(SSH)?)?,
            MOSH => mosh(command.args_of(MOSH)?)?,
            PERL => mosh(script_args(&command.argv, MOSH)?)?,
            MOSH_CLIENT => mosh_client(command.args_of(MOSH_CLIENT)?),
            _ => return None,
        };
        if !command.stdin_is_terminal {
            fact.prompt = None;
        }
        Some(fact)
    }
}

/// What an ssh command line says, or `None` when it connects nowhere or can't be read.
fn ssh(args: &[String]) -> Option<ProgramFact> {
    let mut args = args.iter();
    let mut destination = None;
    let mut command = false;
    // `-t` or `-T`, the last one given.
    let mut tty = None;
    // Set by an option after which nobody types at a remote prompt.
    let mut no_prompt = false;
    let mut options = true;
    while let Some(arg) = args.next() {
        if options && arg == "--" {
            options = false;
        } else if let Some(letters) = arg
            .strip_prefix('-')
            .filter(|letters| options && !letters.is_empty())
        {
            for (at, letter) in letters.char_indices() {
                match letter {
                    't' => tty = Some(true),
                    'T' => tty = Some(false),
                    'N' | 'f' | 'n' => no_prompt = true,
                    // Prints something, such as `-Z` the keys it would try, or talks to a connection that is already
                    // open.
                    'V' | 'G' | 'Q' | 'Z' | 'O' => return None,
                    _ if SSH_VALUES.contains(letter) => {
                        // The value is the rest of this argument, or else the next one.
                        if at + letter.len_utf8() == letters.len() {
                            args.next()?;
                        }
                        no_prompt |= letter == 'W';
                        break;
                    }
                    _ if SSH_FLAGS.contains(letter) => {}
                    _ => return None,
                }
            }
        } else if destination.is_none() {
            // ssh reads options after the host too, unless `--` has ended them.
            destination = Some(arg);
        } else {
            command = true;
            break;
        }
    }
    let host = host_of(destination?);
    let interactive = !no_prompt && tty.unwrap_or(!command);
    Some(ProgramFact {
        place: host.map(|host| Place::Ssh { host }),
        prompt: interactive.then_some(Prompt {
            failure_exit: Some(SSH_ERROR),
        }),
    })
}

/// The host in `[user@]host` or `ssh://[user@]host[:port]`, if it is one that can be shown.
fn host_of(destination: &str) -> Option<String> {
    let after_user = |text: &'_ str| {
        text.rsplit_once('@')
            .map_or(text, |(_, host)| host)
            .to_owned()
    };
    let host = match destination.strip_prefix("ssh://") {
        Some(rest) => {
            let address = after_user(rest.strip_suffix('/').unwrap_or(rest));
            let (host, port) = match address.strip_prefix('[') {
                Some(bracketed) => {
                    let (host, after) = bracketed.split_once(']')?;
                    let port = if after.is_empty() {
                        None
                    } else {
                        Some(after.strip_prefix(':')?)
                    };
                    (host, port)
                }
                None => address
                    .split_once(':')
                    .map_or((address.as_str(), None), |(host, port)| (host, Some(port))),
            };
            if port.is_some_and(|port| port.parse::<u16>().is_err()) || host.contains('/') {
                return None;
            }
            host.to_owned()
        }
        None => after_user(destination),
    };
    (!host.is_empty() && !host.contains(char::is_control)).then_some(host)
}

/// The arguments of `script`, if that is what the interpreter at the start of `line` runs.
fn script_args<'a>(line: &'a [String], script: &str) -> Option<&'a [String]> {
    let (file, args) = line.get(1..)?.split_first()?;
    (file.rsplit('/').next() == Some(script)).then_some(args)
}

/// What the `mosh` wrapper says, or `None` when it connects nowhere. It keeps its process when it becomes
/// `mosh-client`, so it answers the same.
fn mosh(args: &[String]) -> Option<ProgramFact> {
    match mosh_destination(args.iter().map(String::as_str), false) {
        MoshDestination::Nowhere => None,
        MoshDestination::Unknown => Some(at_mosh(None)),
        MoshDestination::Host(host) => Some(at_mosh(host_of(host))),
    }
}

/// What `mosh-client` says. The wrapper starts it as `mosh-client "-# ARGS |" IP PORT`, with `ARGS` its own
/// arguments joined by spaces.
fn mosh_client(args: &[String]) -> ProgramFact {
    let original = args
        .first()
        .and_then(|arg| arg.strip_prefix("-# ")?.strip_suffix(" |"));
    at_mosh(
        original.and_then(|line| match mosh_destination(line.split(' '), true) {
            MoshDestination::Host(host) => host_of(host),
            MoshDestination::Nowhere | MoshDestination::Unknown => None,
        }),
    )
}

/// mosh is at a prompt whatever it runs, and its exit code means nothing.
fn at_mosh(host: Option<String>) -> ProgramFact {
    ProgramFact {
        place: host.map(|host| Place::Ssh { host }),
        prompt: Some(Prompt::default()),
    }
}

/// Where a `mosh` command line leads.
enum MoshDestination<'a> {
    /// `[user@]host`, as typed.
    Host(&'a str),
    /// It can't be told apart.
    Unknown,
    /// It names no host, or only prints something.
    Nowhere,
}

/// Reads the wrapper's arguments up to the host. In a line that was `joined` by spaces the quoting is lost, so an
/// option whose value may hold spaces hides the host. So does an option not listed here: it may be followed by its
/// value.
fn mosh_destination<'a>(
    mut words: impl Iterator<Item = &'a str>,
    joined: bool,
) -> MoshDestination<'a> {
    while let Some(word) = words.next() {
        if word == "--" {
            break;
        }
        if !word.starts_with('-') {
            return MoshDestination::Host(word);
        }
        let (name, attached) = match word.split_once('=') {
            Some((name, _)) => (name, true),
            None => (word, false),
        };
        let known = MOSH_OPTIONS.iter().find(|(option, _)| *option == name);
        match known.map(|(_, takes)| *takes) {
            Some(MoshOption::Flag) if !attached => {}
            Some(MoshOption::Prints) if !attached => return MoshDestination::Nowhere,
            Some(MoshOption::Words) if joined => return MoshDestination::Unknown,
            Some(MoshOption::Word | MoshOption::Words) => {
                if !attached {
                    words.next();
                }
            }
            _ => return MoshDestination::Unknown,
        }
    }
    words
        .next()
        .map_or(MoshDestination::Nowhere, MoshDestination::Host)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Place, Prompt, runs_elsewhere};

    const SSH: Option<Prompt> = Some(Prompt {
        failure_exit: Some(255),
    });

    fn command(name: &str, argv: &[&str]) -> ForegroundCommand {
        ForegroundCommand {
            name: name.into(),
            argv: argv.iter().map(|a| (*a).to_owned()).collect(),
            stdin_is_terminal: true,
        }
    }

    fn fact(host: Option<&str>, prompt: Option<Prompt>) -> ProgramFact {
        ProgramFact {
            place: host.map(|host| Place::Ssh { host: host.into() }),
            prompt,
        }
    }

    /// An ssh command line split at its spaces.
    fn ssh(line: &str) -> Option<ProgramFact> {
        let argv: Vec<&str> = line.split(' ').collect();
        SshProvider.recognise(&command("ssh", &argv))
    }

    #[test]
    fn the_host_and_prompt_of_an_ssh_command_line() {
        for (line, host, prompt) in [
            ("ssh build-box", "build-box", SSH),
            ("ssh -p 22 deploy@build-box", "build-box", SSH),
            ("ssh -p22 build-box", "build-box", SSH),
            ("ssh -Ap 22 build-box", "build-box", SSH),
            ("ssh build-box -p 22", "build-box", SSH),
            ("ssh -l me -i key -J jump build-box", "build-box", SSH),
            ("ssh -o Port=22 -- build-box", "build-box", SSH),
            ("ssh ssh://me@build-box:2222", "build-box", SSH),
            ("ssh ssh://[::1]:22", "::1", SSH),
            ("ssh ssh://build-box/", "build-box", SSH),
            ("ssh a@b@build-box", "build-box", SSH),
            ("ssh build-box make -j8", "build-box", None),
            ("ssh -T build-box", "build-box", None),
            ("ssh -N -L 1:h:2 build-box", "build-box", None),
            ("ssh -f build-box", "build-box", None),
            ("ssh -n build-box", "build-box", None),
            ("ssh -W h:1 build-box", "build-box", None),
            ("ssh -t build-box tmux attach", "build-box", SSH),
            ("ssh build-box -tt htop", "build-box", SSH),
            ("ssh -T -t build-box", "build-box", SSH),
            ("ssh -t -T build-box", "build-box", None),
            ("ssh -tN build-box", "build-box", None),
            // After `--` or the command's first word, the rest is the command's.
            ("ssh build-box -- -t", "build-box", None),
            ("ssh -- build-box -t", "build-box", None),
            ("ssh build-box ls -t", "build-box", None),
            ("/bin/sh /tmp/bin/ssh build-box", "build-box", SSH),
        ] {
            assert_eq!(ssh(line), Some(fact(Some(host), prompt)), "{line}");
        }
    }

    #[test]
    fn an_ssh_that_connects_nowhere_says_nothing() {
        for line in [
            "ssh",
            "ssh -V",
            "ssh -Q cipher",
            "ssh -G build-box",
            "ssh -Z build-box",
            "ssh -AZ build-box",
            "ssh -O exit build-box",
            "ssh -p 22",
            // An option ssh doesn't have: what follows it can't be told apart.
            "ssh -j x build-box",
            "ssh --verbose build-box",
            "ssh-wrapper build-box",
        ] {
            assert_eq!(ssh(line), None, "{line}");
        }
    }

    #[test]
    fn input_that_is_not_the_terminal_leaves_no_prompt() {
        for argv in [&["ssh", "build-box"][..], &["ssh", "-tt", "build-box"]] {
            let mut piped = command("ssh", argv);
            piped.stdin_is_terminal = false;
            assert_eq!(
                SshProvider.recognise(&piped),
                Some(fact(Some("build-box"), None))
            );
        }
    }

    #[test]
    fn a_host_that_cannot_be_shown_is_no_place() {
        for host in [
            "build\u{1b}box",
            "me@",
            "ssh://build-box:secret",
            "ssh://[::1",
            "ssh://me:a/b@build-box:x",
        ] {
            assert_eq!(
                SshProvider.recognise(&command("ssh", &["ssh", host])),
                Some(fact(None, SSH)),
                "{host:?}"
            );
        }
    }

    #[test]
    fn other_programs_are_not_ssh() {
        for name in ["ssh-keygen", "scp", "mosh-server", "sshd", "perl"] {
            assert_eq!(
                SshProvider.recognise(&command(name, &[name, "build-box"])),
                None,
                "{name}"
            );
        }
        assert_eq!(SshProvider.id(), "ssh");
    }

    /// Only the arguments of a program with such a name are read.
    #[test]
    fn only_a_name_it_answers_for_is_recognised() {
        let lines: [&[&str]; 3] = [
            &["ssh", "build-box"],
            &["perl", "/usr/bin/mosh", "build-box"],
            &["mosh-client", "-# build-box |", "192.0.2.1", "60001"],
        ];
        let recognised = |name: &str| {
            lines
                .iter()
                .any(|argv| SshProvider.recognise(&command(name, argv)).is_some())
        };
        for name in [super::SSH, MOSH, MOSH_CLIENT, PERL] {
            assert!(
                SshProvider.answers_for(name) && recognised(name),
                "{name:?}"
            );
        }
        for name in [
            "",
            "SSH",
            "ssh ",
            "sshd",
            "ssh-agent",
            "scp",
            "sftp",
            "et",
            "mosh-server",
            "perl5.40.0",
            "python3",
            "env",
            "fish",
            "bash",
            "vim",
        ] {
            assert!(
                !SshProvider.answers_for(name) && !recognised(name),
                "{name:?}"
            );
        }
    }

    #[test]
    fn every_name_answered_for_runs_elsewhere() {
        for name in [super::SSH, MOSH, MOSH_CLIENT] {
            assert!(runs_elsewhere(name, [name]), "{name}");
            let argv = [name, "build-box"];
            assert!(
                SshProvider.recognise(&command(name, &argv)).is_some(),
                "{name}"
            );
        }
    }

    /// `mosh-client` as the wrapper starts it, for the wrapper's arguments `line`.
    fn mosh(line: &str) -> Option<ProgramFact> {
        let original = format!("-# {line} |");
        let argv = ["mosh-client", &original, "192.0.2.1", "60001"];
        SshProvider.recognise(&command("mosh-client", &argv))
    }

    #[test]
    fn mosh_client_names_the_host_typed_to_the_wrapper() {
        const MOSH: Option<Prompt> = Some(Prompt { failure_exit: None });
        for line in [
            "build-box",
            "me@build-box",
            "-a -4 --no-init build-box",
            "-p 60001 --predict never --family=inet build-box",
            "--port=60001:60010 build-box -- tmux attach",
            "build-box htop",
            "-- build-box",
        ] {
            assert_eq!(mosh(line), Some(fact(Some("build-box"), MOSH)), "{line}");
        }
        // The arguments are joined with spaces, so a value may hold several words; an option not
        // known here may take one.
        for line in [
            "--ssh=ssh -p 2222 build-box",
            "--ssh ssh build-box",
            "--server=LANG=C mosh-server build-box",
            "--client=/opt/my tools/mosh-client build-box",
            "--pred never build-box",
            "--local build-box",
            "-p",
            "",
        ] {
            assert_eq!(mosh(line), Some(fact(None, MOSH)), "{line}");
        }
    }

    #[test]
    fn mosh_client_run_by_hand_is_a_prompt_with_no_place() {
        let by_hand = command("mosh-client", &["mosh-client", "192.0.2.1", "60001"]);
        assert_eq!(
            SshProvider.recognise(&by_hand),
            Some(fact(None, Some(Prompt::default())))
        );
    }

    const MOSH_PROMPT: Option<Prompt> = Some(Prompt { failure_exit: None });

    /// The `mosh` wrapper, a perl script, run with `args`: as its first line starts it, and as a distribution's that
    /// names perl's own path does.
    fn wrapper(args: &[&str]) -> Option<ProgramFact> {
        let [by_env, by_path] =
            [("perl", "perl"), ("mosh", "/usr/bin/perl")].map(|(name, perl)| {
                let line = [&[perl, "/usr/bin/mosh"], args].concat();
                SshProvider.recognise(&command(name, &line))
            });
        assert_eq!(by_env, by_path, "{args:?}");
        by_env
    }

    #[test]
    fn the_mosh_wrapper_names_the_host_while_it_connects() {
        for args in [
            &["build-box"][..],
            &["me@build-box"],
            &["-a", "-4", "-o", "--no-init", "build-box"],
            &[
                "--no-predict-overwrite",
                "--nopredict-overwrite",
                "build-box",
            ],
            &["--no-o", "--noo", "--nossh-pty", "--noinit", "build-box"],
            &["-p", "60001", "--predict", "never", "build-box"],
            &["-p=60001", "--family=inet", "build-box"],
            &["build-box", "tmux", "attach"],
            &["build-box", "--", "htop", "--help"],
            &["--", "build-box"],
            // Its arguments are still apart, so a value may hold spaces.
            &["--ssh=ssh -p 2222", "build-box"],
            &["--ssh", "ssh -p 2222", "build-box"],
            &["--server=LANG=C mosh-server", "build-box"],
            &["--client", "/opt/my tools/mosh-client", "build-box"],
            // A value may start with a dash.
            &["--ssh", "--help", "build-box"],
        ] {
            let expected = Some(fact(Some("build-box"), MOSH_PROMPT));
            assert_eq!(wrapper(args), expected, "{args:?}");
        }
    }

    #[test]
    fn a_mosh_wrapper_with_an_unknown_option_has_no_place() {
        for args in [
            &["--pred", "never", "build-box"][..],
            &["--local", "build-box"],
            &["--init=1", "build-box"],
        ] {
            assert_eq!(wrapper(args), Some(fact(None, MOSH_PROMPT)), "{args:?}");
        }
    }

    #[test]
    fn a_mosh_wrapper_that_connects_nowhere_says_nothing() {
        for args in [
            &[][..],
            &["--help"],
            &["--version"],
            &["-a", "--help", "build-box"],
            &["-p"],
            &["-p", "60001"],
            &["--ssh=ssh"],
            &["--"],
        ] {
            assert_eq!(wrapper(args), None, "{args:?}");
        }
    }

    #[test]
    fn perl_is_the_mosh_wrapper_only_when_it_runs_it() {
        for argv in [
            &["perl", "/usr/bin/other", "mosh", "build-box"][..],
            &["perl", "-e", "1", "mosh", "build-box"],
            &["perl"],
        ] {
            assert_eq!(
                SshProvider.recognise(&command("perl", argv)),
                None,
                "{argv:?}"
            );
        }
    }
}
