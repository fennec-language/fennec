//! Completion: what can be written where the cursor is. After `object.`, the members of the
//! object's type; after a `.` with nothing before it, enum cases; anywhere else, the names in
//! scope there, the program's top-level names, the builtins and the keywords.
//!
//! While someone types, the program seldom parses: `point.` is half an expression. So the text
//! is mended first. After a dot, the dot, what's typed after it and a call or index right after
//! that are taken out, which leaves the object on its own; an object that starts its statement is
//! given to `_`, since a value left unused doesn't check. Anywhere else, what's typed becomes a
//! placeholder name. The mended
//! program is loaded like any other, and the walk go to definition makes finds the names in
//! scope at the placeholder, or the expression that ends at the dot. When the mended program
//! checks, that expression's type says which members it has; when it doesn't, every member of
//! the program's own types is a candidate, as go to definition does.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use fennec_check::Type;
use fennec_kit::{Entry, Overlay};
use fennec_syntax::{FnDef, Generic, Import, Item, Module, Sources, Span, TypeDef};

use crate::declaration::doc_comment;
use crate::definition::around;
use crate::json::Json;
use crate::library::library;
use crate::text;
use crate::typed;

/// What takes the place of the word being typed, so the program parses.
const PLACEHOLDER: &str = "completing_here_";

/// The words the language keeps, with those that are keywords only where a statement or a
/// declaration starts.
const KEYWORDS: [&str; 40] = [
    "and",
    "as",
    "assert",
    "bench",
    "break",
    "case",
    "const",
    "continue",
    "def",
    "elif",
    "else",
    "enum",
    "error",
    "except",
    "export",
    "extend",
    "fail",
    "False",
    "for",
    "from",
    "if",
    "import",
    "in",
    "interface",
    "is",
    "match",
    "mut",
    "None",
    "not",
    "or",
    "pass",
    "ref",
    "return",
    "shared",
    "struct",
    "test",
    "True",
    "while",
    "with",
    "yield",
];

/// The protocol's numbers for the kinds of completion.
const METHOD: usize = 2;
const FUNCTION: usize = 3;
const FIELD: usize = 5;
const VARIABLE: usize = 6;
const CLASS: usize = 7;
const INTERFACE: usize = 8;
const MODULE: usize = 9;
const ENUM: usize = 13;
const KEYWORD: usize = 14;
const ENUM_MEMBER: usize = 20;
const CONSTANT: usize = 21;
const STRUCT: usize = 22;

/// What the word at the cursor is.
#[derive(Clone, Copy)]
enum Completing {
    /// A member of the object before the dot at this offset.
    Member { dot: usize },
    /// An enum case, after a dot with no object.
    Case,
    /// What's written above a function or a field, after its `@`.
    Annotation,
    /// A name.
    Name,
}

/// The serialization hooks, `Serializable.serialize` and `Deserializable.deserialize`, which code
/// the compiler writes calls by name and a program hardly ever does, so they'd only crowd what's
/// offered after a dot, as on every `str`. They're offered once three letters or more of one are
/// typed.
const HOOKS: [&str; 2] = ["serialize", "deserialize"];

/// Methods a program never calls after a dot: `x.len()` is refused, and written `len(x)`, as `abs(x)`
/// and `str(x)` are.
const AS_FUNCTIONS: [&str; 3] = ["len", "abs", "str"];

/// What's offered at byte `offset` of `text`, without the serialization hooks after a dot until
/// three letters or more of one are typed, and whether the editor should ask again as more is
/// typed: only while what's typed could still become a hook's first three letters, so typing
/// anything else doesn't ask again for each letter.
pub(crate) fn without_hooks(items: Vec<Json>, text: &str, offset: usize) -> (Vec<Json>, bool) {
    let Some((start, _, Completing::Member { .. })) = completing(text, offset) else { return (items, false) };
    let typed = text.get(start..offset).unwrap_or("");
    let shown = |label: &str| !HOOKS.contains(&label) || (typed.len() >= 3 && label.starts_with(typed));
    let before = items.len();
    let kept: Vec<Json> =
        items.into_iter().filter(|item| item.get("label").and_then(Json::as_str).is_none_or(shown)).collect();
    let more = kept.len() < before && HOOKS.iter().any(|hook| hook.starts_with(typed));
    (kept, more)
}

/// Whether an object can end in `ch`, before the dot of a member: `find(name)?.hp` has a `?` there.
pub(crate) fn ends_an_object(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | ')' | ']' | '}' | '"' | '\'' | '?')
}

/// What the end of a line is in.
#[derive(PartialEq, Eq)]
enum Within {
    Code,
    /// A text's own words, not the `{value}` of an f-string.
    Words,
    Comment,
}

/// A text a scan of a line is in, as its quote and whether it's an f-string, or a `{` of one, with
/// how many brackets of its own are open in it.
enum In {
    Words(char, bool),
    Value(usize),
}

