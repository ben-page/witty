use super::*;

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
