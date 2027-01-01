//! Choosing the program that opens a file at a line, and the arguments that say where.
//!
//! Pure: no environment, no filesystem. The caller reads `$VISUAL` and `$EDITOR` and the desktop's default text
//! app and passes them in [`EditorEnv`]. Nothing here builds a shell command line: an editor is an argv, and a
//! file path is always one element of it.

use std::path::Path;

use witty_core::{editor_template_is_valid, split_command_line};

/// The `[links] editor` setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorSetting<'a> {
    /// `$VISUAL`, then `$EDITOR`, then the desktop's text app, then the desktop opener.
    Auto,
    /// A command line with `{file}`, `{line}` and `{col}` placeholders.
    Template(&'a str),
    /// As [`Template`](Self::Template), but a usable template always runs in a new terminal tab, a GUI editor's
    /// included.
    TemplateInTab(&'a str),
}

/// What the client's environment says about editors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EditorEnv<'a> {
    /// `$VISUAL`.
    pub visual: Option<&'a str>,
    /// `$EDITOR`.
    pub editor: Option<&'a str>,
    /// The desktop id (`org.kde.kate.desktop`) of the default `text/plain` app.
    pub desktop_text_app: Option<&'a str>,
}

/// How to open a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenPlan {
    /// Run `argv` in a new terminal tab; `name` is what the pill calls it.
    InTab {
        /// Program and arguments.
        argv: Vec<String>,
        /// The editor's display name.
        name: String,
    },
    /// Spawn `argv` detached, as a GUI program; `name` is what the pill calls it.
    Detached {
        /// Program and arguments.
        argv: Vec<String>,
        /// The editor's display name.
        name: String,
    },
    /// Hand the file to the desktop opener.
    Desktop,
}

/// One known editor.
struct Editor {
    /// The program's file name.
    program: &'static str,
    /// Further file names that mean the same editor.
    aliases: &'static [&'static str],
    /// Desktop ids that mean this editor.
    desktop_ids: &'static [&'static str],
    /// What the pill calls it.
    display: &'static str,
    /// Whether it runs in a terminal (else it is a GUI program).
    terminal: bool,
    /// Arguments that open the file at a line, with `{file}`, `{line}` and `{col}`.
    form: &'static [&'static str],
}