/// What of `line` is code, leaving out comments and the words of texts, and what its end is in.
fn code_in(line: &str) -> (String, Within) {
    let mut code = String::new();
    let mut within: Vec<In> = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match (within.last_mut(), ch) {
            (Some(In::Words(..)), '\\') => {
                chars.next();
            }
            (Some(In::Words(quote, _)), _) if ch == *quote => {
                within.pop();
            }
            // `{{` is a `{` in the words.
            (Some(In::Words(_, true)), '{') if chars.next_if_eq(&'{').is_none() => within.push(In::Value(0)),
            (Some(In::Words(..)), _) => {}
            (_, '#') => return (code, Within::Comment),
            (_, '"' | '\'') => {
                let holds_values = code.ends_with('f')
                    && !code.trim_end_matches('f').ends_with(|ch: char| ch.is_alphanumeric() || ch == '_');
                within.push(In::Words(ch, holds_values));
            }
            (Some(In::Value(0)), '}') => {
                within.pop();
            }
            (inside, _) => {
                if let Some(In::Value(open)) = inside {
                    *open += usize::from(ch == '{');
                    *open -= usize::from(ch == '}');
                }
                code.push(ch);
            }
        }
    }
    let end = if matches!(within.last(), Some(In::Words(..))) { Within::Words } else { Within::Code };
    (code, end)
}

/// The word being typed at `offset`, as where it starts and ends, and what it is. None in a
/// comment or a text's words.
fn completing(text: &str, offset: usize) -> Option<(usize, usize, Completing)> {
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let before = text.get(..offset)?;
    let line = before.rsplit('\n').next().unwrap_or(before);
    if code_in(line).1 != Within::Code {
        return None;
    }
    let typed: usize = before.chars().rev().take_while(|ch| word(*ch)).map(char::len_utf8).sum();
    let start = offset - typed;
    let rest: usize = text.get(offset..)?.chars().take_while(|ch| word(*ch)).map(char::len_utf8).sum();
    let kind = match text.get(..start)?.strip_suffix('.') {
        Some(object) if object.ends_with(ends_an_object) => Completing::Member { dot: start - 1 },
        Some(_) => Completing::Case,
        None if text.get(..start)?.ends_with('@') => Completing::Annotation,
        None => Completing::Name,
    };
    Some((start, offset + rest, kind))
}

/// The text with the word being typed mended, in each way it might parse, the closest to what's
/// written first, each with how far that moved the dot, or the start of the placeholder. After a
/// dot, the word and a call or index right after it come out with the dot, so `x = text.sp|lit(",")`
/// reads `x = text`; an object that starts its statement is given to `_`, as `_ = names`.
///
/// A line still being written, as `if text.`, `stdout.print(na` or `[unit for unit in units if un`,
/// is finished: the brackets it leaves open are closed, and a block's head gets its `:` and a body.
/// One that still can't parse becomes the object or the placeholder alone, given to `_`.
fn mended(text: &str, start: usize, end: usize, kind: Completing) -> Option<Vec<(String, usize)>> {
    let (from, to, written) = match kind {
        Completing::Member { dot } => {
            let object = object_start(text, dot);
            (object, past_group(text, end), text.get(object..dot)?)
        }
        // It stands above what it's for on a line of its own, which goes.
        Completing::Annotation => {
            let line = text.get(..start)?.rfind('\n').map_or(0, |newline| newline + 1);
            let below = text.get(end..)?;
            let below = below.get(below.find('\n').unwrap_or(below.len())..)?;
            return Some(vec![(format!("{}{below}", text.get(..line)?), line)]);
        }
        Completing::Case | Completing::Name => (start, end, PLACEHOLDER),
    };
    let line = text.get(..from)?.rfind('\n').map_or(0, |newline| newline + 1);
    let head = text.get(line..from)?;
    // The dot of a member is after its object, and a name is looked for where it starts.
    let within = if matches!(kind, Completing::Member { .. }) { written.len() } else { 0 };
    let starts =
        matches!(kind, Completing::Member { .. }) && head.trim().is_empty() && depth(text, from) == 0;
    let given = if starts { "_ = " } else { "" };
    let before = format!("{}{given}{written}", text.get(..from)?);
    let place = from + given.len() + within;
    let after = text.get(to..)?;
    let (rest, below) = after.split_at(after.find('\n').unwrap_or(after.len()));
    let closers = left_open(&format!("{head}{written}{rest}"));
    let mut ways: Vec<(String, usize)> = ["", ":", ": pass"]
        .iter()
        .map(|body| (format!("{before}{rest}{closers}{body}{below}"), place))
        .collect();
    if !closers.is_empty() {
        ways.insert(0, (format!("{before}{after}"), place));
    }
    let indent = head.get(..head.len() - head.trim_start().len()).unwrap_or("");
    // A case is written after its dot, which stays.
    let dot = if matches!(kind, Completing::Case) { "." } else { "" };
    // A line that a block hangs from, as `cost = prices.get(na` with the lines of an `else:` under
    // it, keeps the block, which may be cases.
    let next = below.lines().find(|line| !line.trim().is_empty()).unwrap_or("");
    let deeper = next.len() - next.trim_start().len() > indent.len();
    let (given, body) = match deeper {
        true if next.trim_start().starts_with("case ") => ("match ", ":"),
        true => ("if ", ":"),
        false => ("_ = ", ""),
    };
    let alone = format!("{}{indent}{given}{dot}", text.get(..line)?);
    let place = alone.len() + within;
    ways.push((format!("{alone}{written}{body}{below}"), place));
    Some(ways)
}

/// What closes the brackets a line leaves open, innermost first.
pub(crate) fn left_open(line: &str) -> String {
    let mut open = Vec::new();
    for ch in code_in(line).0.chars() {
        match ch {
            '(' => open.push(')'),
            '[' => open.push(']'),
            '{' => open.push('}'),
            ')' | ']' | '}' => {
                open.pop();
            }
            _ => {}
        }
    }
    open.iter().rev().collect()
}

