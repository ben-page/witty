# 0064. Application responsibilities

- Status: Accepted
- Date: 2026-12-18
- Deciders: owner

## Context

The [process architecture](../superpowers/specs/2026-12-04-agent-terminal-design.md#5-architecture) separates
windows from the server. Each executable must also manage its own lifetime. The keeper, for instance, has to know
which server owns a terminal when a server exits during an upgrade (ADR-0050, ADR-0055). Its table makes that
decision without making an OS call. A rule limiting apps to wiring alone would exclude both that table and the
port implementations allowed by ADR-0056.

## Decision

An app under `apps/` chooses and composes services. It may also handle startup and shutdown, supervise processes
and implement ports. This includes parsing arguments, setting up logging and signals, acquiring locks and
listeners, launching and reaping children, and translating process or protocol results for a port's caller.

Keep product behavior in `crates/`. For example, `witty-tray` decides whether to notify the user. The tray app
connects the service to the desktop. During a server upgrade the responsibilities divide as follows.

- `witty-ui` decides which upgrade to offer. The client app implements `UpgradePort` by querying the keeper,
  running the starter and translating its exit status.
- The server app starts the new process through the keeper and supplies locks and listeners. `witty-server`
  handles the transfer of workspace and terminal state and what happens to a session if the transfer fails.
- The keeper app pairs the processes, tracks ownership of the held terminals and supervises the children.
  Its process table stays with that supervision. It has no say in which workspace a window shows.

## Alternatives considered

- **Move supervision into a separate keeper crate.** This would expose the table and its process interfaces
  across a crate boundary for a single application. The keeper's library already tests them in isolation.
- **Give the client and server a shared keeper client.** They share wire types in `witty-protocol`. A window
  asks about servers and runs a starter. The server registers terminals and receives descriptors. A common
  socket helper would still leave each app responsible for its own role, deadlines and process lifetime.

## Consequences

The UI can test upgrade offers with a fake `UpgradePort`. The client app tests the starter's exit codes, and
the keeper tests ownership after a failed upgrade without linking `witty-server`. Dependencies still point
inward, and the platform and UI thread rules in the engineering standards still apply.
