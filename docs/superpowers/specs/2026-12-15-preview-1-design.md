# Preview 1: the rename to Witty, the site and the download: design

Date: 2026-12-15
Status: Approved 2026-12-16

Items marked **(call)** were settled by the writing session, not by the owner. Everything else the owner said or picked,
or is a fact about the repo.

## 1. Intent

The owner is about to publish the product's first public build, "preview 1". Today a visitor finds a GitHub repo with no
description, no release and an install that needs a Rust toolchain. This work renames the product
Witty, then gives them a site that shows what Witty does and a file they can download and run.

The owner's words: "make an initial site to promote and demonstrate jetty. keep it clean and professional. will need
additional docs and guides for content"; "hosted on github pages"; "let's just get it ready for downloads. i'll release
preview1 shortly". References: tabby.sh, nimbra.me, flectar.com/mail.

The visitor is someone on Linux who runs coding agents in terminals, probably several at once. In a few seconds they
should see that Witty tells them which agent needs them. Then they download it, install it without root or Rust, and
have a first agent running from one short guide.

## 2. Goals, non-goals, anti-goals

**Goals**
- A landing page that demonstrates Witty: the visitor clicks a status and sees the app in that state.
- A download that runs on common Linux distributions from the last few years, with an installer and an uninstaller.
- The existing user guides readable and searchable on the site, plus three new ones (§7).
- Releasing again later means running one script and changing one file.

**Non-goals**
- `.deb`, Flatpak, AppImage, AUR and other packages; an arm64 build; automatic updates. Each gets an issue when this
  spec lands.
- Windows or macOS downloads. The site says both are planned, in that order.
- A blog, a benchmarks page, translations, versioned docs, a custom domain.
- Pointing Help › User Guides at the site. Installed clients keep the GitHub address, so `docs/user/README.md` stays.

**Anti-goals: it fails if**
- the page claims more than Witty does (§5.4);
- the download fails to start on a distribution the page says it supports;
- a second copy of the guides appears and drifts from `docs/user/`;
- it reads as a template: capital-letter labels over headings, rows of identical cards, gradients for decoration.

## 3. Constraints

- The repo is public: nothing from an employer or a private project, in pictures and example text too. The example
  project is made up.
- Only the owner pushes, changes repository settings, tags and publishes a release.
- An agent never runs an installer against the owner's home folder, and never connects to the owner's running Witty.
  Installer tests run in a sandboxed `HOME` or a container; screenshots use temporary XDG folders and a private X
  server.
- **The product is renamed Witty before anything is published (§4).**
- **A preview may be tagged when the release gate fails (owner, 2026-12-16).** The gate is still run before tagging,
  and each failed gate becomes an issue. Previews make no speed or memory claims. Every other release still needs a
  passing gate. The gate measures its own host build, not the container build people download; for previews that
  difference is accepted. `releasing.md` gains this rule.
- Copy uses Witty's vocabulary: window, workspace, tab, terminal, session, context, Overview.

## 4. The rename to Witty

### 4.1 The decision (owner, 2026-12-16)

- **Jetty is renamed Witty before preview 1.** ADR-0010 deferred a trademark check to release. The check found JETTY
  registered in the US to the Eclipse Foundation for development software (registration 3654634, active), and the
  Eclipse trademark policy forbids using a project's name in another product's name.
- **Written "Witty" in text and `witty` in code.** Never "WiTTY": that styling is another project's.
- What the check found for Witty: no live US trademark for software in third-party trackers (the US register itself was
  not searched; the owner searches it before tagging). Two small terminal projects share the name, a browser terminal
  for teaching (syssecfsu/witty) and a two-star AI terminal (milesxu/witty); the owner accepted that. `witty` on
  crates.io is an unrelated 2017 crate; Witty publishes no crates.
- **No continuity with Jetty (owner: "continuity isn't important").** Witty reads none of Jetty's folders or settings
  and has no code for moving them.

### 4.2 What changes

Everything in the tree, by one re-runnable script, `scripts/rename-to-witty.sh`, then hand fixes:

- crate, package and tool names (`jetty-core` becomes `witty-core`), Rust identifiers (`jetty_core`, `JettyMode`), and
  file and folder names;
