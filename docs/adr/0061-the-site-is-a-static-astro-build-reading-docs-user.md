# 0061. The site is a static Astro build reading `docs/user/`

- Status: Accepted; revised 2026-12-17 (#715)
- Date: 2026-12-17
- Deciders: owner, Codex session

## Context
Witty needs a landing page, a download page and searchable guides that share one design on GitHub Pages.
Help › User Guides already opens the guides on GitHub. Readers there and on the site need the same instructions.
See [the preview design, §8](../superpowers/specs/2026-12-15-preview-1-design.md#8-how-the-site-is-built).

## Decision
Build a static site with Astro and Starlight in `site/`, outside the Cargo workspace. Astro renders the landing
and download pages. Starlight provides the guides, sidebar and search. Pin Node in `site/.node-version` alone
and the packages in `site/package-lock.json`.

Keep the only copy of the guides in `docs/user/`. At build time the prepare step takes each title from the first
heading and writes a gitignored Starlight page. A remark plugin rewrites Markdown links. Check links and anchors
against the generated HTML.

The pages make no requests to other sites and use no analytics or cookies. Serve the site's variable Inter font
unmodified with its SIL OFL 1.1 licence. The app never ships this font, so it stays off
[ADR-0024's list](0024-bundled-asset-licences.md).

GitHub Actions builds and checks the site and publishes only from `main`. While `site/src/data/release.json`
contains placeholder data, publish the guides and a landing page that says “Coming soon”. Omit the download page.
With real release data, include the download page and publish only after the tested systems are listed and
both the archive and its checksum are reachable.

## Alternatives considered
- **Zola** avoids npm but leaves the docs layout and search to us.
- **A hand-written landing page and mdBook** need little tooling but give the guides a separate design.
- **A custom loader** would tie guide preparation to Starlight internals.
- **A regex link rewrite** could change examples inside code blocks. The Markdown tree distinguishes links from code.

## Consequences
Node and npm enter a Rust repository, confined to `site/`. Contributors run `bash site/check.sh` separately.
`scripts/check.sh` still needs no Node. A site change still runs the Rust gate when it lands.

## Revisions

### 2026-12-17 (#715)

The guides can help people building Witty from source while the first release is still being tested.

Replaced in **Decision**

> GitHub Actions builds and checks the site even with placeholder data. Publish from `main` only when
> `site/src/data/release.json` describes a real release and both the archive and its checksum are reachable.
