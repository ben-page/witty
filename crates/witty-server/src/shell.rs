//! Which shell a new terminal starts, and which it falls back on.

/// The shell to start and its fallbacks: the `shell` setting if set (and not
/// empty), then the user's login shell from the user database (`login_shell`),
/// then `$SHELL` (`env_shell`), then `/bin/sh`, without repeats. The login
/// shell comes before `$SHELL` because the server outlives whoever started it:
/// `$SHELL` is the launcher's environment, not the user's choice.
/// Returns `(shell, fallback_shells)` for [`LiveSettings`](crate::LiveSettings).
#[must_use]
pub fn shell_choice(
    configured: Option<Vec<String>>,
    login_shell: Option<String>,
    env_shell: Option<String>,
) -> (Vec<String>, Vec<Vec<String>>) {
    let mut all: Vec<Vec<String>> = Vec::new();
    let candidates = [
        configured.filter(|s| !s.is_empty()),
        login_shell.filter(|s| !s.is_empty()).map(|s| vec![s]),
        env_shell.filter(|s| !s.is_empty()).map(|s| vec![s]),
        Some(vec!["/bin/sh".to_owned()]),
    ];
    for c in candidates.into_iter().flatten() {
        if !all.contains(&c) {
            all.push(c);
        }
    }
    let mut all = all.into_iter();
    let shell = all.next().unwrap_or_else(|| vec!["/bin/sh".to_owned()]);
    (shell, all.collect())
}

#[cfg(test)]
mod tests {
    use super::shell_choice;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn shell_choice_prefers_setting_then_login_shell_then_env_then_sh() {
        let fish = Some("/bin/fish".to_owned());
        let bash = Some("/bin/bash".to_owned());

        let (shell, rest) = shell_choice(Some(v(&["nu"])), fish.clone(), bash.clone());
        assert_eq!(shell, v(&["nu"]));
        assert_eq!(
            rest,
            vec![v(&["/bin/fish"]), v(&["/bin/bash"]), v(&["/bin/sh"])]
        );

        // The login shell wins over $SHELL: the server outlives whoever started
        // it, so $SHELL is the launcher's environment, not the user's choice.
        let (shell, rest) = shell_choice(None, fish.clone(), bash.clone());
        assert_eq!(shell, v(&["/bin/fish"]));
        assert_eq!(rest, vec![v(&["/bin/bash"]), v(&["/bin/sh"])]);

        // No passwd entry (or an empty one): $SHELL, then /bin/sh.
        let (shell, rest) = shell_choice(None, None, bash.clone());
        assert_eq!(shell, v(&["/bin/bash"]));
        assert_eq!(rest, vec![v(&["/bin/sh"])]);
        let (shell, _) = shell_choice(None, Some(String::new()), bash);
        assert_eq!(shell, v(&["/bin/bash"]));

        let (shell, rest) = shell_choice(Some(Vec::new()), None, Some(String::new()));
        assert_eq!(shell, v(&["/bin/sh"]));
        assert_eq!(rest, Vec::<Vec<String>>::new());

        // No repeats.
        let (shell, rest) = shell_choice(None, fish.clone(), fish);
        assert_eq!(shell, v(&["/bin/fish"]));
        assert_eq!(rest, vec![v(&["/bin/sh"])]);
    }
}
