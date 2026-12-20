# The public repo

Read when: committing for the first time in a clone, pushing, writing an issue, writing an agent test fixture, or adding
anything borrowed.

## Identity in the owner's checkout

The hooks and landing script enforce the owner's identity. Contributors working in their own forks use their
own identity.

- **Before committing, verify `git config user.name` and `git config user.email` match
  `Ben Page <744035+ben-page@users.noreply.github.com>`.** The `pre-commit` hook checks the email and
  `scripts/land.sh` checks both author and committer emails.
- **Push only histories whose every author and committer email is `744035+ben-page@users.noreply.github.com`.** Enforced by: the `pre-push` hook.
  Bound: `main`'s history carries only that address; a branch started elsewhere may not, and is rewritten
  (`git filter-repo`) before it is pushed; only the owner rewrites history.
- **Install the hooks once per shared clone with `scripts/install-hooks.sh`.** They cover every worktree.
  Re-run the script after a hook changes.

## Public content

- **Put nothing from any employer or private project in the repo or its issues:** no work email, internal hostnames,
  product names, or text copied from private repositories. Ideas may be borrowed; their wording is our own.
- **Write agent transcript and settings fixtures by hand from the format's shape; never copy them from a real
  transcript or settings file.** Why: a real one carries prompts, code, paths and session ids from whatever the agent
  was working on.

## Upstream issues, comments and pull requests

- **Show the owner the full draft and wait for explicit approval before posting outside Witty's repo.**
  Use a sentence for the title. Lead with the problem, expected behaviour and a minimal reproduction.
  Keep the background short and include only what a reviewer needs. Leave out machine-specific details.
- **Wait for the owner to confirm public promotion before asking another project to recognise Witty by name**
  in a detection list or feature table. Upstream bug fixes can go through the usual draft review at any time.