// Each form is checked against what its "Source" line names: the editor's own help, or its documentation or source.
// A file comes as an absolute path, so a name that starts with `+` or `-` is never taken for a line or an option.
const EDITORS: &[Editor] = &[
    // Source: `man vim`: "+[num]  For the first file the cursor will be positioned on line num".
    Editor {
        program: "vim",
        aliases: &["vi", "view"],
        desktop_ids: &["vim.desktop"],
        display: "vim",
        terminal: true,
        form: &["+{line}", "{file}"],
    },
    // The graphical vim: the same `+{line}` (man vim), but a GUI program.
    Editor {
        program: "gvim",
        aliases: &[],
        desktop_ids: &["gvim.desktop"],
        display: "gvim",
        terminal: false,
        form: &["+{line}", "{file}"],
    },
    // Source: `src/nvim/main.c` of 0.9.5 and 0.11.0: vim's `+{line}`.
    Editor {
        program: "nvim",
        aliases: &[],
        desktop_ids: &["nvim.desktop"],
        display: "nvim",
        terminal: true,
        form: &["+{line}", "{file}"],
    },
    // Source: `helix-term/src/args.rs` of 23.10 and 25.07: `file:row:col`, unless a file has that whole name.
    Editor {
        program: "hx",
        aliases: &["helix"],
        desktop_ids: &["Helix.desktop", "helix.desktop"],
        display: "helix",
        terminal: true,
        form: &["{file}:{line}:{col}"],
    },
    // Source: `nano --help`: "Usage: nano [OPTIONS] [[+LINE[,COLUMN]] FILE]...".
    Editor {
        program: "nano",
        aliases: &[],
        desktop_ids: &["nano.desktop"],
        display: "nano",
        terminal: true,
        form: &["+{line}", "{file}"],
    },
    // Source: `micro -help`: "FILE +LINE[:COL]". The spec's `+{line} {file}` is wrong: the `+LINE` follows the
    // file. (`{file}:{line}` works only with the `parsecursor` option on.)
    Editor {
        program: "micro",
        aliases: &[],
        desktop_ids: &["micro.desktop"],
        display: "micro",
        terminal: true,
        form: &["{file}", "+{line}:{col}"],
    },
    // Source: the manual of Emacs 28, "Action Arguments": "+LINENUM:COLUMNNUM FILE". Graphical by default.
    Editor {
        program: "emacs",
        aliases: &[],
        desktop_ids: &["emacs.desktop"],
        display: "Emacs",
        terminal: false,
        form: &["+{line}:{col}", "{file}"],
    },
    // Source: `src/main.cc` of 2021.11.08, 2024.05.18 and 2025.06.03: `+<line>[:<col>]`, before or after the file.
    Editor {
        program: "kak",
        aliases: &[],
        desktop_ids: &["kakoune.desktop"],
        display: "kakoune",
        terminal: true,
        form: &["+{line}", "{file}"],
    },
    // Source: `kate --help`: "-l, --line <line>  Navigate to this line." and "-c, --column <column>".
    Editor {
        program: "kate",
        aliases: &[],
        desktop_ids: &["org.kde.kate.desktop", "kate.desktop"],
        display: "Kate",
        terminal: false,
        form: &["--line", "{line}", "--column", "{col}", "{file}"],
    },
    // Source: `code --help`: "-g --goto <file:line[:character]>".
    Editor {
        program: "code",
        aliases: &["code-oss"],
        desktop_ids: &[
            "code.desktop",
            "visual-studio-code.desktop",
            "code-oss.desktop",
        ],
        display: "VS Code",
        terminal: false,
        form: &["-g", "{file}:{line}:{col}"],
    },
    // Source: VS Code's `argv.ts`, which VSCodium is built from: "-g --goto <file:line[:character]>".
    Editor {
        program: "codium",
        aliases: &["vscodium"],
        desktop_ids: &["codium.desktop", "vscodium.desktop"],
        display: "VSCodium",
        terminal: false,
        form: &["-g", "{file}:{line}:{col}"],
    },
    // Source: `crates/cli/src/main.rs`: "Use `path:line:column` syntax to open a file at the given line and column".
    Editor {
        program: "zed",
        aliases: &["zeditor"],
        desktop_ids: &["dev.zed.Zed.desktop", "zed.desktop"],
        display: "Zed",
        terminal: false,
        form: &["{file}:{line}"],
    },
    // Source: sublimetext.com/docs/command_line.html: "Filenames may be given a :line or :line:column suffix".
    Editor {
        program: "subl",
        aliases: &["sublime_text"],
        desktop_ids: &["sublime_text.desktop", "sublime-text.desktop"],
        display: "Sublime Text",
        terminal: false,
        form: &["{file}:{line}"],
    },
    // Source: `gedit/gedit-app.c` of 41, 42 and 48: `+LINE[:COLUMN]`, before or after the file.
    Editor {
        program: "gedit",
        aliases: &[],
        desktop_ids: &["org.gnome.gedit.desktop", "gedit.desktop"],
        display: "gedit",
        terminal: false,
        form: &["+{line}", "{file}"],
    },
    // Source: `src/editor-application.c` of 42 to 51. From 44 on, `+LINE[:COLUMN]` is read only right after the file;
    // anywhere else it is a file to open. The column is always given: without one, those versions go to an arbitrary
    // one. 42 and 43 open no file at a line, and take any `+LINE` for a file.
    Editor {
        program: "gnome-text-editor",
        aliases: &[],
        desktop_ids: &["org.gnome.TextEditor.desktop"],
        display: "Text Editor",
        terminal: false,
        form: &["{file}", "+{line}:{col}"],
    },
];

fn by_program(program: &str) -> Option<&'static Editor> {
    let name = Path::new(program).file_name()?.to_str()?;
    EDITORS
        .iter()
        .find(|e| e.program == name || e.aliases.contains(&name))
}

/// Whether the editor runs in a terminal tab given the arguments it was started with: a terminal editor always
/// does, and Emacs does when asked for its text-mode UI (`-nw`, `-t`, `--no-window-system`, `--tty`).
fn runs_in_tab(e: &Editor, args: &[String]) -> bool {
    e.terminal
        || (e.program == "emacs"
            && args
                .iter()
                .any(|a| matches!(a.as_str(), "-nw" | "-t" | "--no-window-system" | "--tty")))
}

fn by_desktop_id(id: &str) -> Option<&'static Editor> {
    EDITORS.iter().find(|e| e.desktop_ids.contains(&id))
}