/// Where the object that ends at the dot at byte `dot` starts: back over names, dots, and
/// brackets or a string each taken whole, as in `units[at].pos`, `f"{a}".upper` or `find(name)?.hp`.
fn object_start(text: &str, dot: usize) -> usize {
    let bytes = text.as_bytes();
    let mut at = dot;
    loop {
        let before = at;
        if at > 0 && bytes.get(at - 1) == Some(&b'?') {
            at -= 1;
        }
        match at.checked_sub(1).and_then(|last| bytes.get(last)) {
            Some(b')' | b']' | b'}') => {
                let mut nested = 0_usize;
                while let Some(last) = at.checked_sub(1) {
                    at = last;
                    match bytes.get(at) {
                        Some(b')' | b']' | b'}') => nested += 1,
                        Some(b'(' | b'[' | b'{') => {
                            nested -= 1;
                            if nested == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some(b'"') => {
                at -= 1;
                while at > 0 && bytes.get(at - 1) != Some(&b'"') {
                    at -= 1;
                }
                at = at.saturating_sub(1);
            }
            _ => {}
        }
        while at > 0 && bytes.get(at - 1).is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_') {
            at -= 1;
        }
        // A chain goes on through a dot before it: `a.b.c`.
        if at > 0 && bytes.get(at - 1) == Some(&b'.') && at != before {
            at -= 1;
            continue;
        }
        return at;
    }
}

/// The end of a call's or index's brackets right at byte `at`, or `at` when none starts there.
fn past_group(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    if !matches!(bytes.get(at), Some(b'(' | b'[')) {
        return at;
    }
    let mut nested = 0_usize;
    let mut in_text = false;
    for (offset, byte) in bytes.iter().enumerate().skip(at) {
        match byte {
            b'"' => in_text = !in_text,
            b'(' | b'[' | b'{' if !in_text => nested += 1,
            b')' | b']' | b'}' if !in_text => {
                nested -= 1;
                if nested == 0 {
                    return offset + 1;
                }
            }
            b'\n' if !in_text && nested == 0 => return at,
            _ => {}
        }
    }
    at
}

/// How many brackets are open at byte `at`, outside strings and comments, so a line inside a
/// call's arguments isn't taken for a statement of its own.
fn depth(text: &str, at: usize) -> usize {
    let mut nested = 0_usize;
    let mut in_text = false;
    let mut in_comment = false;
    for byte in text.as_bytes().iter().take(at) {
        match byte {
            b'\n' => in_comment = false,
            _ if in_comment => {}
            b'#' if !in_text => in_comment = true,
            b'"' => in_text = !in_text,
            b'(' | b'[' | b'{' if !in_text => nested += 1,
            b')' | b']' | b'}' if !in_text => nested = nested.saturating_sub(1),
            _ => {}
        }
    }
    nested
}

/// One thing to offer.
struct Candidate {
    label: String,
    kind: usize,
    detail: Option<String>,
    doc: Option<String>,
}

/// The candidates offered, in the order they're shown, each name once.
#[derive(Default)]
struct Offered {
    candidates: Vec<Candidate>,
    labels: BTreeSet<String>,
}

impl Offered {
    fn add(&mut self, label: &str, kind: usize, detail: Option<String>, doc: Option<String>) {
        let usable = label.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
            && label.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            && label != PLACEHOLDER;
        if usable && self.labels.insert(label.to_owned()) {
            self.candidates.push(Candidate { label: label.to_owned(), kind, detail, doc });
        }
    }

    fn items(self) -> Vec<Json> {
        self.candidates
            .into_iter()
            .enumerate()
            .map(|(at, candidate)| {
                let mut fields = vec![
                    ("label".to_owned(), Json::string(candidate.label)),
                    ("kind".to_owned(), Json::number(candidate.kind)),
                    ("sortText".to_owned(), Json::string(format!("{at:05}"))),
                ];
                if let Some(detail) = candidate.detail {
                    fields.push(("detail".to_owned(), Json::string(detail)));
                }
                if let Some(doc) = candidate.doc {
                    let doc =
                        Json::object([("kind", Json::string("markdown")), ("value", Json::string(doc))]);
                    fields.push(("documentation".to_owned(), doc));
                }
                Json::Object(fields)
            })
            .collect()
    }
}

/// The name an item declares a type by, if it does.
fn type_named(item: &Item) -> Option<&str> {
    match item {
        Item::Struct(def) | Item::Enum(def) | Item::Error(def) => Some(&def.name),
        Item::Interface(interface) => Some(&interface.name),
        Item::TypeAlias { name, .. } => Some(name),
        _ => None,
    }
}

/// Where a declaration is written: in one of the program's files, or in the standard library's
/// file with this text, whose spans the program's sources don't hold.
#[derive(Clone, Copy)]
pub(crate) enum Written {
    Program,
    Library(&'static str),
}

/// What's declared: the program's own items, and the standard library's, which loading leaves
/// for the checker to add.
pub(crate) struct Known<'a> {
    pub(crate) module: &'a Module,
    pub(crate) sources: &'a Sources,
    /// The module's types, when they're worked out already, as a quick analysis has them: `None`
    /// checks the whole module to find an object's type.
    pub(crate) types: Option<&'a fennec_check::Types>,
}

impl<'a> Known<'a> {
    /// The program's items, then the standard library's, but for a type the program declares one of
    /// the same name as, which the name is.
    pub(crate) fn items(&self) -> impl Iterator<Item = (&'a Item, Written)> + use<'a> {
        let own: HashSet<&str> = self.module.items.iter().filter_map(type_named).collect();
        let library =
            fennec_syntax::prelude_modules().unwrap_or_default().iter().zip(fennec_syntax::prelude());
        let library = library
            .flat_map(|(module, text)| module.items.iter().map(move |item| (item, Written::Library(text))))
            .filter(move |(item, _)| match item {
                Item::Extend(extension) => !own.contains(extension.name.as_str()),
                item => type_named(item).is_none_or(|name| !own.contains(name)),
            });
        self.module.items.iter().map(|item| (item, Written::Program)).chain(library)
    }

    /// The imports of the file at `path`, as it's written: loading puts the real name in place of
    /// each one given with `as`.
    pub(crate) fn imports(&self, path: &str) -> Vec<Import> {
        let parsed =
            self.sources.by_path(path).and_then(|(text, base)| fennec_syntax::parse_at(text, base).ok());
        let items = parsed.map(|module| module.items).unwrap_or_default().into_iter();
        items.filter_map(|item| if let Item::Import(import) = item { Some(import) } else { None }).collect()
    }

    /// The standard library's module that `name` names where `span` is: by its own name, or by one
    /// given with `as`, as `data` in `from std import json as data`.
    fn std_module(&self, name: &str, span: Span) -> Option<&'static str> {
        let (path, ..) = self.sources.file_at(span)?;
        let named = self.imports(path).into_iter().find_map(|import| {
            let whole = import.alias.as_deref() == Some(name) && import.module.first()? == "std";
            if whole {
                return import.module.last().cloned();
            }
            let listed = import.bound().find(|(_, bound)| import.module == ["std"] && *bound == name);
            listed.map(|(module, _)| module.to_owned())
        });
        fennec_syntax::std_module(named.as_deref().unwrap_or(name))
    }

    /// Whether the program declares a type named `owner`.
    pub(crate) fn is_own(&self, owner: &str) -> bool {
        self.module.items.iter().filter_map(type_named).any(|name| name == owner)
    }

    /// What the program's own module that `name` names where `span` is declares, as `physics` does
    /// after `from game import physics`, and `game.physics` after `import game.physics`.
    fn own_module(&self, name: &str, span: Span) -> Option<Module> {
        let (path, ..) = self.sources.file_at(span)?;
        let named = self.imports(path).into_iter().find_map(|import| {
            let whole = import.names.is_empty() && import.module.join(".") == name;
            if whole || import.alias.as_deref() == Some(name) {
                return Some(import.module);
            }
            let (listed, _) = import.bound().find(|(_, bound)| *bound == name)?;
            Some(import.module.iter().map(String::as_str).chain([listed]).map(str::to_owned).collect())
        })?;
        let file = format!("/{}.fen", named.join("/"));
        let (path, _) = self.sources.files().find(|(path, _)| path.ends_with(&file))?;
        let (text, base) = self.sources.by_path(path)?;
        fennec_syntax::parse_at(text, base).ok()
    }

    /// The struct, enum and error types.
    pub(crate) fn types(&self) -> impl Iterator<Item = (&'a TypeDef, Written)> + use<'a> {
        self.items().filter_map(|(item, written)| match item {
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => Some((def, written)),
            _ => None,
        })
    }

    /// The methods declared on `owner`, in its own declaration or an `extend`, or an interface's,
    /// which each of its values has.
    pub(crate) fn methods(&self, owner: &str) -> Vec<(&'a FnDef, Written)> {
        let mut found = Vec::new();
        for (item, written) in self.items() {
            let methods = match item {
                Item::Struct(def) | Item::Enum(def) | Item::Error(def) if def.name == owner => &def.methods,
                Item::Extend(extension) if extension.name == owner => &extension.methods,
                Item::Interface(interface) if interface.name == owner => &interface.methods,
                _ => continue,
            };
            found.extend(methods.iter().map(|method| (method, written)));
        }
        found
    }

    /// The text a declaration is written in, with the span's bytes in it.
    pub(crate) fn place(&self, span: Span, written: Written) -> Option<(&'a str, usize, usize)> {
        let (text, base) = match written {
            // Each library file's spans start where its own range does.
            Written::Library(text) => {
                let base = fennec_syntax::prelude_file_at(span).map_or(Span::PRELUDE, |(_, _, base)| base);
                (text, base)
            }
            Written::Program => {
                let (_, text, base) = self.sources.file_at(span)?;
                (text, base)
            }
        };
        let local = |at: u32| usize::try_from(at.saturating_sub(base)).ok();
        Some((text, local(span.start)?, local(span.end)?))
    }

    /// A declaration's first line as written, and its doc comment, when it has one.
    pub(crate) fn described(&self, span: Span, written: Written) -> (Option<String>, Option<String>) {
        self.place(span, written).map_or((None, None), |(text, start, _)| described_at(text, start))
    }

    /// Offers something declared in `span`, with its first line and its doc comment.
    fn offer(&self, offered: &mut Offered, label: &str, kind: usize, span: Span, written: Written) {
        let (detail, doc) = self.described(span, written);
        offered.add(label, kind, detail, doc);
    }
}

/// The first line, as written, of the declaration that starts at byte `start` of `text`, and its doc
/// comment, when it has one.
pub(crate) fn described_at(text: &str, start: usize) -> (Option<String>, Option<String>) {
    let line_start = text.get(..start).and_then(|before| before.rfind('\n')).map_or(0, |newline| newline + 1);
    let first = text.get(start..).and_then(|rest| rest.lines().next());
    let detail = first.map(|line| line.trim().trim_end_matches(':').to_owned());
    let doc = doc_comment(text, line_start);
    (detail, (!doc.is_empty()).then_some(doc))
}

/// The text mended for completing at a place, as `mend` makes it.
pub(crate) struct Mend {
    /// What the word at the cursor is.
    kind: Completing,
    /// The text with the word mended, so it parses.
    pub(crate) text: String,
    /// Where the dot before a member is in the mended text, or where the placeholder starts.
    at: usize,
}

/// The text at byte `offset` mended for completing there, or `None` where nothing's offered,
/// as in a comment.
pub(crate) fn mend(text: &str, offset: usize) -> Option<Mend> {
    let (start, end, kind) = completing(text, offset)?;
    let mut ways = mended(text, start, end, kind)?;
    let parses = ways.iter().position(|(text, _)| fennec_syntax::parse(text).is_ok());
    let (text, at) = ways.swap_remove(parses.unwrap_or(0));
    Some(Mend { kind, text, at })
}

/// What can be written at byte `offset` of `text`, the open document `file` of `program`,
/// loading and checking all of the program as mended. A session answers from a quick analysis
/// of the edited file instead when it can, with `offer`.
pub(crate) fn complete(
    program: &Path,
    file: &Path,
    text: &str,
    offset: usize,
    mut overlay: Overlay,
) -> Vec<Json> {
    let Some(mend) = mend(text, offset) else { return Vec::new() };
    overlay.insert(file.to_path_buf(), mend.text.clone());
    let loaded = fennec_kit::load_despite_names(program, &text::shown(program), Entry::Everything, &overlay);
    let Some(loaded) = loaded else {
        let mut offered = Offered::default();
        if let Completing::Name = mend.kind {
            builtins_and_keywords(&mut offered);
        }
        return offered.items();
    };
    let known = Known { module: &loaded.module, sources: &loaded.sources, types: None };
    offer(&mend, &text::shown(file), &known)
}

/// What can be written where `mend` was made, in the file at `path`, from what `known` declares.
pub(crate) fn offer(mend: &Mend, path: &str, known: &Known<'_>) -> Vec<Json> {
    let mut offered = Offered::default();
    let at = |offset: usize| {
        let (_, base) = known.sources.by_path(path)?;
        base.checked_add(u32::try_from(offset).ok()?)
    };
    match mend.kind {
        Completing::Member { .. } => {
            if let Some(at) = at(mend.at) {
                members(&mut offered, known, at);
            }
        }
        Completing::Case => cases(&mut offered, known),
        Completing::Annotation => {
            for (name, what) in fennec_check::ANNOTATIONS {
                offered.add(name, KEYWORD, None, Some(what.to_owned()));
            }
        }
        Completing::Name => {
            if let Some(at) = at(mend.at + 1) {
                names(&mut offered, known, path, at);
            }
        }
    }
    offered.items()
}

/// The name a type's members are declared under: a struct's own, or `str` for text. What may be
/// None has none until it's tested.
pub(crate) fn owner(ty: &Type) -> Option<&str> {
    match ty {
        Type::Optional(_) => None,
        _ => ty.method_owner(),
    }
}

/// The interfaces that bound the type parameter `param` in the function with key `function`
/// (a top-level function's name, or a method's as `Type.method`), whose methods each of its
/// values has: what's written after `T:`, or, for a parameter typed by an interface, as
/// `shape: Shape`, which the checker gives a type parameter of its own, that interface.
pub(crate) fn bounds(module: &Module, function: &str, param: &str) -> Vec<String> {
    if let Some((interface, _)) = param.split_once(fennec_syntax::visit::HIDDEN) {
        return vec![interface.to_owned()];
    }
    let bounded = in_scope(module, function).into_iter().filter(|generic| generic.name == param);
    bounded.flat_map(|generic| &generic.bounds).map(|bound| bound.name.clone()).collect()
}

/// The type parameters the function with key `function` can name: its own, and its type's or
/// its `extend`'s.
fn in_scope<'a>(module: &'a Module, function: &str) -> Vec<&'a Generic> {
    let (owner, name) =
        function.split_once('.').map_or((None, function), |(owner, name)| (Some(owner), name));
    // An operator defined again has the type on its right after its name, as `-@Length`.
    let name = name.split('@').next().unwrap_or(name);
    let mut found = Vec::new();
    for item in &module.items {
        let (outer, methods): (&[Generic], &[FnDef]) = match item {
            Item::Function(def) if owner.is_none() && def.name == name => {
                found.extend(&def.generics);
                continue;
            }
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) if owner == Some(def.name.as_str()) => {
                (&def.generics, &def.methods)
            }
            Item::Extend(extension) if owner == Some(extension.name.as_str()) => {
                (&extension.generics, &extension.methods)
            }
            Item::Interface(interface) if owner == Some(interface.name.as_str()) => (&[], &interface.methods),
            _ => continue,
        };
        if let Some(method) = methods.iter().find(|method| method.name == name) {
            found.extend(outer);
            found.extend(&method.generics);
        }
    }
    found
}

/// What the object that ends at a place is.
pub(crate) enum Object<'a> {
    /// A value of this type.
    Value(Type),
    /// A value of a type parameter, as `shape` is in `def total[T: Shape](shape: T)` and in
    /// `def total(shape: Shape)`: it has the methods of each interface named, which bound it.
    Bounded(Vec<String>),
    /// The type with this name itself, as in `Type.`.
    Type(&'a str),
    /// A standard library module, as in `json.`, which the file imports.
    Module(&'static str),
    /// What a module of the program's own declares, as in `physics.`.
    OwnModule(Module),
    /// A value whose type isn't known, since the program doesn't check.
    Unknown,
}

/// What the expression that ends at `at` is, if one does.
pub(crate) fn object<'a>(known: &Known<'a>, at: u32) -> Option<Object<'a>> {
    let mut found = around(known.module, known.sources, at);
    let (_, text, base) = known.sources.file_at(Span { start: at, end: at })?;
    let before = text.get(..usize::try_from(at.checked_sub(base)?).ok()?)?;
    // What's in brackets ends before the `)`.
    let closing = before.len() - before.trim_end_matches(')').len();
    let inside = (1..=u32::try_from(closing).ok()?).filter_map(|count| at.checked_sub(count));
    for at in inside {
        if found.ending.is_none() {
            found = around(known.module, known.sources, at);
        }
    }
    // A type is written where no expression ends too, as after `fails`.
    let Some((object, function)) = found.ending else {
        let name = before.rsplit(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_').next()?;
        return known.types().any(|(def, _)| def.name == name).then_some(Object::Type(name));
    };
    let written = known.place(object, Written::Program).and_then(|(text, start, end)| text.get(start..end));
    let local = |name: &str| found.names.iter().any(|(declared, _)| declared == name);
    let is_type = |name: &str| {
        fennec_check::BUILT_IN_TYPES.contains(&name) || known.types().any(|(def, _)| def.name == name)
    };
    if let Some(name) = written.filter(|name| !local(name) && is_type(name)) {
        return Some(Object::Type(name));
    }
    // A module isn't a value, so the mended program doesn't check: it's known by its name.
    let module = written.filter(|name| !local(name)).and_then(|name| known.std_module(name, object));
    if let Some(module) = module {
        return Some(Object::Module(module));
    }
    let module = written.filter(|name| !local(name)).and_then(|name| known.own_module(name, object));
    if let Some(module) = module {
        return Some(Object::OwnModule(module));
    }
    // The line being written seldom checks as it's mended, as `if text:` for `if text.`, and there may
    // be mistakes elsewhere.
    let ty = match known.types {
        Some(types) => typed::expr(types, &function, object),
        None => typed::expr(&fennec_check::types_despite_mistakes(known.module), &function, object),
    };
    if let Some(Type::Param(param)) = &ty {
        return Some(Object::Bounded(bounds(known.module, &function, param)));
    }
    Some(ty.map_or(Object::Unknown, Object::Value))
}

/// Whether the object that ends at `at` is in a test.
fn in_a_test(known: &Known<'_>, at: u32) -> bool {
    let ending = around(known.module, known.sources, at).ending;
    ending.is_some_and(|(_, function)| function.starts_with("test "))
}

/// The members of the object that ends at `at`: what its type has, or for `Type.` what the
/// type itself has.
fn members(offered: &mut Offered, known: &Known<'_>, at: u32) {
    match object(known, at) {
        Some(Object::Type(name)) => type_members(offered, known, name),
        Some(Object::Module(module)) => {
            for name in fennec_syntax::std_exports(module) {
                let kind = if name.starts_with(char::is_uppercase) { CLASS } else { FUNCTION };
                offered.add(name, kind, Some(format!("std.{module}")), None);
            }
        }
        Some(Object::OwnModule(module)) => {
            for (name, kind, span) in module.items.iter().filter_map(top_level) {
                known.offer(offered, name, kind, span, Written::Program);
            }
        }
        // What failed, of the several errors it may be: what every one of them has.
        Some(Object::Value(Type::Errors(names))) => {
            if let [name] = names.as_slice() {
                value_members(offered, known, name);
            }
            failure_members(offered);
        }
        // What every type of a union has can be called on a value of it.
        Some(Object::Value(Type::Union(types))) => {
            let mut each = types.iter().map(|ty| {
                let mut has = Offered::default();
                of_a_type(&mut has, known, ty, at);
                has
            });
            let Some(first) = each.next() else { return };
            let rest: Vec<Offered> = each.collect();
            for candidate in first.candidates {
                if candidate.kind == METHOD && rest.iter().all(|has| has.labels.contains(&candidate.label)) {
                    offered.add(&candidate.label, METHOD, candidate.detail, candidate.doc);
                }
            }
        }
        Some(Object::Value(ty)) => of_a_type(offered, known, &ty, at),
        Some(Object::Bounded(interfaces)) => {
            for interface in &interfaces {
                value_members(offered, known, interface);
            }
        }
        // Without types, every member of the program's own types might be meant.
        Some(Object::Unknown) => {
            let own: Vec<&str> = known
                .types()
                .filter(|(_, written)| matches!(written, Written::Program))
                .map(|(def, _)| def.name.as_str())
                .collect();
            for name in own {
                value_members(offered, known, name);
            }
        }
        None => {}
    }
}

/// What a value of this type has, where the object ends at `at`.
fn of_a_type(offered: &mut Offered, known: &Known<'_>, ty: &Type, at: u32) {
    let Some(owner) = owner(ty) else { return };
    value_members(offered, known, owner);
    if known.items().any(|(item, _)| matches!(item, Item::Error(def) if def.name == owner)) {
        failure_members(offered);
    }
    if !known.is_own(owner) {
        built_in_members(offered, owner, in_a_test(known, at));
    }
}

/// What a value of type `owner` has: its fields, then its methods. The standard library's
/// names that start with `_` are its own business.
fn value_members(offered: &mut Offered, known: &Known<'_>, owner: &str) {
    let shown = |name: &str, written: Written| matches!(written, Written::Program) || !name.starts_with('_');
    for (def, written) in known.types().filter(|(def, _)| def.name == owner) {
        for field in def.fields.iter().filter(|field| shown(&field.name, written)) {
            known.offer(offered, &field.name, FIELD, field.span, written);
        }
    }
    for (method, written) in known.methods(owner) {
        if called_after_a_dot(method) && shown(&method.name, written) {
            known.offer(offered, &method.name, METHOD, method.span, written);
        }
    }
}

/// The methods every failure has, which none declares.
fn failure_members(offered: &mut Offered) {
    for name in fennec_check::FAILURE_METHODS {
        offered.add(name, METHOD, Some("every failure has it".to_owned()), None);
    }
}

fn called_after_a_dot(method: &FnDef) -> bool {
    method.takes_self() && !AS_FUNCTIONS.contains(&method.name.as_str())
}

/// Every method the library's files declare for `owner`, those the compiler has as well.
pub(crate) fn built_in_methods(owner: &str) -> impl Iterator<Item = &'static FnDef> {
    let declared = library().modules.iter().flat_map(|(_, module)| &module.items);
    let methods = declared.filter_map(move |item| match item {
        Item::Struct(def) | Item::Enum(def) | Item::Error(def) if def.name == owner => Some(&def.methods),
        Item::Extend(extension) if extension.name == owner => Some(&extension.methods),
        _ => None,
    });
    methods.flatten()
}

