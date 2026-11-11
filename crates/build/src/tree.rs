//! The second layer of hashing: each definition's syntax tree, with positions and comments
//! left out, so reformatting, editing comments and moving code around change no hash.

use std::fmt::{Debug, Write as _};

use fennec_blake3::{Hash, Hasher};
use fennec_syntax::{Item, Module};

/// What starts a position in a tree's debug text.
const SPAN: &str = "Span { start: ";

/// The syntax tree of a definition, hashed without its positions: its debug text with every
/// `Span { start: .., end: .. }` written as just `Span`, hashed as it's written rather than
/// made into a string and copied without them first.
pub fn tree_hash(tree: &impl Debug) -> Hash {
    let mut stripped = Stripped::default();
    // Writing into a hash can't fail.
    let _ = write!(stripped, "{tree:?}");
    stripped.finish()
}

/// Debug text, hashed as it's written, with its positions left out. Text inside string literals
/// is left alone, so two different strings never look the same.
#[derive(Default)]
struct Stripped {
    hasher: Hasher,
    /// What's kept but not hashed yet, so it's hashed in pieces rather than a character at a time.
    kept: String,
    in_string: bool,
    escaped: bool,
    /// In a position, which ends at its `}`.
    skipping: bool,
    /// How much of `SPAN` was just written, held back until it's known whether it starts one.
    matched: usize,
}

impl Stripped {
    fn keep(&mut self, text: &str) {
        self.kept.push_str(text);
        if self.kept.len() >= 4096 {
            self.hasher.update(self.kept.as_bytes());
            self.kept.clear();
        }
    }

    /// Keeps what was held back as maybe the start of a position, which it isn't.
    fn let_go(&mut self) {
        if let Some(held) = SPAN.get(..self.matched) {
            self.keep(held);
        }
        self.matched = 0;
    }

    fn add(&mut self, c: char) {
        if self.skipping {
            self.skipping = c != '}';
            return;
        }
        if self.in_string {
            self.in_string = self.escaped || c != '"';
            self.escaped = !self.escaped && c == '\\';
            self.keep(c.encode_utf8(&mut [0; 4]));
            return;
        }
        if SPAN.get(self.matched..).is_some_and(|rest| rest.starts_with(c)) {
            self.matched += c.len_utf8();
            if self.matched == SPAN.len() {
                self.keep("Span");
                self.matched = 0;
                self.skipping = true;
            }
            return;
        }
        // Only its first character starts `SPAN` again, so one that doesn't go on with it may
        // start it, and what was held back is kept as it is.
        self.let_go();
        if SPAN.starts_with(c) {
            self.matched = c.len_utf8();
            return;
        }
        self.in_string = c == '"';
        self.keep(c.encode_utf8(&mut [0; 4]));
    }

    fn finish(mut self) -> Hash {
        self.let_go();
        self.hasher.update(self.kept.as_bytes());
        self.hasher.finalize()
    }
}

impl std::fmt::Write for Stripped {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        text.chars().for_each(|c| self.add(c));
        Ok(())
    }
}

/// Every definition in a module and the hash of its tree, keyed by what it is and its name:
/// `def main`, `def Enemy.take_damage`, `struct Enemy`, `test "it works"`, `from std.math
/// import Vec3`. A type's methods
/// are keyed on their own, so changing a method doesn't change the type's hash.
pub fn definitions(module: &Module) -> Vec<(String, Hash)> {
    let mut found = Vec::new();
    for item in &module.items {
        item_definitions(item, &mut found);
    }
    found
}

