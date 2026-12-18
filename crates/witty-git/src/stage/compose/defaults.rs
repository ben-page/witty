//! Read composer defaults on demand. Never open a configured template without a matching,
//! explicit request for its displayed location.

use crate::{parse, runner::Run, write::Task};
use std::{fs, io::Read as _, path::Path};
use witty_core::git::{
    MAX_PATH, label_control,
    stage::{Details, MAX_MESSAGE, MAX_RECENT, valid_text},
    write::Problem,
};

pub(super) fn protected(task: &Task<'_>) -> Result<bool, Problem> {
    let Some(raw) = task.basis.board.stage.branch.as_deref() else {
        return Err(Problem::stale());
    };
    if raw.is_empty() {
        return Ok(false);
    }
    let name = raw
        .strip_prefix(b"refs/heads/")
        .and_then(|s| s.strip_suffix(b"\n"))
        .and_then(|s| std::str::from_utf8(s).ok())
        .ok_or_else(Problem::invalid)?;
    Ok(task.read.protected(name)?)
}

/// Keep malformed or inferred system identities out of a commit. The user can supply
/// a per-commit identity if Git has no configured person.
pub(super) fn person(run: &Run<'_>, variable: &str) -> String {
    run.run(&["-c", "user.useConfigOnly=true", "var", variable], 1200)
        .ok()
        .filter(|o| !o.cut)
        .and_then(|o| String::from_utf8(o.bytes).ok())
        .and_then(|s| s.rsplitn(3, ' ').nth(2).map(str::to_owned))
        .filter(|s| s.len() <= 1024 && !s.chars().any(label_control))
        .unwrap_or_default()
}

fn template(run: &Run<'_>) -> Result<Option<String>, Problem> {
    let config = run.paths(
        &["config", "--null", "--path", "--get", "commit.template"],
        &[],
        MAX_PATH + 1,
        true,
    )?;
    if config.cut {
        return Ok(None);
    }
    Ok(config
        .bytes
        .strip_suffix(&[0])
        .and_then(|b| std::str::from_utf8(b).ok())
        .filter(|s| !s.is_empty() && !s.chars().any(label_control))
        .map(str::to_owned))
}

fn load(task: &Task<'_>, path: &str) -> Result<String, Problem> {
    let error = || {
        Problem::new("The configured commit template must be a readable UTF-8 file up to 64 KiB.")
    };
    let file = Path::new(&task.id.root.path).join(path);
    let meta = file.symlink_metadata().map_err(|_| error())?;
    if !meta.is_file() || meta.len() > MAX_MESSAGE as u64 {
        return Err(error());
    }
    let mut body = String::new();
    fs::File::open(file)
        .map_err(|_| error())?
        .take(MAX_MESSAGE as u64 + 1)
        .read_to_string(&mut body)
        .map_err(|_| error())?;
    let body = body.replace("\r\n", "\n");
    if !valid_text(&body) {
        return Err(error());
    }
    Ok(body)
}

pub(super) fn previous_author(run: &Run<'_>) -> Option<String> {
    let out = run
        .run(
            &[
                "log",
                "-1",
                "--no-show-signature",
                "--format=%an <%ae>",
                "HEAD",
                "--",
            ],
            1025,
        )
        .ok()?;
    if out.cut {
        return None;
    }
    let text = std::str::from_utf8(out.bytes.strip_suffix(b"\n")?).ok()?;
    (!text.chars().any(label_control)).then(|| text.to_owned())
}

fn history(run: &Run<'_>, info: &mut Details) -> Result<(), Problem> {
    info.previous_author = previous_author(run);
    let out = run.run(
        &[
            "log",
            &format!("--max-count={MAX_RECENT}"),
            "-z",
            "--no-show-signature",
            "--encoding=UTF-8",
            "--format=%B",
            "HEAD",
            "--",
        ],
        (MAX_MESSAGE + 1) * MAX_RECENT,
    )?;
    for (i, bytes) in parse::records(&out).take(MAX_RECENT).enumerate() {
        if let Ok(message) = std::str::from_utf8(bytes)
            && valid_text(message)
        {
            let message = message.trim_end_matches('\n').to_owned();
            if i == 0 {
                info.previous_message = Some(message.clone());
            }
            info.recent.push(message);
        }
    }
    Ok(())
}

pub(in crate::stage) fn details(
    task: &Task<'_>,
    expected: Option<&str>,
) -> Result<Details, Problem> {
    let run = &task.read;
    let sign = run.run(
        &[
            "config",
            "--type=bool",
            "--get",
            "--default=false",
            "commit.gpgSign",
        ],
        16,
    )?;
    let mut info = Details {
        author: person(run, "GIT_AUTHOR_IDENT"),
        committer: person(run, "GIT_COMMITTER_IDENT"),
        sign: sign.bytes == b"true\n",
        protected: protected(task)?,
        template: template(run)?,
        ..Details::default()
    };
    if let Some(profile) = crate::local::author(task)? {
        info.author = format!("{} <{}>", profile.name, profile.email);
        info.committer.clone_from(&info.author);
    }
    if let Some(path) = expected {
        if info.template.as_deref() != Some(path) {
            return Err(Problem::stale());
        }
        info.loaded = Some(load(task, path)?);
    }
    if task.basis.board.head.is_some() {
        history(run, &mut info)?;
    }
    Ok(info)
}
