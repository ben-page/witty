use super::*;

mod hidden_shells;

/// `sh -c 'x {file}'` wrapped in `env -S '…'` `levels` times, each level quoted for the one outside it.
fn nested_env(levels: usize) -> String {
    let mut template = "sh -c 'x {file}'".to_owned();
    for _ in 0..levels {
        template = format!("env -S '{}'", template.replace('\'', r"'\''"));
    }
    template
}

#[test]
fn editor_templates_need_a_plain_program_and_a_file_word() {
    for ok in [
        "nvim +{line} {file}",
        "code -g {file}:{line}:{col}",
        "'my ed' {file}",
    ] {
        assert!(editor_template_is_valid(ok), "{ok:?}");
    }
    for bad in [
        "",
        "  ",
        "vim 'x {file}",
        "{file}",
        "{file} --x",
        "{file}x",
        "{line} {file}",
        "vim",
        "vim {line}",
        "{file} {file}",
    ] {
        assert!(!editor_template_is_valid(bad), "{bad:?}");
    }
}

#[test]
fn a_shell_running_a_command_string_is_no_template() {
    for bad in [
        "sh -c 'nvim {file}'",
        "/bin/bash -c 'nvim +{line} {file}'",
        "bash -lc 'nvim {file}'",
        "zsh -i -c 'x {file}'",
        "fish -c 'x {file}'",
        "dash -c 'x {file}'",
        "ksh -c 'x {file}'",
        "mksh -c 'x {file}'",
        "csh -c 'x {file}'",
        "/usr/bin/tcsh -fc 'x {file}'",
        // Behind a wrapper.
        "env sh -c 'nvim {file}'",
        "env FOO=1 bash -lc 'x {file}'",
        "/usr/bin/env -i sh -c 'x {file}'",
        "busybox sh -c 'x {file}'",
        "busybox ash -c 'x {file}'",
        "nice -n 5 sh -c 'x {file}'",
        "nohup sh -c 'x {file}'",
        "setsid -f sh -c 'x {file}'",
        "stdbuf -oL sh -c 'x {file}'",
        "timeout 5 sh -c 'x {file}'",
        "sudo -u me bash -c 'x {file}'",
        "flatpak-spawn --host sh -c 'x {file}'",
        "env -S \"sh -c 'x {file}'\"",
        "env --split-string=\"sh -c 'x {file}'\"",
        // A trailing version, and shells beyond the POSIX ones.
        "/usr/bin/zsh-5.9 -c 'x {file}'",
        "pwsh -Command 'x {file}'",
        "nu -c 'x {file}'",
        // `env -S` forms that POSIX quoting alone doesn't show: a value attached to a short option,
        // `${VAR}`, `\_` as a separator, and `\'` inside single quotes (an unsplittable word).
        "env -S'sh -c \"nvim {file}\"'",
        "env -iS'sh -c \"x {file}\"'",
        "env -S '${SHELL} -c \"nvim {file}\"'",
        "env -S 'sh\\_-c\\_\"nvim {file}\"'",
        r#"env -S "sh -c 'echo \'x {file}'""#,
        // Nested past the depth limit: refused, not waved through.
        &nested_env(FLATTEN_DEPTH + 1),
        // The false positive kept: fail closed.
        "tool --lang sh --color {file}",
    ] {
        assert!(!editor_template_is_valid(bad), "{bad:?}");
    }
    for ok in [
        // Not a shell: its -c is its own.
        "nvim -c 'set ft=rust' {file}",
        "bash-language-server {file}",
        // A shell with no command string runs the file, as any program may get it.
        "bash {file}",
        // A `-c` before the shell word is not its command string.
        "kate -c {col} --syntax bash {file}",
        "nvim -c 'set ft=sh' {file}",
        "env FOO=1 nvim {file}",
        "kate -l {line} -c {col} {file}",
    ] {
        assert!(editor_template_is_valid(ok), "{ok:?}");
    }
}

#[test]
fn a_template_that_flattens_too_far_is_refused() {
    // Each letter of a short option's run repeats the rest of the word as a candidate: 400 letters flatten to
    // some 80 KB, past the budget, so the template is refused rather than searched.
    let long = format!("nvim {{file}} -{}", "a".repeat(400));
    assert!(!editor_template_is_valid(&long));
    // A long template people write is far inside it.
    let long_ok = format!("nvim -c '{}' {{file}}", "set ft=rust ".repeat(100));
    assert!(editor_template_is_valid(&long_ok));
}

fn problem(template: &str) -> Option<TemplateProblem> {
    check_editor_template(template).err()
}

fn inside(word: &str) -> TemplateProblem {
    TemplateProblem::FileInsideWord { word: word.into() }
}

