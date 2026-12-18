//! Resolve the saved definition and exact selected inputs before every invocation.
//! A checkout cannot supply an executable. Arguments are never joined into shell input.
use super::{Preview, Problem, Success, Task, files, parse};
use crate::{stage, write};
use std::{
    ffi::OsString,
    fs,
    os::unix::{ffi::OsStrExt as _, fs::PermissionsExt as _},
    path::{Path, PathBuf},
};
use witty_core::git::local::{Scope, Settings, Target, Tool};
use witty_platform::FileStamp;

struct Action {
    tool: Tool,
    program: PathBuf,
    selection: OsString,
    sides: Option<files::Pair>,
    preview: Preview,
}

fn program(task: &Task<'_>, tool: &Tool) -> Result<(PathBuf, FileStamp), Problem> {
    let missing = || {
        Problem::new(
            "Install the program and set its absolute executable path in Repository settings.",
        )
    };
    let file = Path::new(&tool.program)
        .canonicalize()
        .map_err(|_| missing())?;
    if [&task.id.root, &task.id.common, &task.id.git_dir]
        .iter()
        .any(|dir| file.starts_with(&dir.path))
        || task
            .basis
            .board
            .worktrees
            .iter()
            .any(|w| file.starts_with(&w.path))
    {
        return Err(Problem::new(
            "Choose an installed executable outside the repository and its worktrees.",
        ));
    }
    let meta = file.metadata().map_err(|_| missing())?;
    if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
        return Err(missing());
    }
    Ok((file, FileStamp::of(&meta)))
}
fn resolve(task: &Task<'_>, text: &str, index: u32, target: &Target) -> Result<Action, Problem> {
    if task.read.git.settings.get(task)?.as_deref() != Some(text) {
        return Err(Problem::stale());
    }
    let tool = Settings::parse(text)
        .map_err(Problem::new)?
        .tools
        .into_iter()
        .nth(index as usize)
        .ok_or_else(Problem::invalid)?;
    let (program, stamp) = program(task, &tool)?;
    let mut sides = None;
    let selection = match (tool.scope, target) {
        (Scope::Repository, Target::Repository) => OsString::from(task.read.folder),
        (Scope::File, Target::Working { row, .. }) => files::absolute(task, *row)?.into_os_string(),
        (Scope::Commit, Target::Commit(oid)) if parse::oid(oid.as_bytes()) => {
            task.read
                .run(&["cat-file", "-e", &format!("{oid}^{{commit}}")], 64)?;
            OsString::from(oid)
        }
        (Scope::Diff, _) => {
            sides = Some(files::pair(task, target)?);
            match target {
                Target::History { path, .. } => OsString::from(stage::label(path)),
                Target::Working { row, .. } => {
                    OsString::from(stage::label(&files::working(task, *row)?.path))
                }
                _ => return Err(Problem::invalid()),
            }
        }
        _ => return Err(Problem::invalid()),
    };
    let mut proof = format!("{stamp:?}").into_bytes();
    if let (Scope::File, Target::Working { row, .. }) = (tool.scope, target) {
        proof.extend(stage::proof(task, &[&files::working(task, *row)?.path])?);
    }
    if let Some(pair) = &sides {
        for side in pair {
            proof.extend(side.as_ref().map_or(usize::MAX, Vec::len).to_le_bytes());
            if let Some(bytes) = side {
                proof.extend(bytes);
            }
        }
    }
    let mut action = Action {
        tool,
        program,
        selection,
        sides,
        preview: Preview::default(),
    };
    let root = task.read.folder;
    let label = |s: &std::ffi::OsStr| stage::label(s.as_bytes());
    let args = action
        .arguments(root, None)
        .iter()
        .map(|arg| format!("  • {}", label(arg)))
        .collect::<Vec<_>>()
        .join("\n");
    let description = format!(
        "{} · {}\nFolder   {root}\nSelection   {}\nExecutable   {}\n{args}\n\nThis program runs with your permissions and can change files. Each line is one argument.",
        action.tool.name,
        action.tool.scope.name(),
        label(&action.selection),
        label(action.program.as_os_str())
    );
    action.preview = Preview {
        title: "Run external program".into(),
        description,
        confirm: "Run".into(),
        destructive: true,
        proof,
        ..Preview::default()
    };
    Ok(action)
}

impl Action {
    fn arguments(&self, root: &str, dir: Option<&Path>) -> Vec<OsString> {
        self.tool
            .arguments
            .lines()
            .map(|s| match s {
                "{path}" | "{commit}" => self.selection.clone(),
                "{root}" => OsString::from(root),
                "{old}" | "{new}" => dir.map_or_else(
                    || OsString::from(format!("{s} (private copy)")),
                    |p| {
                        p.join(if s == "{old}" { "before" } else { "after" })
                            .into_os_string()
                    },
                ),
                _ => OsString::from(s),
            })
            .collect()
    }
}
pub(super) fn prepare(
    task: &Task<'_>,
    text: &str,
    index: u32,
    target: &Target,
) -> Result<Preview, Problem> {
    Ok(resolve(task, text, index, target)?.preview)
}
pub(super) fn run(
    task: &Task<'_>,
    text: &str,
    index: u32,
    target: &Target,
    plan: &Preview,
) -> Result<Success, Problem> {
    let action = resolve(task, text, index, target)?;
    if &action.preview != plan {
        return Err(Problem::stale());
    }
    let scratch = action.sides.as_ref().map(copies).transpose()?;
    let args = action.arguments(
        task.read.folder,
        scratch.as_ref().map(tempfile::TempDir::path),
    );
    task.control.progress("Waiting for the external program…");
    write::external(&task.read, &action.program, &args)?;
    Ok(Success::new("External program finished"))
}
fn copies(pair: &files::Pair) -> Result<tempfile::TempDir, Problem> {
    let failed =
        || Problem::new("Cannot create private comparison files. Check temporary storage.");
    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .map_err(|_| failed())?;
    for (name, side) in ["before", "after"].into_iter().zip(pair) {
        let path = temp.path().join(name);
        fs::write(&path, side.as_deref().unwrap_or_default()).map_err(|_| failed())?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o400)).map_err(|_| failed())?;
    }
    Ok(temp)
}
