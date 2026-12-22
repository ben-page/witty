# witty-vt: scope and ruling principles

Part of the engine doc; index: [witty-vt.md](../witty-vt.md).

## Scope and ruling principles

**What belongs in the engine** (owner-approved):

- **The engine owns everything defined by the terminal's state or protocol:** what the bytes mean, what the screen
  and scrollback hold (with their marks and links), and what the program receives (replies and input encoding).
- **The host owns policy and presentation:** settings, gestures, consent, drawing. Where policy shapes a mechanism,
  the engine takes it as a parameter (the word characters, smart case, which replies are on) instead of leaving the
  mechanism outside.
- So the engine never checks the shell-mark nonce, validates OSC 7501 reports, or asks for clipboard consent: it
  parses and reports, and Witty decides.

A v2 or v3 feature (hyperlinks, styled underlines on the wire, images) attaches through the cell's extras marker, the
interned style and stable positions: nothing may need a new cell format, and no table that cells refer to (styles,
extras, links, image references) may have a fixed cap that drops entries when it fills. OSC 8 hyperlinks live in the
interned style, with a link table that is collected as rows leave and capped in bytes
([ADR-0036](../../adr/0036-links-window-asks-server.md)).

`witty-vt` depends on `thiserror`, `regex-automata`, `base64` for direct graphics transfers,
`flate2` to read the first 24 bytes of a compressed PNG header,
`unicode-segmentation` and `unicode-width` (pinned exactly, so the Unicode version
changes only on purpose) and on nothing else without the owner's approval. It is written from scratch: rio-vt and
alacritty may be read to find what to cover, never copied; a passage ever adapted keeps its source's license notice in
the file.

**Ruling principles** (owner-approved; a corpus case's `principle = N` is this numbering: never renumber). Every
expected value is a ruling. The builder makes it, records it in the case with its sources and the principle it used,
and each change that adds rulings lists them for the owner's review before it lands.
1. **xterm is the reference for what programs rely on.** Witty sets `TERM=xterm-256color`, so programs read xterm's
   terminfo and expect xterm's behavior.
2. **Where xterm deliberately differs from DEC, follow xterm.** Deliberately means documented in ctlseqs, explained in
   a source comment, or chosen by a resource's default. Where they agree, follow them, whatever either engine does.
3. **Where xterm has a limitation or a defect, Witty may fix it** (it does not reflow; it limits titles). A fix must
   not break what xterm's terminfo promises or what vim, tmux, readline or ncurses rely on.
4. **Where xterm is silent:** the protocol's own spec first (kitty keyboard, OSC 133 semantic prompts, OSC 7501,
   synchronized output); then what modern terminals agree on (kitty, Ghostty, WezTerm, foot, tmux); for behavior only
   Witty has (damage, positions, search, marks), the witty-vt design
   (`git show 68540ac:docs/superpowers/specs/2026-12-07-witty-vt-engine-design.md`) and the engine doc
   ([index](../witty-vt.md)).
5. **Security beats compatibility** (no title reports; clipboard reads off by default; paste sanitizing).

## The conformance corpus

`tools/vt-diff/corpus/*.toml` is the engine's behavioral spec (schema: `tools/vt-diff/src/spec/`). Every expected value
is a ruling: `sources` quotes the deciding sentence of a primary source read for the purpose, one per entry (xterm by
snapshot commit), and `principle` is the number above. A value never comes from rio-vt's or alacritty's output; a tmux
run may inform a value, never set it.

`covers` names the inventory keys the case tests. In a grouped v1 Key cell, `·` separates independent keys. Copy each
one the case exercises, including its backticks. For example, `print_crlf` names `CR` and `LF`, leaving `VT` and `FF`
to cases that send them. A parameter range stays one key. Other tiers use the whole cell until promoted.
`uncovered.txt` (regenerate with `cargo run -p vt-diff -- uncovered`) lists v1 keys no case covers.
`not-engine.toml` lists v1 keys tested outside the engine. Adding one is a reviewed change.

`known-failures.toml` names each comparison-engine failure with a reason. Witty-vt has none, so a witty-vt failure
is fixed, never recorded. A step or expectation an engine cannot express counts
as not supported, never a pass. On a rebase conflict, regenerate `uncovered.txt` and keep the union of
`known-failures.toml` minus entries that no longer fail. A new case cites the engine doc's file and section
(`docs/engineering/witty-vt/<file>.md § <section>`) for Witty-only behavior; older cases quote the retired design at
`68540ac`.
Enforced by: `tools/vt-diff/tests/sources.rs` (a quote of a repo file is in that file, and in the section it names).