/// The methods the compiler has for a type of the language's or the library's, as `print` for a
/// `Stdout`: the library declares each, in files the program is loaded without. Those that script
/// or read a fake, as `Stdout.captured`, are offered `in_a_test`, the one place they're called.
fn built_in_members(offered: &mut Offered, owner: &str, in_a_test: bool) {
    for method in built_in_methods(owner).filter(|method| called_after_a_dot(method)) {
        let Some((_, text, base)) = library().sources.file_at(method.span) else { continue };
        let start = usize::try_from(method.span.start.saturating_sub(base)).unwrap_or(0);
        let callable = in_a_test || !fennec_check::only_in_tests(owner, &method.name);
        if callable && !method.name.starts_with('_') {
            let (detail, doc) = described_at(text, start);
            offered.add(&method.name, METHOD, detail, doc);
        }
    }
}

/// What `Type.` reaches: an enum's cases, and the methods that don't take `self`.
fn type_members(offered: &mut Offered, known: &Known<'_>, owner: &str) {
    for (def, written) in known.types().filter(|(def, _)| def.name == owner) {
        for case in &def.cases {
            known.offer(offered, &case.name, ENUM_MEMBER, case.span, written);
        }
    }
    for (method, written) in known.methods(owner) {
        let its_own = matches!(written, Written::Library(_)) && method.name.starts_with('_');
        if !method.takes_self() && !its_own {
            known.offer(offered, &method.name, FUNCTION, method.span, written);
        }
    }
}

