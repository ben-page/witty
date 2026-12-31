//! The Unix implementation of the capabilities the root of this crate exports, one file per capability. Every
//! call into `std::os::unix`, `rustix` or `nix` lives here (or in a desktop module), so a Windows or macOS port
//! adds a sibling of this module and leaves the root's names alone. Code that only Linux has (pidfd, `/proc`,
//! eventfd) is under `cfg(target_os = "linux")`.

/// Waiting on descriptors and child processes, and the process handle.
pub(crate) mod child;
/// Whether a foreground program works on another machine or in a container.
#[cfg(target_os = "linux")]
pub(crate) mod elsewhere;
/// Packet sockets that carry descriptors: the keeper's socket (Linux).
#[cfg(target_os = "linux")]
pub(crate) mod fdpass;
/// Descriptors inherited at start, and the open-file limit.
pub(crate) mod fds;
/// Private files and folders, no-follow opens, file identity and `flock` locks.
pub(crate) mod files;
/// Finding a file in a folder's child folders.
pub(crate) mod find;
/// The program in front of a terminal: its name, arguments and input (Linux).
#[cfg(target_os = "linux")]
pub(crate) mod foreground;
/// The per-user server socket and peer checks.
pub(crate) mod ipc;
/// Binding the server and keeper sockets after a crash.
mod listen;
/// Bytes carried across `exec` in a memory file (Linux).
#[cfg(target_os = "linux")]
pub(crate) mod memfd;
/// The mount table from `/proc/self/mountinfo` (Linux).
#[cfg(target_os = "linux")]
pub(crate) mod mounts;
/// A child that dies with its parent (Linux).
#[cfg(target_os = "linux")]
pub(crate) mod parent_death;
/// Well-known directories and files.
pub(crate) mod paths;
/// The process's priority, standard streams, user and host name.
pub(crate) mod process;
/// `/proc` readers.
#[cfg(target_os = "linux")]
pub(crate) mod procfs;
/// Installed shells and commands.
pub(crate) mod programs;
/// The PTY master's descriptor and the PTY writer's wake-up (feature `pty`).
#[cfg(feature = "pty")]
pub(crate) mod pty;
/// Random nonces from the OS.
pub(crate) mod random;
/// The subreaper and reaping any child (Linux).
#[cfg(target_os = "linux")]
pub(crate) mod reaper;
/// Replacing a file through a temp file and a rename, and sweeping the temp files of crashed saves.
pub(crate) mod replace;
/// A control group of its own for a program, and the spawn that waits for it (Linux).
#[cfg(target_os = "linux")]
pub(crate) mod scope;
/// The monotonic clock and the next local midnight.
pub(crate) mod time;
