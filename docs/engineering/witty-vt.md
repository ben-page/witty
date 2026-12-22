# witty-vt: engine architecture

`crates/witty-vt` is Witty's VT engine: it turns the bytes a program writes into screen state, replies and events, and
turns host input into the bytes the program expects. It is pure: no I/O, threads, clocks or OS calls (standards §1.1);
time arrives as an `Instant`. What it must cover is the inventory ([`vt-inventory.md`](vt-inventory.md)), and the
decision to build it is [ADR-0020](../adr/0020-own-vt-engine.md).

This is the index of the engine doc. Read the one file for your task; a new ruling goes in the file that owns its
topic. Keep each file under 25 KB: one at the limit splits by topic.

| Topic | File |
|---|---|
| What belongs in the engine, its dependencies, the numbered ruling principles, the corpus | [`witty-vt/principles.md`](witty-vt/principles.md) |
| The module map, how a feed and a read run, why it is shaped this way, the invariants | [`witty-vt/architecture.md`](witty-vt/architecture.md) |
| Departures from the DEC parser table, and the bounds on parameters, strings and titles | [`witty-vt/parser.md`](witty-vt/parser.md) |
| Keys, paste, focus, mouse and text as the bytes a program receives | [`witty-vt/input.md`](witty-vt/input.md) |
| Print and string rulings, modes, replies, synchronized updates, resets, cursor and grid operations | [`witty-vt/operations.md`](witty-vt/operations.md) |
| Positions, scrollback, the viewport, screen switches, resize and reflow | [`witty-vt/storage.md`](witty-vt/storage.md) |
| Text, search, spans, and prompt and command marks | [`witty-vt/queries.md`](witty-vt/queries.md) |
| The terminal's state as VT bytes for a handoff, and what is not carried | [`witty-vt/state-writer.md`](witty-vt/state-writer.md) |
| The speed and memory gate against rio-vt, and measuring a fix | [`witty-vt/measuring.md`](witty-vt/measuring.md) |
| The `witty-term` adapter, and input, positions and queries over the wire | [`witty-vt/embedding.md`](witty-vt/embedding.md) |
| Linux rendering, clipboard, hyperlink and protocol results against Terminal Ninja | [`terminal-ninja.md`](terminal-ninja.md) |
