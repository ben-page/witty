//! Randomized and hostile-input tests: seeded generators on `rand`, 2000 cases each. A failure
//! names its seed and case; set `WITTY_DBUS_SEED=<n>` to replay or to explore other seeds.
#![allow(clippy::unwrap_used)]

use std::panic::{AssertUnwindSafe, catch_unwind};

use rand::rngs::StdRng;
use rand::{RngExt as _, SeedableRng};
use witty_dbus::testing::encode_body_big_endian;
use witty_dbus::{
    DbusError, MAX_ARRAY, MAX_MESSAGE, MAX_VALUES, Message, Signature, Value, decode_body,
    encode_body,
};

const CASES: usize = 2000;
/// Deepest signature the round trip generates.
const MAX_GEN_DEPTH: usize = 6;

fn seed(default: u64) -> u64 {
    std::env::var("WITTY_DBUS_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

fn sig(s: &str) -> Signature {
    Signature::parse(s).unwrap()
}

/// A generated type: the test's own model, independent of the crate's.
#[derive(Debug, Clone)]
enum Ty {
    Basic(u8),
    Variant,
    Array(Box<Ty>),
    Dict(u8, Box<Ty>),
    Struct(Vec<Ty>),
}

const BASIC: &[u8] = b"ybnqiuxtdsog";

impl Ty {
    fn write(&self, out: &mut String) {
        match self {
            Ty::Basic(c) => out.push(char::from(*c)),
            Ty::Variant => out.push('v'),
            Ty::Array(e) => {
                out.push('a');
                e.write(out);
            }
            Ty::Dict(k, v) => {
                out.push_str("a{");
                out.push(char::from(*k));
                v.write(out);
                out.push('}');
            }
            Ty::Struct(fields) => {
                out.push('(');
                for f in fields {
                    f.write(out);
                }
                out.push(')');
            }
        }
    }

    fn sig(&self) -> String {
        let mut s = String::new();
        self.write(&mut s);
        s
    }
}

fn basic(rng: &mut StdRng) -> u8 {
    BASIC[rng.random_range(0..BASIC.len())]
}

fn gen_ty(rng: &mut StdRng, depth: usize) -> Ty {
    let pick = if depth == 0 {
        rng.random_range(0..6)
    } else {
        rng.random_range(0..10)
    };
    match pick {
        0..=4 => Ty::Basic(basic(rng)),
        5 => Ty::Variant,
        6 | 7 => Ty::Array(Box::new(gen_ty(rng, depth - 1))),
        8 => Ty::Dict(basic(rng), Box::new(gen_ty(rng, depth - 1))),
        _ => Ty::Struct(
            (0..rng.random_range(1..=3))
                .map(|_| gen_ty(rng, depth - 1))
                .collect(),
        ),
    }
}

fn gen_string(rng: &mut StdRng) -> String {
    const SAMPLES: &[char] = &[
        'a', 'Z', '0', ' ', '_', '/', 'é', '日', '🦀', '\u{7f}', '\n', '\u{fffd}',
    ];
    (0..rng.random_range(0..8))
        .map(|_| {
            if rng.random_bool(0.5) {
                SAMPLES[rng.random_range(0..SAMPLES.len())]
            } else {
                // Any scalar value but NUL, which a D-Bus string cannot hold.
                let c: char = rng.random();
                if c == '\0' { 'x' } else { c }
            }
        })
        .collect()
}

fn gen_path(rng: &mut StdRng) -> String {
    const CHARS: &[u8] = b"abcXYZ019_";
    let n = rng.random_range(0..4);
    if n == 0 {
        return "/".into();
    }
    let mut path = String::new();
    for _ in 0..n {
        path.push('/');
        for _ in 0..rng.random_range(1..5) {
            path.push(char::from(CHARS[rng.random_range(0..CHARS.len())]));
        }
    }
    path
}

fn gen_basic_value(rng: &mut StdRng, code: u8) -> Value {
    match code {
        b'y' => Value::Byte(rng.random()),
        b'b' => Value::Bool(rng.random()),
        b'n' => Value::I16(rng.random()),
        b'q' => Value::U16(rng.random()),
        b'i' => Value::I32(rng.random()),
        b'u' => Value::U32(rng.random()),
        b'x' => Value::I64(rng.random()),
        b't' => Value::U64(rng.random()),
        b'd' => {
            let f = f64::from_bits(rng.random());
            Value::F64(if f.is_nan() { 0.5 } else { f })
        }
        b's' => Value::Str(gen_string(rng)),
        b'o' => Value::Path(gen_path(rng)),
        b'g' => {
            let n = rng.random_range(0..3);
            Value::Sig((0..n).map(|_| gen_ty(rng, 2).sig()).collect())
        }
        _ => unreachable!("not a basic code"),
    }
}

/// A random value of type `t`; a variant holds a random type no deeper than `depth`.
fn gen_value(rng: &mut StdRng, t: &Ty, depth: usize) -> Value {
    match t {
        Ty::Basic(c) => gen_basic_value(rng, *c),
        Ty::Variant => {
            let inner = gen_ty(rng, depth.saturating_sub(1));
            Value::Variant(Box::new(gen_value(rng, &inner, depth.saturating_sub(1))))
        }
        // An `ay` is one `Bytes` value, however the generator reaches it.
        Ty::Array(e) if matches!(**e, Ty::Basic(b'y')) => {
            Value::Bytes((0..rng.random_range(0..4)).map(|_| rng.random()).collect())
        }
        Ty::Array(e) => {
            let items = (0..rng.random_range(0..4))
                .map(|_| gen_value(rng, e, depth))
                .collect();
            Value::Array(sig(&e.sig()), items)
        }
        Ty::Dict(k, v) => {
            let entries = (0..rng.random_range(0..4))
                .map(|_| (gen_basic_value(rng, *k), gen_value(rng, v, depth)))
                .collect();
            Value::Dict(sig(&char::from(*k).to_string()), sig(&v.sig()), entries)
        }
        Ty::Struct(fields) => {
            Value::Struct(fields.iter().map(|f| gen_value(rng, f, depth)).collect())
        }
    }
}

/// A random body: up to four complete types, each up to `MAX_GEN_DEPTH` deep, signature within 255 bytes.
fn gen_body(rng: &mut StdRng) -> (Signature, Vec<Value>) {
    loop {
        let types: Vec<Ty> = (0..rng.random_range(0..=4))
            .map(|_| gen_ty(rng, MAX_GEN_DEPTH))
            .collect();
        let text: String = types.iter().map(Ty::sig).collect();
        if text.len() > 255 {
            continue;
        }
        let values = types
            .iter()
            .map(|t| gen_value(rng, t, MAX_GEN_DEPTH))
            .collect();
        return (sig(&text), values);
    }
}

fn gen_message(rng: &mut StdRng, serial: u32) -> Message {
    let mut m = match rng.random_range(0..4) {
        0 => {
            let mut m = Message::method_call("/org/example/Obj", "Frob");
            m.interface = rng.random_bool(0.5).then(|| "org.example.Iface".into());
            m.destination = Some("org.example.Service".into());
            m.no_reply = rng.random();
            m
        }
        1 => Message::method_return(rng.random_range(1..=u32::MAX)),
        2 => Message::error(rng.random_range(1..=u32::MAX), "org.example.Error.Failed"),
        _ => Message::signal("/", "org.example.Iface", "Changed"),
    };
    m.serial = serial;
    if rng.random_bool(0.5) {
        m.sender = Some(":1.7".into());
    }
    let (s, body) = gen_body(rng);
    m.signature = s;
    m.body = body;
    m
}

mod generated;
mod hostile;
