//! Whether the name of the process a terminal started is a shell's: how a program that replaced the shell (`exec`) is
//! told from the shell, whose pid it keeps.

use std::path::Path;

/// The shells known by name. The program a terminal was started with counts as one too, whatever its name.
const SHELLS: [&str; 14] = [
    "sh", "bash", "dash", "zsh", "fish", "ksh", "mksh", "tcsh", "csh", "ash", "nu", "pwsh",
    "elvish", "xonsh",
];

/// The most bytes of a program's file name the kernel keeps as its process name.
const PROCESS_NAME_MAX: usize = 15;

/// The process name the kernel gives a program started as `program`: its file name, cut. `None` for a path that names
/// no file.
pub(super) fn process_name_of(program: &str) -> Option<String> {
    let name = Path::new(program).file_name()?.to_str()?;
    // A name cut inside a character is not UTF-8, so it is never read back: where it is cut here does not matter.
    Some(name[..name.floor_char_boundary(PROCESS_NAME_MAX)].to_owned())
}

/// Whether process name `name` is a shell's, in a terminal started with the program whose process name is `started`
/// (`None` when it is not known).
pub(super) fn is_shell(name: &str, started: Option<&str>) -> bool {
    SHELLS.contains(&name) || started == Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_known_shells_are_shells_whatever_the_terminal_started() {
        for name in [
            "sh", "bash", "dash", "zsh", "fish", "ksh", "mksh", "tcsh", "csh", "ash", "nu", "pwsh",
            "elvish", "xonsh",
        ] {
            assert!(is_shell(name, None), "{name}");
            assert!(is_shell(name, Some("odd")), "{name}");
        }
    }

    #[test]
    fn the_program_the_terminal_started_is_its_shell_under_the_cut_name() {
        let started = process_name_of("/opt/odd/my-long-named-shell");
        assert_eq!(started.as_deref(), Some("my-long-named-s"));
        assert!(is_shell("my-long-named-s", started.as_deref()));
        assert!(
            !is_shell("my-long-named-s", None),
            "a terminal that started another program"
        );
        assert!(is_shell("zsh", started.as_deref()), "`exec zsh` from it");
        assert_eq!(process_name_of("myshell").as_deref(), Some("myshell"));
    }

    #[test]
    fn other_programs_are_no_shells() {
        let started = process_name_of("/usr/bin/zsh");
        for name in ["vim", "claude", "node", "python3", ""] {
            assert!(!is_shell(name, started.as_deref()), "{name:?}");
            assert!(!is_shell(name, None), "{name:?}");
            assert!(!is_shell(name, process_name_of("").as_deref()), "{name:?}");
        }
    }
}