- the programs: `witty`, `witty-server`, `witty-tray`, `witty-keeper`; the hook command `witty-server hook`;
- the app id `witty`, and with it the config, state and runtime folders, the desktop entry, the icon names and the
  window class;
- every `JETTY_*` environment variable, file suffixes such as `.jetty-backup-…`, and names in UI text ("Jetty mode"
  becomes "Witty mode");
- the user guides, rules, standards, ADRs, specs, plans, results, scripts and tests; `scripts/new-worktree.sh` makes
  `witty-<name>` worktrees; `scripts/land.sh`'s lock file;
- **records too: accepted ADR bodies, specs and results are renamed in place**, as an exception to the rules that keep
  records as written (`specs-and-plans.md`, `docs-and-rules.md`), stated once in `docs-and-rules.md`. Git keeps the old
  text. Why: a record naming crates that no longer exist misleads every later session. **(call)**
- the app's GitHub links, to `github.com/ben-page/witty`.

What stays:
- git history, and the text of GitHub issues;
- ADR-0010, revised in place under the repo's rules: its body names Witty, and its Revisions section keeps the Jetty
  text and the trademark finding;
- protocol numbers such as OSC 7501, and every behaviour.

Words that mean the pier, not the product, are reworded by hand, not replaced: ADR-0010's history, the icon's
descriptions, alt text. The plan lists each one.

The traps a blind replace hits, each handled by the plan:
- `Cargo.lock` and `tools/vt-reference/Cargo.lock` are sorted by package name: regenerate both, don't edit them.
- The insta snapshot files are named after their crate (`jetty_ui__…snap`) and are renamed with it.
- The icon PNGs and SVGs change by file name only; no checked-in binary holds the bytes "jetty".
- The open GitHub issues keep their text. `docs/rules/process/tracker.md` gains one line: issues filed before the rename
  name Jetty's crates and programs; read them as Witty's. **(call)**
- The agent memory files that name `jetty` paths, and the capture scripts in `.superpowers/site-design`, are updated
  by the session that lands the rename.

Also: "witty" leaves the word list that names new workspaces (`crates/jetty-core/src/lifecycle/names.rs`), replaced
by another adjective so the list keeps its length and seeded tests keep their shape.

**A new icon, made in another session (owner, 2026-12-16), lands before the rename,** under today's file names
(`assets/icons/jetty.svg`, `jetty-symbolic.svg`, and the PNGs `scripts/export-icons.sh` makes), so the rename renames
it with everything else.

### 4.3 When it lands

The rename touches nearly every file, and a branch started before it cannot be rebased across it without rewriting its
history. **So every other branch lands first, this spec's included, and no plan session runs while the rename does.**
Sessions in flight finish and land; the rename starts from a `main` with no other unlanded branch, and the next sessions
start after it lands. `scripts/rename-to-witty.sh` does the mechanical part of the rename and is deleted in the same
plan, once the hand fixes are done. **(call)**

### 4.4 Proof

- `scripts/check.sh` passes, with its counts.
- `git grep -i jetty` finds only ADR-0010's history, the rename script, and this spec; the plan lists each kept hit.
- The sandboxed install test installs and removes Witty's files under the new names.
- A Witty window opens in the sandbox and takes a screenshot.

### 4.5 The owner's steps

Nothing is needed before the rename lands: Jetty and Witty share no program, folder, socket, desktop entry or hook, so
the installed Jetty keeps running beside the renamed repo. Jetty's hooks in `~/.claude/settings.json` do nothing
outside a Jetty terminal.

After it lands, at a convenient moment:
1. Rename the GitHub repo to `witty`, and point the local remote at it. GitHub redirects the old address, so links in
   earlier builds keep working; never create a new `jetty` repo under the account, which would end that redirect.
2. Install Witty (`scripts/install.sh`). Optionally copy `~/.config/jetty/config.toml` to `~/.config/witty/`; it holds
   nothing named after Jetty.
