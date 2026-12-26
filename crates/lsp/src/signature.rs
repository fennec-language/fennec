//! Signature help: inside a call's parentheses, the signature of what's called, with the
//! argument being written marked. A function's parameters, a struct's fields for its
//! constructor, an enum case's fields, and a method's parameters after `self`, found from the
//! object's type the way completion finds its members.
//!
//! The call is found by reading the text up to the cursor, skipping strings and comments, to
//! the innermost `(` still open. Half-written calls don't parse, so the text is mended the way
//! completion mends it: the call's parentheses and what's in them are taken out, and for a
//! method its name too, which leaves the object on its own.

use std::path::Path;

use fennec_kit::{Entry, Overlay};
use fennec_syntax::{Field, FnDef, Item, Span, TypeExpr};

use crate::completion::{
    Known, Object, Written, built_in_methods, described_at, ends_an_object, left_open, object, owner,
};
use crate::json::Json;
use crate::library::library;
use crate::references::imported;
use crate::text;

/// A call open at the cursor.
#[derive(Debug, PartialEq, Eq)]
struct Call {
    /// Where its `(` is.
    open: usize,
    /// How many arguments come before the one being written.
    commas: usize,
    /// Where the argument being written starts.
    argument: usize,
}

/// Reads `text` from its start, skipping strings and comments, and calls `bracket` on each
/// bracket and comma outside them, with its offset.
fn scan(text: &str, mut bracket: impl FnMut(usize, char) -> bool) {
    let mut quote = None;
    let mut chars = text.char_indices();
    while let Some((at, ch)) = chars.next() {
        if let Some(open) = quote {
            match ch {
                '\\' => {
                    chars.next();
                }
                '\n' => quote = None,
                _ if ch == open => quote = None,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '#' if !chars.by_ref().any(|(_, ch)| ch == '\n') => return,
            '(' | '[' | '{' | ')' | ']' | '}' | ',' if !bracket(at, ch) => return,
            _ => {}
        }
    }
}

/// The innermost call whose `(` is open at `offset`.
fn open_call(text: &str, offset: usize) -> Option<Call> {
    let mut open: Vec<(char, Call)> = Vec::new();
    scan(text.get(..offset)?, |at, ch| {
        match ch {
            ',' => {
                if let Some((_, call)) = open.last_mut() {
                    call.commas += 1;
                    call.argument = at + 1;
                }
            }
            '(' | '[' | '{' => open.push((ch, Call { open: at, commas: 0, argument: at + 1 })),
            _ => {
                open.pop();
            }
        }
        true
    });
    open.into_iter().rev().find(|(ch, _)| *ch == '(').map(|(_, call)| call)
}

/// Where the call whose `(` is at `open` ends: just past its `)`, or the end of the line the
/// cursor is on when it isn't closed yet.
fn call_end(text: &str, open: usize, offset: usize) -> usize {
    let line_end = text.get(offset..).and_then(|rest| rest.find('\n')).map_or(text.len(), |at| offset + at);
    let mut depth = 0_usize;
    let mut end = None;
    scan(text.get(open..).unwrap_or(""), |at, ch| {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 {
            end = Some(open + at + 1);
        }
        depth > 0
    });
    end.unwrap_or(line_end)
}

/// What's called.
#[derive(Debug, PartialEq, Eq)]
enum Callee {
    /// A function or a constructor, by name.
    Name(String),
    /// A method of the object before the dot at this offset.
    Member { dot: usize, name: String },
    /// `.Case(`.
    Case(String),
}

/// What's called by the call whose `(` is at `open`.
fn callee(text: &str, open: usize) -> Option<Callee> {
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    // Type arguments written between the name and the `(`, as `json.loads[Save](`, are stepped
    // back over: the name is before their `[`.
    let open = type_arguments_start(text, open).unwrap_or(open);
    let before = text.get(..open)?;
    let length: usize = before.chars().rev().take_while(|ch| word(*ch)).map(char::len_utf8).sum();
    let name = before.get(open - length..)?.to_owned();
    if name.is_empty() || name.starts_with(|ch: char| ch.is_ascii_digit()) {
        return None;
    }
    Some(match before.get(..open - length)?.strip_suffix('.') {
        Some(object) if object.ends_with(ends_an_object) => Callee::Member { dot: open - length - 1, name },
        Some(_) => Callee::Case(name),
        None => Callee::Name(name),
    })
}

/// Where the `[` is of the type arguments that end just before `open`, if a `]` is right there.
fn type_arguments_start(text: &str, open: usize) -> Option<usize> {
    let before = text.get(..open)?;
    if !before.ends_with(']') {
        return None;
    }
    let mut depth = 0_usize;
    for (at, ch) in before.char_indices().rev() {
        match ch {
            ']' => depth += 1,
            '[' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            '\n' => return None,
            _ => {}
        }
    }
    None
}

/// A signature as the protocol shows it.
struct Shape {
    label: String,
    /// Where each parameter is in the label, in UTF-16 units.
    params: Vec<(usize, usize)>,
    /// Each parameter's name, to find the one a keyword argument names: empty for one that's only
    /// given by its place.
    names: Vec<String>,
    doc: Option<String>,
}

impl Shape {
    /// `head(each, parameter) tail`, with each parameter as written.
    fn new(head: &str, params: Vec<(String, String)>, tail: &str, doc: Option<String>) -> Shape {
        let mut label = format!("{head}(");
        let mut places = Vec::new();
        let mut names = Vec::new();
        for (at, (name, written)) in params.into_iter().enumerate() {
            if at > 0 {
                label.push_str(", ");
            }
            let start = label.encode_utf16().count();
            label.push_str(&written);
            places.push((start, label.encode_utf16().count()));
            names.push(name);
        }
        label.push(')');
        label.push_str(tail);
        Shape { label, params: places, names, doc }
    }

    fn protocol(&self) -> Json {
        let params = self.params.iter().map(|(start, end)| {
            Json::object([("label", Json::Array(vec![Json::number(*start), Json::number(*end)]))])
        });
        let mut fields = vec![
            ("label".to_owned(), Json::string(self.label.as_str())),
            ("parameters".to_owned(), Json::Array(params.collect())),
        ];
        if let Some(doc) = &self.doc {
            let doc =
                Json::object([("kind", Json::string("markdown")), ("value", Json::string(doc.as_str()))]);
            fields.push(("documentation".to_owned(), doc));
        }
        Json::Object(fields)
    }
}

/// A span's text as written, on one line.
fn written(known: &Known<'_>, span: Span, place: Written) -> Option<String> {
    let (text, start, end) = known.place(span, place)?;
    Some(on_one_line(text.get(start..end)?))
}

fn on_one_line(text: &str) -> String {
    let shown = text.split_whitespace().collect::<Vec<_>>().join(" ");
    shown.trim_end_matches([',', ':']).to_owned()
}

/// A function's or method's signature, without `self`.
fn function(known: &Known<'_>, head: &str, def: &FnDef, place: Written) -> Shape {
    signature(head, def, |span| written(known, span, place), known.described(def.span, place).1)
}

/// A signature whose parts `written` reads.
fn signature(
    head: &str,
    def: &FnDef,
    written: impl Fn(Span) -> Option<String>,
    doc: Option<String>,
) -> Shape {
    let params = def.params.iter().filter(|param| !param.is_self);
    let params = params
        .map(|param| (param.name.clone(), written(param.span).unwrap_or_else(|| param.name.clone())))
        .collect();
    let said = |ty: &Option<TypeExpr>, before: &str| {
        let shown = ty.as_ref().and_then(|ty| written(ty.span));
        shown.map_or_else(String::new, |shown| format!(" {before} {shown}"))
    };
    let tail = said(&def.ret, "->") + &said(&def.fails, "fails");
    Shape::new(head, params, &tail, doc)
}

/// A constructor's or a case's signature: its fields, each as its first line is written.
fn fields(known: &Known<'_>, head: &str, fields: &[Field], span: Span, place: Written) -> Shape {
    Shape::new(head, field_params(known, fields, place), "", known.described(span, place).1)
}

fn field_params(known: &Known<'_>, fields: &[Field], place: Written) -> Vec<(String, String)> {
    let shown = |field: &Field| {
        let first = known.described(field.span, place).0;
        (field.name.clone(), first.unwrap_or_else(|| field.name.clone()))
    };
    fields.iter().map(shown).collect()
}

/// What a name called as a function can be: a function, or a struct's or error's constructor.
/// A function the file imports from the standard library is named for its module there, and one
/// imported with `as` has the name it's declared by.
fn named(known: &Known<'_>, called: &str, path: &str) -> Vec<Shape> {
    let real = known.imports(path).into_iter().find_map(|import| {
        import.bound().find(|(_, bound)| *bound == called).map(|(name, _)| name.to_owned())
    });
    let name = real.as_deref().unwrap_or(called);
    let in_file = |span: Span| known.sources.file_at(span).is_some_and(|(file, ..)| file == path);
    let imports =
        imported(known.sources).into_iter().any(|(listed, span)| listed.name() == name && in_file(span));
    let qualified =
        |declared: &str| imports && declared.rsplit_once('.').is_some_and(|(_, last)| last == name);
    // One the file imports, before one of the same name that the program declares elsewhere.
    let library = |item: &Item| matches!(item, Item::Function(def) if qualified(&def.name));
    let listed = known.items().any(|(item, _)| library(item));
    let mut shapes = Vec::new();
    for (item, place) in known.items().filter(|(item, _)| !listed || library(item)) {
        match item {
            Item::Function(def) if listed || def.name == name => {
                shapes.push(function(known, called, def, place));
            }
            Item::Struct(def) | Item::Error(def) if def.name == name => {
                shapes.push(fields(known, called, &def.fields, def.span, place));
            }
            _ => {}
        }
    }
    shapes.truncate(1);
    if shapes.is_empty() {
        shapes = builtin(called);
    }
    shapes
}

/// A builtin function's signatures, one for each way it's called, from the checker's table: none
/// is declared in a file.
fn builtin(name: &str) -> Vec<Shape> {
    let Some(builtin) = fennec_check::builtin(name).filter(|builtin| builtin.offered) else {
        return Vec::new();
    };
    let doc = Some(builtin.doc.to_owned());
    builtin
        .forms
        .iter()
        .map(|(params, gives)| {
            let params = params
                .iter()
                .map(|written| {
                    // Only those that have a default are given by name.
                    let name = written.split_once('=').map_or("", |(name, _)| name);
                    (name.to_owned(), (*written).to_owned())
                })
                .collect();
            Shape::new(name, params, &format!(" -> {gives}"), doc.clone())
        })
        .collect()
}

/// What a method called on the object ending at `at` can be.
fn method(known: &Known<'_>, at: u32, name: &str) -> Vec<Shape> {
    let of = |owner: &str, takes_self: bool| -> Vec<Shape> {
        let methods = known.methods(owner).into_iter();
        let methods = methods.filter(|(def, _)| def.name == name && def.takes_self() == takes_self);
        let mut shapes: Vec<Shape> = methods.map(|(def, place)| function(known, name, def, place)).collect();
        if shapes.is_empty() && !known.is_own(owner) {
            let methods = built_in_methods(owner);
            shapes.extend(
                methods
                    .filter(|def| def.name == name && def.takes_self() == takes_self)
                    .filter_map(in_library),
            );
        }
        shapes
    };
    match object(known, at) {
        Some(Object::Value(ty)) => owner(&ty).map(|owner| of(owner, true)).unwrap_or_default(),
        Some(Object::Bounded(interfaces)) => {
            interfaces.iter().flat_map(|interface| of(interface, true)).collect()
        }
        Some(Object::Type(owner)) => {
            let mut shapes = of(owner, false);
            for (def, place) in known.types().filter(|(def, _)| def.name == owner) {
                let cases = def.cases.iter().filter(|case| case.name == name);
                shapes.extend(
                    cases.map(|case| {
                        fields(known, &format!("{owner}.{name}"), &case.fields, case.span, place)
                    }),
                );
            }
            shapes
        }
        Some(Object::Unknown) => {
            let own: Vec<&str> = known
                .types()
                .filter(|(_, place)| matches!(place, Written::Program))
                .map(|(def, _)| def.name.as_str())
                .collect();
            own.into_iter().flat_map(|owner| of(owner, true)).collect()
        }
        // A module's function, as `math.sqrt(`, is declared in its module's own file.
        Some(Object::Module(module)) => module_function(module, name).into_iter().collect(),
        Some(Object::OwnModule(module)) => {
            let declared = module.items.iter().filter_map(|item| match item {
                Item::Function(def) if def.name == name => Some(function(known, name, def, Written::Program)),
                Item::Struct(def) | Item::Error(def) if def.name == name => {
                    Some(fields(known, name, &def.fields, def.span, Written::Program))
                }
                _ => None,
            });
            declared.collect()
        }
        None => Vec::new(),
    }
}

/// A std module's function's signature, as `math.sqrt(number: float) -> float`, with its doc,
/// read from the module's own file, which a program reaches as `math.sqrt`.
fn module_function(module: &str, name: &str) -> Option<Shape> {
    let (_, module) = library().modules.iter().find(|(file, _)| *file == module)?;
    module.items.iter().find_map(|item| match item {
        Item::Function(def) if def.name == name => in_library(def),
        _ => None,
    })
}

/// The signature of a function or method one of the library's files declares.
fn in_library(def: &FnDef) -> Option<Shape> {
    let (_, text, base) = library().sources.file_at(def.span)?;
    let at = |place: u32| usize::try_from(place.checked_sub(base)?).ok();
    let written = |span: Span| Some(on_one_line(text.get(at(span.start)?..at(span.end)?)?));
    let (_, doc) = described_at(text, at(def.span.start)?);
    Some(signature(&def.name, def, written, doc))
}

/// What `.Case(` can be: each enum's case of that name.
fn case(known: &Known<'_>, name: &str) -> Vec<Shape> {
    let mut shapes = Vec::new();
    for (def, place) in known.types() {
        for found in def.cases.iter().filter(|case| case.name == name && !case.fields.is_empty()) {
            shapes.push(fields(known, &format!(".{name}"), &found.fields, found.span, place));
        }
    }
    shapes
}

/// Which parameter the argument being written is: the one it names, as in `power=3`, or the
/// one in its place.
fn active(text: &str, offset: usize, call: &Call, shape: &Shape) -> usize {
    let written = text.get(call.argument..offset).unwrap_or("").trim_start();
    let named = written
        .split_once('=')
        .filter(|(name, value)| {
            !value.starts_with('=') && name.trim().chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        })
        .and_then(|(name, _)| shape.names.iter().position(|param| param == name.trim()));
    named.unwrap_or(call.commas)
}

/// Of a builtin's several ways to be called, as `range`'s, the first that takes as many
/// arguments as the call has so far; the first, when none does.
fn chosen(shapes: &[Shape], call: &Call) -> usize {
    shapes.iter().position(|shape| shape.names.len() > call.commas).unwrap_or(0)
}

/// The signature help for byte `offset` of `text`, the open document `file` of `program`.
pub(crate) fn help(program: &Path, file: &Path, text: &str, offset: usize, overlay: Overlay) -> Json {
    let Some(call) = open_call(text, offset) else { return Json::Null };
    let shapes = shapes(program, file, text, (offset, &call), overlay);
    let chosen = chosen(&shapes, &call);
    let Some(first) = shapes.get(chosen) else { return Json::Null };
    let parameter = active(text, offset, &call, first);
    Json::object([
        ("signatures", Json::Array(shapes.iter().map(Shape::protocol).collect())),
        ("activeSignature", Json::number(chosen)),
        ("activeParameter", Json::number(parameter)),
    ])
}

/// The parameters of the call open at byte `offset` of `text` that no argument gives yet, when
/// what's being written there is the start of an argument: what completion offers first, as
/// `name=`, since many calls are refused until their arguments are named (#3002). Those an
/// argument before it gives in its place, and those one names, are left out.
pub(crate) fn unwritten(
    program: &Path,
    file: &Path,
    text: &str,
    offset: usize,
    overlay: Overlay,
) -> Vec<String> {
    let Some(call) = open_call(text, offset) else { return Vec::new() };
    let typed = text.get(call.argument..offset).unwrap_or("").trim_start();
    if !typed.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
        return Vec::new();
    }
    let mut shapes = shapes(program, file, text, (offset, &call), overlay);
    let chosen = chosen(&shapes, &call);
    if chosen >= shapes.len() {
        return Vec::new();
    }
    let shape = shapes.swap_remove(chosen);
    // The arguments before this one, each named or in its place, split at the call's own commas.
    let before = text.get(call.open + 1..call.argument).unwrap_or("");
    let (mut given, mut start, mut depth) = (Vec::new(), 0, 0_usize);
    scan(before, |at, ch| {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => {
                given.push(before.get(start..at).unwrap_or("").trim().to_owned());
                start = at + 1;
            }
            _ => {}
        }
        true
    });
    let named: Vec<&str> = given
        .iter()
        .filter_map(|argument| argument.split_once('=').map(|(name, _)| name.trim()))
        .filter(|name| name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_'))
        .collect();
    let in_place = given.iter().take_while(|argument| !argument.contains('=')).count();
    let unwritten = shape.names.into_iter().skip(in_place);
    unwritten.filter(|name| !name.is_empty() && !named.contains(&name.as_str())).collect()
}

