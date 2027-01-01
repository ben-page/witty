//! The contract of [`ProgramProvider`], for each implementation's tests.

use super::{ForegroundCommand, ProgramProvider};

/// Checks `provider` against the contract. `commands` are command lines it recognises, run at a terminal: between them
/// they leave a prompt and name a place, and at least one holds the password `secret`.
///
/// # Panics
/// When the provider breaks the contract, or `commands` can't show that it keeps it.
pub fn program_provider_conformance(
    provider: &dyn ProgramProvider,
    commands: &[ForegroundCommand],
    secret: &str,
) {
    assert_ne!(provider.id(), "", "a provider without a name");
    let (mut prompts, mut places, mut secrets) = (0, 0, 0);
    for command in commands {
        let name = &command.name;
        assert!(command.stdin_is_terminal, "{name}: not run at a terminal");
        assert!(provider.answers_for(name), "no answer for {name}");
        let fact = provider
            .recognise(command)
            .unwrap_or_else(|| panic!("nothing said of {command:?}"));
        assert_eq!(
            provider.recognise(command).as_ref(),
            Some(&fact),
            "{name}: another answer the second time"
        );
        prompts += usize::from(fact.prompt.is_some());
        places += usize::from(fact.place.is_some());
        secrets += usize::from(command.argv.iter().any(|arg| arg.contains(secret)));
        // Not printed: it would show the password.
        assert!(
            !format!("{fact:?}").contains(secret),
            "{name}: the fact holds the password"
        );

        let piped = ForegroundCommand {
            stdin_is_terminal: false,
            ..command.clone()
        };
        let prompt = provider.recognise(&piped).and_then(|fact| fact.prompt);
        assert_eq!(prompt, None, "{name}: a prompt without a terminal");
        let bare = ForegroundCommand {
            argv: Vec::new(),
            ..command.clone()
        };
        assert_eq!(
            provider.recognise(&bare),
            None,
            "{name}: an answer without arguments"
        );
        for other in ["", "not-a-program"] {
            assert!(!provider.answers_for(other), "it answers for {other:?}");
            let renamed = ForegroundCommand {
                name: other.to_owned(),
                ..command.clone()
            };
            assert_eq!(
                provider.recognise(&renamed),
                None,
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
    use crate::{DatabaseProvider, Place, ProgramFact, Prompt, SshProvider};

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

    /// A provider that breaks one rule.
    struct Broken(fn(&ForegroundCommand) -> Option<ProgramFact>);

    impl ProgramProvider for Broken {
        fn id(&self) -> &'static str {
            "broken"
        }

        fn answers_for(&self, name: &str) -> bool {
            name == "ssh"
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

    fn run(rule: fn(&ForegroundCommand) -> Option<ProgramFact>) {
        let commands = commands(&[("ssh", "ssh ssh://me:secret@build-box")]);
        program_provider_conformance(&Broken(rule), &commands, "secret");
    }

    #[test]
    fn a_provider_that_keeps_every_rule_passes() {
        run(|c| (c.name == "ssh" && !c.argv.is_empty()).then(|| fact(c, "build-box")));
    }

    #[test]
    #[should_panic(expected = "holds the password")]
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
