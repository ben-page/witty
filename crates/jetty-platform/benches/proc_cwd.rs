//! Reading the working directory of 100 live processes through `/proc`, as the server's view
//! builds do for their terminals (one `proc_cwd` per terminal whose folder a build shows).
//!
//! - `view/cwd_of_100_terminals`: `proc_cwd` of 100 live child processes, each started in its own
//!   folder. Time per iteration = all 100 reads.
//!
//! Setup (the folders and the processes) stays outside the timed region; the processes are
//! stopped and reaped after the bench. Ids are compared across plans, so do not rename them.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

#[cfg(target_os = "linux")]
mod linux {
    use std::hint::black_box;
    use std::process::{Child, Command, Stdio};

    use criterion::Criterion;
    use jetty_platform::proc_cwd;

    /// How many terminals' folders one view build reads.
    const TERMINALS: usize = 100;

    /// Live child processes, each waiting on its standard input in a folder of its own; stopped
    /// and reaped on drop.
    struct Children {
        _dir: tempfile::TempDir,
        children: Vec<Child>,
    }

    impl Children {
        fn start(n: usize) -> Self {
            let dir = tempfile::tempdir().expect("view/cwd_of_100_terminals needs a temp folder");
            let children = (0..n)
                .map(|i| {
                    let folder = dir.path().join(format!("project-{i:03}"));
                    std::fs::create_dir(&folder).unwrap();
                    Command::new("cat")
                        .current_dir(&folder)
                        .stdin(Stdio::piped())
                        .stdout(Stdio::null())
                        .spawn()
                        .expect("view/cwd_of_100_terminals needs `cat` on PATH")
                })
                .collect();
            Self {
                _dir: dir,
                children,
            }
        }

        fn pids(&self) -> Vec<u32> {
            self.children.iter().map(Child::id).collect()
        }
    }

    impl Drop for Children {
        fn drop(&mut self) {
            for child in &mut self.children {
                drop(child.stdin.take());
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    pub fn cwd_of_100_terminals(c: &mut Criterion) {
        let children = Children::start(TERMINALS);
        let pids = children.pids();
        for &pid in &pids {
            assert!(
                proc_cwd(pid).is_some_and(|cwd| cwd.contains("project-")),
                "view/cwd_of_100_terminals: process {pid} has no readable folder",
            );
        }
        c.bench_function("view/cwd_of_100_terminals", |b| {
            b.iter(|| {
                for &pid in &pids {
                    black_box(proc_cwd(black_box(pid)));
                }
            });
        });
        drop(children);
    }
}

#[cfg(target_os = "linux")]
criterion::criterion_group!(benches, linux::cwd_of_100_terminals);
#[cfg(target_os = "linux")]
criterion::criterion_main!(benches);

/// `/proc` is Linux's: elsewhere the target has no ids.
#[cfg(not(target_os = "linux"))]
fn main() {}
