//! Telling the shared Codex server to read its MCP servers again. `codex app-server proxy` copies bytes to and from it,
//! and the server speaks JSON-RPC in WebSocket messages (RFC 6455), so this is the client's side of those.

use serde_json::{Value, json};

use crate::host::{Heard, Talk};

/// The opening handshake. Its key is no secret, and nothing between the two ends could mistake it: it only has to be 16
/// bytes in base64.
const UPGRADE: &[u8] =
    b"GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
    Sec-WebSocket-Key: d2l0dHktd2l0dHktMTIzNA==\r\nSec-WebSocket-Version: 13\r\n\r\n";
const SWITCHING: &[u8] = b"HTTP/1.1 101";
const END_OF_HEAD: &[u8] = b"\r\n\r\n";
/// Most that is kept of what the server sent and that has no end yet. Its answers are short.
const MAX_WAITING: usize = 1024 * 1024;

const INITIALIZE: u64 = 1;
const RELOAD: u64 = 2;

const TEXT: u8 = 1;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;
/// What the kinds of control frames have in common.
const CONTROL: u8 = 8;
/// The longest body that a control frame may have.
const MAX_CONTROL: usize = 125;

/// The talk: the handshake, `initialize`, and `config/mcpServer/reload`.
#[derive(Default)]
pub(crate) struct Reload {
    /// What came and is not taken yet.
    waiting: Vec<u8>,
    /// The parts so far of a message sent in several.
    message: Vec<u8>,
    upgraded: bool,
}

/// One WebSocket frame, unmasked: only a client masks.
struct Frame {
    last: bool,
    kind: u8,
    body: Vec<u8>,
}

fn unreadable() -> String {
    "Codex's server gave an answer that Witty cannot read".to_owned()
}

/// `body` as one whole client frame. Its mask is zero, which changes nothing: masks guard caches on the way, and there is
/// no way here.
fn frame(kind: u8, body: &[u8]) -> Vec<u8> {
    const LAST: u8 = 0x80;
    const MASKED: u8 = 0x80;
    /// In place of a length: it follows, in two bytes or in eight.
    const TWO: u8 = 0x7e;
    const EIGHT: u8 = 0x7f;
    let mut out = vec![LAST | kind];
    match (u8::try_from(body.len()), u16::try_from(body.len())) {
        (Ok(n), _) if n < TWO => out.push(MASKED | n),
        (_, Ok(n)) => {
            out.push(MASKED | TWO);
            out.extend(n.to_be_bytes());
        }
        _ => {
            out.push(MASKED | EIGHT);
            out.extend((body.len() as u64).to_be_bytes());
        }
    }
    out.extend([0; 4]);
    out.extend(body);
    out
}

fn say(message: &Value) -> Vec<u8> {
    frame(TEXT, message.to_string().as_bytes())
}

/// Takes one whole frame off the front of `from`; `None` if it is not all there yet.
fn take_frame(from: &mut Vec<u8>) -> Result<Option<Frame>, String> {
    let [head, length, rest @ ..] = from.as_slice() else {
        return Ok(None);
    };
    let (head, length) = (*head, *length);
    if length & 0x80 != 0 {
        return Err(unreadable());
    }
    let long = |n: usize| -> Option<u64> {
        let bytes = rest.get(..n)?;
        Some(bytes.iter().fold(0, |sum, b| sum << 8 | u64::from(*b)))
    };
    let (extra, length) = match length {
        126 => (2, long(2)),
        127 => (8, long(8)),
        n => (0, Some(u64::from(n))),
    };
    let Some(length) = length else {
        return Ok(None);
    };
    let length = usize::try_from(length).ok().filter(|n| *n <= MAX_WAITING);
    let length = length.ok_or_else(unreadable)?;
    let (last, kind) = (head & 0x80 != 0, head & 0x0f);
    if kind & CONTROL != 0 && (length > MAX_CONTROL || !last) {
        return Err(unreadable());
    }
    let start = 2 + extra;
    let end = start + length;
    let Some(body) = from.get(start..end) else {
        return Ok(None);
    };
    let frame = Frame {
        last,
        kind,
        body: body.to_vec(),
    };
    from.drain(..end);
    Ok(Some(frame))
}

