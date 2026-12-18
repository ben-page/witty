//! Lightweight, line-local syntax colours. Use the patch's path headers for the language.
//! Hunk gaps hide lexical state, so never carry a quote or comment across a line.

use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) enum Ink {
    Keyword,
    Literal,
    Number,
    Comment,
}

pub(super) struct Token {
    pub span: Range<usize>,
    pub ink: Ink,
}

#[derive(Clone, Copy)]
pub(super) enum Language {
    Slash,
    Hash,
    Sql,
    Json,
}

impl Language {
    pub(super) fn path(name: &str) -> Option<Self> {
        let ext = name.trim_end_matches(['\t', '"']).rsplit_once('.')?.1;
        if ext.len() > 12 {
            return None;
        }
        match ext.to_ascii_lowercase().as_str() {
            "rs" | "c" | "h" | "cpp" | "cc" | "hpp" | "cs" | "java" | "kt" | "swift" | "go"
            | "ts" | "tsx" | "js" | "jsx" | "jsonc" | "mjs" | "php" | "scala" | "dart" => {
                Some(Self::Slash)
            }
            "py" | "rb" | "sh" | "zsh" | "bash" | "fish" | "pl" | "toml" | "yml" | "yaml"
            | "ps1" | "ini" => Some(Self::Hash),
            "sql" => Some(Self::Sql),
            "json" => Some(Self::Json),
            _ => None,
        }
    }

    fn keyword(self, word: &str) -> bool {
        if matches!(self, Self::Sql) {
            return [
                "select", "from", "where", "group", "by", "join", "as", "on", "and", "or", "order",
                "create", "table", "update", "set", "insert", "into", "delete", "null",
            ]
            .iter()
            .any(|k| word.eq_ignore_ascii_case(k));
        }
        if matches!(self, Self::Json) {
            return matches!(word, "true" | "false" | "null");
        }
        matches!(
            word,
            "as" | "async"
                | "await"
                | "break"
                | "case"
                | "class"
                | "const"
                | "continue"
                | "def"
                | "default"
                | "do"
                | "dyn"
                | "else"
                | "end"
                | "enum"
                | "except"
                | "export"
                | "extern"
                | "false"
                | "False"
                | "fn"
                | "for"
                | "from"
                | "func"
                | "function"
                | "if"
                | "impl"
                | "import"
                | "in"
                | "interface"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "new"
                | "None"
                | "null"
                | "package"
                | "private"
                | "pub"
                | "public"
                | "ref"
                | "return"
                | "self"
                | "static"
                | "struct"
                | "switch"
                | "throw"
                | "trait"
                | "true"
                | "True"
                | "try"
                | "type"
                | "unsafe"
                | "use"
                | "var"
                | "where"
                | "while"
                | "with"
                | "yield"
        )
    }

    fn comment(self, bytes: &[u8]) -> bool {
        match self {
            Self::Slash => bytes.starts_with(b"//"),
            Self::Hash => bytes.starts_with(b"#"),
            Self::Sql => bytes.starts_with(b"--"),
            Self::Json => false,
        }
    }

    pub(super) fn tokens(self, body: &str, base: usize, result: &mut Vec<Token>) {
        let bytes = body.as_bytes();
        let mut i = 0;
        // A pathological density of tiny tokens should cost colour, never text.
        while i < bytes.len() && result.len() < 200_000 {
            let start = i;
            let c = bytes[i];
            let ink = if self.comment(&bytes[i..]) {
                i = bytes.len();
                Ink::Comment
            } else if matches!(self, Self::Slash | Self::Sql) && bytes[i..].starts_with(b"/*") {
                i += 2;
                while i < bytes.len() && !bytes[i..].starts_with(b"*/") {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                Ink::Comment
            } else if matches!(c, b'\'' | b'"' | b'`') {
                i += 1;
                while let Some(&ch) = bytes.get(i) {
                    i += 1;
                    if ch == c {
                        break;
                    }
                    if ch == b'\\' && i < bytes.len() {
                        i += 1;
                    }
                }
                Ink::Literal
            } else if c.is_ascii_alphanumeric() || c == b'_' {
                i += 1;
                while bytes
                    .get(i)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                {
                    i += 1;
                }
                if c.is_ascii_digit() {
                    Ink::Number
                } else if self.keyword(&body[start..i]) {
                    Ink::Keyword
                } else {
                    continue;
                }
            } else {
                i += 1;
                continue;
            };
            result.push(Token {
                span: (base + start)..(base + i),
                ink,
            });
        }
    }
}
