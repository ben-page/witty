//! The settings dialog's view of the loader's `profiles` rules: the same
//! messages, each with the profile it belongs to. It copies none of the rules.

use super::Settings;
use super::problem::Seg;

/// One loader message about `profiles`, and the profile it is placed at.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProfileProblem {
    /// Index into [`Settings::profiles`]; `None` for the list itself.
    pub index: Option<usize>,
    /// What is wrong, as the loader words it.
    pub message: String,
    /// The variable's name, for a problem about one environment variable of
    /// the profile (the key below `env`); `None` otherwise.
    pub env_name: Option<String>,
}

/// Every message the loader's check gives under the key `profiles`, in its
/// order, each with the profile it is placed at. No I/O.
#[must_use]
pub fn profile_problems(s: &Settings) -> Vec<ProfileProblem> {
    s.problems()
        .into_iter()
        .filter(|(key, _)| *key == "profiles")
        .map(|(_, p)| ProfileProblem {
            index: match p.at.first() {
                Some(Seg::Index(i)) => Some(*i),
                _ => None,
            },
            env_name: match p.at.as_slice() {
                [Seg::Index(_), Seg::Key(env), Seg::Key(name), ..] if env == "env" => {
                    Some(name.clone())
                }
                _ => None,
            },
            message: p.message,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::load_strict;
    use crate::schema::profiles::{MAX_PROFILE_ARGS, MAX_PROFILE_ENV, MAX_PROFILE_TEXT};
    use crate::{Profile, ProfileCwd, ProfileSplit, Settings, default_profiles, parse_profile_cwd};

    fn prof(name: &str, f: impl FnOnce(&mut Profile)) -> Profile {
        let mut p = Profile {
            name: name.to_owned(),
            ..Profile::default()
        };
        f(&mut p);
        p
    }

    fn with(profiles: Vec<Profile>) -> Settings {
        Settings {
            profiles,
            ..Settings::default()
        }
    }

    fn x(n: usize) -> String {
        "x".repeat(n)
    }

    /// The loader's first message for `text`, without its `file:L:C: ` prefix.
    fn loader_message(text: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        std::fs::write(&p, text).unwrap();
        let e = load_strict(&p).expect_err(text).to_string();
        e.split_once(": ").map_or(e.clone(), |(_, r)| r.to_owned())
    }

    fn a(body: &str) -> String {
        format!("[[profiles]]\nname = \"A\"\n{body}")
    }

    /// The launch-cap and NUL rows: the loader's text, and the settings it means.
    fn cap_rows() -> Vec<(String, Settings)> {
        let over = MAX_PROFILE_TEXT + 1;
        let env = |n: usize, v: &str| -> String {
            let pairs: Vec<String> = (0..n).map(|i| format!("K{i} = \"{v}\"")).collect();
            format!("{{ {} }}", pairs.join(", "))
        };
        let one = |name: &str, f: &dyn Fn(&mut Profile)| with(vec![prof(name, |p| f(p))]);
        let mut rows = Vec::new();
        let long_cmd = |n: usize| Some(vec!["a".to_owned(); n]);
        for (body, f) in [
            (
                format!(
                    "command = [{}]\n",
                    vec!["\"a\""; MAX_PROFILE_ARGS + 1].join(", ")
                ),
                Box::new(move |p: &mut Profile| p.command = long_cmd(MAX_PROFILE_ARGS + 1))
                    as Box<dyn Fn(&mut Profile)>,
            ),
            (
                format!("command = [\"{}\"]\n", x(over)),
                Box::new(move |p| p.command = Some(vec![x(over)])),
            ),
            (
                format!("cwd = \"/{}\"\n", x(MAX_PROFILE_TEXT)),
                Box::new(|p| p.cwd = ProfileCwd::Fixed(format!("/{}", x(MAX_PROFILE_TEXT)))),
            ),
            (
                format!("env = {}\n", env(MAX_PROFILE_ENV + 1, "1")),
                Box::new(|p| {
                    for i in 0..=MAX_PROFILE_ENV {
                        p.env.insert(format!("K{i}"), "1".into());
                    }
                }),
            ),
            (
                format!("env = {{ {} = \"1\" }}\n", x(over)),
                Box::new(move |p| {
                    p.env.insert(x(over), "1".into());
                }),
            ),
            (
                format!("env = {}\n", env(1, &x(over))),
                Box::new(move |p| {
                    p.env.insert("K0".into(), x(over));
                }),
            ),
            (
                "command = [\"a\\u0000b\"]\n".into(),
                Box::new(|p| p.command = Some(vec!["a\0b".into()])),
            ),
            (
                "cwd = \"/a\\u0000b\"\n".into(),
                Box::new(|p| p.cwd = ProfileCwd::Fixed("/a\0b".into())),
            ),
            (
                "env = { \"A\\u0000\" = \"1\" }\n".into(),
                Box::new(|p| {
                    p.env.insert("A\0".into(), "1".into());
                }),
            ),
            (
                "env = { A = \"1\\u0000\" }\n".into(),
                Box::new(|p| {
                    p.env.insert("A".into(), "1\0".into());
                }),
            ),
            (
                "icon = \"\\u0000\"\n".into(),
                Box::new(|p| p.icon = Some("\0".into())),
            ),
        ] {
            rows.push((a(&body), one("A", &*f)));
        }
        rows
    }

    #[test]
    fn an_env_values_message_quotes_a_shortened_name() {
        let name = x(100);
        let s = with(vec![prof("A", |p| {
            p.env.insert(name.clone(), x(MAX_PROFILE_TEXT + 1));
        })]);
        let got = profile_problems(&s);
        assert_eq!(got.len(), 1, "{got:?}");
        let message = &got[0].message;
        assert!(
            message.contains(&format!("env \"{}…\"", x(64))),
            "{message}"
        );
        assert!(!message.contains(&x(65)), "{message}");
    }

    #[test]
    fn an_env_problem_names_its_variable() {
        let name = x(100);
        let s = with(vec![prof("A", |p| {
            p.env.insert(name.clone(), x(MAX_PROFILE_TEXT + 1));
        })]);
        let got = profile_problems(&s);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].env_name.as_deref(), Some(name.as_str()));
        let dup = with(vec![prof("A", |_| {}), prof("A", |_| {})]);
        let got = profile_problems(&dup);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got.iter().all(|p| p.env_name.is_none()), "{got:?}");
    }

    #[test]
    fn profile_problems_agree_with_the_loader() {
        let long = x(65);
        let one = |name: &str, f: &dyn Fn(&mut Profile)| with(vec![prof(name, |p| f(p))]);
        let mut rows: Vec<(String, Settings)> = vec![
            (
                "[[profiles]]\nname = \"A\"\n[[profiles]]\nname = \"A\"\n".into(),
                with(vec![prof("A", |_| {}), prof("A", |_| {})]),
            ),
            ("[[profiles]]\nname = \"\"\n".into(), one("", &|_| {})),
            (format!("[[profiles]]\nname = \"{long}\"\n"), one(&long, &|_| {})),
            (a("command = []\n"), one("A", &|p| p.command = Some(vec![]))),
            (
                a("env = { \"A=B\" = \"1\" }\n"),
                one("A", &|p| {
                    p.env.insert("A=B".into(), "1".into());
                }),
            ),
            (
                a("env = { \"\" = \"1\" }\n"),
                one("A", &|p| {
                    p.env.insert(String::new(), "1".into());
                }),
            ),
            (a("icon = \"abcde\"\n"), one("A", &|p| p.icon = Some("abcde".into()))),
            (a("shortcut = \"ctrl+l\"\n"), one("A", &|p| p.shortcut = Some("ctrl+l".into()))),
            (
                a("shortcut = \"ctrl+shift+t\"\n"),
                one("A", &|p| p.shortcut = Some("ctrl+shift+t".into())),
            ),
            (
                "[[profiles]]\nname = \"A\"\nshortcut = \"ctrl+shift+k\"\n[[profiles]]\nname = \"B\"\nshortcut = \"ctrl+shift+k\"\n".into(),
                with(vec![
                    prof("A", |p| p.shortcut = Some("ctrl+shift+k".into())),
                    prof("B", |p| p.shortcut = Some("ctrl+shift+k".into())),
                ]),
            ),
            (a("agent = \"Bad Id!\"\n"), one("A", &|p| p.agent = Some("Bad Id!".into()))),
            (
                a("agent = \"claude-code\"\nsplit = \"duplicate\"\n"),
                one("A", &|p| {
                    p.agent = Some("claude-code".into());
                    p.split = Some(ProfileSplit::Duplicate);
                }),
            ),
            ("profiles = []\n".into(), with(vec![])),
        ];
        rows.extend(cap_rows());
        rows.push((
            "[[profiles]]\nname = \"A\\u0000\"\n".into(),
            one("A\0", &|_| {}),
        ));
        for (text, settings) in &rows {
            let got = profile_problems(settings);
            let first = got
                .first()
                .unwrap_or_else(|| panic!("no problem for {text:.80?}"));
            assert_eq!(first.message, loader_message(text), "{text:.80?}");
        }
        assert_eq!(profile_problems(&Settings::default()), []);
        assert_eq!(profile_problems(&with(default_profiles())), []);
        let at_limits = with(vec![prof("A", |p| {
            p.command = Some(vec![x(MAX_PROFILE_TEXT); MAX_PROFILE_ARGS]);
            for i in 0..MAX_PROFILE_ENV {
                p.env.insert(format!("K{i}"), x(MAX_PROFILE_TEXT));
            }
            p.cwd = ProfileCwd::Fixed(format!("/{}", x(MAX_PROFILE_TEXT - 1)));
        })]);
        assert_eq!(profile_problems(&at_limits), []);
    }

    #[test]
    fn problems_are_placed_at_their_profile() {
        let dup = profile_problems(&with(vec![
            prof("A", |_| {}),
            prof("B", |_| {}),
            prof("A", |_| {}),
        ]));
        assert_eq!(dup.len(), 1, "{dup:?}");
        assert_eq!(dup[0].index, Some(2));

        let clash = profile_problems(&with(vec![prof("A", |p| {
            p.shortcut = Some("ctrl+shift+t".into());
        })]));
        assert_eq!(clash.first().map(|p| p.index), Some(Some(0)), "{clash:?}");

        let mut s = with(vec![
            prof("A", |_| {}),
            prof("B", |p| p.shortcut = Some("alt+t".into())),
        ]);
        s.menus.chord_modifiers = vec![crate::ChordModifier::Alt];
        let menu = profile_problems(&s);
        assert_eq!(menu.len(), 1, "{menu:?}");
        assert_eq!(menu[0].index, Some(1));
        assert!(menu[0].message.contains("menu"), "{}", menu[0].message);

        let empty = profile_problems(&with(vec![]));
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].index, None);
        assert!(empty[0].message.contains("at least one"));
    }

    #[test]
    fn parse_profile_cwd_is_the_loader_s_rule() {
        assert_eq!(parse_profile_cwd("current"), Ok(ProfileCwd::Current));
        for ok in ["~", "~/notes", "/srv"] {
            assert_eq!(
                parse_profile_cwd(ok),
                Ok(ProfileCwd::Fixed(ok.into())),
                "{ok}"
            );
        }
        for (bad, file_text) in [
            ("relative/dir", "relative/dir"),
            ("", ""),
            ("~user", "~user"),
            ("a\"b\nc", "a\\\"b\\nc"),
        ] {
            let Err(crate::ProfileCwdError { text }) = parse_profile_cwd(bad) else {
                panic!("{bad:?} parsed");
            };
            assert_eq!(text, bad);
            let shown = parse_profile_cwd(bad).unwrap_err().to_string();
            assert_eq!(
                shown,
                format!(
                    "invalid cwd {bad:?}: expected \"current\", \"~\", \"~/…\" or an absolute path"
                )
            );
            let loader = loader_message_raw(&format!(
                "[[profiles]]\nname = \"A\"\ncwd = \"{file_text}\"\n"
            ));
            assert!(loader.contains(&shown), "{bad:?}: {loader}");
        }
    }

    fn loader_message_raw(text: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        std::fs::write(&p, text).unwrap();
        crate::io::load_strict(&p).expect_err(text).to_string()
    }
}
