//! OS integration for Witty, grouped by capability. The root names what callers use; each name is implemented in a
//! file of `src/unix/` (Linux first; a Windows or macOS port adds a sibling module), so no other crate reaches
//! for the OS directly. It depends on `witty-core` only, and on `witty-dbus` with feature `desktop-settings` or
//! `systemd-scopes`; it must not depend on any other Witty crate. A capability, a trait or a module, and why:
//!
//! - Child processes (`unix/child.rs`): [`ProcessHandle`] (a pidfd, so a recycled pid is never signalled),
//!   [`wait_readable`] and [`wait_readable_or_exit`]. The sealed trait [`Pollable`] takes the reader, so callers
//!   name no descriptor type and EINTR is retried in one place. [`signal_group`] signals a process group.
//! - The keeper's socket (`unix/fdpass.rs`, Linux): [`SeqListener`] and [`SeqStream`], `SOCK_SEQPACKET` sockets
//!   whose packets carry descriptors ([`send_with_fds`], [`recv_with_fds`]; every one received close-on-exec), and
//!   [`seq_pair`], two connected ones bound to no path (an upgrade's channel between two servers).
//! - Carried text (`unix/memfd.rs`, Linux): [`text_memfd`] leaves bytes open across `exec`, and
//!   [`take_text_memfd`] reads them back in the new program (a window's clipboard across its relaunch).
//! - Reaping (`unix/reaper.rs`, Linux): [`become_subreaper`] and [`reap_any`], which reports a [`ChildExit`].
//! - Files (`unix/files.rs`): private files and folders (0600 and 0700, owner checked through the open
//!   handle; a FIFO or other non-regular file at a private path refused without waiting), no-follow opens and
//!   the `flock` locks ([`lock_server`], [`lock_state`], and [`lock_file`], a lock file waited on for a bound).
//! - Finding a file (`unix/find.rs`): [`child_folders_holding`], the child folders of a folder that hold a regular
//!   file, and [`nested_files`], a search at an exact depth. Both are capped and use open folder handles.
//! - Replacing a file (`unix/replace.rs`): [`replace_file`], one temp-file-and-rename writer whose fixed
//!   guarantees are its own and whose choices ([`ReplaceOptions`]: the mode, a symlink, the folder sync, the
//!   [`FileStamp`] check) each caller names; [`remove_stale_temps`] sweeps the temp files of crashed saves.
//! - Dying with the parent (`unix/parent_death.rs`, Linux): [`die_with_parent`], which makes a spawned child get
//!   `SIGKILL` when the thread that started it ends.
//! - A program in a control group of its own (`unix/scope.rs`, Linux): the port [`ProcessScopes`], and
//!   [`spawn_placed`], which holds the program back until it is there. `SystemdScopes` (feature `systemd-scopes`,
//!   which only `apps/server` and `apps/tray` enable) asks the user's systemd for a transient scope.
//! - The process (`unix/process.rs`): its priority, standard streams, user database entry, host name and a new
//!   session ([`new_session`]).
//! - `/proc` (`unix/procfs.rs`, Linux): [`ProcFs`], a process's identity, parent, working directory and group, and
//!   whether it shares this process's mounts. The PTY reader and link query use [`process_is_elsewhere`]
//!   (`unix/elsewhere.rs`) for the foreground group leader, and [`foreground_command`] (`unix/foreground.rs`) for its
//!   name and, of the few programs asked for, its arguments.
//! - The mount table (`mounts.rs`, the trait; `unix/mounts.rs`, Linux): [`MountTable`], the mount points the process
//!   sees, read from `/proc/self/mountinfo` by [`ProcMountTable`] (`mount_table`); [`NoMountTable`] knows none.
//! - Filesystem calls with a deadline (`probe.rs`, portable): [`probe::Prober`] runs each call on a kept worker thread
//!   and abandons one that outlives its timeout; its [`probe::ProbeGuard`] refuses a path or mount that is still
//!   stuck, so a dead mount costs one deadline. Any caller that must not hang on a dead mount
//!   may use it; the context host and a window's link worker do.
//! - The server socket (`unix/ipc.rs`) and its paths (`unix/paths.rs`), the clock and local midnight
//!   (`unix/time.rs`) and random nonces (`unix/random.rs`).
//! - The PTY's descriptor (`unix/pty.rs`, feature `pty`, which only `witty-pty` enables): `dup_master_fd`,
//!   the `Waker` the writer and the reader wait on, and the master's size and foreground group
//!   (`pty_size`, `pty_cell_pixels`, `set_pty_size`, `pty_foreground_group`). Its signatures name a descriptor type, because a PTY
//!   master is nothing else; so do the keeper's socket's, whose packets carry descriptors, and
//!   [`ProcessHandle::from_owned`] and [`ProcessHandle::try_clone`], which hand a pidfd across it.
//! - Starting Witty's programs ([`launch`], std and `tracing` only, so it builds on every platform): the client's
//!   command line for a [`launch::LaunchTarget`], the activation token's variables, the lookup of a sibling or
//!   replaced binary and the reaped spawn, for `apps/client` and `apps/tray`. [`ActivationToken`] (`token.rs`) is a
//!   token only a valid one can build.
//! - A client window's session (`window.rs`, feature `window-session`): the traits `WindowSession` (pumped per
//!   frame, the key tap, closed with the window) and `TokenSource` (tokens) and `Activator` (raising), and
//!   `window_session`, which makes the one that applies to a window: the Wayland session with feature `wayland`,
//!   the X11 session with feature `x11` (`X11Session`, on pure-Rust `x11rb` connections of its own: one raises the
//!   window and also serves the tray's `server_time` and `click_token`; the key tap's reads core key events and
//!   XKB's keymap, set up on a helper thread), none elsewhere.
//! - `accessibility` says what the platform's screen readers do by themselves.
//! - `appearance` follows the optional portal color preference.
//! - Desktop modules (the font, opening files and URLs, the XDG settings portal, the Wayland session and its key
//!   tap, the X11 session) name the desktop's interfaces and may use `std::os::unix` for what they speak.
//!
//! On a target with no implementation yet (Windows) the root holds only the portable names: the error, the
//! activation token, `launch`, the font question, the editor plan, the key tap's types, the mount table's trait and
//! `NoMountTable`, the filesystem prober, and the window session traits. Every Unix-only name, `Desktop` included, is
//! absent, never stubbed, so a missing port is a compile error; the gate's Windows `cargo check` keeps it so
//! (ADR-0038).
//!
//! This crate is the product library crates' home for system calls of their
//! own and for `unsafe` code (a tool may make its own, as
//! `tools/witty-latency-probe` does through `rustix`). System calls go through
//! `rustix` and peer credentials through `interprocess`; local time goes
//! through the C library (`nix::libc`). Other crates use std's Unix extensions
//! (`std::os::unix`, `std::os::fd`) for what std already wraps (standards
//! §1.1): behind `#[cfg(unix)]` in a crate the gate builds for Windows, as
//! `witty-dbus` does for its Unix socket and `witty-term` for the keeper's
//! descriptors; ungated in the Unix-only crates, such as `witty-pty` for the
//! bytes of OS strings (it spawns through `portable-pty`), `witty-server` and
//! `witty-agents`. The `unsafe` items
//! are `dup_master_fd` and `attach_pty` (feature `pty`), the `pre_exec` hook of [`die_with_parent`], the
//! `localtime_r`, `mktime` and `tzset` calls behind [`local_time`] and
//! [`next_local_midnight`] and, with feature `wayland`, the two
//! foreign-pointer adoptions behind `WaylandSession::new` (eframe's
//! `wl_display` and the window's `wl_surface`) and the libxkbcommon calls of
//! the key tap's xkb wrapper. Tests also borrow display and window handles for the private
//! Wayland and X11 servers and use the counting allocator (`alloc_count`, feature `conformance`).
//! The held child of [`spawn_placed`] makes its system calls through `nix::libc`, in a `pre_exec` hook.
//! Each unsafe use is documented at its definition.
//! `WaylandSession` is the window's Wayland connection, a `WindowSession`
//! with both capabilities: activation (a `TokenSource` for tokens, an `Activator` for raising) and
//! the key tap (keypad keys and the full modifier set, through libxkbcommon
//! loaded at run time). `X11Session` raises (an `Activator`) and is the key tap too, through XKB's
//! own tables resolved in Rust, with no library and no `unsafe`.
#![deny(unsafe_code)]