3. Move your work to Witty windows, then quit Jetty with File › Quit and End Everything. Its terminals end.
4. Uninstall Jetty: `cargo uninstall` the four `jetty-*-app` packages, then delete
   `~/.local/share/applications/jetty.desktop` and the `jetty` icons under `~/.local/share/icons/hicolor`. (The
   checkout's `install.sh --uninstall` now removes Witty, not Jetty.)
5. Optionally delete the hooks whose command contains `jetty-server hook` from `~/.claude/settings.json`.
6. Decide whether to rename the local folders. Claude Code's memory for this project is keyed on the primary checkout's
   path, so a session moves it.

## 5. The landing page

### 5.1 Look (owner's pick: "live tabs, amber download button")

The picked mockup is direction C in `.superpowers/site-design/mockup/landing.html` in the primary checkout (untracked,
so the plan carries over the markup and values it needs). Its parts:

```
[icon] Witty                                        Docs   GitHub
Know which agent              Witty is a terminal for Linux that shows what each of
needs you                     your coding agents is doing, and keeps them running
                              when you close the window.
                              [Download preview 1]  [View on GitHub]
                              Free and open source. For Linux on Wayland or X11.
[● Needs you ] [○ Working   ] [● Done      ] [Overview    ]
+---------------------------------------------------------+
|  large picture of the app in the chosen state           |
+---------------------------------------------------------+
[picture, light colours]      Close the window, keep the work
Keep worktrees straight | See what the agent ran | Use it for everything else
footer
```

- Page `#f6f7f8`, text `#1b1c1f`, secondary text `#4e5157`, all type in Inter. Headline weight 600, tight spacing, left
  aligned. Roomy; areas are separated by space and shade, not lines.
- **The Download button is the icon's amber, `#fdaf46` (the new icon's accent; the mockup used the old icon's `#f2b54c`), with `#1b1c1f` text. It is the only amber button on the page.**
  "View on GitHub" stays grey.
- The landing page is light only, as drawn. The docs pages offer light and dark. **(call)**
- The top bar has Docs and GitHub. The mockup's "Features" and "Guides" are dropped: the features are on the page
  itself, and the guides are in the docs sidebar. **(call)**

### 5.2 The live tabs

- Four buttons: Needs you (selected at load), Working, Done, Overview. Pressing one changes the picture at once and
  nothing else moves.
- They work by mouse, touch and keyboard, say which is pressed to a screen reader, and each picture has its own
  description. With scripts off, the first picture still shows.
- The other three pictures load after the page is ready, so a press does not wait on the network.
- On a phone, a full window shrinks until its text is unreadable. Narrow screens get their own crops, showing the tab
  bar and the part that matters in each state. **(call)**

### 5.3 Pictures

- Real captures of the preview 1 build with a made-up project. The agent conversations are scripted, and a short caption
  says so: "Screens from Witty itself. The project and conversations are examples." **(call)**
- The capture scripts are committed under `site/`, so one command retakes the pictures for a later release. Rough
  working versions are in `.superpowers/site-design/captures/` in the primary checkout (untracked; their paths are
  fixed to a temporary folder).
- The window in the mockup's captures has a lot of empty space. The final ones use a smaller window so the text is
  larger on the page.
- The Done picture is taken with the window unfocused, as it looks when you come back from another app: a focused window
  clears Done. **(call)**
- The same scripts make the social preview picture (1200 by 630).

### 5.4 What the copy may claim

- Say plainly that Claude Code is the agent with full support today: status, session titles and the list of commands.
  Other programs get a status when they report one (OSC 7501), ring the bell, send a notification, or run for a while.
  The landing page carries this in one sentence near the first picture or in "See what the agent ran". **(call)**
- "Keeps them running" means through closed windows, and on Linux through a server crash or an **Upgrade…**. It does not
  mean through a reboot or logging out: layouts come back with fresh shells. The page must not blur this.
- No speed or memory claims until the release gate has measured them.
- The footer has the licence (MIT or Apache-2.0), links to issues and the security policy, "Windows and macOS are
  planned", and a line that Claude Code is Anthropic's product and Witty is not affiliated with Anthropic.

## 6. The download page

"Download preview 1" opens `/witty/download/`, not the file itself, because the file needs three more steps to be of
use. **(call)** The page has:

- an amber button that downloads the archive, with its size, architecture (x86-64) and SHA-256;
- the commands: check the sum, unpack, `./install.sh`, start Witty from the app menu;
- what it needs: the oldest supported distributions, a Wayland or X11 session, a Vulkan or OpenGL driver; and for the
  tray icon on GNOME, the extension;
- what a preview means: the author uses it daily, things may change, where to report a problem;
- how to uninstall, and a link to building from source.

The version, tag, archive name, size and sum come from one file, `site/src/data/release.json`. Nothing else on the site
repeats them. The link names the release's tag, because GitHub's "latest release" address skips pre-releases.

## 7. Docs and guides

- **`docs/user/` stays the only copy.** The site build reads those files. They must keep reading well on GitHub, so they
  gain no site-only syntax. The build takes the title from the first heading and turns links between guides, with their
  anchors, into site links. A link to another file in the repo becomes a GitHub link.
- **A broken link or anchor between guides fails the site build.**
- Addresses: `/witty/docs/` and `/witty/docs/<file name>/`. The sidebar has two groups: Guides (the new ones and
  Installing) and Reference (the rest). Search is Starlight's built-in one. Each page has an "Edit on GitHub" link.
- Three new guides, each short, task-first, and listed in `docs/user/README.md`:
  1. **`getting-started.md`**: install, open Witty, start Claude Code, see its status change, answer it, close the
     window and come back.
  2. **`agents-in-worktrees.md`**: run several agents at once, one per git worktree: making the worktrees, a tab for
     each, branch labels and repository colours, the Overview, notifications, workspaces per repo.
  3. **`keep-terminals-running.md`**: what survives a closed window, a crash, an upgrade and a reboot, and what does
     not. It links to the long version in `workspaces.md` and does not repeat it.
- **`install.md` is rewritten around the download**, with installing from a checkout second. `README.md`, and other
  guides that name `scripts/install.sh`, are corrected to match.
- The long guides are not split or rewritten here.

## 8. How the site is built

- **Astro with Starlight, in `site/`** (owner's pick). The landing and download pages are plain Astro pages; Starlight
  renders the docs. Starlight's colours and font are set to match the landing page.
- It is static and outside the Cargo workspace. Node's version and every package are pinned by a lockfile.
- **No requests to other sites, no analytics, no cookies.** Inter is served from the site. **(call)**
- It also has a page-not-found page, a favicon from Witty's icon, page descriptions and a sitemap.
- **Address: `https://ben-page.github.io/witty/`.** The address and base path are set in one place, so a domain can be
  added later.
- **A GitHub Actions workflow builds and publishes** when `main` is pushed with a change to the site, the guides or the
  icons, and when started by hand. It has only the permissions Pages needs, and every action is pinned to a commit.
  Astro's telemetry is turned off.
- **The site is not published before there is something to download.** While `release.json` is the placeholder, the
  workflow builds and checks but does not publish. After that, it refuses to publish if the download link does not
  answer, and a failed build leaves the last good site up. **(call)**
- `scripts/check.sh` does not need Node. A site change runs `site/`'s own check (types, build, links) by hand before
  landing. `scripts/land.sh` is unchanged, so a change under `site/` still runs the Rust gate. **(call)**
- Records: an ADR for the site (static Astro build outside the workspace, `docs/user/` as its source), a row in the
  rules index, and a line in `docs-and-rules.md` that the guides are published on the site.

## 9. The download

### 9.1 The packaging script

`scripts/package.sh` builds the four binaries and writes to `target/dist/`:

- `witty-<version>-x86_64-linux.tar.xz`
- the same name with `.sha256`
- a `release.json` to copy into `site/src/data/`
- the debug symbols in a separate archive, kept by the owner, so a crash report from the stripped binaries can be read.

Requirements:
- **It builds in a container with an older glibc.** The owner's installed `jetty` needs glibc 2.44, which Ubuntu 24.04
  (2.39) does not have. Target: glibc 2.35 or older, which covers Ubuntu 22.04 and Debian 12. The base image is pinned.
  **(call)**
- It uses podman or docker, the toolchain pinned in `rust-toolchain.toml`, the lockfile, and one build per app, as the
  release rules require.
- It refuses a tree with uncommitted changes, and takes the version from the workspace's `Cargo.toml`.
- The binaries are stripped (measured: about 357 MB before, 37 MB after, under 10 MB compressed) and hold no path from
  the build machine's home folder.
- It never tags, uploads or installs, so an agent may run it.

### 9.2 The archive and its installer

One top folder holds the binaries, the icons, `install.sh`, both licence files, the third-party notices and a short
`README`. `install.sh`:

- installs for the current user, no root: binaries in `~/.local/bin`, the desktop entry and icons under
  `~/.local/share`, reusing `scripts/install-desktop.sh`; **(call)**
- is run again to upgrade, safely while Witty is running. If a server is running it says so, and what to do next: open
  a new window and choose **Upgrade…** if it is offered; if it is not, the old server keeps running until File ›
  Quit and End Everything, which ends every terminal. Witty offers **Upgrade…** only when the new build's protocol
  version is higher (`crates/witty-ui/src/banner.rs`), not for every new build. The guides say the same. Offering it for
  every new build is app work outside this design: an issue, to be closed before preview 2; **(call)**
- warns when `~/.local/bin` is not on `PATH`, or when another `witty`, such as one from `cargo install`, comes first;
- checks the architecture and glibc before copying anything, and names what is missing;
- `--uninstall` removes exactly what it installed and keeps settings and sessions.

### 9.3 Third-party notices (#77)

The licence texts of every crate linked into the four binaries, and of the bundled fonts, go in one generated file
(cargo-about or similar, a build-time tool only). About a dozen linked crates, `egui` among them, publish no licence
file. For those, the text and copyright line come from the crate's own repository at that version, kept in this repo.
Packaging fails if a crate has neither, so a new dependency cannot ship without its notice. This closes #77. **(call)**

### 9.4 Proof that it works

- The installer has script tests beside the existing ones: install, run again, uninstall, `PATH` warnings, unsupported
  system. They use a sandboxed home.
- Before release, the archive is installed in clean containers. In each, Witty opens on a virtual display and takes a
  screenshot with a shell prompt in it. Ubuntu 24.04 and 26.04, Debian 13 and current Fedora must pass, or the release
  waits. Ubuntu 22.04 and Debian 12 are tried too; one that fails gets an issue and is left off the download page, which
  names only distributions that passed. **(call)**
- Containers do not cover real GPUs or Wayland desktops. The release notes say what was tried.

## 10. Order of work

Three plans. The rename runs first, alone (§4.3); then the other two can run at the same time:

0. **Rename:** §4.
1. **Packaging:** §9, and the steps in `releasing.md`.
2. **Site:** §5 to §8, with a placeholder `release.json` marked as such.

The rewritten `install.md` and `README.md` (§7) are the site plan's last step and land with the real `release.json`, not
before. `main` is pushed for other reasons, and GitHub and Help › User Guides would otherwise point at a download that
does not exist. **(call)**

The plans meet at the archive name, the `release.json` fields (`version`, `label`, `tag`, `archive`, `size`, `sha256`),
and the installer's commands, all fixed here. The final screenshots are taken last, from the preview 1 commit.

**The owner's steps at release**, written into `releasing.md`:
1. Set the version and land it. Suggested: version `0.1.0-preview.1`, tag `v0.1.0-preview.1`, shown as "preview 1".
   **(call)**
2. On that commit, run the release gate (`releasing.md` steps 3 to 6) and record it in `docs/releases/<version>.md`.
   File an issue for each failed gate; for a preview, go on.
3. Run `scripts/package.sh`, tag, and publish a GitHub pre-release with the archive and its sum.
4. Land the real `release.json`, the final screenshots, and the rewritten `install.md` and `README.md`.
5. Once only: set Pages to publish from GitHub Actions, and fill in the repo's description and website.
6. Push `main`, and check the live download.

## 11. Approaches considered

- **Astro with Starlight (picked).** A custom landing page and full docs (sidebar, search, light and dark) in one
  design. It costs Node and npm in a Rust repo, kept inside `site/`. Recommended because the docs are half of the site.
- **Zola.** One Rust program and no npm, but the docs layout and search would be ours to build and maintain.
- **A hand-written page plus mdBook.** The least tooling, and it reads the guides almost as they are. The docs would
  look like a Rust manual, separate from the landing page.

The owner picked the first. For the look, "The pier" (an illustrated page with the app standing on the icon's jetty) and
"Dusk" (dark, navy, with the picture running off the edge) were mocked up and not picked.

## 12. Left to the builder

File layout inside `site/`, how the guides are loaded (a loader or a copy step), image formats and sizes, the final
wording within §5.4, the container image, the notices tool, and how the tests are arranged.
