//! Where a terminal's front program works, and whose title the terminal then has.

use super::{DEFAULT_TITLE, Model};
use crate::ids::TerminalId;
use crate::program::Place;

/// What mosh-client puts before every title of the remote side, unless `MOSH_TITLE_NOPREFIX` is set.
const MOSH_TITLE_PREFIX: &str = "[mosh] ";

impl Model {
    /// Sets a terminal's title. It counts as the [place](Self::set_place)'s while there is one, unless it is the
    /// command line that leads there. Unknown terminals are ignored.
    pub fn set_title(&mut self, t: TerminalId, title: String) {
        self.retitle(t, title, is_command_line);
    }

    /// [`set_title`](Self::set_title) for the title that led to the place being found, so nothing tells which side of
    /// the program's start it comes from. A shell names the command it is about to run, often with more around it, so
    /// such a title is the shell's as well.
    pub fn set_title_found_with_place(&mut self, t: TerminalId, title: String) {
        self.retitle(t, title, names_command);
    }

    /// Sets terminal `t`'s title, the place's unless there is none or `is_shells` says that it is the shell's. At an
    /// ssh host it goes without mosh's own prefix, which says nothing of the remote side and names a command. One that
    /// can hold a password isn't kept.
    fn retitle(&mut self, t: TerminalId, mut title: String, is_shells: fn(&str, &Place) -> bool) {
        checked!(self, {
            if let Some(info) = self.terminals.get_mut(&t) {
                if matches!(info.place, Some(Place::Ssh { .. }))
                    && title.starts_with(MOSH_TITLE_PREFIX)
                {
                    title.drain(..MOSH_TITLE_PREFIX.len());
                }
                let place = info.place.as_ref();
                let drops = can_hold_password(&title, place);
                info.title_from_place = !drops && place.is_some_and(|p| !is_shells(&title, p));
                if drops {
                    DEFAULT_TITLE.clone_into(&mut title);
                }
                info.title = title;
            }
        });
    }

    /// Sets where terminal `t`'s front program works, or `None` for here; whether that changed. A title set from the
    /// old place goes with it, and so does one with the command of a database client that is there now: it can
    /// hold a password. Unknown terminals are ignored.
    pub fn set_place(&mut self, t: TerminalId, place: Option<Place>) -> bool {
        checked!(self, {
            let Some(info) = self.terminals.get_mut(&t).filter(|i| i.place != place) else {
                return false;
            };
            info.place = place;
            let drops = can_hold_password(&info.title, info.place.as_ref());
            if std::mem::take(&mut info.title_from_place) || drops {
                DEFAULT_TITLE.clone_into(&mut info.title);
            }
            true
        })
    }
}

/// Whether `title` is the command line that led to `place`: a shell shows it while the command runs, and that report
/// can come after the program was seen in front.
fn is_command_line(title: &str, place: &Place) -> bool {
    place.commands().any(|command| {
        title
            .strip_prefix(command)
            .is_some_and(|rest| rest.starts_with(' '))
    })
}

/// Whether `title` has a command that leads to `place` as a word of its own, as in `~/app - ssh`. A longer name that
/// holds it, such as `ssh-box` or `me@ssh`, is another word.
fn names_command(title: &str, place: &Place) -> bool {
    title
        .split(|c: char| !c.is_alphanumeric() && !"-_.@".contains(c))
        .any(|word| place.commands().any(|command| command == word))
}