mod accessibility;
#[cfg(any(test, feature = "conformance"))]
mod alloc_count;
mod appearance;
mod clipboard;
#[cfg(all(target_os = "linux", feature = "desktop-settings"))]
mod desktop;
mod editors;
mod error;
mod font;
mod keys;
pub mod launch;
mod mounts;
#[cfg(unix)]
mod open;
pub mod probe;
mod programs;
mod token;
#[cfg(unix)]
mod unix;
#[cfg(feature = "wayland")]
mod wayland;
#[cfg(feature = "window-session")]
mod window;
#[cfg(feature = "x11")]
mod x11;
#[cfg(feature = "wayland")]
mod xkb;

pub use accessibility::READERS_FOLLOW_TERMINALS;
pub use appearance::{DesktopAppearance, DesktopPreference};
pub use clipboard::{ClipboardOffer, clipboard_holds, offer_if_empty};
pub use editors::{EditorEnv, EditorSetting, OpenPlan, plan_open};
pub use error::PlatformError;
pub use font::MonospaceFamilies;
pub use keys::{
    HeldKeys, KeyAction, KeyMods, KeyRecord, KeyTap, KeypadKey, MAX_HELD_KEYS, MAX_KEY_RECORDS,
    NoKeyTap, RecordedKey,
};
pub use mounts::{MountTable, NoMountTable};
#[cfg(unix)]
pub use open::{Desktop, DesktopApp, DesktopQueries, OnOpenerFailure, ShellEditor, XdgDesktop};
pub use programs::{Found, FoundShell, ProgramFinder};
/// The window handle traits the `WindowSession`, `TokenSource` and `Activator` methods take, at the version this
/// crate uses.
#[cfg(feature = "window-session")]
pub use raw_window_handle;
pub use token::{ActivationToken, MAX_ACTIVATION_TOKEN};
#[cfg(unix)]
pub use unix::child::{Pollable, Signal, set_nonblocking, signal_group, wait_readable};
#[cfg(all(unix, target_os = "linux"))]
pub use unix::child::{ProcessHandle, Ready, wait_readable_or_exit};
#[cfg(all(unix, target_os = "linux"))]
pub use unix::elsewhere::process_is_elsewhere;
#[cfg(all(unix, target_os = "linux"))]
pub use unix::fdpass::try_send_with_fds;
#[cfg(all(unix, target_os = "linux"))]
pub use unix::fdpass::{
    SCM_MAX_FD, SeqListener, SeqStream, recv_with_fds, send_with_fds, seq_connect_at,
    seq_listen_at, seq_pair,
};
#[cfg(all(unix, target_os = "linux"))]
pub use unix::fds::close_inherited_fds;
#[cfg(unix)]
pub use unix::fds::open_file_limit;
#[cfg(unix)]
pub use unix::files::{
    FileLock, LockError, ServerLock, StateLock, create_new_private_file, create_private_dir_all,
    file_change_time, file_identity, lock_file, lock_server, lock_state, mode_bits,
    open_read_no_follow, open_read_nonblocking, open_regular, open_write_no_ctty, owned_by_us,
};
#[cfg(unix)]
pub use unix::find::{ChildFolders, child_folders_holding, nested_files};
#[cfg(all(unix, target_os = "linux"))]
pub use unix::foreground::foreground_command;
#[cfg(all(unix, target_os = "linux"))]
pub use unix::ipc::listener_from_fd;
#[cfg(unix)]
pub use unix::ipc::{
    ConnectError, Listener, Stream, accept, claim_listener, connect, connect_at,
    connect_trusted_at, listen, listen_at, listener_fd, listener_into_fd, own_euid, peer_is_us,
    peer_pid, set_read_timeout, set_write_timeout, shutdown_listener, shutdown_stream,
    shutdown_stream_read, shutdown_stream_write, wake_accept,
};
#[cfg(all(unix, target_os = "linux"))]
pub use unix::memfd::{memfd_of, take_text_memfd, text_memfd};
#[cfg(all(unix, target_os = "linux"))]
pub use unix::mounts::{MAX_MOUNT_TABLE_BYTES, ProcMountTable, mount_table};
#[cfg(all(unix, target_os = "linux"))]
pub use unix::parent_death::die_with_parent;
#[cfg(unix)]
pub use unix::paths::{
    APP_ID, config_path, config_path_from, home_dir, home_dir_from, keeper_log_in,
    keeper_socket_in, runtime_dir, runtime_dir_in, socket_path, socket_path_in, state_dir,
    state_dir_from,
};
#[cfg(unix)]
pub use unix::process::{
    host_name, login_shell, lower_thread_priority, new_session, passwd_home, redirect_stdout_stderr,
};
#[cfg(all(unix, target_os = "linux"))]
pub use unix::procfs::{
    MAX_GROUP_MEMBERS, ProcFs, ProcIdentity, proc_cwd, proc_identity, process_name, shares_mounts,
};
#[cfg(unix)]
pub use unix::programs::{UnixPrograms, login_shell_path_until};
#[cfg(all(unix, target_os = "linux", feature = "pty"))]
pub use unix::pty::{Waker, Writable, attach_pty, poll_writable_or_woken, pty_shell};
#[cfg(all(unix, feature = "pty"))]
pub use unix::pty::{dup_master_fd, pty_cell_pixels, pty_foreground_group, pty_size, set_pty_size};
#[cfg(unix)]
pub use unix::random::random_nonce;
#[cfg(all(unix, target_os = "linux"))]
pub use unix::reaper::{ChildExit, become_subreaper, reap_any};
#[cfg(unix)]
pub use unix::replace::{
    FileMode, FileStamp, OnSymlink, ReplaceError, ReplaceOptions, remove_stale_temps, replace_file,
};
#[cfg(all(unix, target_os = "linux", feature = "systemd-scopes"))]
pub use unix::scope::SystemdScopes;
#[cfg(all(unix, target_os = "linux"))]
pub use unix::scope::{PLACE_LIMIT, ProcessScopes, ScopeError, ScopeLabel, spawn_placed};
#[cfg(unix)]
pub use unix::time::{LocalTime, local_time, monotonic_ns, next_local_midnight};
#[cfg(feature = "wayland")]
pub use wayland::WaylandSession;
#[cfg(feature = "window-session")]
pub use window::{Activator, Compositing, TokenSource, WindowSession, compositing, window_session};
#[cfg(feature = "x11")]
pub use x11::{X11Session, click_token, server_time, token_time};

/// The contract suites for this crate's ports, for adapter crates' own tests, and the allocator that counts a
/// test's allocations.
#[cfg(any(test, feature = "conformance"))]
pub mod conformance {
    pub use crate::alloc_count::{CountingAllocator, allocations};
    pub use crate::keys::conformance::key_tap_conformance;
    pub use crate::mounts::conformance::mount_table_conformance;
    #[cfg(feature = "window-session")]
    pub use crate::window::conformance::{
        activator_conformance, token_source_conformance, window_session_conformance,
    };
}
