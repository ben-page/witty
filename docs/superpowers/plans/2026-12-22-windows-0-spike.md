# Windows phase 0: spike — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Answer the questions the Windows design leaves open, on real Windows 11 and Windows 10 machines, with small
programs that are then thrown away.

**Architecture:** A separate Cargo workspace, `spike/windows/`, holds one probe per question. A script on the Linux
machine sends the branch to each Windows machine over SSH, builds it there, runs a probe and brings its report back.
What stays is a results document and any correction to the design.

**Tech Stack:** Rust 1.100 (pinned), `windows-sys` 0.61, eframe 0.38 with the repo's pinned winit, `rustix` for the
Linux side, OpenSSH, Git, WSL2.

**Spec:** `docs/superpowers/specs/2026-12-22-windows-design.md` (§5.3, §5.4, §5.9, §6.1, §6.2, §8 phase 0)

## Global Constraints

- Windows 11 and Windows 10 22H2, x64. Every result names its machine, or says NOT MEASURED.
- The branch reaches Windows "with Git over SSH to a clone on the Windows machine, never through GitHub".
- "No host names or addresses in the repo", nor account names. The two SSH destinations come from the environment:
  `WITTY_WIN11` and `WITTY_WIN10`.
- Spike code is exempt from standards §1, §4 and lint strictness (§7). It uses `cargo fmt` and no `unwrap` on anything
  another process sent.
- Nothing outside `spike/windows/` and `docs/` changes. No root workspace dependency is added.
- A probe finishes within about a minute and always writes its report, also when a check fails.
- These are the owner's machines. Change no system setting, account or WSL distribution without the owner's word. Never
  run `wsl --shutdown` or `wsl --terminate` on the Windows 11 machine. Test programs keep to their own folder.

## Before starting (owner)

- [ ] On both machines: OpenSSH Server with key login, Git for Windows, rustup, the MSVC build tools, and one WSL2
  distribution (Ubuntu). The virtual machine needs nested virtualization for WSL2.
- [ ] Someone signed in to the desktop on each machine while the probes run.
- [ ] On the Windows 10 machine only: a second, ordinary local account for Task 3. Without it, that check is NOT
  MEASURED.

## The questions

| | Question | Settled by |
|---|---|---|
| Q1 | Which sequences does ConPTY pass unchanged and in order, with the system's host and with Microsoft's newer one? | Task 2 |
| Q2 | Ship `conpty.dll` and `OpenConsole.exe`, or use the system's? | Task 2, rule below |
| Q3 | Do spawn in a job, exit, drain, resize and close behave as design §5.4 says? | Task 2 |
| Q4 | Can pipes be limited to one user, and administrator pipes to elevated programs? | Task 3 |
| Q5 | Does an egui window open, draw and get raised by another process on both machines? | Task 4 |
| Q6 | Does `wsl.exe` carry a terminal's bytes unchanged, and fast enough? | Task 5, rule below |
| Q7 | Can the helper be installed, replaced while running, and ended through `wsl.exe`? | Task 6 |
| Q8 | How are distributions listed with their ID and version, without starting them? | Task 6 |

**Rule for Q2:** use the system's host if both Windows versions pass every *required* sequence of Task 2 unchanged and
in order. Otherwise ship Microsoft's, if it passes there and its licence allows redistribution. If neither passes,
bring the owner the list of what is lost.

**Rule for Q6:** the design's WSL2 terminal stands if every byte arrives unchanged in both directions, the echo round
trip through the pipe is no slower at p50 and p99 than `wsl.exe` in a ConPTY on the same machine, and a flood through
it is no slower either. If any of the three fails, bring the owner the numbers and the fallback in design §6.2.

## Review Focus

- A program floods output while nobody reads: memory must stay level and the program must wait. (Task 5)
- The Windows side is killed, not closed: nothing of the helper or its shell may be left in the distribution. (Task 5)
- A program exits with output still unread: the last bytes must arrive before the exit is reported. (Task 2)
- A normal program creates the administrator pipe's name first: the elevated window must refuse it. (Task 3)
- A user name, folder or distribution name with a space or a non-ASCII letter: install and launch must work. (Task 6)

---

### Task 1: Reach both machines

**Files:**
- Create: `spike/windows/Cargo.toml` (own `[workspace]`, members `report`, `conpty`, `pipes`, `window`, `wslhost`,
  `wslterm`; each later task adds its own member), `spike/windows/report/src/lib.rs`, `spike/windows/run.sh`,
  `spike/windows/.gitignore` (`target/`, `out/`)