/// Whether a top-level name can be used without importing it: the program's own, and the
/// standard library's that are everywhere.
fn everywhere(name: &str, written: Written) -> bool {
    matches!(written, Written::Program)
        || (fennec_syntax::importable_type(name).is_none() && !name.starts_with('_'))
}

/// Every case a `.Case` can name, an enum's or an error's, with its type beside it: those of the
/// types the program declares, those that are everywhere, and those of each of the library's modules
/// it imports from, as `.Json` for a `Log` from `std.log`.
fn cases(offered: &mut Offered, known: &Known<'_>) {
    let files = known.sources.files().map(|(path, _)| path);
    let imports: Vec<Import> = files.flat_map(|path| known.imports(path)).collect();
    let from = |module: &str| {
        let whole =
            |import: &Import| import.module == ["std"] && import.names.iter().any(|name| name == module);
        imports.iter().any(|import| whole(import) || import.module == ["std", module])
    };
    let enums = known.items().filter_map(|(item, written)| match item {
        Item::Enum(def) | Item::Error(def)
            if everywhere(&def.name, written)
                || fennec_syntax::importable_type(&def.name).is_some_and(from) =>
        {
            Some((def, written))
        }
        _ => None,
    });
    for (def, written) in enums {
        for case in &def.cases {
            let (_, doc) = known.described(case.span, written);
            offered.add(&case.name, ENUM_MEMBER, Some(format!("{}.{}", def.name, case.name)), doc);
        }
    }
}

