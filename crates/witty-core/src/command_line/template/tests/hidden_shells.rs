//! Shells hidden from a plain reading of the words: by `env -S`'s own quoting, by a `${…}`, or by an option with `+`.

use super::*;

/// Checks that each template is refused as a shell running a command string, naming the word beside it.
fn assert_shells(cases: &[(&str, &str)]) {
    for (template, word) in cases {
        assert_eq!(
            problem(template),
            Some(TemplateProblem::RunsShell {
                word: (*word).into()
            }),
            "{template:?}"
        );
    }
}

fn assert_loads(templates: &[&str]) {
    for ok in templates {
        assert_eq!(check_editor_template(ok), Ok(()), "{ok:?}");
    }
}

#[test]
fn a_shell_hidden_by_env_s_quoting_is_found() {
    assert_shells(&[
        // `\c` ends the string of `env -S`.
        (r"env -S 'sh\c' -c {file}", "sh"),
        (r"env -S 'sh\c more' -c {file}", "sh"),
        // Quotes left in the string, around a word or inside it.
        (r#"env -S "'sh'" -c {file}"#, "sh"),
        (r#"env -S "s''h" -c {file}"#, "sh"),
        (r#"env -S 's"h"' -c {file}"#, "sh"),
        (r"env -S 's\h' -c {file}", "sh"),
        (r#"env --split-string="'sh'" -c {file}"#, "sh"),
        (r#"env -S"'sh'" -c {file}"#, "sh"),
        // A lone quote elsewhere in the string hides nothing.
        (r#"env -S "'sh'\\c '" -c {file}"#, "sh"),
        // `\c` is also a plain escaped `c`: both readings count.
        (r"x 'sh -\c' {file}", "sh"),
        (r"x 't\csh -c' {file}", "tcsh"),
        // `env -S` lets `\'` stand inside single quotes; a word that then has a lone quote is read without its quotes.
        (r#"env -S "'/it\'s/ba'sh" -c {file}"#, "/its/bash"),
    ]);
}

#[test]
fn an_option_in_the_value_of_another_is_read_too() {
    assert_shells(&[
        ("env --split-string=-Ssh -c {file}", "sh"),
        ("env -S-Ssh -c {file}", "sh"),
        ("env -S--split-string=sh -c {file}", "sh"),
    ]);
    assert_loads(&["x --args=--file=a --column {col} {file}"]);
}

#[test]
fn a_later_expansion_can_supply_a_shell_option() {
    // A literal option still gets the original diagnostic, even with a later variable.
    assert_shells(&[("bash -c ${O} {file}", "bash")]);
    for (template, shell) in [
        ("env -S 'bash ${O}' {file}", "bash"),
        ("env -S 'bash -${O}' {file}", "bash"),
        ("env -S 'bash ${O:-c}' {file}", "bash"),
        ("env -S '${EDITOR} ${ARGS}' {file}", "${EDITOR}"),
        ("sudo /usr/bin/env -S 'sh $O' {file}", "sh"),
        ("uu-env --split-string='zsh +$O' {file}", "zsh"),
        (r"env -S'bash\_${O}' {file}", "bash"),
        ("wrapper bash args=${O} {file}", "bash"),
        (
            "env -S '${X:/my dir/bash} ${O}' {file}",
            "${X:/my dir/bash}",
        ),
        ("sh ${O}", "sh"),
        ("sh ${O} 'open {file}'", "sh"),
    ] {
        assert_eq!(
            problem(template),
            Some(TemplateProblem::ShellVariable { word: shell.into() }),
            "{template:?}"
        );
    }
}

#[test]
fn one_variable_is_not_both_the_program_and_its_option() {
    assert_loads(&[
        "nvim +{line} {file}",
        "./my-open {file}",
        "sh open.sh {file}",
        "env -S 'bash open.sh' {file}",
        "bash $O {file}",
        "env -S '${EDITOR} --wait' {file}",
        "env -S 'nvim ${ARGS}' {file}",
        "env --split-string='nvim $ARGS' {file}",
        "env -S '${HOME}/bin/nvim ${ARGS}' {file}",
        "env -S 'X=${VALUE} bash open.sh' {file}",
        "env -S '${X:/my dir}/bin/nvim ${ARGS}' {file}",
    ]);
}

#[test]
fn an_option_may_start_with_a_plus() {
    assert_shells(&[
        ("bash +c {file}", "bash"),
        ("env bash +c {file}", "bash"),
        ("zsh +lc {file}", "zsh"),
        ("sh +xC {file}", "sh"),
        ("env -S 'bash +c' {file}", "bash"),
        (r#"env -S 'bash +"c"' {file}"#, "bash"),
        // zsh has options that are digits, and a line number is digits.
        ("zsh +1c {file}", "zsh"),
        ("zsh +{line}c {file}", "zsh"),
        // zsh trims an option.
        ("zsh '+c ' {file}", "zsh"),
    ]);
    assert_loads(&[
        "sh open.sh +{line}:{col} {file}",
        "sh open.sh +{col} {file}",
        "vim '+call cursor({line},{col})' {file}",
        // No shell takes an option that holds a space. `nu` is a shell and a vim setting.
        "vim '+set nu' '+call cursor({line},{col})' {file}",
        "nvim -c 'set nu' '+call cursor({line},{col})' {file}",
        // A `c` past the leading letters and digits makes no option.
        "sh open.sh +/c {file}",
        "sh open.sh +x:c {file}",
    ]);
}

#[test]
fn a_default_value_with_a_space_still_names_the_program() {
    assert_shells(&[
        (
            "env -S '${X:/my dir/bash} --rcfile /etc/rc -c' {file}",
            "${X:/my dir/bash} --rcfile /etc/rc -c",
        ),
        (
            "env -S '${X:/my {dir/bash} --rcfile /etc/rc -c' {file}",
            "${X:/my {dir/bash} --rcfile /etc/rc -c",
        ),
        (
            r"env -S '${X:/my dir/bash}\_--rcfile=/etc/rc\_-c' {file}",
            r"${X:/my dir/bash}\_--rcfile=/etc/rc\_-c",
        ),
        (
            "env -S '${X:/my dir/ba}sh --rcfile /etc/rc -c' {file}",
            "${X:/my dir/ba}sh --rcfile /etc/rc -c",
        ),
    ]);
    assert_loads(&[
        "env -S '${HOME}/bin/nvim -c \"set nu\"' {file}",
        "env -S '${X:/my dir}/bin/nvim -c \"set nu\"' {file}",
        // Braces that are no expansion.
        "nvim -c 'lua require(\"x\").setup({ a = 1 })' -c 'set ro' {file}",
        "nvim -c 'let g:x = {\"a\": \"b/c\"}' -c 'set ro' {file}",
    ]);
}

#[test]
fn quotes_and_backslashes_in_a_word_are_no_shell() {
    assert_loads(&[
        "nvim \"+set path=it's\" {file}",
        "nvim -c \"set path=it's\" -c 'set ro' {file}",
        r#"nvim -c 'let g:x = "a b"' -c 'set ro' {file}"#,
        r"nvim -c '%s/\\/x/' -c 'set ro' {file}",
        r"'C:\my ed\ed.exe' --column {col} {file}",
        "nvim -c 'cd $HOME' -c e {file}",
    ]);
}

#[test]
fn a_hostile_word_is_answered_quickly() {
    let many = |piece: &str| piece.repeat(10_000);
    // Quotes go at the first split. Backslashes halve with each split: 10 000 come to an odd number, which is a lone
    // one and ends it, and 16 384 are still there past the depth limit. The `-c` behind each word has every word
    // checked for a shell.
    for (word, expected) in [
        (format!("\"{}\"", many("'")), None),
        (format!("\"{}'\"", many("'")), None),
        (format!("'{}'", many("\"")), None),
        (format!("'{}'", many(r"\")), None),
        (
            format!("'{}'", r"\".repeat(16_384)),
            Some(TemplateProblem::TooNested),
        ),
        (format!("'{}'", many(r"\c")), None),
        (format!("'{}/'", many("${}/")), None),
        (format!("'/{}'", many("}")), None),
        (
            format!("'{}'", many("-S")),
            Some(TemplateProblem::TooNested),
        ),
    ] {
        let template = format!("x {word} -c {{file}}");
        assert_eq!(problem(&template), expected, "{}", &template[..20]);
    }
}