/// What `definitions` finds in one item.
pub(crate) fn item_definitions(item: &Item, found: &mut Vec<(String, Hash)>) {
    {
        match item {
            Item::Function(function) => found.push((format!("def {}", function.name), tree_hash(function))),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                let kind = match item {
                    Item::Struct(_) => "struct",
                    Item::Enum(_) => "enum",
                    _ => "error",
                };
                let fields = (&def.name, &def.fields, &def.cases);
                found.push((format!("{kind} {}", def.name), tree_hash(&fields)));
                for method in &def.methods {
                    found.push((format!("def {}.{}", def.name, method.name), tree_hash(method)));
                }
            }
            Item::Interface(interface) => {
                found.push((format!("interface {}", interface.name), tree_hash(interface)));
            }
            // An extension's methods are the type's, keyed like the ones in its declaration.
            Item::Extend(extension) => {
                for method in &extension.methods {
                    found.push((format!("def {}.{}", extension.name, method.name), tree_hash(method)));
                }
            }
            Item::TypeAlias { name, .. } => found.push((format!("type {name}"), tree_hash(item))),
            Item::Const { name, .. } => found.push((format!("const {name}"), tree_hash(item))),
            Item::Import(import) => {
                let module = import.module.join(".");
                let key = if import.names.is_empty() {
                    format!("import {module}")
                } else {
                    format!("from {module} import {}", import.names.join(", "))
                };
                found.push((key, tree_hash(import)));
            }
            Item::Test(test) => {
                let word = if test.bench { "bench" } else { "test" };
                found.push((format!("{word} \"{}\"", test.name), tree_hash(test)));
            }
            Item::Stmt(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::{SPAN, Stripped, tree_hash};

    /// A tree's debug text with every `Span { start: .., end: .. }` written as just `Span`, as
    /// it was worked out before it was hashed as it's written. `Stripped` hashes the same.
    fn without_positions(debug: &str) -> String {
        let mut out = String::with_capacity(debug.len());
        let mut in_string = false;
        let mut escaped = false;
        let mut skipping = false;
        for (at, c) in debug.char_indices() {
            if skipping {
                skipping = c != '}';
                continue;
            }
            if in_string {
                in_string = escaped || c != '"';
                escaped = !escaped && c == '\\';
            } else if c == '"' {
                in_string = true;
            } else if debug.get(at..).is_some_and(|rest| rest.starts_with(SPAN)) {
                out.push_str("Span");
                skipping = true;
                continue;
            }
            out.push(c);
        }
        out
    }

    /// The hash of `debug` as `Stripped` gives it, written in pieces of `size` characters.
    fn stripped(debug: &str, size: usize) -> fennec_blake3::Hash {
        let mut stripped = Stripped::default();
        let chars: Vec<char> = debug.chars().collect();
        for piece in chars.chunks(size) {
            let _ = stripped.write_str(&piece.iter().collect::<String>());
        }
        stripped.finish()
    }

    #[test]
    fn positions_go_but_strings_stay() {
        assert_eq!(
            without_positions("Stmt { span: Span { start: 3, end: 9 }, s: \"Span { start: 1 }\" }"),
            "Stmt { span: Span, s: \"Span { start: 1 }\" }"
        );
        assert_eq!(
            without_positions("\"a\\\"Span { start: 1 }\" Span { start: 2, end: 3 }"),
            "\"a\\\"Span { start: 1 }\" Span"
        );
        assert_eq!(without_positions("\"\\\\\" Span { start: 2, end: 3 }"), "\"\\\\\" Span");
    }

    /// Hashing debug text as it's written gives what hashing it without its positions did,
    /// however the text is split as it's written.
    #[test]
    fn a_tree_hashes_as_its_text_without_positions_did() {
        let texts = [
            "Stmt { span: Span { start: 3, end: 9 }, s: \"Span { start: 1 }\" }",
            "\"a\\\"Span { start: 1 }\" Span { start: 2, end: 3 }",
            "\"\\\\\" Span { start: 2, end: 3 }",
            "SSpan { start: 1, end: 2 } SpanSpan { start: 4, end: 5 }",
            "Span { star Span { start: 7, end: 8 } Span {",
            "é Span { start: 1, end: 2 } ü \"Span\" Spa",
            "",
        ];
        for text in texts {
            let expected = fennec_blake3::hash(without_positions(text).as_bytes());
            for size in [1, 2, 3, 7, 100] {
                assert_eq!(stripped(text, size), expected, "{text:?} in pieces of {size}");
            }
        }
        let program = "def greet(name: str) -> str:\n    \"Span { start: 1 } and \\\" {name}\"\n\n\
                       struct Point:\n    x: int\n\n    def norm(self) -> int:\n        self.x * self.x\n";
        let module = fennec_syntax::parse(program).unwrap();
        for item in &module.items {
            let expected = fennec_blake3::hash(without_positions(&format!("{item:?}")).as_bytes());
            assert_eq!(tree_hash(item), expected, "{item:?}");
        }
    }
}
