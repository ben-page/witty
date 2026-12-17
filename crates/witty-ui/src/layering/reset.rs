//! The reset scan: the window's `reset` (in `app/session.rs`) names no part of
//! a component's field; it replaces the whole field or calls its owner's
//! method.

use std::fs;
use std::path::Path;

use super::fields::{assigns_at, place_end};
use super::{block_end, tokens, without_test_code};

/// The body of the first `fn <name>` in the tokens `t`, inside its braces.
fn fn_body<'a, 'b>(t: &'b [&'a str], name: &str) -> Option<&'b [&'a str]> {
    let at = t.windows(2).position(|w| w == ["fn", name])?;
    let open = at + t[at..].iter().position(|s| *s == "{")?;
    Some(&t[open + 1..block_end(t, open) - 1])
}

/// The places in `body` (a method's tokens) that name a part of a field
/// rather than the whole field: any `self.a.b…` (a field step after the
/// field), whether written, read or called on (`self.a.b.clear()`); a
/// write in place to `self.a[i]`; and a `&mut self.a…` taken anywhere but
/// as a whole field handed first to `mem::take`, `mem::replace` or
/// `mem::swap` (`let x = &mut self.a; x.b = …` writes `a`'s field through a
/// local). NOT MEASURED: a write through a method's result
/// (`self.a.get_mut(k)`) and a `ref mut` pattern.
fn component_fields(body: &[&str]) -> Vec<String> {
    let ident = |s: &&str| s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
    let mut found = Vec::new();
    for i in 0..body.len() {
        let place = |k: usize| {
            body.get(k) == Some(&"self")
                && body.get(k + 1) == Some(&".")
                && body.get(k + 2).is_some_and(ident)
        };
        if body[i..].starts_with(&["&", "mut"]) && place(i + 2) {
            let end = place_end(body, i + 2);
            let handed = i >= 4
                && body[i - 1] == "("
                && matches!(body[i - 2], "take" | "replace" | "swap")
                && body[i - 4..i - 2] == ["mem", "::"];
            if end > i + 5 || !handed {
                found.push(format!("&mut {}", body[i + 2..end].concat()));
            }
        } else if place(i) && (i == 0 || body[i - 1] != "mut") {
            let end = place_end(body, i);
            // A `.name` step among the place's steps (the others are `[…]`).
            let mut field_step = false;
            let mut j = i + 3;
            while j < end {
                if body[j] == "." {
                    field_step = true;
                    j += 2;
                } else {
                    j = block_end(body, j);
                }
            }
            if field_step || (end > i + 3 && assigns_at(body, end)) {
                found.push(body[i..end].concat());
            }
        }
    }
    found
}

#[test]
fn reset_names_no_component_field() {
    let mut wrong = Vec::new();
    for (src, want) in [
        // A component's field, written in place.
        (
            "fn reset(&mut self) { self.scratch.has_keyboard = false; }",
            &["self.scratch.has_keyboard"][..],
        ),
        (
            "fn reset(&mut self) { self.a.b[i] += 1; self.c[k] = v; self.d.e.take(); }",
            &["self.a.b[i]", "self.c[k]", "self.d.e"],
        ),
        // Through a local `&mut`: the field is the component's all the same.
        (
            "fn reset(&mut self) { let x = &mut self.a; x.b = 1; }",
            &["&mut self.a"],
        ),
        (
            "fn reset(&mut self) { if let Some(x) = &mut self.a.b { x.c = 1; } }",
            &["&mut self.a.b"],
        ),
        (
            "fn reset(&mut self) { let p = std::mem::take(&mut self.a.b); }",
            &["&mut self.a.b"],
        ),
        // A component's field named at all: read, called on or borrowed.
        (
            "fn reset(&mut self) { self.a.b.clear(); let n = self.c.d; f(&self.e.g.h); }",
            &["self.a.b", "self.c.d", "self.e.g.h"],
        ),
        (
            "fn reset(&mut self) { if self.a.b.is_some() { self.c[k].d.e(); } }",
            &["self.a.b", "self.c[k].d"],
        ),
        // Whole fields, method calls and a whole field taken: none.
        (
            "fn reset(&mut self) { self.a = A::default(); self.b.clear(); self.n += 1; \
             let e = std::mem::take(&mut self.p).end(); self.q.reset(); \
             self.r.extend(self.m.reset()); self.f(E { sep: None, ..e }); \
             if !self.mode.is_on() { self.end(); } self.o = None; let v = self.c[k]; }",
            &[],
        ),
    ] {
        let t = tokens(src);
        let body = fn_body(&t, "reset").unwrap_or_default();
        let got = component_fields(body);
        if got != want {
            wrong.push(format!("{src:?}: got {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // The window's own `reset`.
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app/session.rs");
    let text = fs::read_to_string(&file).unwrap();
    let all = tokens(&text);
    let (code, _) = without_test_code(&all);
    let body = fn_body(&code, "reset").expect("app/session.rs has `fn reset`");
    assert!(
        body.len() > 50,
        "reset's body is {} tokens: the function was not read",
        body.len()
    );
    let writes = component_fields(body);
    assert!(
        writes.is_empty(),
        "reset names part of a field (replace the whole field or call its owner's method): {writes:?}"
    );
}
