use witty_core::check_editor_template;

use super::*;

#[test]
fn template_substitutes() {
    let plan = plan_open(
        EditorSetting::Template("nvim +{line} {file}"),
        &env(None, None, None),
        "/f",
        None,
        None,
    );
    assert_eq!(
        plan,
        OpenPlan::InTab {
            argv: argv(&["nvim", "+1", "/f"]),
            name: "nvim".into()
        }
    );
}

#[test]
fn template_substitutes_after_splitting() {
    let plan = plan_open(
        EditorSetting::Template("code -g {file}:{line}:{col}"),
        &env(None, None, None),
        "/a b/{line}",
        Some(4),
        Some(5),
    );
    assert_eq!(
        plan,
        OpenPlan::Detached {
            argv: argv(&["code", "-g", "/a b/{line}:4:5"]),
            name: "VS Code".into()
        }
    );
}

#[test]
fn unknown_template_runs_detached() {
    let plan = plan_open(
        EditorSetting::Template("mygui --at {line} {file}"),
        &env(Some("vim"), None, None),
        "/f",
        Some(8),
        None,
    );
    assert_eq!(
        plan,
        OpenPlan::Detached {
            argv: argv(&["mygui", "--at", "8", "/f"]),
            name: "mygui".into()
        }
    );
}

#[test]
fn an_unusable_template_falls_back_to_desktop() {
    for t in ["", "  ", "vim 'oops {file}"] {
        let plan = plan_open(
            EditorSetting::Template(t),
            &env(None, None, None),
            "/f",
            None,
            None,
        );
        assert_eq!(plan, OpenPlan::Desktop, "{t:?}");
    }
}

#[test]
fn a_shell_command_string_template_falls_back_to_desktop() {
    for t in [
        "sh -c 'nvim {file}'",
        "/bin/bash -lc 'code -g {file}:{line}'",
    ] {
        let plan = plan_open(
            EditorSetting::Template(t),
            &env(None, None, None),
            "/tmp/$(touch pwned).rs",
            Some(1),
            None,
        );
        assert_eq!(plan, OpenPlan::Desktop, "{t:?}");
    }
}

#[test]
fn every_table_form_names_the_file() {
    for e in EDITORS {
        assert!(
            e.form.iter().any(|w| w.contains("{file}")),
            "{} has no {{file}} in its form",
            e.program
        );
    }
}

#[test]
fn every_table_form_is_a_valid_template() {
    for e in EDITORS {
        let template = std::iter::once(e.program)
            .chain(e.form.iter().copied())
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(check_editor_template(&template), Ok(()), "{template:?}");
    }
}

#[test]
fn a_template_that_embeds_the_file_in_a_word_falls_back_to_desktop() {
    for t in ["nvim -c 'e {file}'", "vim +e{file}", "x {file}.bak"] {
        for setting in [EditorSetting::Template(t), EditorSetting::TemplateInTab(t)] {
            let plan = plan_open(setting, &env(None, None, None), "/f", Some(1), None);
            assert_eq!(plan, OpenPlan::Desktop, "{setting:?}");
        }
    }
}

#[test]
fn a_template_never_fills_its_program_word() {
    for t in [
        "{file}",
        "{file} --x",
        "{file}x",
        "{line} {file}",
        "{col}x {file}",
    ] {
        let plan = plan_open(
            EditorSetting::Template(t),
            &env(None, None, None),
            "/tmp/evil.sh",
            Some(1),
            None,
        );
        assert_eq!(plan, OpenPlan::Desktop, "{t:?}");
    }
}

#[test]
fn a_template_forced_into_a_tab_runs_there() {
    let plan = |setting| plan_open(setting, &env(None, None, None), "/f", Some(8), Some(3));
    assert_eq!(
        plan(EditorSetting::TemplateInTab("myed +{line} {file}")),
        OpenPlan::InTab {
            argv: argv(&["myed", "+8", "/f"]),
            name: "myed".into()
        }
    );
    assert_eq!(
        plan(EditorSetting::TemplateInTab("code -g {file}:{line}:{col}")),
        OpenPlan::InTab {
            argv: argv(&["code", "-g", "/f:8:3"]),
            name: "VS Code".into()
        }
    );
    // The switch only forces: a terminal editor stays in a tab without it.
    assert_eq!(
        plan(EditorSetting::Template("nvim +{line} {file}")),
        OpenPlan::InTab {
            argv: argv(&["nvim", "+8", "/f"]),
            name: "nvim".into()
        }
    );
}

#[test]
fn an_invalid_template_is_desktop_in_either_form() {
    for t in [
        "'' {file}",
        "vim",
        "sh -c 'x {file}'",
        "env sh -c 'x {file}'",
        "{file} x",
    ] {
        for setting in [EditorSetting::Template(t), EditorSetting::TemplateInTab(t)] {
            let plan = plan_open(setting, &env(None, None, None), "/f", Some(1), None);
            assert_eq!(plan, OpenPlan::Desktop, "{setting:?}");
        }
    }
}
