# Building or publishing the site

Read when changing the site, its pictures or the guides it publishes.

- **Run `bash site/check.sh` before landing.** Use the Node version in `site/.node-version`.
  Keep `scripts/check.sh` independent of Node.
- **Write guides in plain GitHub Markdown.** Link each new guide from `docs/user/README.md` and put it in a
  group in `site/sidebar.mjs`. The prepare step checks both.
- **Retake the pictures with `bash site/captures/capture.sh --bin-dir DIR` using the release's binaries.**
  Keep `HOME` and every XDG directory under one fresh temporary directory. Never connect to the owner's Witty
  or session bus. Focus and send keys only on the private Xvfb the script started. The script refuses `:0`
  even when Xvfb assigns it on a headless machine. Stop only processes whose environment names this run's
  `XDG_RUNTIME_DIR`.
- **Keep version data only in `site/src/data/release.json`.** Copy the file produced by `scripts/package.sh`.
- **Pin every GitHub Action to a full commit SHA.** Enforced by `scripts/tests/site-workflow.test.sh`.
- **Leave enabling GitHub Pages to the owner.**
