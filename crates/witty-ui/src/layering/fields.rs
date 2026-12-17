//! The field ratchet: every `ClientApp` field is written from one file (#212).
//! It finds the struct's fields and the `impl` blocks of the type, then the
//! fields each impl assigns, and fails when two files write the same one.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use super::{block_end, scan_crate, tokens, without_test_code};

/// The names of the fields of `struct <name> { … }` in the tokens `t` (test
/// code already removed): each identifier followed by `:` at the struct's own
/// depth, after its opening brace, a comma, an attribute or a visibility.
fn struct_fields(t: &[&str], name: &str) -> Vec<String> {
    let Some(at) = t.windows(3).position(|w| w[0] == "struct" && w[1] == name) else {
        return Vec::new();
    };
    let Some(open) = t[at..].iter().position(|s| *s == "{").map(|k| at + k) else {
        return Vec::new();
    };
    let end = block_end(t, open);
    let mut fields = Vec::new();
    let mut i = open + 1;
    while i < end.saturating_sub(1) {
        match t[i] {
            "(" | "[" | "{" => i = block_end(t, i),
            s if t.get(i + 1) == Some(&":")
                && s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && matches!(t[i - 1], "{" | "," | "]" | "pub" | ")") =>
            {
                fields.push(s.to_owned());
                i += 2;
            }
            _ => i += 1,
        }
    }
    fields
}

/// The tokens of the `impl` blocks of type `name` in `t` (`impl name {…}`,
/// `impl Trait for name {…}`, with generics or a `where`): only there does
/// `self` mean a `name`, so another type's field of the same name is not one of `name`'s.
fn impl_bodies<'a>(t: &[&'a str], name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if t[i] != "impl" {
            i += 1;
            continue;
        }
        let Some(open) = t[i..].iter().position(|s| *s == "{").map(|k| i + k) else {
            break;
        };
        let end = block_end(t, open);
        let head = &t[i + 1..open];
        let ty = head
            .iter()
            .position(|s| *s == "where")
            .unwrap_or(head.len());
        if head[..ty].last() == Some(&name) {
            out.extend_from_slice(&t[open..end]);
        }
        // An `impl` block, or the item whose `impl Trait` argument this was.
        i = end;
    }
    out
}

