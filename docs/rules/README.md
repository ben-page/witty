# Rules index

Start with the [core rules](core.md), then read the guidance for your task. For project status, check
`gh issue list` and [current plans](../superpowers/plans/). The [product spec](../superpowers/specs/2026-12-04-agent-terminal-design.md)
describes what we're building.

| Working on… | Read |
|---|---|
| starting work, committing, rebasing, removing a worktree | [process/branches-and-worktrees.md](process/branches-and-worktrees.md) |
| landing a branch on `main` | [process/landing.md](process/landing.md) |
| filing, starting or closing work | [process/tracker.md](process/tracker.md) |
| launching a branch build, taking screenshots or testing keyboard input | [process/gui-checks.md](process/gui-checks.md) |
| preparing a release, packaging the download, installing, running the windowed gates | [process/releasing.md](process/releasing.md) |
| building or publishing the site | [process/site.md](process/site.md) |
| writing, executing or retiring a spec or plan | [process/specs-and-plans.md](process/specs-and-plans.md) |
| changing a rule file or this index | [process/docs-and-rules.md](process/docs-and-rules.md) |
| commit identity, pushing, public text or upstream work | [process/public-repo.md](process/public-repo.md) |
| writing code: architecture, Rust, tests, performance, security | [`docs/engineering/standards.md`](../engineering/standards.md) |
| a decision that is expensive to reverse | [`docs/adr/`](../adr/) (template `0000-template.md`) |

## Product decisions

| Working on… | Start here |
|---|---|
| new UI | Let the owner choose a mockup before building. Follow [product spec §7.10](../superpowers/specs/2026-12-04-agent-terminal-design.md) for spacing and stable layouts and [chrome colour roles](../adr/0058-the-chromes-colours-are-perceptual-roles.md) for new surfaces. |
| desktop comparisons | `zellij terminal` means the desktop app. Compare its tray, notifications and attention inbox when evaluating [Overview](../user/notifications-and-tray.md). |
| agent integration | [Adapter and consent rules](../adr/0019-agent-adapters-and-consent.md). Show the proposed change and get consent before writing another tool's settings. |
| terminal behaviour | [Witty's own engine](../engineering/witty-vt.md) and [inventory](../engineering/vt-inventory.md). Treat differences with [reference engines](../adr/0059-reference-engines-outside-the-workspace.md) as leads to investigate. |
| wire changes | [Wire format and version bumps](../adr/0012-feedback-tuned-push-protocol.md) and [compatibility from 1.0](../adr/0029-protocol-versions-from-1-0.md). Until the first stable release, keep `SUPPORTED_PROTOS` at `[PROTO_VERSION]`. |
| Windows behaviour | Ask the owner for access to a Windows test session when the [cross-build](../../scripts/check.sh) can't verify runtime behaviour. |
