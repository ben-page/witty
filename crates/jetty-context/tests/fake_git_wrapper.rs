//! The defensive git wrapper: what git is run with, one child at a time, the output cap.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use common::fake::{branch, discovery, fake_repo};
use common::{
    FakeClock, canon, clean_env, config, counting_git, git, install_script, repo_with_commit,
};
use jetty_context::GitProvider;
use jetty_core::Branch;
use std::ffi::OsString;

/// The subcommand of a logged argv: the first word after the global options.
fn subcommand(argv: &str) -> Option<String> {
    let mut words = argv.split(' ');
    while let Some(w) = words.next() {
        match w {
            "--no-pager" => {}
            "-c" | "-C" => {
                words.next();
            }
            other => return Some(other.to_owned()),
        }
    }
    None
}

#[test]
fn only_rev_parse_is_ever_run() {
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("argv");
    let program = counting_git(tmp.path(), &log);
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));

    let plain = tmp.path().join("plain");
    repo_with_commit(&plain);
    assert_eq!(branch(&mut p, &canon(&plain)), Branch::Named("main".into()));

    let detached = tmp.path().join("detached");
    repo_with_commit(&detached);
    git(&detached, &["checkout", "-q", "--detach"]);
    assert!(matches!(
        branch(&mut p, &canon(&detached)),
        Branch::Detached(_)
    ));

    let unborn = tmp.path().join("unborn");
    std::fs::create_dir_all(&unborn).unwrap();
    git(&unborn, &["init", "-q"]);
    assert_eq!(
        branch(&mut p, &canon(&unborn)),
        Branch::Named("main".into())
    );

    // Reftable (git 2.45+): the branch, detached and unborn fallbacks.
    let rt = tmp.path().join("rt");
    std::fs::create_dir_all(&rt).unwrap();
    let reftable = std::process::Command::new("git")
        .args([
            "-c",
            "init.defaultBranch=main",
            "init",
            "-q",
            "--ref-format=reftable",
        ])
        .arg(&rt)
        .env_clear()
        .envs(clean_env())
        .status()
        .unwrap()
        .success();
    assert!(
        reftable,
        "this test needs git 2.45 or newer for the reftable format"
    );
    assert_eq!(branch(&mut p, &canon(&rt)), Branch::Unknown);
    git(&rt, &["commit", "-q", "--allow-empty", "-m", "first"]);
    assert_eq!(branch(&mut p, &canon(&rt)), Branch::Named("main".into()));
    git(&rt, &["checkout", "-q", "--detach"]);
    assert!(matches!(branch(&mut p, &canon(&rt)), Branch::Detached(_)));

    let text = std::fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.len() >= 3, "{lines:?}");
    for argv in &lines {
        assert!(
            argv.starts_with("--no-pager -c core.fsmonitor=false -c color.ui=false -C /"),
            "{argv}"
        );
        assert_eq!(subcommand(argv).as_deref(), Some("rev-parse"), "{argv}");
    }
    if reftable {
        assert!(lines.iter().any(|l| l.contains("--abbrev-ref HEAD")));
        assert!(lines.iter().any(|l| l.contains("--short=7 HEAD")));
    }
}

#[test]
fn git_runs_with_a_clean_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, git_dir) = fake_repo(tmp.path(), "r", "ref: refs/heads/main\n");
    let out = canon(tmp.path());
    let program = tmp.path().join("fake-git");
    install_script(
        &program,
        &format!(
            "env > '{out}/env'\n\
             readlink /proc/$$/fd/0 > '{out}/stdin'\n\
             if read -r line; then echo data; else echo eof; fi > '{out}/stdin-read'\n\
             readlink /proc/$$/fd/2 > '{out}/stderr'\n\
             echo noise >&2\n\
             echo \"$*\" > '{out}/argv'\n\
             {}",
            discovery(&root, &git_dir)
        ),
    );
    let mut cfg = config(&program, &FakeClock::new());
    let replaced = ["HOME", "XDG_CONFIG_HOME", "LC_ALL"];
    let mut env: Vec<(OsString, OsString)> = clean_env()
        .into_iter()
        .filter(|(k, _)| !replaced.iter().any(|r| k == r))
        .collect();
    for (k, v) in [
        ("GIT_DIR", "/bogus"),
        ("GIT_WORK_TREE", "/bogus"),
        ("GIT_PAGER", "less"),
        ("GIT_TERMINAL_PROMPT", "1"),
        ("HOME", "/fake/home"),
        ("XDG_CONFIG_HOME", "/fake/xdg"),
        ("LC_ALL", "de_DE.UTF-8"),
    ] {
        env.push((k.into(), v.into()));
    }
    cfg.env = env;
    let mut p = GitProvider::with_config(cfg);
    assert_eq!(branch(&mut p, &root), Branch::Named("main".into()));

    let read = |f: &str| std::fs::read_to_string(tmp.path().join(f)).unwrap();
    let env = read("env");
    let vars: Vec<&str> = env.lines().collect();
    assert!(!vars.iter().any(|l| l.starts_with("GIT_DIR=")), "{env}");
    assert!(
        !vars.iter().any(|l| l.starts_with("GIT_WORK_TREE=")),
        "{env}"
    );
    for want in [
        "GIT_TERMINAL_PROMPT=0",
        "GIT_OPTIONAL_LOCKS=0",
        "GIT_PAGER=cat",
        "LC_ALL=C",
        "HOME=/fake/home",
        "XDG_CONFIG_HOME=/fake/xdg",
    ] {
        assert!(vars.contains(&want), "missing {want} in {env}");
    }
    let git_vars: Vec<&&str> = vars.iter().filter(|l| l.starts_with("GIT_")).collect();
    assert_eq!(
        git_vars.len(),
        3,
        "only the fixed GIT_ variables: {git_vars:?}"
    );
    assert_eq!(read("stdin").trim(), "/dev/null");
    assert_eq!(read("stdin-read").trim(), "eof");
    assert_eq!(read("stderr").trim(), "/dev/null");
    let argv = read("argv");
    assert!(argv.starts_with("--no-pager "), "{argv}");
    assert!(
        argv.contains(" rev-parse --path-format=absolute "),
        "{argv}"
    );
}