/// The index after the place that starts at `self` at `i` (`self.f`, then
/// `.name` steps that are not method calls and `[index]` steps).
pub(super) fn place_end(t: &[&str], i: usize) -> usize {
    let mut j = i + 3;
    loop {
        if t.get(j) == Some(&".")
            && t.get(j + 1)
                .is_some_and(|n| n.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
            && t.get(j + 2) != Some(&"(")
            && t.get(j + 2) != Some(&"::")
        {
            j += 2;
        } else if t.get(j) == Some(&"[") {
            j = block_end(t, j);
        } else {
            return j;
        }
    }
}

/// Whether the tokens at `j`, right after a place, write it: `=` (not `==`
/// or `=>`), an operator assignment (`+=`, `<<=` and the like), or an
/// in-place write (`.take()`, `.replace(`, `.insert(`, `.get_or_insert(`,
/// `.get_or_insert_with(`).
pub(super) fn assigns_at(t: &[&str], j: usize) -> bool {
    const OPS: [&str; 8] = ["+", "-", "*", "/", "%", "^", "&", "|"];
    const IN_PLACE: [&str; 5] = [
        "take",
        "replace",
        "insert",
        "get_or_insert",
        "get_or_insert_with",
    ];
    match (t.get(j), t.get(j + 1), t.get(j + 2)) {
        (Some(&"="), next, _) => !matches!(next, Some(&"=" | &">")),
        // `<<=`, `>>=`.
        (Some(shift @ (&"<" | &">")), Some(again), Some(&"=")) if shift == again => true,
        (Some(op), Some(&"="), next) => OPS.contains(op) && next != Some(&"="),
        (Some(&"."), Some(m), Some(&"(")) => IN_PLACE.contains(m),
        _ => false,
    }
}

/// The fields of `fields` that the tokens `t` assign: `self.f = …`,
/// `self.f.x[i] = …`, an operator assignment (`+=`, `-=`, `|=`, `<<=`,
/// `>>=` and the like), an in-place write on the place (`self.f.x.take()`,
/// `.replace(`, `.insert(`, `.get_or_insert(`, `.get_or_insert_with(`), or
/// `mem::take`, `mem::replace` or `mem::swap` of `&mut self.f…`. A
/// take-and-put-back buffer counts. NOT MEASURED: other method calls
/// (`self.f.push(x)`), a write through a method's result
/// (`self.f.get_mut(k).unwrap().x = …`), and a write through a binding
/// (`let x = &mut self.f; x.y = …`): no token scan can tell those from reads.
fn assigned_fields(t: &[&str], fields: &[String]) -> BTreeSet<String> {
    let field_at = |i: usize| -> Option<&str> {
        (t.get(i) == Some(&"self") && t.get(i + 1) == Some(&"."))
            .then(|| t.get(i + 2).copied())
            .flatten()
            .filter(|f| fields.iter().any(|x| x == f))
    };
    let mut found = BTreeSet::new();
    for i in 0..t.len() {
        if t[i] == "mem"
            && t.get(i + 1) == Some(&"::")
            && t.get(i + 2)
                .is_some_and(|f| matches!(*f, "take" | "replace" | "swap"))
            && t.get(i + 3) == Some(&"(")
        {
            let end = block_end(t, i + 3);
            for k in i + 4..end {
                if t[k - 2..k] == ["&", "mut"]
                    && let Some(f) = field_at(k)
                {
                    found.insert(f.to_owned());
                }
            }
            continue;
        }
        let Some(f) = field_at(i) else { continue };
        if assigns_at(t, place_end(t, i)) {
            found.insert(f.to_owned());
        }
    }
    found
}

/// Every `ClientApp` field is written from one file (#212): each has one
/// owner, a method in that file or a small type of its own, and every
/// other file calls it.
#[test]
fn no_app_field_is_assigned_from_two_files() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (_, read, _) = scan_crate(&src);
    let code = |file: &Path| {
        let text = fs::read_to_string(file).unwrap();
        let all = tokens(&text);
        let (kept, _) = without_test_code(&all);
        kept.into_iter().map(str::to_owned).collect::<Vec<String>>()
    };
    let app = code(&src.join("app.rs"));
    let app: Vec<&str> = app.iter().map(String::as_str).collect();
    let fields = struct_fields(&app, "ClientApp");
    assert!(
        fields.len() >= 60,
        "found {} ClientApp fields, want at least 60: the struct was not read",
        fields.len()
    );
    let mut writers: std::collections::BTreeMap<String, BTreeSet<String>> =
        std::collections::BTreeMap::new();
    let mut files = 0;
    let mut with_impls = 0;
    for file in &read {
        let shown = file.strip_prefix(&src).unwrap_or(file);
        let shown = shown.to_string_lossy().replace('\\', "/");
        if shown != "app.rs" && !shown.starts_with("app/") {
            continue;
        }
        files += 1;
        let toks = code(file);
        let toks: Vec<&str> = toks.iter().map(String::as_str).collect();
        let impls = impl_bodies(&toks, "ClientApp");
        if !impls.is_empty() {
            with_impls += 1;
        }
        for f in assigned_fields(&impls, &fields) {
            writers.entry(f).or_default().insert(shown.clone());
        }
    }
    assert!(
        files >= 30,
        "read {files} window files, want at least 30: the module tree was lost"
    );
    assert!(
        with_impls >= 30,
        "found ClientApp impls in {with_impls} window files, want at least 30: the impl finder \
         no longer matches the tree"
    );
    let shared: Vec<String> = writers
        .iter()
        .filter(|(_, files)| files.len() > 1)
        .map(|(f, files)| format!("{f}: {files:?}"))
        .collect();
    assert!(
        shared.is_empty(),
        "ClientApp fields assigned from more than one file (give each one owner):\n{}",
        shared.join("\n")
    );
}

