# witty-vt: input encoding

Part of the engine doc; index: [witty-vt.md](../witty-vt.md).

## Input encoding

`input/` turns host events into the bytes a program receives. Every encoder is a stateless function that reads the
live `Modes`, `KittyFlags` (and for the mouse the active `ScreenKind`) and appends to `out`. `InputModes`
(`Terminal::input_modes()`) is a copy of those three that encodes without the terminal, and `Terminal`'s own encoders
go through it.

- `mod.rs`: the five entry points, focus, and the newline-mode pass. `seq.rs`: `CSI`/`SS3`/decimal writers.
- `paste.rs`: bracketing and sanitizing. `mouse_report.rs`: tracking filter, button codes, the three encodings,
  alternate scroll (reads tracking level, encoding, DECCKM, 1007 and the screen kind).
- `key.rs`, `mouse.rs`: the public event types; their rustdoc is the host's half of the contract. `keymap.rs`: one
  table row per `NamedKey` (class, legacy form, kitty form).
- `legacy.rs`: xterm key bytes (DECCKM, DECKPAM). `modify_other_keys.rs`: `CSI 27 ; m ; k ~`. `kitty.rs`: the kitty
  keyboard protocol.

**Key pipeline.** With kitty flags set, `kitty::encode` writes the escape-coded keys; a key it does not code falls
back to `legacy::encode`. With no flag, a release produces nothing, then modifyOtherKeys (level 1 or 2) reports what
it covers, then `legacy::encode` writes the rest. Last, if newline mode (LNM) is set, every CR written becomes CR LF.
modifyOtherKeys never runs while a kitty flag is set. `kitty::encode` takes `KittyFlags` and no `&Modes`: it reads no
mode, and the fallback and LNM pass run in `mod.rs`, which holds `&Modes`.

**The host's half.** The encoders are stateless, so the contract lives in `KeyEvent` and `MouseEvent`: send a move
only when the pointer changes cell, put the held button in `Move`, report keypad keys by Num Lock, and give
`Key::Char` the unshifted character.

**Paste** has its markers (`ESC [ 200 ~`, `ESC [ 201 ~`) removed; line breaks become CR, HT is kept, and every other
control (C0, DEL, C1) becomes a space, in one pass: pasted text must not end the bracket or type controls, whether or not the program
asked for brackets. **Paste Raw** (`encode_paste_raw`) keeps every byte, controls and line breaks included, and
removes exactly four forms: `ESC [ 200 ~`, `ESC [ 201 ~`, and the same with U+009B (UTF-8 `c2 9b`) in place of
`ESC [`, in one pass that also removes a marker a removal rebuilds.

**Alternate scroll** (1007) is the one mouse path that reads the active screen: with no tracking, the alternate
screen shown and 1007 set, a wheel press sends one cursor up or down (`SS3` under DECCKM). xterm sends five per
notch (its default `scroll-back(5,line)` binding); here the host sends one press per line it wants scrolled.

**Text without a key** (an IME commit) goes through `encode_text`: with kitty flags 8 and 16 set it is
`CSI 0 ; ; code-points u` with its control characters left out (nothing if none remain); otherwise the text as typed.

**Rulings.** Each is a corpus case in `tools/vt-diff/corpus/05-*.toml` with its quoted source. Alt sends ESC before
the key, as `metaSendsEscape` does; xterm's default sets the eighth bit, which UTF-8 input cannot carry. Without kitty
flags, a key xterm does not encode (media, volume, Print Screen, Pause, modifier and lock keys) sends nothing: programs
get it by asking for the kitty protocol. Under kitty flag 2 alone, F13-F35 and media keys are escape-coded
(`CSI 57376 u`), and Menu keeps `CSI 29 ~`. A wheel release is never reported. A mouse coordinate past the encoding's
limit is sent as `0x00`, xterm's past-end marker: past 223 in the default encoding, past 2015 in UTF-8; SGR has no
limit.
