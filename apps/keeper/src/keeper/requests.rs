//! A request from a connected peer. Starters supply the server's environment in
//! the packet or through a descriptor. Server requests use the identity at accept.

use std::ffi::OsString;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::time::Instant;

use witty_protocol::keeper::{Environment, FromKeeper, ToKeeper};

use super::{Flow, Hold, Keeper, Processes};

impl<H: Hold, P: Processes> Keeper<H, P> {
    pub(super) fn on_msg(
        &mut self,
        conn: u64,
        msg: ToKeeper,
        fds: Vec<OwnedFd>,
        now: Instant,
    ) -> Flow {
        // The request can win select! against a ready SIGCHLD. Collect exits without
        // waiting before looking up the requester, which may itself have died.
        if matches!(msg, ToKeeper::TakeOrphans) && self.reap(now) == Flow::Exit {
            return Flow::Exit;
        }
        let Some(c) = self.conns.get(&conn) else {
            return Flow::Go;
        };
        let pid = c.pid;
        let out = c.out.clone();
        let server = c.server.filter(|&id| self.table.runs(id));
        match (msg, server) {
            (
                ToKeeper::StartServer {
                    exe,
                    args,
                    env,
                    log,
                },
                _,
            ) => return self.start_server(conn, exe, args, env, log),
            (ToKeeper::StartServerEnv { exe, args, log }, _) => {
                return self.start_server_env(conn, exe, args, log, fds);
            }
            (ToKeeper::List, _) => self.list(&out),
            (ToKeeper::ListServers, _) => self.list_servers(&out),
            // The reader lets no second hello through.
            (ToKeeper::Hello { .. }, _) => {}
            // Only a server sends the rest. A reaped server's exit is decided only once its connections have ended, so
            // every message it sent before dying is applied first. This one came after that decision's wait ran out:
            // what it carries (its descriptors) is dropped.
            (msg, None) => tracing::warn!(
                conn,
                pid,
                msg = msg.name(),
                "from a server whose exit was decided; ignored"
            ),
            (ToKeeper::Register { terminal, pid }, Some(server)) => {
                self.register(conn, server, terminal, pid, fds);
            }
            (ToKeeper::Close { terminal }, Some(server)) => self.close(server, &out, terminal),
            (ToKeeper::TakeOrphans, Some(server)) => self.request_orphans(server, conn, &out),
            (
                ToKeeper::ServerInfo {
                    takeover_proto,
                    build,
                },
                Some(server),
            ) => self.server_info(server, takeover_proto, build),
            (ToKeeper::TakeOver { client }, Some(server)) => {
                self.take_over(server, &out, client, now);
            }
            (ToKeeper::TakeTerminals { from }, Some(server)) => {
                self.take_terminals(server, &out, from);
            }
            // Retired: no build sends it any more, and an older one's is ignored.
            (ToKeeper::End { .. }, Some(_)) => tracing::debug!("End is retired; ignored"),
            (ToKeeper::TakeOverResult { ok, text }, Some(server)) => {
                self.take_over_result(server, ok, text);
            }
        }
        Flow::Go
    }

    /// Starts a server for starter `conn`, with its environment read from the file `fds` holds. An environment
    /// that cannot be read is a failed start.
    fn start_server_env(
        &mut self,
        conn: u64,
        exe: Vec<u8>,
        args: Vec<Vec<u8>>,
        log: Vec<u8>,
        fds: Vec<OwnedFd>,
    ) -> Flow {
        let read = <[OwnedFd; 1]>::try_from(fds)
            .map_err(|_| io::Error::other("no file"))
            .and_then(|[file]| (self.read_env)(file));
        match read {
            Ok(env) => self.start_server(conn, exe, args, env, log),
            Err(e) => {
                let text = format!("read the server's environment: {e}");
                tracing::warn!(%text, "a server did not start");
                self.send(conn, FromKeeper::StartFailed { text });
                self.exit_if_empty()
            }
        }
    }

    /// Starts a server for starter `conn`, with the starter's environment `env`, and answers it.
    fn start_server(
        &mut self,
        conn: u64,
        exe: Vec<u8>,
        args: Vec<Vec<u8>>,
        env: Environment,
        log: Vec<u8>,
    ) -> Flow {
        let exe = PathBuf::from(OsString::from_vec(exe));
        let args: Vec<OsString> = args.into_iter().map(OsString::from_vec).collect();
        let env: Vec<(OsString, OsString)> = env
            .into_iter()
            .map(|(k, v)| (OsString::from_vec(k), OsString::from_vec(v)))
            .collect();
        let log = PathBuf::from(OsString::from_vec(log));
        match self.procs.spawn(&exe, &args, &env, &log) {
            Ok(pid) => {
                tracing::info!(pid, exe = %exe.display(), "started a server");
                let server = self.table.server_started(pid, exe, args, env, log);
                self.starters.insert(server, conn);
                self.send(conn, FromKeeper::Started { pid });
                Flow::Go
            }
            Err(e) => {
                let text = format!("start {}: {e}", exe.display());
                tracing::warn!(%text, "a server did not start");
                self.send(conn, FromKeeper::StartFailed { text });
                self.exit_if_empty()
            }
        }
    }
}