/// Decides how to open `file`, an absolute path, at `line` and `col`.
///
/// A `Template` replaces `{file}`, `{line}` and `{col}` in each word of the command line, after splitting it, so a
/// path with spaces stays one argument; a missing line or column is 1. A template the config refuses plans
/// [`OpenPlan::Desktop`] ([`editor_template_is_valid`]): one whose program word holds a placeholder, one that is a
/// shell running a command string (`sh -c …`), one with an empty program word, one with no `{file}`, and one that
/// holds `{file}` inside a larger word (`nvim -c 'e {file}'`, `vim +e{file}`): `{file}` must be an argument of its
/// own, bare or as `{file}:{line}:{col}`, `--option={file}` or `file://{file}`.
///
/// A `Template`'s program runs in a tab if the table knows it as a terminal editor, else detached. A `TemplateInTab`
/// always runs in a tab, and never moves a terminal editor out of one. `Auto` tries `$VISUAL`, then `$EDITOR` (an
/// unknown one runs in a tab, with the file only), then the desktop's text app if the table knows it, else
/// [`OpenPlan::Desktop`].
#[must_use]
pub fn plan_open(
    setting: EditorSetting<'_>,
    env: &EditorEnv<'_>,
    file: &str,
    line: Option<u32>,
    col: Option<u32>,
) -> OpenPlan {
    match setting {
        EditorSetting::Template(t) => from_template(t, false, file, line, col),
        EditorSetting::TemplateInTab(t) => from_template(t, true, file, line, col),
        EditorSetting::Auto => [env.visual, env.editor]
            .into_iter()
            .flatten()
            .find_map(|v| from_env_var(v, file, line, col))
            .or_else(|| {
                let editor = by_desktop_id(env.desktop_text_app?)?;
                Some(known(
                    editor,
                    vec![editor.program.to_owned()],
                    file,
                    line,
                    col,
                ))
            })
            .unwrap_or(OpenPlan::Desktop),
    }
}

fn from_template(
    template: &str,
    in_tab: bool,
    file: &str,
    line: Option<u32>,
    col: Option<u32>,
) -> OpenPlan {
    // The one rule the config loads by: a template it refuses is never planned.
    if !editor_template_is_valid(template) {
        return OpenPlan::Desktop;
    }
    // A valid template has split already, so this second split can't fail.
    let Some(words) = split_command_line(template) else {
        return OpenPlan::Desktop;
    };
    let argv: Vec<String> = words.iter().map(|w| fill(w, file, line, col)).collect();
    match by_program(&words[0]) {
        Some(e) if in_tab || runs_in_tab(e, &words[1..]) => OpenPlan::InTab {
            argv,
            name: e.display.to_owned(),
        },
        Some(e) => OpenPlan::Detached {
            argv,
            name: e.display.to_owned(),
        },
        None if in_tab => OpenPlan::InTab {
            name: program_name(&argv[0]),
            argv,
        },
        None => OpenPlan::Detached {
            name: program_name(&argv[0]),
            argv,
        },
    }
}

/// `$VISUAL` or `$EDITOR`: `None` if it is blank or does not split.
fn from_env_var(var: &str, file: &str, line: Option<u32>, col: Option<u32>) -> Option<OpenPlan> {
    let words = split_command_line(var).filter(|w| !w.is_empty())?;
    if let Some(e) = by_program(&words[0]) {
        return Some(known(e, words, file, line, col));
    }
    let name = program_name(&words[0]);
    let mut argv = words;
    argv.push(file.to_owned());
    Some(OpenPlan::InTab { argv, name })
}

/// A table editor: `argv` (program and the user's own arguments) plus the form that opens `file` at `line`.
fn known(
    e: &Editor,
    mut argv: Vec<String>,
    file: &str,
    line: Option<u32>,
    col: Option<u32>,
) -> OpenPlan {
    let in_tab = runs_in_tab(e, &argv[1..]);
    if line.is_some() {
        argv.extend(e.form.iter().map(|w| fill(w, file, line, col)));
    } else {
        argv.push(file.to_owned());
    }
    let name = e.display.to_owned();
    if in_tab {
        OpenPlan::InTab { argv, name }
    } else {
        OpenPlan::Detached { argv, name }
    }
}

fn program_name(program: &str) -> String {
    Path::new(program)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(program)
        .to_owned()
}

/// Replaces `{file}`, `{line}` and `{col}` in one word in a single pass, so a placeholder inside the file name is
/// left alone.
fn fill(word: &str, file: &str, line: Option<u32>, col: Option<u32>) -> String {
    let mut out = String::with_capacity(word.len() + file.len());
    let mut rest = word;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some(r) = rest.strip_prefix("{file}") {
            out.push_str(file);
            rest = r;
        } else if let Some(r) = rest.strip_prefix("{line}") {
            out.push_str(&line.unwrap_or(1).to_string());
            rest = r;
        } else if let Some(r) = rest.strip_prefix("{col}") {
            out.push_str(&col.unwrap_or(1).to_string());
            rest = r;
        } else {
            out.push('{');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests;
