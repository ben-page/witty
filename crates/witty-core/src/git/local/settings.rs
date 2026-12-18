//! Canonical tab-separated records. Fields cannot include tabs, newlines or
//! display controls. Only entire arguments act as placeholders.
use super::{
    super::{label_control, stage::Author, valid_folder},
    MAX_TEXT,
};

/// Inputs available to a saved action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    /// Checkout root.
    #[default]
    Repository,
    /// Absolute selected working path.
    File,
    /// Full commit ID.
    Commit,
    /// Private before and after files.
    Diff,
}
impl Scope {
    /// Stable record tag.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Repository => "repository",
            Self::File => "file",
            Self::Commit => "commit",
            Self::Diff => "diff",
        }
    }
    /// Supported scopes.
    pub const ALL: [Self; 4] = [Self::Repository, Self::File, Self::Commit, Self::Diff];
    /// Required argument tokens.
    #[must_use]
    pub fn required(self) -> &'static [&'static str] {
        match self {
            Self::Repository => &[],
            Self::File => &["{path}"],
            Self::Commit => &["{commit}"],
            Self::Diff => &["{old}", "{new}"],
        }
    }
}
/// An executable chosen by the user.
#[derive(Default, Clone, PartialEq, Eq)]
pub struct Tool {
    /// Display label.
    pub name: String,
    /// Required selection.
    pub scope: Scope,
    /// Absolute executable.
    pub program: String,
    /// One argument per line.
    pub arguments: String,
}
impl Tool {
    fn check(&self) -> Result<(), &'static str> {
        if self.name.trim().is_empty() || self.name.len() > 128 || !valid_folder(&self.program) {
            return Err("Give each action a short name and an absolute executable path.");
        }
        let args: Vec<_> = self.arguments.split_terminator('\n').collect();
        let required = self.scope.required();
        if args.len() > 64
            || args.iter().any(|a| {
                a.is_empty()
                    || a.len() > 4096
                    || (a.contains(['{', '}']) && *a != "{root}" && !required.contains(a))
            })
            || !required.iter().all(|arg| args.contains(arg))
        {
            return Err(
                "Use up to 64 nonempty argument lines. Put each required placeholder on its own line and use only the placeholders for this scope.",
            );
        }
        Ok(())
    }
}
/// Preferences shared by a repository's worktrees.
#[derive(Default, Clone, PartialEq, Eq)]
pub struct Settings {
    /// HTTPS link pattern with one numeric identifier slot.
    pub issues: String,
    /// Author and committer choices.
    pub profiles: Vec<Author>,
    /// Index to use for new commits without a manual override.
    pub active: Option<usize>,
    /// Explicit actions, including external comparisons.
    pub tools: Vec<Tool>,
}
fn valid_link(link: &str) -> bool {
    let Some((host, path)) = link
        .strip_prefix("https://")
        .and_then(|s| s.split_once('/'))
    else {
        return false;
    };
    !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b))
        && path.matches("{id}").count() == 1
        && path.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
}
impl Settings {
    /// Resolve a ticket number without interpreting URL input.
    #[must_use]
    pub fn issue(&self, id: &str) -> Option<String> {
        (!id.is_empty()
            && id.len() <= 20
            && id.bytes().all(|b| b.is_ascii_digit())
            && valid_link(&self.issues))
        .then(|| self.issues.replace("{id}", id))
    }
    /// Read an exact canonical document.
    /// # Errors
    /// Reject ambiguous records, invalid fields and oversize documents.
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        const BAD: &str = "Invalid repository settings.";
        let mut s = Self::default();
        if text.len() > MAX_TEXT {
            return Err(BAD);
        }
        for line in text.lines() {
            let fields: Vec<_> = line.split('\t').collect();
            match fields.as_slice() {
                ["issues", url] => s.issues = (*url).into(),
                [kind @ ("profile" | "default"), name, email] => {
                    if *kind == "default" {
                        s.active = Some(s.profiles.len());
                    }
                    s.profiles.push(Author {
                        name: (*name).into(),
                        email: (*email).into(),
                    });
                }
                [kind, name, program, args @ ..] => {
                    let scope = Scope::ALL
                        .into_iter()
                        .find(|v| v.name() == *kind)
                        .ok_or(BAD)?;
                    s.tools.push(Tool {
                        scope,
                        name: (*name).into(),
                        program: (*program).into(),
                        arguments: args.join("\n"),
                    });
                }
                _ => return Err(BAD),
            }
        }
        if s.encode()? != text {
            return Err(BAD);
        }
        Ok(s)
    }
    /// Validate the form and encode it.
    /// # Errors
    /// Returns a correction for the first invalid field.
    pub fn encode(&self) -> Result<String, &'static str> {
        if self.profiles.len() > 32
            || self.tools.len() > 32
            || self.active.is_some_and(|i| i >= self.profiles.len())
        {
            return Err("Choose up to 32 profiles and 32 actions.");
        }
        let mut lines = vec![];
        if !self.issues.is_empty() {
            if !valid_link(&self.issues) {
                return Err("Use an HTTPS issue address with {id} in its path.");
            }
            lines.push(format!("issues\t{}", self.issues));
        }
        for (i, profile) in self.profiles.iter().enumerate() {
            if !profile.valid() {
                return Err("Enter a name and a valid email address for every profile.");
            }
            let tag = if Some(i) == self.active {
                "default"
            } else {
                "profile"
            };
            lines.push(format!("{tag}\t{}\t{}", profile.name, profile.email));
        }
        for t in &self.tools {
            t.check()?;
            let mut fields = vec![t.scope.name(), &t.name, &t.program];
            fields.extend(t.arguments.split_terminator('\n'));
            if fields.iter().any(|s| s.chars().any(label_control)) {
                return Err("Remove control characters from the action.");
            }
            lines.push(fields.join("\t"));
        }
        let text = lines.join("\n");
        if text.len() > MAX_TEXT {
            return Err("Keep settings below 128 KiB.");
        }
        Ok(text)
    }
}
