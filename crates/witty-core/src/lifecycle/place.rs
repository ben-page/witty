//! Where a terminal's front program works, and whose title the terminal then has.

use super::{DEFAULT_TITLE, Model};
use crate::ids::TerminalId;
use crate::program::Place;

impl Model {
    /// Sets where terminal `t`'s front program works, or `None` for here; whether that changed. A title set from the
    /// old place goes with it. Unknown terminals are ignored.
    pub fn set_place(&mut self, t: TerminalId, place: Option<Place>) -> bool {
        checked!(self, {
            let Some(info) = self.terminals.get_mut(&t).filter(|i| i.place != place) else {
                return false;
            };
            info.place = place;
            if std::mem::take(&mut info.title_from_place) {
                DEFAULT_TITLE.clone_into(&mut info.title);
            }
            true
        })
    }
}

/// Whether `title` is the command line that led to `place`: a shell shows it while the command runs, and that report
/// can come after the program was seen in front.
pub(super) fn is_command_line(title: &str, place: &Place) -> bool {
    place.commands().any(|command| {
        title
            .strip_prefix(command)
            .is_some_and(|rest| rest.starts_with(' '))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lifecycle::test_support::{first_terminal, w};

    fn ssh(host: &str) -> Place {
        Place::Ssh { host: host.into() }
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
        let program = "psql".to_owned();
        let (host, database) = (None, Some("staging".to_owned()));
        m.set_place(
            t,
            Some(Place::Database {
                program,
                host,
                database,
            }),
        );
        for (text, places) in [("psql staging", false), ("mosh build-box", true)] {
            m.set_title(t, text.into());
            assert_eq!(title(&m, t), (text, places));
        }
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