impl Reload {
    /// Whether the handshake is through; `None` while its answer has no end.
    fn upgrade(&mut self) -> Result<Option<()>, String> {
        let head = self.waiting.windows(END_OF_HEAD.len());
        let Some(end) = head.into_iter().position(|w| w == END_OF_HEAD) else {
            return Ok(None);
        };
        if !self.waiting.starts_with(SWITCHING) {
            return Err(unreadable());
        }
        self.waiting.drain(..end + END_OF_HEAD.len());
        self.upgraded = true;
        Ok(Some(()))
    }

    /// Takes what is there. Gives what to say, and whether it is done.
    fn take(&mut self) -> Result<(Vec<u8>, bool), String> {
        let mut out = Vec::new();
        if !self.upgraded {
            if self.upgrade()?.is_none() {
                return Ok((out, false));
            }
            let client =
                json!({"name": "witty", "title": "Witty", "version": env!("CARGO_PKG_VERSION")});
            out.extend(say(
                &json!({"id": INITIALIZE, "method": "initialize", "params": {"clientInfo": client}}),
            ));
        }
        while let Some(f) = take_frame(&mut self.waiting)? {
            match f.kind {
                PING => out.extend(frame(PONG, &f.body)),
                PONG => {}
                CLOSE => return Err("Codex's server ended the talk".to_owned()),
                // Text, or its next part.
                _ => {
                    self.message.extend(f.body);
                    if self.message.len() > MAX_WAITING {
                        return Err(unreadable());
                    }
                    if !f.last {
                        continue;
                    }
                    let message = std::mem::take(&mut self.message);
                    let message: Value =
                        serde_json::from_slice(&message).map_err(|_| unreadable())?;
                    if Self::answered(&message, &mut out)? {
                        return Ok((out, true));
                    }
                }
            }
        }
        Ok((out, false))
    }

    /// Goes on after `message`, if it is the answer to a request; whether it was the last.
    fn answered(message: &Value, out: &mut Vec<u8>) -> Result<bool, String> {
        // What the server asks or tells by itself is for other clients.
        if message.get("method").is_some() {
            return Ok(false);
        }
        let id = message.get("id").and_then(Value::as_u64);
        if message.get("error").is_some() && id.is_some() {
            return Err("Codex's server refused it".to_owned());
        }
        match id {
            Some(INITIALIZE) => {
                out.extend(say(&json!({"method": "initialized"})));
                out.extend(say(
                    &json!({"id": RELOAD, "method": "config/mcpServer/reload"}),
                ));
                Ok(false)
            }
            Some(RELOAD) => Ok(true),
            _ => Ok(false),
        }
    }
}

impl Talk for Reload {
    fn start(&mut self) -> Vec<u8> {
        UPGRADE.to_vec()
    }