/// Field 19 (nice) of a `/proc/.../stat` line.
fn nice_of(stat: &str) -> i32 {
    let after_comm = &stat[stat.rfind(')').unwrap() + 1..];
    after_comm
        .split_whitespace()
        .nth(16)
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn git_runs_at_lower_priority() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, git_dir) = fake_repo(tmp.path(), "r", "ref: refs/heads/main\n");
    let out = canon(tmp.path());
    let program = tmp.path().join("fake-git");
    install_script(
        &program,
        &format!(
            "cat /proc/$$/stat > '{out}/stat'\n{}",
            discovery(&root, &git_dir)
        ),
    );
    let main_nice = nice_of(&std::fs::read_to_string("/proc/thread-self/stat").unwrap());
    let cfg = config(&program, &FakeClock::new());
    // Built before the priority drops: the child inherits the nice value only because the prober starts its
    // worker on the first call, on the lowered thread.
    let mut p = GitProvider::with_config(cfg);
    std::thread::spawn(move || {
        jetty_platform::lower_thread_priority(10).unwrap();
        assert_eq!(branch(&mut p, &root), Branch::Named("main".into()));
    })
    .join()
    .unwrap();
    let stat = std::fs::read_to_string(tmp.path().join("stat")).unwrap();
    assert_eq!(nice_of(&stat), main_nice.max(10));
}

#[test]
fn one_git_child_at_a_time() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, git_dir) = fake_repo(tmp.path(), "r", "ref: refs/heads/.invalid\n");
    let log = tmp.path().join("log");
    let program = tmp.path().join("fake-git");
    install_script(
        &program,
        &format!(
            "echo \"start $$\" >> '{log}'\nsleep 0.05\n\
             case \"$*\" in *--abbrev-ref*) echo topic ;; *) {} ;; esac\n\
             echo \"end $$\" >> '{log}'",
            discovery(&root, &git_dir),
            log = log.display(),
        ),
    );
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));
    assert_eq!(branch(&mut p, &root), Branch::Named("topic".into()));
    assert_eq!(branch(&mut p, &root), Branch::Named("topic".into()));
    let text = std::fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    // Discovery, then one --abbrev-ref per resolve.
    assert_eq!(lines.len(), 6, "{text}");
    for pair in lines.chunks(2) {
        let (start, end) = (pair[0], pair[1]);
        assert!(start.starts_with("start "), "{text}");
        assert_eq!(end, start.replacen("start", "end", 1), "{text}");
    }
}

#[test]
fn oversized_output_is_capped() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, git_dir) = fake_repo(tmp.path(), "r", "ref: refs/heads/main\n");
    let done = tmp.path().join("done");
    let program = tmp.path().join("fake-git");
    // 200 KB after the discovery: more than a pipe holds, so the fake only
    // finishes if the wrapper keeps reading past its 64 KiB cap.
    install_script(
        &program,
        &format!(
            "{}\nhead -c 200000 /dev/zero | tr '\\0' x\necho done > '{}'",
            discovery(&root, &git_dir),
            done.display()
        ),
    );
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));
    assert_eq!(branch(&mut p, &root), Branch::Named("main".into()));
    assert!(done.exists(), "the fake was killed before it finished");
}