#[test]
fn the_write_finder_reads_only_the_apps_impls() {
    let fields: Vec<String> = ["focus", "empty", "a"].map(str::to_owned).to_vec();
    let found = |src: &str| -> Vec<String> {
        let t = tokens(src);
        assigned_fields(&impl_bodies(&t, "ClientApp"), &fields)
            .into_iter()
            .collect()
    };
    let mut wrong = Vec::new();
    for (src, want) in [
        // `self` is a ClientApp in its own impls, inherent or of a trait.
        (
            "impl ClientApp { fn f(&mut self) { self.focus = s; } }",
            &["focus"][..],
        ),
        (
            "impl eframe::App for ClientApp { fn f(&mut self) { self.a = 1; } }",
            &["a"],
        ),
        (
            "impl<T> Tr<T> for ClientApp where T: Copy { fn f(&mut self) { self.a = 1; } }",
            &["a"],
        ),
        // Another type's field of the same name is that type's.
        (
            "impl RaiseUi { fn reset(&mut self) { self.focus = F::default(); } }",
            &[],
        ),
        (
            "impl EmptyWindow { fn f(&mut self) -> bool { std::mem::take(&mut self.empty) } }",
            &[],
        ),
        (
            "impl Tr for Vec<ClientApp> { fn f(&mut self) { self.a = 1; } }",
            &[],
        ),
        // A free function's body is no impl's, even one that takes an `impl`.
        (
            "fn g(f: impl FnOnce(&mut ClientApp)) { self.a = 1; }\nimpl ClientApp { fn f(&mut self) { self.empty = e; } }",
            &["empty"],
        ),
    ] {
        let want: Vec<String> = want.iter().map(|s| (*s).to_owned()).collect();
        let got = found(src);
        if got != want {
            wrong.push(format!("{src:?}: got {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_write_finder_tells_a_field_from_its_prefix() {
    let fields: Vec<String> = ["focus", "focused", "events", "a", "b", "terms", "n"]
        .map(str::to_owned)
        .to_vec();
    let found = |src: &str| -> Vec<String> {
        let t = tokens(src);
        assigned_fields(&t, &fields).into_iter().collect()
    };
    let mut wrong = Vec::new();
    for (src, want) in [
        // A field whose name is a prefix of another's.
        (
            "fn f(&mut self) { self.focused = Some(t); }",
            &["focused"][..],
        ),
        ("fn f(&mut self) { self.focus = s; }", &["focus"]),
        ("fn f(&mut self) { self.focus.window = true; }", &["focus"]),
        // Operator assignments, an index and a deref.
        ("fn f(&mut self) { self.a += 1; self.b |= x; }", &["a", "b"]),
        ("fn f(&mut self) { self.n -= 1; }", &["n"]),
        ("fn f(&mut self) { self.terms[&t] = v; }", &["terms"]),
        ("fn f(&mut self) { *self.n = 1; }", &["n"]),
        ("fn f(&mut self) { self.focus.0 = 1; }", &["focus"]),
        // A take-and-put-back buffer, and a swap of two fields.
        (
            "fn f(&mut self) { let e = std::mem::take(&mut self.events); self.events = e; }",
            &["events"],
        ),
        (
            "fn f(&mut self) { mem::swap(&mut self.a, &mut self.b); }",
            &["a", "b"],
        ),
        (
            "fn f(&mut self) { let o = mem::replace(&mut self.focused, None); }",
            &["focused"],
        ),
        // In-place writes: take, replace, insert, get-or-insert.
        (
            "fn f(&mut self) { self.terms.insert(t, v); self.focus.take(); }",
            &["focus", "terms"],
        ),
        ("fn f(&mut self) { let o = self.a.x.replace(1); }", &["a"]),
        ("fn f(&mut self) { self.n.get_or_insert(1); }", &["n"]),
        ("fn f(&mut self) { self.b.get_or_insert_with(g); }", &["b"]),
        (
            "fn f(&mut self) { if let Some(d) = self.focused.take() {} }",
            &["focused"],
        ),
        // Shifts.
        (
            "fn f(&mut self) { self.a <<= 1; self.b >>= 2; }",
            &["a", "b"],
        ),
        // Reads, comparisons and other method calls are not assignments.
        ("fn f(&self) -> bool { self.focused == Some(t) }", &[]),
        (
            "fn f(&self) -> bool { self.a != 1 && self.b <= 2 && self.n >= 3 }",
            &[],
        ),
        ("fn f(&self) -> bool { self.a < b && self.b > c }", &[]),
        (
            "fn f(&mut self) { self.terms.push(t); self.a.taken(); }",
            &[],
        ),
        // NOT MEASURED: a write through a method's result or a binding.
        (
            "fn f(&mut self) { self.terms.get_mut(&t).unwrap().x = 1; }",
            &[],
        ),
        ("fn f(&mut self) { let x = &mut self.a; x.y = 1; }", &[]),
        (
            "fn f(&mut self) { match self.a { A => {} } let g = |x| self.b == x; }",
            &[],
        ),
        (
            "fn f(&mut self) { other.focused = Some(t); self.other = 1; }",
            &[],
        ),
    ] {
        let want: Vec<String> = want.iter().map(|s| (*s).to_owned()).collect();
        let got = found(src);
        if got != want {
            wrong.push(format!("{src:?}: got {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // The struct's own fields, past generics, attributes and visibility.
    let t = tokens(
        "pub struct ClientApp {\n    a: HashMap<TerminalId, (u8, u16)>,\n    /// Doc.\n    #[allow(x)]\n    pub(crate) focus: Box<dyn Fn(u8) -> u8 + Send>,\n    focused: Option<[u8; 3]>,\n}",
    );
    assert_eq!(struct_fields(&t, "ClientApp"), ["a", "focus", "focused"]);
}
