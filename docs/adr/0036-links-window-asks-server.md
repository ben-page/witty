# 0036. Links: the window asks the server; the engine keeps the folder per mark; file checks and opens run in the window's worker

- Status: Accepted (2026-12-11); revised 2026-12-14 (#254, #410); revised 2026-12-15 (#257, #264, #629, #656); revised 2026-12-17 (#263); revised 2026-12-18 (#682); revised 2026-12-23 (#792); revised 2026-12-28 (HTML browser action and image previews)
- Date: 2026-12-09
- Deciders: owner, Claude session

## Context
Terminal output is full of URLs, file paths with `:line` suffixes, and OSC 8 links that programs send. Witty should
underline a link under a resting pointer, arm it with Ctrl, and open it on Ctrl+click: URLs in the browser, text files
in the editor at the line, media in the desktop's app, folders in the file manager. Design:
`docs/superpowers/specs/2026-12-09-links-and-previews-design.md` (§1 to §6; retired, its last version at 7da71101,
and its previews half is now `docs/superpowers/specs/2026-12-09-previews-design.md`); user guide:
`docs/user/links.md`.

The forces:
- the server owns the grid, the soft-wrap flags, the OSC 8 links, the scrollback and the shell marks; the window sees
  only the rows it was sent (ADR-0001, ADR-0012);
- nothing may block the render loop, the router (ADR-0011) or a PTY read loop, and nothing may cost anything while no
  one points at text;
- a relative path means the folder that was current when its line was printed, not the folder now;
- the desktop opener (`xdg-open`) may run what it is given, and no text from output may ever be executed;
- a remote client (#137) will run windows away from the server, so the files a window checks are the window's.

## Decision
- **The owner's rules for links** (the design's anti-goals, binding on every later change):
  - nothing from output is ever executed: no text from output goes into a shell command line, and scripts,
    executables and `.desktop` files never reach the desktop opener; only `http`, `https` and `file` links open;
  - no wrong file opens silently: where Witty can't know which machine or folder a path belongs to, the path is not
    a link, and the pill always shows the full resolved path;
  - no link text may disguise its target: what opens is shown first, in the pill;
  - no cost when nobody points at text: nothing is added to the frame stream, and no request is sent while the
    pointer is still or off the terminal; Witty looks for a link only under the pointer, never across the screen
    (quick-select hints, #65, is the keyboard way to see every match);
  - nothing blocks the render loop, the router or a PTY read loop;
  - no pop-up on plain hover: it only underlines; the pill and the hand need Ctrl.
- **The window asks the server what is under the pointer.** When the pointer enters a new cell outside the current
  link, the window sends one `LinkAt` (terminal, request id, position); the server answers with exactly one `Link`
  carrying the same id: nothing, or the link's cell ranges and its target. One request is in flight per window; a
  newer one supersedes it; a stale answer is dropped. Nothing is sent while the pointer is still, off the grid, or
  dragging. The server answers from the cell's OSC 8 link first, else runs the pure detector (`witty-core`) on at
  most 16 rows or 4 KiB of the logical line around the pointer; a detected token that runs to an end where that
  window cut the line, or one whose line's first rows have left the scrollback, is not a link, since its cut part
  could name another target. `PROTO_VERSION` is 22; the pair is appended.
- **OSC 8 links live in the engine's interned style.** The link is part of the pen. Interned links are collected as
  rows leave the scrollback, with no count cap and a byte ceiling on held link text; past it a new link prints
  unlinked. Wire runs group by the wire style, so links add nothing to the frame stream.
- **`sandbox:/absolute/path` names a local file path.** Plain text and OSC 8 use the same spelling.
  Strip the lowercase prefix before resolving the absolute path, including any line and column. Require a
  single leading slash and a nonempty path. Reject authorities, relative paths, escapes, query strings and
  fragments. The alias uses the same host, row, file and opener checks as a local file. The desktop never
  receives the custom URI.
- **The engine keeps the folder per prompt mark.** Each mark stores the folder current when it was written (the
  latest OSC 7). A relative path resolves against the nearest mark at or above its line, looked for at most
  10 000 rows up. A file link also needs the mark's host, including a `file:` URL or a `sandbox:` path.
  If the mark or folder is missing, a relative path uses the terminal's current folder (OSC 7, else `/proc`).
  An OSC 7 over 4096 bytes makes the folder unknown.
- **Paths from another machine or a container are not links.** The PTY reader checks the foreground process
  group before each batch of output. The reader and the link query share the program and subcommand list in
  `witty-core/src/elsewhere.rs`. It includes `ssh`, `sftp`, `mosh` and commands such as `docker exec` or
  `kubectl exec`. Commands on local files such as `docker build` and `kubectl apply` keep their paths.
  The reader checks again during a pause to catch short jobs. It keeps a remote verdict through the first batch
  after a change of job, since the PTY may still hold the last writes. That can include the next local prompt.
  Each row printed on during those batches keeps the flag through scrolling, reflow and a server upgrade.
  Erasing the whole row clears the flag. Witty flags `ssh`'s own messages too because they share the same stream.
  The query refuses plain-text paths and local or empty-host `file://` URLs if a remote program is in front, the
  latest OSC 7 names another host, or any row of the run under the pointer is flagged or has a remote host at its
  nearest mark. The window reuses a hover target across all returned runs. Check up to 64 runs in the same way. Search
  backwards for the first mark once, then walk forwards through the runs and gaps.
  Omit a sibling cut at the viewport edge. Once the pointer row leaves the viewport, check only its own run.
  Web URLs stay links. A `file://` URL naming another host is a link that does not open.
  The reader can miss jobs that finish between checks, background jobs and programs hidden behind another
  group leader, including `ssh` inside `tmux`, under a script or later in a pipeline.
- **Hovers and opens run on separate threads in the window's link worker.** A hover's
  `witty-links` thread checks and sniffs the target before the underline shows. Only existing regular files and
  folders qualify. The file reader never reads a FIFO or device. The worker caches facts for 2 s. Hover and
  click checks share four slots for active and stuck filesystem calls, including mount table reads. Each call
  gets up to 1 s. A timeout can take another second to find the mount. Checks resolve symlinks one step at a
  time so a stalled call can identify its mount. Other checks on a known stuck mount fail immediately.
  After the call returns, hovers avoid its path and descendants for 5 s, doubling up to 5 minutes (ADR-0028).
  A late hover result is cached and shown only if the pointer still waits for it. While cooling, a hover can
  reuse the last facts but leaves a previous desktop refusal to the click. A child with no facts stays unlinked.
- **A file click expires 3 s after submission.** The `witty-open` thread checks the file afresh and may retry
  a cooling path. Queueing, disk reads and desktop checks all count toward the limit. Only the open thread
  dispatches an opener or editor, and the window checks expiry again before sending a tab launch. A timeout
  or full pool gives one failure notice. Late checks cannot open anything. The deadline ends at dispatch.
- **Desktop queries for one hover or click share 2 s.** Each thread has two slots for metadata, separate from
  file probes. The budget includes finding and starting `xdg-mime`, reading its output and looking for the app
  name in regular desktop files up to 1 MiB. The initial login query has its own 3 s. A helper still running
  at expiry is killed with its process group. Its slot stays occupied through reaping, even on a dead mount.
  A timeout or busy worker never supplies a cached answer. When the app is unknown the pill can say “Open”
  without naming an app. The app named for a PDF or a media file is the one for the desktop's own type, never the
  one for the type Witty read from its bytes: that one can be wider (`audio/ogg` for `audio/x-vorbis+ogg`) and
  have another app. `xdg-mime` reads the file for it, so while a path cools only a type already known counts.
  A text handoff requires a fresh match between the file type's app and the default text app at click time. Both lookups count toward the same deadline.
- **What opens is decided by `plan_open` in `witty-platform`:** `[links] editor` (`auto` or a template); `auto` tries
  `$VISUAL`, `$EDITOR`, the desktop's text app when the editor table knows it, then the desktop opener. `$VISUAL` and
  `$EDITOR` come from the window's environment; when it has neither (a window started from the desktop, which never ran
  the shell's startup files), the worker asks the login shell once, interactive with no terminal and a 3 s deadline, and
  uses its answer. A template's program word is never filled from output, and the config refuses a template whose
  program is a placeholder, that is a shell running a command string (`sh -c`, `bash -lc`, …), or that holds `{file}`
  inside a larger word; `plan_open` plans the desktop opener for one. A shell running a command string is refused
  wherever it stands in the template (`env sh -c …`), also behind the quoting of `env -S`, and whether its option starts
  with `-` or `+`. After a possible shell name, any later word containing `${` counts as a possible command option.
  A bare `$` counts too when the template names `env` or `uu-env`. A single expansion cannot count as both the
  shell and the option. `{file}` may appear only as a word of its own: bare, `{file}:{line}:{col}`,
  `--option={file}` or `file://{file}`. A word that holds it inside other text (`nvim -c 'e {file}'`, `vim +e{file}`)
  is refused since a program could read the file's name as code. The config says which word and why. Witty can't
  tell when a program runs or evaluates an argument of its own (`watch`, `ssh`, `python -c {file}`), so a template
  for such a program is the user's to write safely. A template runs in a tab when the table knows its program as
  a terminal editor, or when `editor_in_tab` is set.
- **The desktop opener is guarded in layers.** A text file goes to it only with no execute bit, no `#!` start, no
  `.desktop` name, no `[Desktop Entry]` line, and an `xdg-mime query filetype` answer whose default app
  (`xdg-mime query default`, asked afresh) is the default `text/plain` app, whatever its top type: the desktop
  would open it as text anyway. The ordinary text action refuses `text/html` and desktop types even then.
  A media file goes to it only when
  `xdg-mime`'s type has the sniffed kind's top type (`image/`, `audio/`, `video/`), isn't `image/svg+xml`, and the
  name isn't `.desktop`. An unknown type or default app (no `xdg-mime`, a failure, a timeout) refuses. Only `http`,
  `https` and `file` links open; editors still open scripts, as text.
- **Local PNG and JPEG files can open in the side panel.** Ctrl+click and Quick Select use
  `[links] open_image_file_previews`, on by default. The panel worker reads a regular file
  independently of the hover thumbnail and checks its identity through the read. It uses the
  same decoder and resource limits with a separate texture of at most 4,096 pixels per side.
  External opening from either surface still goes through the desktop checks.
- **The source panel alone can request an HTML browser launch.** Hover and link activation keep HTML
  inert. The user sees the full path and a script and network warning before choosing Open in browser.
  The button is consent for this launch. A separate worker request checks for a regular, canonical
  local `.html` or `.htm` file with no execute bits, shebang or desktop entry. Require UTF-8 without
  NUL throughout, with an 8 MiB limit on the full read. Require the desktop type `text/html` and
  matching HTML and HTTPS handler IDs. Check again within the click deadline and reject a change
  of handler or file stamp since the source read. The external browser can run scripts. The desktop
  reopens the path, so a replacement after dispatch can still affect what it loads.
- **PDFs open through the desktop.** Check the PDF version header before testing for text, since the
  first 8 KiB can be ASCII. Require the desktop to agree on `application/pdf` and apply the same execute-bit
  and desktop entry checks as for text. Check again on click.
- **Ctrl+click is Witty's only over an armed link.** Over one, neither the press nor the release reaches a program
  with mouse reporting on; elsewhere the click is reported as before. Shift wins over Ctrl.

## Alternatives considered
- **Links travel with every frame (spec Approach B).** OSC 8 ranges and soft-wrap flags go out with each row and the
  window detects plain paths itself. Lost: bytes and encode work on every frame of every terminal even when no one
  points, a second copy of the line-joining logic, and no view of scrollback the window was not sent.
- **Detection in the window from visible text only (spec Approach C).** Lost: it can't see OSC 8 targets, the
  folder per mark, or the foreground program.
- **OSC 8 links in the cell extras,** as the engine design first planned. Lost: a link covers runs of cells that share
  the pen, which the interned style already deduplicates; extras per cell would repeat the link per cell and need
  their own collection.
- **Resolving relative paths against the current folder only.** Lost: after a `cd`, every path printed earlier would
  resolve to the wrong file, silently.
- **A remote flag on the shell mark.** Some shells send no marks. A long session can evict its first mark
  while its output remains in scrollback.
- **Ranges of remote line numbers.** Live rows can change numbers and numbers do not survive an upgrade.
  A cleared row can keep its number when a shell redraws it locally.
- **A remote flag in the cell style.** This would distinguish parts of a row, but remote blanks would cease
  to be plain blanks and reflow would keep trailing spaces.
- **The router's foreground poll.** It sees output after parsing and can miss a whole `ssh box ls` between
  half-second polls.
- **`stat` and sniff on the server.** Lost: the router must not touch the filesystem for this, and a remote window
  must check its own machine's files.
- **A deny-list for the desktop opener** (refuse script and executable types). Lost: a file whose name gives it
  another type (a polyglot named `.jar`) passed; the allow-list fails closed. A `text/` allow-list let
  `text/x-python` and `text/tcl` through to an interpreter on some desktops, and refused TOML and JSON files the
  desktop opens as text; comparing the type's default app with the text app's does neither.
- **Setting `FORCE_HYPERLINK=1` for children.** Lost: children inherit it and write link escapes into pipes and
  files. Programs get `TERM_PROGRAM=witty` instead (ADR-0030).

## Consequences
- Easier: quick-select hints (#65) can reuse the detector; previews (#155) reuse the worker, the file check and the
  arm state.
- Easier: a remote client (#137) gets links unchanged: the server answers positions, the window checks its own files.
- Harder: one local round trip per new cell under the pointer; the window's link state must drop a hover when the
  text under it changes (its base chars and zero-width chars; style is ignored), when its rows move, or when the
  terminal scrolls, resizes or changes its viewport offset. So an OSC 8 target swapped under the same text keeps the
  old target until the pointer moves; the pill names what opens.
- Harder: without `xdg-mime`, external media opens are unavailable and external text opens require an editor. Text files on
  FAT or NTFS mounts (every execute bit set) need an editor.
- Must do: the follow-ups filed from the plans (#253 to #264, #410, #656, #657), Windows and macOS openers (#435), the
  owner's hand check in a real window (#409), and the upstream request for tools to recognise `TERM_PROGRAM=witty`
  (#277).

## Revisions
- 2026-12-14 (#254, #410): a template can be forced into a tab, and the shell refusal covers a wrapped shell.
  Replaced, in Decision, the "What opens is decided by `plan_open`" bullet's last clause:
  > and the config refuses a template whose program is a placeholder or that is a shell running a command string (`sh -c`, `bash -lc`, …); `plan_open` plans the desktop opener for one.

  Why: the owner ruled (2026-12-14) that `[links] editor_in_tab` runs any template in a tab, and that a shell word
  anywhere in the template, followed by an option holding `c` or `C`, is refused, so `env sh -c …` and
  `sudo bash -lc …` are caught.
- 2026-12-15 (#257, #264): opens have a thread of their own, and a hover outlives a repaint that leaves its text.
  Replaced, in Decision, the "File checks and opens" bullet's first two sentences:
  > File checks and opens run on one worker thread per window. The worker `stat`s and sniffs a file target before the underline shows (cached 2 s; only an existing regular file or folder is a link; a FIFO or device is never opened for reading), checks the file again before opening, runs `xdg-mime` with a 2 s deadline, and makes every spawn.

  Why: an open waited behind a hover's file check stuck on a hung mount (#257); opens now run on `witty-open`.
  Replaced, in Consequences, the "Harder: one local round trip" item's last clause:
  > the window's link state must drop a hover when its rows are redrawn or scrolled.

  Why: `watch` and full-screen programs redraw rows with the same text, which disarmed a still pointer (#264).
- 2026-12-15 (#629): `{file}` is an argument of its own, and a refusal names its reason.
  Replaced, in Decision, the "What opens is decided by `plan_open`" bullet's sentence about what the config refuses:
  > A template's program word is never filled from output, and the config refuses a template whose program is a placeholder or that is a shell running a command string (`sh -c`, `bash -lc`, …); `plan_open` plans the desktop opener for one.

  Why: the owner ruled (2026-12-15) that a template holds `{file}` only as an argument of its own, since a path from
  output put inside a word such as `e {file}` or `+e{file}` is read by the program as code (`|!cmd` in a name runs a
  command in vim). The rule is a whitelist, so it needs no list of special characters. It narrows the shell rule's `$`:
  a word with `$` counts as a shell only with `${`, or when a word names `env` or `uu-env`. `env -S` in uutils coreutils
  expands a bare `$NAME` in releases 0.0.27 through 0.9.0 (read in its source, `parse_unbraced_variable_name`; gone in
  0.10.0, not run), so `env -S '$SHELL -c' {file}` stays refused, while `nvim -c 'cd $HOME' -c e {file}` loads. A
  `${NAME:default}` whose default holds a `/` counts too: what decides is whether the last part of the path comes from
  the `${…}`, so `${X:/bin/sh}` and `${X:/my dir/bash}` are shell words and `${HOME}/bin/nvim` is not. A word is split
  again for its quotes and backslashes too, and `\c` reads as a space, since `env -S` knows them
  (`env -S "s''h" -c {file}` ran its command string with GNU env 9.12). `+c` counts as `-c` does: bash and zsh run its
  command string (zsh also that of `+1c`). Only the letters and digits after the `+` count, and only in a word without a
  space, which those shells refuse; so `sh open.sh +{line}:{col} {file}` and
  `vim '+set nu' '+call cursor({line},{col})' {file}` load (`nu` is a shell's name). Witty builds no list of programs,
  so `watch nvim {file}`, `ssh host nvim {file}`, `python -c {file}` and `env --split-string={file}` still load.
- 2026-12-18 (#682) extends the #629 shell rule in Decision. The previous sentence read

  > A shell running a command string is refused wherever it stands in the template (`env sh -c …`), also behind
  > the quoting of `env -S`, and whether its option starts with `-` or `+`.

  A variable can supply `-c` even when the template spells no option. This also refuses a variable editor
  followed by variable arguments, since both values are unknown when settings load.
- 2026-12-15 (#656): a hover's file reads run on a pool with a deadline.
  Replaced, in Decision, the "File checks and opens" bullet's sentence on the hover's check:
  > A hover's check runs on the worker's `witty-links` thread: it `stat`s and sniffs a file target before the underline shows (cached 2 s; only an existing regular file or folder is a link; a FIFO or device is never opened for reading).

  and its sentence on a helper's deadline:
  > A helper past its deadline is killed with its process group, and its output is read with the same deadline, so a child it left holding the pipe can't stall the worker.

  Why: one file on a hung mount stopped every later hover of its window until the mount answered. The owner ruled
  (2026-12-15) for a pool with a cap and the mount rule the server's git probes follow, over one thread per hover, which
  a pointer crossing a dead mount would pile up. A killed `xdg-mime` could hold the same thread.
- 2026-12-17 (#263). In Decision, the previous rule for paths from another machine or a container read
  > - **Paths from another machine or a container are not links.** When the terminal's OSC 7 names another host, or
  >   its foreground program is `ssh`, `mosh`, `mosh-client` or `et`, or a container or machine entry (`docker`,
  >   `podman` or `nerdctl` `exec`/`run`/`attach`, `kubectl` or `oc` `exec`/`attach`/`run`/`debug`, `toolbox`,
  >   `distrobox`, `lxc` or `incus` `exec`/`shell`, `machinectl shell`, `vagrant ssh`; the list is in `query/link.rs`),
  >   plain-text paths and `file://` URLs with an empty or local host are not links; URLs still are. The same programs
  >   on this machine's files (`docker build`, `kubectl apply`) keep their paths. A `file://` URL naming another host
  >   is a link that does not open.

  Once a remote job exited, its paths could open unrelated local files. Each row now records where its text came from.

- 2026-12-18 (#706). A local document printed as `sandbox:/…` acquired a working directory in plain text
  and an unsupported scheme in OSC 8. Both now give a file target. The earlier mark lookup rule read

  > A relative path resolves against the nearest mark at or above its line, looked for at most
  > 10 000 rows up and only for a plain-text path or a `file:` URL (a web URL needs no folder); if that mark stored no
  > folder, or there is no mark, the server uses the terminal's current folder (OSC 7, else `/proc`).

- 2026-12-18 (#714) extends the mark check to every row that can reuse a file target. Previously a remote mark
  could disable a direct lookup while a nearby local run still highlighted the remote text. This updates the following rule.

  > The query refuses plain-text paths and local or empty-host `file://` URLs if any row of the run under the pointer
  > is flagged, a remote program is in front, or the nearest mark or latest OSC 7 names another host. The window reuses a
  > hover target across all returned runs. Within the 64-run limit, omit other runs of the same file link
  > that touch a flagged row.

- 2026-12-18 (#680, #681). A hung file recheck could hold later opens indefinitely. Starting a helper or
  reading a desktop file could hold later hovers. The deadlines and shared file checks above replace this rule.

  > - **File checks and opens run on the window's link worker, each on a thread of its own.** A hover's check is the job of
  > the worker's `witty-links` thread: it `stat`s and sniffs a file target before the underline shows (cached 2 s; only an
  > existing regular file or folder is a link; a FIFO or device is never opened for reading). The reads themselves run on
  > a pool of at most four threads beside it, each waited for up to 1 s (and as long again for the mount table after a
  > timeout), so a file on a hung mount holds the hovers behind it once. The check resolves the path's symlinks one step
  > at a time, so a hung one names its mount. Until it returns, the other files on that mount are no links, and they are
  > refused at once; after it returns, its own path is refused for a while (the prober's cool-down, ADR-0028). A late
  > answer is cached, and shown if the pointer still waits for that file; a hover goes by its last answer while its path
  > cools down (up to five minutes), so a file on a slow disk stays a link. A desktop refusal kept with that answer is
  > left to the click's own check, since a slow disk can cause it. With all four threads stuck no file is a link until one
  > returns. An open runs on the worker's `witty-open` thread, which checks the file again before opening, so an open
  > never waits behind a hover's check stuck on a hung mount; an open whose own file is on a hung mount still holds the
  > opens after it. The worker runs `xdg-mime` with a 2 s deadline and makes every spawn. A helper past its deadline is
  > killed with its process group and reaped on a thread of its own, as one stuck on a hung mount outlives the kill; its
  > output is read with the same deadline, so a child it left holding the pipe can't stall the worker. The render loop
  > only sends jobs and reads replies.

- 2026-12-23 (#792): Added the PDF rule in Decision. A PDF can look like text or an unsupported binary.
  The existing text and media rules still apply to those types.

- 2026-12-28. Added the browser action and narrowed the wording in Decision, “The desktop opener
  is guarded in layers”. The owner chose the button itself as consent for this separate request.
  > `text/html` and desktop types refuse even then.

- 2027-01-01 (#873): the named app follows the desktop's type. Added, in Decision, in the "Desktop queries" bullet,
  the sentences from "The app named for a PDF or a media file" to "counts". Why: the card named the app of the type
  sniffed from the bytes, and another app opened.
