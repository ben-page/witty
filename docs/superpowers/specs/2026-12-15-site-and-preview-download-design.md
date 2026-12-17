# The Jetty site and the preview download: design

Date: 2026-12-15
Status: Draft, waiting for the owner's approval

Items marked **(call)** were settled by the writing session, not by the owner. Everything else the owner said or picked,
or is a fact about the repo.

## 1. Intent

The owner is about to publish Jetty's first public build, "preview 1". Today a visitor finds a GitHub repo with no
description, no release and an install that needs a Rust toolchain. This work gives them a site that shows what Jetty
does and a file they can download and run.

The owner's words: "make an initial site to promote and demonstrate jetty. keep it clean and professional. will need
additional docs and guides for content"; "hosted on github pages"; "let's just get it ready for downloads. i'll release
preview1 shortly". References: tabby.sh, nimbra.me, flectar.com/mail.

The visitor is someone on Linux who runs coding agents in terminals, probably several at once. In a few seconds they
should see that Jetty tells them which agent needs them. Then they download it, install it without root or Rust, and
have a first agent running from one short guide.

## 2. Goals, non-goals, anti-goals

**Goals**
- A landing page that demonstrates Jetty: the visitor clicks a status and sees the app in that state.
- A download that runs on common Linux distributions from the last few years, with an installer and an uninstaller.
- The existing user guides readable and searchable on the site, plus three new ones (§6).
- Releasing again later means running one script and changing one file.

**Non-goals**
- `.deb`, Flatpak, AppImage, AUR and other packages; an arm64 build; automatic updates. Each gets an issue when this
  spec lands.
- Windows or macOS downloads. The site says both are planned, in that order.
- A blog, a benchmarks page, translations, versioned docs, a custom domain.
- Pointing Help › User Guides at the site. Installed clients keep the GitHub address, so `docs/user/README.md` stays.

**Anti-goals: it fails if**
- the page claims more than Jetty does (§4.4);
- the download fails to start on a distribution the page says it supports;
- a second copy of the guides appears and drifts from `docs/user/`;
- it reads as a template: capital-letter labels over headings, rows of identical cards, gradients for decoration.

## 3. Constraints

- The repo is public: nothing from an employer or a private project, in pictures and example text too. The example
  project is made up.
- Only the owner pushes, changes repository settings, tags and publishes a release.
- An agent never runs an installer against the owner's home folder, and never connects to the owner's running Jetty.
  Installer tests run in a sandboxed `HOME` or a container; screenshots use temporary XDG folders and a private X
  server.
- **The name stays Jetty (owner, 2026-12-16).** ADR-0010 deferred a trademark check to release. The check found JETTY
  registered in the US to the Eclipse Foundation for development software (registration 3654634, active), and the
  Eclipse trademark policy forbids using a project's name in another product's name. The owner chose to ship as Jetty
  knowing this. The site plan records it in ADR-0010 as a revision.
- **A preview may be tagged when the release gate fails (owner, 2026-12-16).** The gate is still run before tagging,
  and each failed gate becomes an issue. Previews make no speed or memory claims. Every other release still needs a
  passing gate. The gate measures its own host build, not the container build people download; for previews that
  difference is accepted. `releasing.md` gains this rule.
- Copy uses Jetty's vocabulary: window, workspace, tab, terminal, session, context, Overview.

## 4. The landing page

### 4.1 Look (owner's pick: "live tabs, amber download button")

The picked mockup is direction C in `.superpowers/site-design/mockup/landing.html` in the primary checkout (untracked,
so the plan carries over the markup and values it needs). Its parts:

```
[icon] Jetty                                        Docs   GitHub
Know which agent              Jetty is a terminal for Linux that shows what each of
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
- **The Download button is the icon's amber, `#f2b54c`, with `#1b1c1f` text. It is the only amber button on the page.**
  "View on GitHub" stays grey.
- The landing page is light only, as drawn. The docs pages offer light and dark. **(call)**
- The top bar has Docs and GitHub. The mockup's "Features" and "Guides" are dropped: the features are on the page
  itself, and the guides are in the docs sidebar. **(call)**

