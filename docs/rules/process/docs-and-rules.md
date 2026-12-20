# Docs and rules

Read when changing a rule file, an agent entry point, the standards, an ADR, a user guide or a code comment.

## Where a rule goes

- **Put each text in its one home:** how we work in `docs/rules/process/`; how code is built in
  `docs/engineering/standards.md`; why an expensive decision was made in a new ADR; work for later in an issue.
- **Point developers and assistants to the same [core rules](../core.md) and [task index](../README.md).**
  Keep [README.md](../../../README.md) and [AGENTS.md](../../../AGENTS.md) short, and let
  [CLAUDE.md](../../../CLAUDE.md) import the shared guidance. Put new task links in the index.
- **A changed decision revises its ADR in place, keeping the replaced text; an obsolete one keeps its body and changes
  only its status.** A revision rewrites the body so it reads as the current decision, adds `; revised <date> (#N)` to
  the status line, and adds an entry to a `## Revisions` section at the end: the date, the issue, the replaced text
  quoted verbatim with the section it stood in, and one line on why it changed. An ADR the project no longer follows
  keeps its body untouched and takes the status `Superseded by NNNN (<what>)` when a new ADR replaces it, or
  `Deprecated (<date>): <why, in one line>` when nothing does. `<what>` names the topic in a few words. Why: the ADR
  stays the one place a decision is read, and its record of what changed stays beside it.
  Deliberate: older status lines that say `superseded in part by` or `amended by` stay as written; new ones don't.
- **Records (accepted ADR bodies, specs, results) name the product Witty, also those written before the rename; git
  keeps the old text.** Why: a record naming crates that no longer exist misleads every later session. Deliberate:
  the one exception to `specs-and-plans.md`'s "records stay as written".

## The write rule

- **State the rule, not its story; the story goes in the commit message.**
- **Replace or tighten existing text before adding.** A new rule that overlaps an old one rewrites it.
- **Write a doc as its current state, never a timeline: no "revised on" blocks or "used to" notes.** Git is the
  timeline. A spec or results doc may carry one "as of <date>" line; an ADR keeps its `## Revisions` section.
- **Write each rule as: the rule, one imperative sentence; Why, when it isn't obvious; Bound, a known gap or limit;
  Deliberate, when the design looks wrong and isn't; Rejected, an alternative that must not come back; Enforced by, the
  test, hook or check that holds it.**
- **Never write in a rule file: dates, counts, commit hashes, measurements, or line numbers.** Why: they go stale.
  Measurements belong in results docs.

## User guides

- **Keep `docs/user/README.md` at that path, and list every guide in it.** Why: Help › User Guides opens it on
  GitHub's `main` (`USER_GUIDES_URL` in `crates/witty-ui/src/help.rs`), and installed clients keep that address. A
  guide missing from it is unreachable from the app.
- **Write the guides for both GitHub and the site at `https://ben-page.github.io/witty/docs/`.** A broken link or
  anchor between guides fails the site build.

## Size limits

- **Keep `AGENTS.md`, `CLAUDE.md` and `docs/rules/core.md` within 10 KB together and every other file under `docs/rules/` within 25 KB**
  (`wc -c`). A file at its limit splits by task; never trim a live rule to fit.

## Code comments

- **Write a comment only for what no other file says:** a contract the signature can't show, a trap for the next
  editor, a justified exception pointing at its rule.
- **Never restate a rule, narrate history, or cite task numbers, dates or measurements in a comment.**
- **Fix every comment your change made false, in the same change.**