/// The kind of completion a top-level item is, with its name and where it's declared.
fn top_level(item: &Item) -> Option<(&str, usize, Span)> {
    Some(match item {
        Item::Function(def) => (def.name.as_str(), FUNCTION, def.span),
        Item::Struct(def) => (def.name.as_str(), STRUCT, def.span),
        Item::Enum(def) => (def.name.as_str(), ENUM, def.span),
        Item::Error(def) => (def.name.as_str(), CLASS, def.span),
        Item::Interface(interface) => (interface.name.as_str(), INTERFACE, interface.span),
        Item::TypeAlias { name, span, .. } => (name.as_str(), CLASS, *span),
        Item::Const { name, span, .. } => (name.as_str(), CONSTANT, *span),
        Item::Extend(_) | Item::Test(_) | Item::Import(_) | Item::Stmt(_) => return None,
    })
}

/// The names that can be written at `at` in the file at `path`: those in scope, innermost
/// first, then the program's top-level names, what the file imports, the standard library's
/// names that are everywhere, the builtins and the keywords.
fn names(offered: &mut Offered, known: &Known<'_>, path: &str, at: u32) {
    for (name, declared) in around(known.module, known.sources, at).names.iter().rev() {
        let (detail, doc) = known.described(*declared, Written::Program);
        // A local's line is the statement that declares it, which says little about it.
        match detail {
            Some(line) if line.starts_with("def ") => offered.add(name, FUNCTION, Some(line), doc),
            _ => offered.add(name, VARIABLE, None, None),
        }
    }
    let top: Vec<(&str, usize, Span, Written)> = known
        .items()
        .filter_map(|(item, written)| top_level(item).map(|(name, kind, span)| (name, kind, span, written)))
        .collect();
    let mut own: Vec<_> = top.iter().filter(|(.., written)| matches!(written, Written::Program)).collect();
    own.sort_by_key(|(name, ..)| *name);
    for (name, kind, span, written) in own {
        known.offer(offered, name, *kind, *span, *written);
    }
    for import in known.imports(path) {
        for (name, bound) in import.bound() {
            match top.iter().find(|(declared, ..)| *declared == name) {
                Some((_, kind, span, written)) => known.offer(offered, bound, *kind, *span, *written),
                None => offered.add(bound, MODULE, None, None),
            }
        }
        if let Some(bound) =
            import.alias.as_ref().or(import.module.last().filter(|_| import.names.is_empty()))
        {
            offered.add(bound, MODULE, None, None);
        }
    }
    let mut library: Vec<_> = top
        .iter()
        .filter(|(name, _, _, written)| matches!(written, Written::Library(_)) && everywhere(name, *written))
        .collect();
    library.sort_by_key(|(name, ..)| *name);
    for (name, kind, span, written) in library {
        known.offer(offered, name, *kind, *span, *written);
    }
    builtins_and_keywords(offered);
}