- Create: `docs/superpowers/spike/2026-12-windows-results.md`

**Interfaces:**
- Produces: `run.sh <win11|win10> [--desktop] <crate> [args…]`. It sends `HEAD`, builds the crate in release mode on
  that machine, runs it and copies its report to `spike/windows/out/<machine>-<crate>.md` (git-ignored).
- Produces, in `report`: `struct Report`; `Report::new(probe: &str) -> Report`;
  `Report::check(&mut self, question: &str, name: &str, pass: bool, detail: &str)`;
  `Report::not_measured(&mut self, question: &str, name: &str, why: &str)`;
  `Report::write(self, path: &Path) -> io::Result<()>`, a Markdown table whose heading holds the Windows build number
  and whether the process is elevated and in the desktop session.

- [ ] **Step 1: Check the way in.** With `ssh "$WITTY_WIN11" ver` and the same for `$WITTY_WIN10`, confirm both answer.
  If a variable is unset or a machine does not answer, stop and ask the owner; do not search for hosts.
- [ ] **Step 2: Write a failing test** in `report`: `a_report_lists_failures_and_unmeasured_checks` builds a report with
  one pass, one failure and one unmeasured check, writes it, and asserts the file contains `PASS`, `FAIL` and
  `NOT MEASURED`, each on the line with its check's name.
- [ ] **Step 3: Implement `report`** and run `cargo test -p report` in `spike/windows`. Expected: 1 passed, 0 failed.
- [ ] **Step 4: Write `run.sh`.** Transfer is a Git bundle: `git bundle create`, `scp`, then on Windows `git fetch` from
  the bundle and `git checkout --detach` in a clone kept in the login's home folder. A bundle avoids the quoting
  problems people report when pushing to a Windows SSH server. The script must refuse to run with uncommitted changes.
- [ ] **Step 5: Add `--desktop`.** A program started over SSH has no desktop, and an administrator's SSH login may be
  elevated. `--desktop` runs the probe as an interactive scheduled task with limited rights in the signed-in session,
  waits for its report, and deletes the task. Prove both modes with a report: the plain one must say it is not in the
  desktop session, and the `--desktop` one that it is, and is not elevated.
- [ ] **Step 6: Record** in the results document: Windows builds, WSL version, whether plain SSH is elevated, whether
  `wsl.exe` works from plain SSH, and the exact set-up steps, without names or addresses.
- [ ] **Step 7: Commit** `spike/windows` and the results document: `chore(spike): reach Windows machines over SSH`.

### Task 2: What ConPTY does to a terminal (Q1, Q2, Q3)

**Files:**
- Create: `spike/windows/conpty/src/main.rs` (the console owner), `spike/windows/conpty/src/lib.rs` (module `compare`;
  no Windows calls, so its tests run on Linux), `spike/windows/conpty/src/bin/emit.rs` (the program inside the console)

**Interfaces:**
- Consumes: `report`.
- Produces: `conpty --host <system|FOLDER>`, where FOLDER holds `conpty.dll` and `OpenConsole.exe`.
- Produces, in `compare`: `struct Case { name: &'static str, required: bool, bytes: Vec<u8> }`;
  `enum Outcome { Exact, Moved, Changed(Vec<u8>), Missing }`;
  `fn compare(cases: &[Case], got: &[u8]) -> Vec<(&'static str, Outcome)>`. `emit` prints a unique text marker before
  and after each case; `Moved` means the bytes arrived outside their markers.