    fn hear(&mut self, said: &[u8]) -> Heard {
        self.waiting.extend_from_slice(said);
        if self.waiting.len() > MAX_WAITING + 16 {
            return Heard::Over(Err(unreadable()));
        }
        match self.take() {
            Ok((_, true)) => Heard::Over(Ok(())),
            Ok((out, false)) => Heard::Say(out),
            Err(why) => Heard::Over(Err(why)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `body` as the server sends it.
    fn from_server(head: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![head];
        match u8::try_from(body.len()) {
            Ok(n) if n < 126 => out.push(n),
            _ => {
                out.push(126);
                out.extend(u16::try_from(body.len()).unwrap().to_be_bytes());
            }
        }
        out.extend(body);
        out
    }

    fn text(message: &str) -> Vec<u8> {
        from_server(0x81, message.as_bytes())
    }

    /// The JSON messages in what the client said.
    fn said(bytes: &[u8]) -> Vec<Value> {
        let mut rest = bytes;
        let mut found = Vec::new();
        while !rest.is_empty() {
            assert_eq!((rest[0], rest[1] & 0x80), (0x81, 0x80), "masked text");
            let short = usize::from(rest[1] & 0x7f);
            let (start, n) = if short == 126 {
                (4, usize::from(u16::from_be_bytes([rest[2], rest[3]])))
            } else {
                (2, short)
            };
            assert_eq!(rest[start..start + 4], [0; 4]);
            let end = start + 4 + n;
            found.push(serde_json::from_slice(&rest[start + 4..end]).unwrap());
            rest = &rest[end..];
        }
        found
    }

    fn hears(r: &mut Reload, bytes: &[u8]) -> Vec<Value> {
        match r.hear(bytes) {
            Heard::Say(out) => said(&out),
            Heard::Over(result) => panic!("over: {result:?}"),
        }
    }

    const ACCEPTED: &[u8] =
        b"HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nsec-websocket-accept: x\r\n\r\n";

    #[test]
    fn the_server_is_asked_to_reload() {
        let mut r = Reload::default();
        assert!(r.start().starts_with(b"GET / HTTP/1.1\r\n"));
        assert!(r.start().ends_with(b"\r\n\r\n"));
        let first = hears(&mut r, ACCEPTED);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0]["method"], "initialize");
        assert_eq!(first[0]["params"]["clientInfo"]["name"], "witty");
        let next = hears(&mut r, &text(r#"{"id":1,"result":{"userAgent":"x"}}"#));
        let methods: Vec<_> = next.iter().map(|m| m["method"].as_str().unwrap()).collect();
        assert_eq!(methods, ["initialized", "config/mcpServer/reload"]);
        assert_eq!(
            hears(&mut r, &text(r#"{"method":"x","id":2}"#)),
            Vec::<Value>::new()
        );
        assert_eq!(
            r.hear(&text(r#"{"id":2,"result":{}}"#)),
            Heard::Over(Ok(()))
        );
    }

    /// Bytes come as they come: one by one, or all at once.
    #[test]
    fn it_does_not_matter_how_the_bytes_are_cut() {
        let long = format!(
            r#"{{"id":1,"result":{{"userAgent":"{}"}}}}"#,
            "x".repeat(300)
        );
        let mut all = [ACCEPTED, &text(&long)].concat();
        // The last answer in two frames, with a ping between.
        all.extend(from_server(0x01, br#"{"id":2,"#));
        all.extend(from_server(0x89, b"hi"));
        all.extend(from_server(0x80, br#""result":{}}"#));
        assert_eq!(Reload::default().hear(&all), Heard::Over(Ok(())));
        let mut r = Reload::default();
        let (last, before) = all.split_last().unwrap();
        for b in before {
            assert!(matches!(r.hear(&[*b]), Heard::Say(_)));
        }
        assert_eq!(r.hear(&[*last]), Heard::Over(Ok(())));
    }

    #[test]
    fn a_ping_is_answered() {
        let mut r = Reload::default();
        hears(&mut r, ACCEPTED);
        let pong = r.hear(&from_server(0x89, b"hi"));
        assert_eq!(
            pong,
            Heard::Say([&[0x8a, 0x82, 0, 0, 0, 0][..], b"hi"].concat())
        );
    }

    /// A ping is echoed, so a long one would have Witty write as much.
    #[test]
    fn a_control_frame_is_short_and_whole() {
        let hears = |head: u8, body: &[u8]| {
            let mut r = Reload::default();
            r.hear(ACCEPTED);
            r.hear(&from_server(head, body))
        };
        for head in [0x89, 0x8a] {
            assert!(matches!(hears(head, &[b'x'; 125]), Heard::Say(_)));
            assert!(matches!(hears(head, &[b'x'; 126]), Heard::Over(Err(_))));
            let part = head & 0x0f;
            assert!(matches!(hears(part, b"x"), Heard::Over(Err(_))), "a part");
        }
        // What comes of one is refused before all of it is there.
        let mut r = Reload::default();
        r.hear(ACCEPTED);
        let long = r.hear(&[0x89, 127, 0, 0, 0, 0, 0, 0x0f, 0, 0]);
        assert!(matches!(long, Heard::Over(Err(_))));
    }

    #[test]
    fn anything_else_ends_it() {
        let fails = |bytes: &[u8]| {
            let mut r = Reload::default();
            matches!(r.hear(bytes), Heard::Over(Err(_)))
        };
        assert!(fails(b"HTTP/1.1 404 Not Found\r\n\r\n"));
        let after = |bytes: &[u8]| fails(&[ACCEPTED, bytes].concat());
        assert!(after(&text(
            r#"{"id":1,"error":{"code":1,"message":"no"}}"#
        )));
        assert!(after(&from_server(0x88, b"")));
        assert!(after(&text("not json")));
        assert!(after(&[0x81, 0x85, 0, 0, 0, 0]), "a masked frame");
        assert!(after(&[0x81, 127, 0, 0, 1, 0, 0, 0, 0, 0]), "too long");
        assert!(fails(&vec![b'x'; MAX_WAITING + 17]));
        assert!(matches!(Reload::default().hear(ACCEPTED), Heard::Say(_)));
    }
}