/// The first argument of `call`, once there's a comma after it.
fn first_argument<'a>(text: &'a str, call: &Call) -> Option<&'a str> {
    let inside = text.get(call.open + 1..call.argument)?;
    let (mut end, mut depth) = (None, 0_usize);
    scan(inside, |at, ch| {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => end = Some(at),
            _ => {}
        }
        end.is_none()
    });
    inside.get(..end?).map(str::trim)
}

/// What `copy(value, ` takes: the fields of the struct `value` is, which ends at `at`. `None` where
/// that isn't known, or the program has a `copy` of its own.
fn copy(known: &Known<'_>, at: u32, value: &str) -> Option<Shape> {
    let own = known.module.items.iter().any(|item| matches!(item, Item::Function(def) if def.name == "copy"));
    let Some(Object::Value(ty)) = object(known, at).filter(|_| !own) else { return None };
    let owner = owner(&ty)?;
    let (def, place) = known.types().find(|(def, _)| def.name == owner)?;
    let mut params = vec![(String::new(), value.to_owned())];
    params.extend(field_params(known, &def.fields, place));
    let doc = fennec_check::builtin("copy").map(|builtin| builtin.doc.to_owned());
    Some(Shape::new("copy", params, &format!(" -> {owner}"), doc))
}

/// The signatures of what the call open at `offset` calls.
fn shapes(
    program: &Path,
    file: &Path,
    text: &str,
    (offset, call): (usize, &Call),
    mut overlay: Overlay,
) -> Vec<Shape> {
    let Some(callee) = callee(text, call.open) else { return Vec::new() };
    // `copy(unit, hp=3)` takes the fields of its first argument, which is left in its place.
    let copied = match &callee {
        Callee::Name(name) if name == "copy" => first_argument(text, call),
        _ => None,
    };
    let cut = match (&callee, copied) {
        (Callee::Member { dot, .. }, _) => *dot,
        (Callee::Name(name), Some(_)) => call.open - name.len(),
        (Callee::Name(_) | Callee::Case(_), _) => call.open,
    };
    let kept = copied.unwrap_or("");
    // A call that isn't closed yet may seem to end at the `)` of the call around it. Cutting it
    // only up to the cursor mends that one. And a line still being written is finished: the brackets
    // around the call are closed, and a block's head gets its `:` and a body.
    let line = text.get(..cut).and_then(|before| before.rfind('\n')).map_or(0, |newline| newline + 1);
    let closers = text.get(line..cut).map(left_open).unwrap_or_default();
    let line_end = text.get(offset..).and_then(|rest| rest.find('\n')).map_or(text.len(), |at| offset + at);
    let finished = ["", ":", ": pass"].map(|body| (line_end, format!("{closers}{body}")));
    let as_written = [call_end(text, call.open, offset), offset].map(|end| (end, String::new()));
    let Some(loaded) = as_written.into_iter().chain(finished).find_map(|(end, added)| {
        let mended = format!("{}{kept}{added}{}", text.get(..cut)?, text.get(end..)?);
        overlay.insert(file.to_path_buf(), mended);
        fennec_kit::load_despite_names(program, &text::shown(program), Entry::Everything, &overlay)
    }) else {
        return Vec::new();
    };
    let known = Known { module: &loaded.module, sources: &loaded.sources, types: None };
    let path = text::shown(file);
    let in_program = |at: usize| {
        let (_, base) = loaded.sources.by_path(&path)?;
        base.checked_add(u32::try_from(at).ok()?)
    };
    match &callee {
        Callee::Name(name) => {
            let changed = copied.and_then(|value| copy(&known, in_program(cut + value.len())?, value));
            changed.map_or_else(|| named(&known, name, &path), |shape| vec![shape])
        }
        Callee::Case(name) => case(&known, name),
        Callee::Member { dot, name } => {
            in_program(*dot).map(|at| method(&known, at, name)).unwrap_or_default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Call, Callee, call_end, callee, open_call};

    #[test]
    fn the_open_call_skips_strings_comments_and_inner_brackets() {
        let text = "x = hit(fighter, [1, 2], \"(,\", ";
        assert_eq!(open_call(text, text.len()), Some(Call { open: 7, commas: 3, argument: text.len() - 1 }));
        assert_eq!(callee(text, 7), Some(Callee::Name("hit".to_owned())));
        let text = "y = point.moved(1, f(2)) # (\nz = (";
        assert_eq!(open_call(text, 23), Some(Call { open: 15, commas: 1, argument: 18 }));
        assert_eq!(callee(text, 15), Some(Callee::Member { dot: 9, name: "moved".to_owned() }));
        assert_eq!(call_end(text, 15, 23), 24);
        assert_eq!(callee("x = .Lit(", 8), Some(Callee::Case("Lit".to_owned())));
        assert_eq!(callee("x = (1 + 2)(", 11), None);
    }
}