/// Whether `title` can hold a password for `place`: a shell may have put the command line of a database client in it.
/// While the client runs, its title isn't shown, but it would be saved with the terminal and shown afterwards.
fn can_hold_password(title: &str, place: Option<&Place>) -> bool {
    place.is_some_and(|p| matches!(p, Place::Database { .. }) && names_command(title, p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lifecycle::test_support::{first_terminal, w};

    fn ssh(host: &str) -> Place {
        Place::Ssh { host: host.into() }
    }

    fn mysql(database: Option<&str>) -> Place {
        Place::Database {
            program: "mysql".into(),
            host: None,
            database: database.map(Into::into),
        }
    }

    fn one_terminal() -> (Model, TerminalId) {
        let mut m = Model::new(vec![]);
        let (ws, _) = m.attach_window(w(1)).unwrap();
        let t = first_terminal(&m, ws);
        (m, t)
    }

    /// The title, and whether it counts as the place's.
    fn title(m: &Model, t: TerminalId) -> (&str, bool) {
        let info = m.terminal(t).unwrap();
        (&info.title, info.title_from_place)
    }

    #[test]
    fn setting_a_place_says_whether_it_changed() {
        let (mut m, t) = one_terminal();
        assert!(!m.set_place(t, None));
        assert!(m.set_place(t, Some(ssh("build-box"))));
        assert!(!m.set_place(t, Some(ssh("build-box"))));
        assert_eq!(m.terminal(t).unwrap().place, Some(ssh("build-box")));
        assert!(m.set_place(t, Some(ssh("db-1"))));
        assert!(m.set_place(t, None));
        assert_eq!(m.terminal(t).unwrap().place, None);
        assert!(!m.set_place(TerminalId::from(99), Some(ssh("build-box"))));
    }

    #[test]
    fn a_title_is_the_places_only_while_there_is_one() {
        let (mut m, t) = one_terminal();
        m.set_title(t, "~/app".into());
        assert_eq!(title(&m, t), ("~/app", false));
        m.set_place(t, Some(ssh("build-box")));
        assert_eq!(title(&m, t), ("~/app", false), "set before");
        m.set_title(t, "~/app".into());
        assert_eq!(title(&m, t), ("~/app", true));
        // The shell can be late with the command line, and a later title is again the place's.
        m.set_title(t, "ssh build-box".into());
        assert_eq!(title(&m, t), ("ssh build-box", false));
        m.set_title(t, "sshfs".into());
        assert_eq!(title(&m, t), ("sshfs", true));
    }

    #[test]
    fn a_command_line_is_the_shells_also_for_mosh() {
        let (mut m, t) = one_terminal();
        m.set_place(t, Some(ssh("build-box")));
        for (text, places) in [
            ("ssh build-box", false),
            ("mosh build-box", false),
            ("mosh", true),
            ("moshpit", true),
            ("psql staging", true),
        ] {
            m.set_title(t, text.into());
            assert_eq!(title(&m, t), (text, places));
        }
    }

    /// A shell can put the whole command line in its title, and a database client's can hold a password.
    #[test]
    fn a_title_with_a_database_clients_command_is_not_kept() {
        let named = [
            "mysql -u root -psecret",
            "app: mysql -psecret",
            "MYSQL_PWD=secret mysql",
            "/usr/bin/mysql -psecret",
            "mysql",
        ];
        for database in [Some("staging"), None] {
            for text in named {
                let (mut m, t) = one_terminal();
                m.set_title(t, text.into());
                m.set_place(t, Some(mysql(database)));
                assert_eq!(title(&m, t), (DEFAULT_TITLE, false), "before: {text}");
                for set in [Model::set_title, Model::set_title_found_with_place] {
                    set(&mut m, t, text.into());
                    assert_eq!(title(&m, t), (DEFAULT_TITLE, false), "after: {text}");
                }
            }
        }
    }

    #[test]
    fn another_title_outlives_a_database_client() {
        for text in ["~/app", "mysqldump", "psql -d staging"] {
            let (mut m, t) = one_terminal();
            m.set_title(t, text.into());
            m.set_place(t, Some(mysql(None)));
            m.set_place(t, None);
            assert_eq!(title(&m, t), (text, false));
        }
        let (mut m, t) = one_terminal();
        m.set_place(t, Some(mysql(None)));
        m.set_title(t, "orders".into());
        assert_eq!(title(&m, t), ("orders", true), "the client's own");
    }

    #[test]
    fn an_ssh_command_in_the_shells_title_is_kept() {
        let (mut m, t) = one_terminal();
        m.set_title(t, "ssh build-box".into());
        m.set_place(t, Some(ssh("build-box")));
        assert_eq!(title(&m, t), ("ssh build-box", false));
    }

    #[test]
    fn a_title_that_came_with_a_place_is_the_shells_when_it_names_the_command() {
        let (mut m, t) = one_terminal();
        m.set_place(t, Some(ssh("build-box")));
        for (text, places) in [
            ("~/app - ssh", false),
            ("ssh", false),
            ("mosh: ~/app", false),
            ("ssh build-box", false),
            ("me@build-box: ~", true),
            ("me@ssh: ~", true),
            ("[ssh-box] ~/.ssh", true),
            ("ssh.example.com: ~", true),
        ] {
            m.set_title_found_with_place(t, text.into());
            assert_eq!(title(&m, t), (text, places));
        }
        m.set_place(t, None);
        m.set_title_found_with_place(t, "~/app".into());
        assert_eq!(title(&m, t), ("~/app", false));
    }

    /// mosh-client starts every title of the remote side with its own name.
    #[test]
    fn the_mark_mosh_puts_before_a_title_is_dropped() {
        for set in [Model::set_title, Model::set_title_found_with_place] {
            let (mut m, t) = one_terminal();
            m.set_place(t, Some(ssh("build-box")));
            for (text, kept, places) in [
                ("[mosh] me@build-box: ~/app", "me@build-box: ~/app", true),
                ("[mosh] htop", "htop", true),
                ("[mosh] ", "", true),
                ("[mosh] ssh db-1", "ssh db-1", false),
                ("[moshpit] htop", "[moshpit] htop", true),
            ] {
                set(&mut m, t, text.into());
                assert_eq!(title(&m, t), (kept, places), "{text}");
            }
        }
        let (mut m, t) = one_terminal();
        m.set_title(t, "[mosh] htop".into());
        assert_eq!(title(&m, t), ("[mosh] htop", false), "no place");
    }

    #[test]
    fn a_title_from_a_place_goes_with_it() {
        let (mut m, t) = one_terminal();
        m.set_place(t, Some(ssh("build-box")));
        m.set_title(t, "htop".into());
        m.set_place(t, Some(ssh("build-box")));
        assert_eq!(title(&m, t), ("htop", true), "the same place");
        m.set_place(t, Some(ssh("db-1")));
        assert_eq!(title(&m, t), (DEFAULT_TITLE, false), "another place");
        m.set_title(t, "htop".into());
        m.set_place(t, None);
        assert_eq!(title(&m, t), (DEFAULT_TITLE, false));
    }

    #[test]
    fn the_shells_title_outlives_a_place() {
        let (mut m, t) = one_terminal();
        m.set_title(t, "~/app".into());
        m.set_place(t, Some(ssh("build-box")));
        m.set_place(t, None);
        assert_eq!(title(&m, t), ("~/app", false));
    }
}