- [ ] **Step 1: Write four failing tests** for `compare` with two cases, `a` (`ESC ] 7;x BEL`) and `b` (`ESC ] 8;;u
  BEL`): unchanged input gives `[Exact, Exact]`; `a`'s bytes after its closing marker give `Moved`; `a` removed gives
  `Missing`; `a` with BEL replaced by `ESC \` gives `Changed` with those bytes.
- [ ] **Step 2: Implement `compare`** and run `cargo test -p conpty --lib`. Expected: 4 passed, 0 failed.
- [ ] **Step 3: Write the cases.** Required: OSC 0, 7, 8, 9;4, 133 and 633 with a nonce, 7501, and 24-bit colour.
  Wanted: OSC 52, 9;9, 1337 image, kitty graphics (`ESC _ G`), sixel, `DECSET 2026`, `DECSET 2004`, kitty keyboard
  push and query, and cursor shape. Take exact forms from `docs/engineering/vt-inventory.md`.
- [ ] **Step 4: Start `emit` in a pseudoconsole** through `windows-sys`: load the three functions from the chosen host
  by absolute path, and pass the pseudoconsole and a job in the process's attribute list. Record the first bytes the
  console sends before `emit` prints (is `?9001h` among them, and a cursor position request?).
- [ ] **Step 5: Check behaviour,** one report line each: every process `emit` starts is in the job's list; a windowed
  program started by it survives closing the console; output written just before exit arrives before the exit is
  reported; closing the console with unread output blocks or not; ten quick resizes end at the last size.
- [ ] **Step 6: Get Microsoft's host** from the `Microsoft.Windows.Console.ConPTY` package's current stable version,
  into a new folder on each machine. Record the version, its licence text and its size.
- [ ] **Step 7: Run all four combinations** (two machines, two hosts) and apply the rule for Q2 in the results document.
- [ ] **Step 8: Commit:** `chore(spike): measure ConPTY on Windows 10 and 11`.

### Task 3: Who can reach a pipe (Q4)

**Files:**
- Create: `spike/windows/pipes/src/main.rs`

**Interfaces:**
- Consumes: `report`.
- Produces: `pipes serve --name <NAME> [--elevated-only]` and
  `pipes connect --name <NAME> [--expect-elevated]`. `connect` exits 0 when it accepts the server, 3 when the system
  refuses the connection, and 4 when it connects but refuses the server.

- [ ] **Step 1: Write `serve`:** first instance only, remote clients refused, an access list for the current user, and
  with `--elevated-only` a high integrity label that denies reading and writing from below. It checks the client's
  user.
- [ ] **Step 2: Write `connect`:** it opens the pipe, finds the server's process, and compares its user and elevation
  with what it expects before sending a byte.
- [ ] **Step 3: Run the checks,** each a report line with the exit code expected. Elevated programs run over plain SSH
  if Task 1 found it elevated; otherwise the owner starts them:
  - same user, normal to normal: 0
  - normal client to `--elevated-only` server: 3
  - elevated client to `--elevated-only` server with `--expect-elevated`: 0
  - elevated client with `--expect-elevated` to a normal program holding that name: 4
  - a second `serve` on a name in use fails to start
  - the second account to the owner's server: 3 (Windows 10 machine)
- [ ] **Step 4: Show one check can fail:** serve without the access list and label, and record that the second account
  or the normal client now gets in.
- [ ] **Step 5: Commit:** `chore(spike): check named pipe access on Windows`.

### Task 4: A window (Q5)

**Files:**
- Create: `spike/windows/window/src/main.rs`

**Interfaces:**
- Consumes: `report`; `run.sh --desktop`.
- Produces: `window [--raise-test]`.

- [ ] **Step 1: Open an eframe window** with the root `Cargo.toml`'s eframe version and features and its winit patch. It
  draws text, saves a screenshot through eframe after 60 frames, records the graphics adapter and backend, and closes.
- [ ] **Step 2: Run it on both machines.** Look at each screenshot. The virtual machine may have only a software
  adapter; record whether the window still opens.
- [ ] **Step 3: Raise test.** Process A has the focus and lets process B take the foreground; B raises itself. Record
  whether B is in front. Repeat without A's permission and record whether the taskbar button flashes instead.
- [ ] **Step 4: Commit:** `chore(spike): open and raise a window on Windows`.

### Task 5: A Linux terminal through `wsl.exe` (Q6)

**Files:**
- Create: `spike/windows/wslterm/src/main.rs` (Linux), `spike/windows/wslterm/src/lib.rs` (module `frame`),
  `spike/windows/wslhost/src/main.rs` (Windows; uses `frame.rs` through a path dependency on `wslterm`'s library)

**Interfaces:**
- Consumes: `report`.
- Produces: `enum Frame { Data(Vec<u8>), Resize { cols: u16, rows: u16 }, Exit(i32) }`, with
  `fn write_frame(w: &mut impl Write, f: &Frame) -> io::Result<()>` and
  `fn read_frame(r: &mut impl Read) -> io::Result<Frame>`. A frame over 1 MiB is an `InvalidData` error.
- Produces: `wslterm term -- <program> [args…]` (opens a pseudo-terminal and carries it over its own input and output)
  and `wslhost --distro <NAME> <bytes|echo|flood|stall|kill>`.

- [ ] **Step 1: Write three failing tests** for `frame`: each kind survives a round trip; a stream cut inside a frame
  is an `UnexpectedEof` error; a length of 1 MiB + 1 is refused before it is allocated.
- [ ] **Step 2: Implement `frame`** and run `cargo test -p wslterm --lib`. Expected: 3 passed, 0 failed.
- [ ] **Step 3: Write `wslterm`** and build it with `--target x86_64-unknown-linux-musl` on the Linux machine (add the
  target with `rustup target add`). Confirm with `file` that it is static. Try it locally first, without WSL.
- [ ] **Step 4: `bytes`:** send all 256 byte values, then 64 MiB of seeded random data, each way, with the
  pseudo-terminal in raw mode. Compare SHA-256 at both ends.
- [ ] **Step 5: `echo`:** 1,000 single keys to a raw echo program. Report p50, p99 and the maximum, through the pipe and
  through `wsl.exe` in a ConPTY, taking turns so both see the same load.
- [ ] **Step 6: `flood`:** 256 MiB of text through each path, taking turns, three times. Report MiB/s.
- [ ] **Step 7: `stall`:** the program floods and the Windows side reads nothing for 10 s. Memory of `wslterm` and
  `wsl.exe` must grow by less than 16 MiB, and all output must arrive once reading resumes.
- [ ] **Step 8: `kill`:** end `wslhost` by force, then list the distribution's processes. `wslterm` and its shell must
  be gone within 5 s.
- [ ] **Step 9: Run on both machines** and apply the rule for Q6.
- [ ] **Step 10: Commit:** `chore(spike): carry a Linux terminal through wsl.exe`.

### Task 6: Installing the helper and listing distributions (Q7, Q8)

**Files:**
- Modify: `spike/windows/wslhost/src/main.rs` (subcommands `install` and `list`)

**Interfaces:**
- Consumes: `wslterm` built in Task 5.
- Produces: `wslhost --distro <NAME> install <FILE>` and `wslhost list`.

- [ ] **Step 1: `install`** writes the file through `wsl.exe`'s input to `~/.local/share/witty-spike/wslterm`, mode
  0700, by a temporary name and a rename, then runs it and checks its version line and SHA-256. Record how long it
  takes.
- [ ] **Step 2: Replace it while a copy runs.** The running one must keep working and a new start must be the new one.
- [ ] **Step 3: `list`** gives name, ID and WSL version for each distribution. Compare `wsl.exe --list --verbose` with
  the registry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss`). A distribution that was stopped must still be
  stopped afterwards. Record text encoding and how other products' distributions can be told apart.