/// The builtins, each with how it's called and what it does, from the checker's table, which no
/// file declares; the language's own types, as `dict`; and the keywords.
fn builtins_and_keywords(offered: &mut Offered) {
    for builtin in fennec_check::builtins().iter().filter(|builtin| builtin.offered) {
        let detail = builtin.signatures().next();
        offered.add(builtin.name, FUNCTION, detail, Some(builtin.doc.to_owned()));
    }
    let written = |name: &&&str| {
        name.chars().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
            && !matches!(**name, "nothing" | "tuple")
    };
    for name in fennec_check::BUILT_IN_TYPES.iter().filter(written) {
        offered.add(name, CLASS, None, None);
    }
    for word in KEYWORDS {
        offered.add(word, KEYWORD, None, None);
    }
}

#[cfg(test)]
mod tests {
    use super::mend;

    /// The mended text that parses, with where the member's object ends in it, or where the
    /// placeholder starts. The cursor is at `|`.
    fn made(marked: &str) -> Option<(String, usize)> {
        let offset = marked.find('|')?;
        let made = mend(&marked.replacen('|', "", 1), offset)?;
        Some((made.text, made.at))
    }

    #[test]
    fn the_word_being_typed_is_mended_so_the_program_parses() {
        let within = |line: &str| format!("def f(names: list[str], text: str):\n    {line}\n");
        let kept = [
            // The member comes out with its dot, and an object that starts its statement is given
            // to `_`.
            ("x = text.sp|lit(\",\")", "x = text"),
            ("names.ap|", "_ = names"),
            ("x = .Re|", "x = .completing_here_"),
            // A line still being written is finished: its brackets are closed, and a block's head
            // gets its `:` and a body.
            ("if text.|", "if text: pass"),
            ("if te|", "if completing_here_: pass"),
            ("print(names[le|", "print(names[completing_here_])"),
            ("x = [n for n in names if n.|", "x = [n for n in names if n]"),
            ("for n in names: print(n, te|", "for n in names: print(n, completing_here_)"),
            ("if text == \"#(\" and te|", "if text == \"#(\" and completing_here_: pass"),
            // One that can't be is left for the object or the name alone.
            ("match te|", "_ = completing_here_"),
            ("match names.|", "_ = names"),
            ("x = = .Re|", "_ = .completing_here_"),
        ];
        for (typed, wanted) in kept {
            let (text, at) = made(&within(typed)).unwrap();
            assert_eq!(text, within(wanted), "for `{typed}`");
            let place = if wanted.contains("completing") {
                text.get(at..).is_some_and(|rest| rest.starts_with("completing"))
            } else {
                text.get(..at)
                    .is_some_and(|before| ["text", "names", "n"].iter().any(|name| before.ends_with(name)))
            };
            assert!(place, "for `{typed}`, {at} in:\n{text}");
        }
        // A head with its body below it gets only its `:`.
        let body = "def f(text: str):\n    if te|\n        print(1)\n";
        assert_eq!(made(body).unwrap().0, "def f(text: str):\n    if completing_here_:\n        print(1)\n");
        assert!(mend("x = 1  # po", 11).is_none());
        // Words aren't code, but what an f-string shows is.
        for words in ["x = \"a po", "x = 'it po", "x = f\"a {b} po", "x = f\"{{po", "x = \"\\\" po"] {
            assert!(mend(words, words.len()).is_none(), "{words}");
        }
        for code in ["x = \"a\" + po", "x = f\"a {po", "x = f\"{b[\"c\"] + po", "x = \"it's\" + po"] {
            assert!(mend(code, code.len()).is_some(), "{code}");
        }
        assert!(mend("x = \"#\" + po", 12).is_some());
    }
}