#[test]
fn a_file_inside_a_larger_word_is_refused() {
    for (template, word) in [
        (r#"python -c 'open("{file}")'"#, r#"open("{file}")"#),
        (r#"perl -e 'do "{file}"'"#, r#"do "{file}""#),
        (r#"node -e 'require("{file}")'"#, r#"require("{file}")"#),
        (r#"ruby -e 'load "{file}"'"#, r#"load "{file}""#),
        ("nu -e 'open {file}'", "open {file}"),
        ("su -c 'nvim {file}' me", "nvim {file}"),
        ("script -qc 'nvim {file}' /dev/null", "nvim {file}"),
        ("tmux new-window 'nvim {file}'", "nvim {file}"),
        ("nvim -c 'e {file}'", "e {file}"),
        (
            r#"emacs --eval '(find-file "{file}")'"#,
            r#"(find-file "{file}")"#,
        ),
        (
            r#"emacs '--eval=(find-file "{file}")'"#,
            r#"--eval=(find-file "{file}")"#,
        ),
        ("env -S 'nvim {file}'", "nvim {file}"),
        (r"env -S 'nvim\_{file}'", r"nvim\_{file}"),
        ("vim +e{file}", "+e{file}"),
        ("vim -ce{file}", "-ce{file}"),
        ("x /mnt/h{file}", "/mnt/h{file}"),
        ("x {file}.bak", "{file}.bak"),
        ("x '{file}({line})'", "{file}({line})"),
        ("x {file}{file}", "{file}{file}"),
        ("x {file}:{col}", "{file}:{col}"),
        ("x ' {file}'", " {file}"),
        ("x --={file}", "--={file}"),
        ("x '--a b={file}'", "--a b={file}"),
        ("x 'sh://{file}'", "sh://{file}"),
        ("x {file} 'e {file}'", "e {file}"),
    ] {
        assert_eq!(problem(template), Some(inside(word)), "{template:?}");
    }
}

#[test]
fn a_file_argument_loads() {
    for ok in [
        "nvim +{line} {file}",
        "code -g {file}:{line}:{col}",
        "my-open {file}",
        "tool --file={file}",
        "tool --file-uri=file://{file}",
        "x {file}:{line}",
        "x --file={file}",
        "x -f={file}",
        "x --goto={file}:{line}:{col}",
        "x file://{file}",
        "x --file-uri=file://{file}",
        "vim '+call cursor({line},{col})' {file}",
        "vim {file} {file}",
        "watch nvim {file}",
        "ssh host nvim {file}",
        "tmux new-window nvim +{line} {file}",
    ] {
        assert_eq!(check_editor_template(ok), Ok(()), "{ok:?}");
    }
}

#[test]
fn a_bare_dollar_counts_only_beside_env() {
    assert_eq!(
        check_editor_template("nvim -c 'cd $HOME' -c e {file}"),
        Ok(())
    );
    // A `${` earlier in the word does not make the program a shell.
    assert_eq!(
        check_editor_template("env -S '${HOME}/bin/nvim -c \"set nu\"' {file}"),
        Ok(())
    );
    for (template, word) in [
        ("env -S '${SHELL} -c' {file}", "${SHELL}"),
        ("env -S '$SHELL -c' {file}", "$SHELL"),
        ("/usr/bin/env -S '$SHELL -c' {file}", "$SHELL"),
        ("env -S 'A=1 ba$X -c' {file}", "ba$X"),
        ("sudo env -S '$SHELL -c' {file}", "$SHELL"),
        ("nvim -c 'cd ${HOME}' -c e {file}", "${HOME}"),
        // A shell word inside a larger word is found before its parts.
        ("x 'foo -c /bin/sh' {file}", "foo -c /bin/sh"),
        ("env -S 'nvim -c ${X}' {file}", "nvim -c ${X}"),
        ("nvim -c 'set a -c ${HOME}' {file}", "set a -c ${HOME}"),
        // A default value may hold a `/`, which hides the `${` from the file name.
        ("env -S '${X:/bin/sh} -c' {file}", "${X:/bin/sh}"),
        ("env -S '${X:/bin/ba}sh -c' {file}", "${X:/bin/ba}sh"),
        (
            "env -S '${X:/opt/my dir/sh} -c' {file}",
            "${X:/opt/my dir/sh} -c",
        ),
    ] {
        assert_eq!(
            problem(template),
            Some(TemplateProblem::RunsShell { word: word.into() }),
            "{template:?}"
        );
    }
}

#[test]
fn the_first_problem_is_the_one_named() {
    let shell = |word: &str| Some(TemplateProblem::RunsShell { word: word.into() });
    for (template, expected) in [
        ("vim 'x {file}", Some(TemplateProblem::Unterminated)),
        ("", Some(TemplateProblem::NoProgram)),
        ("'' {file}", Some(TemplateProblem::NoProgram)),
        ("{file} x", Some(TemplateProblem::PlaceholderProgram)),
        ("{line} {file}", Some(TemplateProblem::PlaceholderProgram)),
        ("sh -c 'nvim {file}'", shell("sh")),
        ("nvim -c 'setf sh' -c 'norm G' {file}", shell("sh")),
        (
            &nested_env(FLATTEN_DEPTH + 1),
            Some(TemplateProblem::TooNested),
        ),
        ("vim +{line}", Some(TemplateProblem::NoFile)),
        ("nvim -c 'e {file}'", Some(inside("e {file}"))),
        ("nvim {file}", None),
    ] {
        assert_eq!(problem(template), expected, "{template:?}");
    }
}

#[test]
fn each_problem_says_what_to_do() {
    let text = |t: &str| check_editor_template(t).unwrap_err().to_string();
    assert_eq!(
        text("nvim -c 'e {file}'"),
        "{file} must be an argument of its own ({file}, {file}:{line}:{col} or --option={file}), not part of \"e {file}\", which a program could read as code"
    );
    assert_eq!(
        text("sh -c 'nvim {file}'"),
        "\"sh\" followed by an option with a \"c\" looks like a shell running a command string, which would read the file's name as code; put the command in a script and give the script {file}"
    );
    assert_eq!(text("vim"), "it has no {file}");
    assert_eq!(text(""), "it names no program");
    assert_eq!(
        text("{file} x"),
        "its program, the first word, can't hold {file}, {line} or {col}"
    );
    assert_eq!(
        text("vim 'x"),
        "it has an unclosed quote, or a backslash at the end"
    );
    assert_eq!(
        text(&nested_env(FLATTEN_DEPTH + 1)),
        "its quoting is nested too deeply to check"
    );
}
