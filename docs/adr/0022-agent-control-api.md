# 0022. Agents message and start each other through a server control API, exposed over MCP

- Status: Accepted (2026-12-30); revised 2026-12-31 (#19, #799)
- Date: 2026-12-08, rewritten 2026-12-30 before it was accepted
- Deciders: owner, Claude session

## Context
Several long-lived agents from different vendors work on parts of one project, and the user carries questions between
them. An agent should also be able to start others, wait for them, read their results and stop them (#136). Design, with
what was tested: `docs/superpowers/specs/2026-12-08-agent-control-design.md`. The server owns every terminal, reads
agent status and knows each agent's session (ADR-0019), so it is the natural owner of both.

## Decision
- **Witty builds messaging between open agents.** Starting agents is a backlog idea that may not be built (#799).
- **MCP is the way in.** `witty-server mcp <adapter-id>` is a stdio MCP server over the control API. There is no
  control CLI.
- **The control API has its own socket:** JSON lines, fields only added, peer user id checked. MCP servers and waiting
  hooks live as long as their agent and outlive Witty upgrades. The window protocol accepts only its own version.
- **Notice, then fetch.** Witty wakes the receiver with fixed text that names no sender and quotes nothing. The agent
  reads the message with a tool. An agent's words never appear as the user's prompt.
- **Each agent is woken by its own mechanism, supplied by its adapter:** `codex queue` for Codex, a waiting
  `asyncRewake` hook for Claude Code. Witty never types a message at a prompt.
- **The adapter identifies the caller:** the terminal's environment for Claude Code, the call's thread id for Codex,
  whose terminals share one server process and its environment. A Claude caller must be a child of the agent Witty sees in
  that terminal.
- **A pair of agents pauses after a set number of messages, and the session asks the user whether to continue,** through
  MCP elicitation in the sender's terminal. The user answers, never the model.
- **Permission prompts belong to the user.** No operation answers one, and a message grants nothing.
- **Witty does not check whether the receiver is idle.** Its status cannot tell for an agent typed by hand, and both
  mechanisms are safe while an agent works or waits at a prompt.
- **Messaging has its own consent, off until given.** It amends ADR-0019: the change can include a vendor's command
  (`claude mcp add`, `codex mcp add`), shown in full, checked by reading the entry back and undone if a later step fails.
  The settings file is compared with the one the question was about before the first command and read again after the last
  one, for the vendor's program can change it too. What Witty adds is the text that the user was shown.
  The waiting hook is a second hook client mode, which prints and exits 2.
- **What cannot be told counts as "no".** Only the agent's own words for "no such entry" mean that there is none; any
  other failure stops the change. The store says that a change is under way before its first command and until its last,
  and the next server takes back what it finds unfinished. A stored yes counts at a start only while the entry, and for
  Claude Code the settings, are what would be set up now. In an upgrade (ADR-0037) the older server's last save names
  its process, and without that save no yes counts. A yes that did not count once stays so until the user gives it again.
- **One change of an agent's configuration at a time, and the user's latest answer wins.** For each kind of agent at
  most one thread runs. An answer that comes meanwhile is kept, a "no" is stored at once, and what is left to do
  follows. No removal begins while the user is asked about that kind: it would change what the question shows.
- **The tools are added globally through that dialog,** never per process: a profile finds them in the user's settings,
  and for Codex a `-c` override takes the session off its shared server. The permission rule names each tool, never
  a wildcard.
- **Witty implements MCP itself,** on `serde_json` with threads and blocking I/O, and checks it against Claude Code and
  Codex each release.
- **If starting agents is built:** the prompt goes through the adapter's launch plan, never typed and never read as a
  flag. Only `spawnable` profiles can be spawned, with the profile's permissions. Live children and depth are capped by settings.
- **Attribution is not a security boundary** against processes of the same user.
- **Replies carry content, not server-side paths,** so a remote client (#137) can use the same API.

## Alternatives considered
- **Typing at the prompt once the agent is idle.** Lost: Witty cannot see a half-typed prompt, and Enter sends both
  together. The message also reads as the user's own words.
- **The full message in the wake-up.** Lost: Codex shows it as the user's prompt, and Claude refused one as coming
  "through a stop hook, not from you".
- **Claude Code's inbox socket.** Lost for now: it is documented, but its message format is not. Revisit when it is.
- **Claude Code channels.** Lost: a research preview that needs a flag on every launch.
- **Leaving Claude to Claude to Claude Code's own messaging.** Lost: it works, but Witty can neither show nor limit it,
  and it does not reach Codex.
- **A secret token per terminal in the environment.** Lost: Codex's shared server would present one terminal's token for
  every Codex, and it was attribution only.
- **Control messages in `witty-protocol`.** Lost: an MCP server from before an upgrade could not talk to the new server.
- **The official Rust MCP SDK (`rmcp`).** Lost: it runs on tokio, which ADR-0011 keeps out of the server, so it would
  need its own binary and dependency tree for a few tools over stdio. Revisit if Witty's MCP surface grows well past that
  (resources, prompts, more servers).
- **Letting the caller pass flags or a permission mode.** Lost: a restricted parent could start an unrestricted child
  without any reviewer seeing it.
- **Letting a parent answer its children's permission prompts.** Lost: the same escalation.
- **A general control CLI** (run, act, stream events). Lost: it has no named use, agents have the MCP tools, and an agent
  could run it from its shell to press what only the user may press.

## Consequences
- Easier: agents of any supported vendor settle questions directly.
- Harder: one waiting process per Claude session, a mechanism to maintain per vendor, and a second socket whose format
  must stay compatible.
- Claude sessions already running when the user consents need one restart to get the tools.
- Messages sent with Claude Code's own tool do not appear in Witty or count towards the limit.
- An agent with no wake mechanism cannot receive messages.
- Must do: track MCP revisions, `codex queue` and `asyncRewake` against each release.

## Revisions

- 2026-12-31 (#136). Decision: added "**What cannot be told counts as "no".**" and "**One change of an agent's
  configuration at a time, and the user's latest answer wins.**" Why: the change is made by several commands and one
  file write, so it can fail or be cut off between them, and an answer can come while it runs or be lost in an upgrade.
  Without these rules messages could be on although the user had said no, or an entry of Witty's could stay behind
  unseen.
- 2026-12-31 (#19, #799). Decision, replaced: "**Messaging between open agents comes first.** Starting agents follows on
  the same API."; "A `witty agent …` CLI follows with v2 CLI control."; "**For starting agents:**". Alternatives: added
  the general control CLI. Consequences, removed: "The v2 CLI and the new-agent dialog reuse the API." Why: the owner cut
  the CLI and made starting agents a backlog idea.
