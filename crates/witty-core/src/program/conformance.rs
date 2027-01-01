//! The contract of [`ProgramProvider`], for each implementation's tests.

use super::{ForegroundCommand, Place, ProgramFact, ProgramProvider};

/// Programs that a terminal often has in front and that lead nowhere. Reading their arguments can take long.
const ELSEWHERE: [&str; 12] = [
    "", "bash", "cargo", "claude", "fish", "git", "less", "node", "python3", "sh", "vim", "zsh",
];

/// How much of a password counts as a part of it, in characters.
const PART: usize = 4;

/// Checks `provider` against the contract. `commands` are command lines it recognises, run at a terminal: between them
/// they leave a prompt and name a place, and at least one holds the password `secret`, of which no four characters in a
/// row stand anywhere in what it may say.
///
/// # Panics
/// When the provider breaks the contract, or `commands` can't show that it keeps it.
pub fn program_provider_conformance(
    provider: &dyn ProgramProvider,
    commands: &[ForegroundCommand],
    secret: &str,
) {
    assert_ne!(provider.id(), "", "a provider without a name");
    let letters: Vec<char> = secret.chars().collect();
    let parts: Vec<String> = letters
        .windows(PART)
        .map(|part| part.iter().collect())
        .collect();
    assert_ne!(parts.len(), 0, "the password is too short");
    // A failure prints no fact before this has passed it: it would show the password.
    let keeps_secret = |name: &str, fact: &ProgramFact| {
        let shown = format!("{fact:?}");
        assert!(
            !parts.iter().any(|part| shown.contains(part)),
            "{name}: the fact holds a part of the password"
        );
    };

    let (mut prompts, mut places, mut secrets) = (0, 0, 0);
    for command in commands {
        let name = &command.name;
        assert!(command.stdin_is_terminal, "{name}: not run at a terminal");
        assert!(provider.answers_for(name), "no answer for {name}");
        let fact = provider
            .recognise(command)
            .unwrap_or_else(|| panic!("nothing said of {command:?}"));
        keeps_secret(name, &fact);
        assert!(
            provider.recognise(command).as_ref() == Some(&fact),
            "{name}: another answer the second time"
        );
        prompts += usize::from(fact.prompt.is_some());
        places += usize::from(fact.place.as_ref().is_some_and(Place::is_named));
        secrets += usize::from(command.argv.iter().any(|arg| arg.contains(secret)));

        let piped = provider.recognise(&ForegroundCommand {
            stdin_is_terminal: false,
            ..command.clone()
        });
        if let Some(piped) = piped {
            keeps_secret(name, &piped);
            assert_eq!(piped.prompt, None, "{name}: a prompt without a terminal");
        }
        let bare = ForegroundCommand {
            argv: Vec::new(),
            ..command.clone()
        };
        assert!(
            provider.recognise(&bare).is_none(),
            "{name}: an answer without arguments"
        );
        // Names near its own, and well-known ones.
        let near = [
            format!("{name}x"),
            format!("x{name}"),
            format!("{name} "),
            name.to_uppercase(),
        ];
        for other in near.iter().map(String::as_str).chain(ELSEWHERE) {
            assert!(!provider.answers_for(other), "it answers for {other:?}");
            let renamed = ForegroundCommand {
                name: other.to_owned(),
                ..command.clone()
            };
            assert!(
                provider.recognise(&renamed).is_none(),
                "{name}: an answer under the name {other:?}"
            );
        }
    }
    assert!(
        prompts > 0 && places > 0 && secrets > 0,
        "the commands need a prompt, a place and a password"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DatabaseProvider, Prompt, SshProvider};

    /// Command lines split at their spaces, each run by the program of the given name.
    fn commands(lines: &[(&str, &str)]) -> Vec<ForegroundCommand> {
        let command = |(name, line): &(&str, &str)| ForegroundCommand {
            name: (*name).to_owned(),
            argv: line.split(' ').map(str::to_owned).collect(),
            stdin_is_terminal: true,
        };
        lines.iter().map(command).collect()
    }

    #[test]
    fn ssh_keeps_the_contract() {
        let mut commands = commands(&[
            ("ssh", "ssh me@build-box"),
            ("ssh", "ssh ssh://me:secret@build-box"),
            ("ssh", "ssh build-box make"),
            ("mosh", "/usr/bin/perl /usr/bin/mosh build-box"),
            ("perl", "perl /usr/bin/mosh build-box"),
            ("mosh-client", "mosh-client 192.0.2.1 60001"),
        ]);
        let mut client = commands[5].clone();
        client.argv.insert(1, "-# build-box |".to_owned());
        commands.push(client);
        program_provider_conformance(&SshProvider, &commands, "secret");
    }

    #[test]
    fn database_clients_keep_the_contract() {
        let commands = commands(&[
            ("psql", "psql postgres://u:secret@db-1/staging"),
            (
                "pgcli",
                "python3 /usr/bin/pgcli password=secret dbname=staging",
            ),
            ("mysql", "mysql -h db-1 -psecret staging"),
            ("mariadb", "mariadb --password=secret staging"),
            ("sqlcmd", "sqlcmd -S db-1 -P secret -Z secret"),
            ("sqlite3", "sqlite3 file:app.db?key=secret"),
            ("sqlite3", "sqlite3"),
        ]);
        program_provider_conformance(&DatabaseProvider, &commands, "secret");
    }

    /// A provider that breaks one rule: what it says, and the names it answers for.
    struct Broken(
        fn(&ForegroundCommand) -> Option<ProgramFact>,
        fn(&str) -> bool,
    );

    impl ProgramProvider for Broken {
        fn id(&self) -> &'static str {
            "broken"
        }

        fn answers_for(&self, name: &str) -> bool {
            (self.1)(name)
        }

        fn recognise(&self, command: &ForegroundCommand) -> Option<ProgramFact> {
            (self.0)(command)
        }
    }

    fn fact(command: &ForegroundCommand, host: &str) -> ProgramFact {
        ProgramFact {
            place: Some(Place::Ssh { host: host.into() }),
            prompt: command.stdin_is_terminal.then(Prompt::default),
        }
    }

    /// What a provider that keeps the contract says, but with `host` for its place.
    fn sound(command: &ForegroundCommand, host: &str) -> Option<ProgramFact> {
        (command.name == "ssh" && !command.argv.is_empty()).then(|| fact(command, host))
    }

    fn run(rule: fn(&ForegroundCommand) -> Option<ProgramFact>) {
        run_for(rule, |name| name == "ssh");
    }

    fn run_for(rule: fn(&ForegroundCommand) -> Option<ProgramFact>, names: fn(&str) -> bool) {
        let commands = commands(&[("ssh", "ssh ssh://me:secret@build-box")]);
        program_provider_conformance(&Broken(rule, names), &commands, "secret");
    }

    #[test]
    fn a_provider_that_keeps_every_rule_passes() {
        run(|c| sound(c, "build-box"));
    }

    #[test]
    #[should_panic(expected = "holds a part of the password")]
    fn a_part_of_a_password_is_found() {
        run(|c| {
            let host = if c.stdin_is_terminal {
                "cret"
            } else {
                "build-box"
            };
            sound(c, host)
        });
    }

    #[test]
    #[should_panic(expected = "holds a part of the password")]
    fn a_password_shown_only_without_a_terminal_is_found() {
        run(|c| {
            let host = if c.stdin_is_terminal {
                "build-box"
            } else {
                "secret"
            };
            sound(c, host)
        });
    }

    #[test]
    #[should_panic(expected = "it answers for")]
    fn answering_for_nearly_every_name_is_found() {
        run_for(
            |c| sound(c, "build-box"),
            |name| !["", "not-a-program"].contains(&name),
        );
    }

    #[test]
    #[should_panic(expected = "holds a part of the password")]
    fn a_password_in_a_fact_is_found() {
        run(|c| Some(fact(c, c.argv.last()?)));
    }

    #[test]
    #[should_panic(expected = "a prompt without a terminal")]
    fn a_prompt_without_a_terminal_is_found() {
        run(|c| {
            let prompt = Some(Prompt::default());
            Some(ProgramFact {
                prompt,
                ..fact(c, "build-box")
            })
        });
    }

    #[test]
    #[should_panic(expected = "an answer without arguments")]
    fn an_answer_without_arguments_is_found() {
        run(|c| Some(fact(c, "build-box")));
    }

    #[test]
    #[should_panic(expected = "an answer under the name")]
    fn an_answer_for_another_name_is_found() {
        run(|c| (!c.argv.is_empty()).then(|| fact(c, "build-box")));
    }
}