- [ ] **Step 4: Awkward names.** On the Windows 10 machine, with the owner's word, import a small distribution whose
  name holds a space and `é`, install and start in it, then unregister that one only.
- [ ] **Step 5: First start.** On the Windows 10 machine only, with the owner's word, stop WSL and time `install` and
  the first terminal from cold. Compare with the design's 15 s wait.
- [ ] **Step 6: Clean up:** remove `~/.local/share/witty-spike` from both distributions.
- [ ] **Step 7: Commit:** `chore(spike): install a helper and list distributions`.

### Task 7: Findings

**Files:**
- Modify: `docs/superpowers/spike/2026-12-windows-results.md`, `docs/superpowers/specs/2026-12-22-windows-design.md`
- Delete: `spike/windows/`, this plan

- [ ] **Step 1: Complete the results document:** for Q1 to Q8, the answer, the evidence per machine, and what was NOT
  MEASURED. Name the last commit that holds the spike's code.
- [ ] **Step 2: Bring the owner** the answers to Q2 and Q6 and any design statement the spike disproved, with a
  recommendation for each. Wait for the owner's word before changing a decision in the design.
- [ ] **Step 3: Correct the design:** replace each "the spike decides" with what was decided.
- [ ] **Step 4: Remove** the clone, tasks and files the spike left on both Windows machines. List what was removed.
- [ ] **Step 5: Delete `spike/windows/` and retire this plan** by the rules in `docs/rules/process/specs-and-plans.md`,
  so the branch's net change is documents only.
- [ ] **Step 6: Land** with `scripts/land.sh`, check the printed sha, and remove the worktree and branch.
