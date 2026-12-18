use std::time::Duration;

use crossbeam_channel::{Receiver, unbounded};

use super::*;
use crate::OnOpenerFailure;

const SHORT: Duration = Duration::from_millis(250);
const WAIT: Duration = Duration::from_secs(10);

struct Held(Receiver<()>);

impl Desktop for Held {
    fn open_url(&self, _: &str, _: OnOpenerFailure) -> io::Result<()> {
        unreachable!()
    }
    fn open_path(&self, _: &Path, _: OnOpenerFailure) -> io::Result<()> {
        unreachable!()
    }
    fn spawn_detached(&self, _: &[String], _: OnOpenerFailure) -> io::Result<()> {
        unreachable!()
    }
    fn login_shell_editor(&self) -> Option<ShellEditor> {
        let _ = self.0.recv_timeout(WAIT);
        Some(ShellEditor::default())
    }
    fn default_app(&self, _: &str) -> Option<DesktopApp> {
        let _ = self.0.recv_timeout(WAIT);
        None
    }
    fn file_type(&self, _: &Path) -> Option<String> {
        Some("text/plain".to_owned())
    }
}

#[test]
fn slow_login_and_app_queries_have_two_slots_and_no_backlog() {
    let (gate, blocked) = unbounded();
    let mut queries = DesktopQueries::new(Arc::new(Held(blocked)));
    let login = queries.login_shell_editor(Instant::now() + SHORT);
    assert_eq!(login.unwrap_err().kind(), io::ErrorKind::TimedOut);
    let path = Path::new("/healthy");
    assert!(
        queries
            .file_type(path, Instant::now() + WAIT)
            .unwrap()
            .is_some()
    );
    assert_eq!(
        queries
            .default_app("text/plain", Instant::now() + SHORT)
            .unwrap_err()
            .kind(),
        io::ErrorKind::TimedOut
    );
    let third = queries.file_type(path, Instant::now() + WAIT);
    drop(gate);
    assert_eq!(third.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    for job in queries.late.drain(..) {
        job.join().unwrap();
    }
    assert!(
        queries
            .file_type(path, Instant::now() + WAIT)
            .unwrap()
            .is_some()
    );
}

#[test]
fn a_late_start_cannot_delay_a_healthy_query_or_supply_a_result() {
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    let (gate, blocked) = unbounded::<()>();
    let (reaped, done) = unbounded();
    let (pid, child) = unbounded();
    let mut queries = DesktopQueries::new(Arc::new(Held(blocked.clone())));
    let deadline = Instant::now() + Duration::from_secs(1);
    let late = queries.run(deadline, move |_| {
        // Hold the spawn until the lane has given up. Once it returns a real child, the
        // expired helper must kill and reap that child without giving it a new budget.
        let answer = super::super::xdg::capture(WAIT, Some(deadline), || {
            let _ = blocked.recv_timeout(WAIT);
            let job = Command::new("sleep").arg("60").process_group(0).spawn()?;
            pid.send(job.id()).unwrap();
            Ok(job)
        });
        let _ = reaped.send(());
        answer
    });
    assert_eq!(late.unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert_eq!(
        queries
            .run(Instant::now() + WAIT, |_| Some("healthy"))
            .unwrap(),
        Some("healthy")
    );
    drop(gate);
    let pid = child.recv_timeout(WAIT).unwrap();
    done.recv_timeout(WAIT).expect("a late helper was stopped");
    for job in queries.late.drain(..) {
        job.join().unwrap();
    }
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "helper not reaped"
    );
    assert_eq!(
        queries
            .run(Instant::now(), |_| Some("expired"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::TimedOut
    );
}