### 4.2 The live tabs

- Four buttons: Needs you (selected at load), Working, Done, Overview. Pressing one changes the picture at once and
  nothing else moves.
- They work by mouse, touch and keyboard, say which is pressed to a screen reader, and each picture has its own
  description. With scripts off, the first picture still shows.
- The other three pictures load after the page is ready, so a press does not wait on the network.
- On a phone, a full window shrinks until its text is unreadable. Narrow screens get their own crops, showing the tab
  bar and the part that matters in each state. **(call)**

### 4.3 Pictures

- Real captures of the preview 1 build with a made-up project. The agent conversations are scripted, and a short caption
  says so: "Screens from Jetty itself. The project and conversations are examples." **(call)**
- The capture scripts are committed under `site/`, so one command retakes the pictures for a later release. Rough
  working versions are in `.superpowers/site-design/captures/` in the primary checkout (untracked; their paths are
  fixed to a temporary folder).
- The window in the mockup's captures has a lot of empty space. The final ones use a smaller window so the text is
  larger on the page.
- The Done picture is taken with the window unfocused, as it looks when you come back from another app: a focused window
  clears Done. **(call)**
- The same scripts make the social preview picture (1200 by 630).

### 4.4 What the copy may claim

- Say plainly that Claude Code is the agent with full support today: status, session titles and the list of commands.
  Other programs get a status when they report one (OSC 7501), ring the bell, send a notification, or run for a while.
  The landing page carries this in one sentence near the first picture or in "See what the agent ran". **(call)**
- "Keeps them running" means through closed windows, and on Linux through a server crash or an **Upgrade…**. It does not
  mean through a reboot or logging out: layouts come back with fresh shells. The page must not blur this.
- No speed or memory claims until the release gate has measured them.
- The footer has the licence (MIT or Apache-2.0), links to issues and the security policy, "Windows and macOS are
  planned", and a line that Claude Code is Anthropic's product and Jetty is not affiliated with Anthropic.

## 5. The download page

"Download preview 1" opens `/jetty/download/`, not the file itself, because the file needs three more steps to be of
use. **(call)** The page has:

- an amber button that downloads the archive, with its size, architecture (x86-64) and SHA-256;
- the commands: check the sum, unpack, `./install.sh`, start Jetty from the app menu;
- what it needs: the oldest supported distributions, a Wayland or X11 session, a Vulkan or OpenGL driver; and for the
  tray icon on GNOME, the extension;
- what a preview means: the author uses it daily, things may change, where to report a problem;
- how to uninstall, and a link to building from source.

The version, tag, archive name, size and sum come from one file, `site/src/data/release.json`. Nothing else on the site
repeats them. The link names the release's tag, because GitHub's "latest release" address skips pre-releases.

## 6. Docs and guides

- **`docs/user/` stays the only copy.** The site build reads those files. They must keep reading well on GitHub, so they
  gain no site-only syntax. The build takes the title from the first heading and turns links between guides, with their
  anchors, into site links. A link to another file in the repo becomes a GitHub link.
- **A broken link or anchor between guides fails the site build.**
- Addresses: `/jetty/docs/` and `/jetty/docs/<file name>/`. The sidebar has two groups: Guides (the new ones and
  Installing) and Reference (the rest). Search is Starlight's built-in one. Each page has an "Edit on GitHub" link.
- Three new guides, each short, task-first, and listed in `docs/user/README.md`:
  1. **`getting-started.md`**: install, open Jetty, start Claude Code, see its status change, answer it, close the
     window and come back.
  2. **`agents-in-worktrees.md`**: run several agents at once, one per git worktree: making the worktrees, a tab for
     each, branch labels and repository colours, the Overview, notifications, workspaces per repo.
  3. **`keep-terminals-running.md`**: what survives a closed window, a crash, an upgrade and a reboot, and what does
     not. It links to the long version in `workspaces.md` and does not repeat it.
- **`install.md` is rewritten around the download**, with installing from a checkout second. `README.md`, and other
  guides that name `scripts/install.sh`, are corrected to match.
- The long guides are not split or rewritten here.

## 7. How the site is built

- **Astro with Starlight, in `site/`** (owner's pick). The landing and download pages are plain Astro pages; Starlight
  renders the docs. Starlight's colours and font are set to match the landing page.
- It is static and outside the Cargo workspace. Node's version and every package are pinned by a lockfile.
- **No requests to other sites, no analytics, no cookies.** Inter is served from the site. **(call)**
- It also has a page-not-found page, a favicon from Jetty's icon, page descriptions and a sitemap.
- **Address: `https://ben-page.github.io/jetty/`.** The address and base path are set in one place, so a domain can be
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

## 8. The download

### 8.1 The packaging script

`scripts/package.sh` builds the four binaries and writes to `target/dist/`:

- `jetty-<version>-x86_64-linux.tar.xz`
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

### 8.2 The archive and its installer

One top folder holds the binaries, the icons, `install.sh`, both licence files, the third-party notices and a short
`README`. `install.sh`:

- installs for the current user, no root: binaries in `~/.local/bin`, the desktop entry and icons under
  `~/.local/share`, reusing `scripts/install-desktop.sh`; **(call)**
- is run again to upgrade, safely while Jetty is running. If a server is running it says so, and what to do next: open
  a new window and choose **Upgrade…** if it is offered; if it is not, the old server keeps running until File ›
  Quit and End Everything, which ends every terminal. Jetty offers **Upgrade…** only when the new build's protocol
  version is higher (`crates/jetty-ui/src/banner.rs`), not for every new build. The guides say the same. Offering it for
  every new build is app work outside this design: an issue, to be closed before preview 2; **(call)**
- warns when `~/.local/bin` is not on `PATH`, or when another `jetty`, such as one from `cargo install`, comes first;
- checks the architecture and glibc before copying anything, and names what is missing;
- `--uninstall` removes exactly what it installed and keeps settings and sessions.

### 8.3 Third-party notices (#77)

The licence texts of every crate linked into the four binaries, and of the bundled fonts, go in one generated file
(cargo-about or similar, a build-time tool only). About a dozen linked crates, `egui` among them, publish no licence
file. For those, the text and copyright line come from the crate's own repository at that version, kept in this repo.
Packaging fails if a crate has neither, so a new dependency cannot ship without its notice. This closes #77. **(call)**

### 8.4 Proof that it works

- The installer has script tests beside the existing ones: install, run again, uninstall, `PATH` warnings, unsupported
  system. They use a sandboxed home.
- Before release, the archive is installed in clean containers. In each, Jetty opens on a virtual display and takes a
  screenshot with a shell prompt in it. Ubuntu 24.04 and 26.04, Debian 13 and current Fedora must pass, or the release
  waits. Ubuntu 22.04 and Debian 12 are tried too; one that fails gets an issue and is left off the download page, which
  names only distributions that passed. **(call)**
- Containers do not cover real GPUs or Wayland desktops. The release notes say what was tried.

## 9. Order of work

Two plans, which can run at the same time:

1. **Packaging:** §8, and the steps in `releasing.md`.
2. **Site:** §4 to §7, with a placeholder `release.json` marked as such.

The rewritten `install.md` and `README.md` (§6) are the site plan's last step and land with the real `release.json`, not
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

## 10. Approaches considered

- **Astro with Starlight (picked).** A custom landing page and full docs (sidebar, search, light and dark) in one
  design. It costs Node and npm in a Rust repo, kept inside `site/`. Recommended because the docs are half of the site.
- **Zola.** One Rust program and no npm, but the docs layout and search would be ours to build and maintain.
- **A hand-written page plus mdBook.** The least tooling, and it reads the guides almost as they are. The docs would
  look like a Rust manual, separate from the landing page.

The owner picked the first. For the look, "The pier" (an illustrated page with the app standing on the icon's jetty) and
"Dusk" (dark, navy, with the picture running off the edge) were mocked up and not picked.

## 11. Left to the builder

File layout inside `site/`, how the guides are loaded (a loader or a copy step), image formats and sizes, the final
wording within §4.4, the container image, the notices tool, and how the tests are arranged.
