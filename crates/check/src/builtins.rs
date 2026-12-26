//! The builtins' signatures: Python's builtins that Fennec keeps, `Ok`, `Err`, `replace` and
//! `ignore`, and the methods of built-in values. Methods that change a value need it held in
//! a `mut` place.

use fennec_syntax::{Arg, Diagnostic, Expr, ExprKind, Span};

use crate::function::FnCx;
use crate::infer::Hole;
use crate::messages::{mismatch, needless_mut, no_method, signature_of, wrong_count};
use crate::stdlib;
use crate::types::{Type, a, article};
use crate::{ParamType, Signature};

/// A function the language provides everywhere, called bare, as `len` and `round` are: how the
/// checker counts what it's given, and how an editor shows it in hover, signature help and
/// completion. None is declared in a file, so this is where each is described. Standard library
/// functions, like `json.loads`, are in `stdlib`, and exist only once imported.
pub struct Builtin {
    pub name: &'static str,
    /// Each way it's called: its parameters as written, then what it gives back.
    pub forms: &'static [(&'static [&'static str], &'static str)],
    /// What it does, for a reader.
    pub doc: &'static str,
    /// How many plain arguments it takes, at least and at most. `None` for `len` and `abs`, which
    /// are typed apart, through a type's own `def len` and `def abs`.
    arity: Option<(usize, usize)>,
    /// Whether an editor offers it as a name to write. `Ok` and `Err` are there only for what
    /// lowering writes, and `replace` only for the error that renames it to `copy`.
    pub offered: bool,
}

impl Builtin {
    /// Each way it's called, as `sorted(items, key=f) -> list[T]`.
    pub fn signatures(&self) -> impl Iterator<Item = String> + '_ {
        self.forms.iter().map(|(params, gives)| format!("{}({}) -> {gives}", self.name, params.join(", ")))
    }
}

/// A builtin the editor shows, with each way it's called and what it does.
const fn shown(
    name: &'static str,
    forms: &'static [(&'static [&'static str], &'static str)],
    arity: Option<(usize, usize)>,
    doc: &'static str,
) -> Builtin {
    Builtin { name, forms, doc, arity, offered: true }
}

/// A builtin no program writes, which an editor doesn't offer.
const fn hidden(name: &'static str, arity: (usize, usize)) -> Builtin {
    Builtin { name, forms: &[], doc: "", arity: Some(arity), offered: false }
}

/// A sized integer: `i8(x)` and the like.
const fn sized(
    name: &'static str,
    gives: &'static [(&'static [&'static str], &'static str)],
    doc: &'static str,
) -> Builtin {
    shown(name, gives, Some((1, 1)), doc)
}

/// What Python's `enumerate(items, 1)` and `start=1` are written as.
const COUNTS_FROM_0: &str = "`enumerate` counts from 0, so write `at + 1` where you'd count from 1";

/// Every builtin.
const BUILTINS: [Builtin; 35] = [
    shown(
        "len",
        &[(&["items"], "int")],
        None,
        "How many items a list, dict, set or bytes holds, or how many characters a string has: `len(\"café\")` is 4. A type with `def len(self) -> int` is counted by it.",
    ),
    shown(
        "abs",
        &[(&["x: int"], "int"), (&["x: float"], "float")],
        None,
        "A number without its sign. A type with `def abs(self) -> Self` gives its own.",
    ),
    hidden("Err", (1, 1)),
    hidden("Ok", (0, 1)),
    shown(
        "all",
        &[(&["items"], "bool")],
        Some((1, 1)),
        "Whether every item is `True`, and `True` when there are none. The items are bools: Fennec has no truthiness, so compare, as `all(x > 0 for x in xs)`.",
    ),
    shown(
        "any",
        &[(&["items"], "bool")],
        Some((1, 1)),
        "Whether any item is `True`, and `False` when there are none. The items are bools: Fennec has no truthiness, so compare, as `any(x > 0 for x in xs)`.",
    ),
    shown(
        "bytes",
        &[(&[], "bytes"), (&["items: list[int]"], "bytes")],
        Some((0, 1)),
        "Bytes: none, or one for each int in a list.",
    ),
    shown(
        "enumerate",
        &[(&["items"], "list[(int, T)]")],
        Some((1, 1)),
        "Each item with its place, from 0: `for at, name in enumerate(names):`.",
    ),
    shown(
        "float",
        &[(&["x"], "float")],
        Some((1, 1)),
        "A number as a float. It never fails: text is read with `float.parse(text)`, which can.",
    ),
    sized(
        "i8",
        &[(&["x: int"], "i8")],
        "An int as an `i8`, -128 to 127, which stops the program if it doesn't fit. `i8.from(x)?` fails instead, and `i8.parse(text)?` reads text.",
    ),
    sized(
        "i16",
        &[(&["x: int"], "i16")],
        "An int as an `i16`, -32,768 to 32,767, which stops the program if it doesn't fit. `i16.from(x)?` fails instead, and `i16.parse(text)?` reads text.",
    ),
    sized(
        "i32",
        &[(&["x: int"], "i32")],
        "An int as an `i32`, about minus to plus 2.1 billion, which stops the program if it doesn't fit. `i32.from(x)?` fails instead, and `i32.parse(text)?` reads text.",
    ),
    sized(
        "u8",
        &[(&["x: int"], "u8")],
        "An int as a `u8`, 0 to 255, which stops the program if it doesn't fit. `u8.from(x)?` fails instead, and `u8.parse(text)?` reads text.",
    ),
    sized(
        "u16",
        &[(&["x: int"], "u16")],
        "An int as a `u16`, 0 to 65,535, which stops the program if it doesn't fit. `u16.from(x)?` fails instead, and `u16.parse(text)?` reads text.",
    ),
    sized(
        "u32",
        &[(&["x: int"], "u32")],
        "An int as a `u32`, 0 to about 4.3 billion, which stops the program if it doesn't fit. `u32.from(x)?` fails instead, and `u32.parse(text)?` reads text.",
    ),
    sized(
        "u64",
        &[(&["x: int"], "u64")],
        "An int as a `u64`, 0 and up, which stops the program if it's below 0. `u64.from(x)?` fails instead, and `u64.parse(text)?` reads text.",
    ),
    sized("f32", &[(&["x"], "f32")], "The `f32` nearest a number. Text is read with `f32.parse(text)?`."),
    sized("i64", &[(&["x"], "int")], "`int` by the name of its size: `i64(small)` widens a smaller int."),
    sized("f64", &[(&["x"], "float")], "`float` by the name of its size."),
    shown(
        "copy",
        &[(&["value", "field=new", "..."], "Self")],
        Some((1, 1)),
        "A copy of a value with the fields named changed: `copy(player, level=3)`. The value itself stays as it was.",
    ),
    shown(
        "int",
        &[(&["x"], "int")],
        Some((1, 1)),
        "A number as an int, dropping what's after a float's point, and stopping the program on a float too big for an int. It never fails: text is read with `int.parse(text)`, which can.",
    ),
    shown(
        "list",
        &[(&["items"], "list[T]")],
        Some((1, 1)),
        "The items of anything you can loop over, in a new list.",
    ),
    shown(
        "max",
        &[(&["items", "key=f"], "T"), (&["a", "b", "..."], "T")],
        Some((1, usize::MAX)),
        "The largest of the items, or of the values given, compared with `<`, or by what `key` gives for each.",
    ),
    shown(
        "min",
        &[(&["items", "key=f"], "T"), (&["a", "b", "..."], "T")],
        Some((1, usize::MAX)),
        "The smallest of the items, or of the values given, compared with `<`, or by what `key` gives for each.",
    ),
    shown(
        "parallel",
        &[(&["items"], "list[T]")],
        Some((1, 1)),
        "In a `for` loop, runs the loop's body for its items on the runtime's threads: `for x in parallel(items):`. Over a server, `for conn in parallel(server):` takes each connection as a task of its own.",
    ),
    shown(
        "range",
        &[
            (&["stop: int"], "list[int]"),
            (&["start: int", "stop: int"], "list[int]"),
            (&["start: int", "stop: int", "step: int"], "list[int]"),
        ],
        Some((1, 3)),
        "The ints from `start`, or 0, up to but not including `stop`, `step` apart.",
    ),
    hidden("replace", (1, usize::MAX)),
    shown(
        "repr",
        &[(&["value"], "str")],
        Some((1, 1)),
        "The value as it's written in code: text in quotes, and a failure as it is, rather than its words.",
    ),
    shown(
        "reversed",
        &[(&["items"], "list[T]"), (&["text: str"], "str")],
        Some((1, 1)),
        "The items in the opposite order, in a new list, or a string's characters reversed.",
    ),
    shown(
        "round",
        &[(&["x: float"], "int"), (&["x: float", "places: int"], "float")],
        Some((1, 2)),
        "The nearest int, a half going to the even one (`round(2.5)` is 2), or the float nearest to `places` digits after the point.",
    ),
    shown(
        "set",
        &[(&[], "set[T]"), (&["items"], "set[T]")],
        Some((0, 1)),
        "An empty set, or the items of anything you can loop over, each once.",
    ),
    shown(
        "sorted",
        &[(&["items", "key=f", "reverse=False"], "list[T]")],
        Some((1, 1)),
        "The items in a new list, smallest first, compared with `<`, or by what `key` gives for each.",
    ),
    shown(
        "str",
        &[(&["value"], "str")],
        Some((1, 1)),
        "The value as text, as `print` shows it: a failure as its words.",
    ),
    shown(
        "sum",
        &[(&["items", "start=0"], "T")],
        Some((1, 2)),
        "The items added up, from `start`: 0, or 0.0 for floats.",
    ),
    shown(
        "zip",
        &[(&["a", "b"], "list[(A, B)]")],
        Some((2, 2)),
        "Each item of `a` with the item of `b` at the same place: `for name, score in zip(names, scores):`.",
    ),
];

/// Every builtin, as an editor shows them.
pub fn builtins() -> &'static [Builtin] {
    &BUILTINS
}

/// The builtin called `name`, if there is one.
pub fn builtin(name: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|builtin| builtin.name == name)
}

/// How the builtin `name` is written, as an editor shows it: `round(x: float) -> int` says what each
/// argument is.
fn written(name: &str, arity: (usize, usize)) -> String {
    match builtin(name) {
        Some(known) if !known.forms.is_empty() => known.signatures().collect::<Vec<_>>().join("` or `"),
        _ => signature_of(name, &[], arity),
    }
}

/// The names of the functions the language provides everywhere, called bare, as `round` and `len`.
pub(crate) fn names() -> impl Iterator<Item = &'static str> {
    BUILTINS.iter().map(|builtin| builtin.name)
}

/// Builtins whose arguments have to be plain values, not results or optionals.
const NEEDS_VALUES: [&str; 14] =
    ["float", "int", "range", "round", "i8", "i16", "i32", "u8", "u16", "u32", "u64", "f32", "i64", "f64"];

/// Whether a call of `name` is checked as a builtin's or a std function's: `len` and `abs` are
/// typed apart, through a type's own method.
pub(crate) fn is_builtin(name: &str) -> bool {
    BUILTINS.iter().any(|builtin| builtin.name == name && builtin.arity.is_some())
        || stdlib::function(name).is_some()
}

/// The modules a program can import a function of this name from, like `json` and `toml` for
/// `loads`: not one that keeps it for its own code, as `random` does its `random_int`.
pub(crate) fn modules_with(name: &str, span: Span) -> Vec<&'static str> {
    stdlib::functions()
        .filter_map(|builtin| builtin.split_once('.').filter(|(_, function)| *function == name))
        .map(|(module, _)| module)
        .filter(|module| *module != "intrinsics" && fennec_syntax::std_member(module, name, span).is_ok())
        .chain(fennec_syntax::importable_type(name))
        .collect()
}

/// A method of a built-in value: whether it changes the value, what it takes and gives
/// back, and how many arguments it takes.
pub(crate) struct Method {
    pub(crate) changes: bool,
    /// The types of its arguments, in order. Arguments past these can be anything.
    pub(crate) params: Vec<Type>,
    pub(crate) returns: Type,
    arity: (usize, usize),
    /// The types an arrow function passed to it receives, like the item for `remove_where`.
    receives: Vec<Type>,
}

pub(crate) fn reads(params: &[Type], returns: Type) -> Method {
    let count = params.len();
    Method { changes: false, params: params.to_vec(), returns, arity: (count, count), receives: Vec::new() }
}

fn changes(params: &[Type], returns: Type) -> Method {
    Method { changes: true, ..reads(params, returns) }
}

impl Method {
    /// Its signature as a person reads it, for a hover: `def split(self, str) -> list[str]`, with
    /// `ref self` when it changes the value, and the arguments that can be left out in `[...]`.
    /// A built-in method's entry has only its arguments' types, not their names.
    pub(crate) fn shown(&self, name: &str) -> String {
        let receiver = if self.changes { "ref self" } else { "self" };
        let mut takes = vec![receiver.to_owned()];
        for (at, param) in self.params.iter().enumerate() {
            takes.push(if at >= self.arity.0 { format!("[{param}]") } else { param.to_string() });
        }
        // One that takes any number, as `print`.
        if self.arity.1 > self.params.len() {
            takes.push("...".to_owned());
        }
        // What can fail is written as a signature says it: `-> str fails IoError`.
        let (gives, fails) = match &self.returns {
            Type::Result(value, error) => (value.as_ref(), Some(error.as_ref())),
            other => (other, None),
        };
        let gives = if *gives == Type::Unit { String::new() } else { format!(" -> {gives}") };
        let fails = fails.map_or_else(String::new, |error| format!(" fails {error}"));
        format!("def {name}({}){gives}{fails}", takes.join(", "))
    }

    /// An arrow function passed to this method receives an item.
    fn receiving(self, item: &Type) -> Method {
        Method { receives: vec![item.clone()], ..self }
    }

    /// The last `optional` arguments can be left out.
    pub(crate) fn optional(self, optional: usize) -> Method {
        Method { arity: (self.arity.0.saturating_sub(optional), self.arity.1), ..self }
    }

    /// Takes any number of arguments of any type.
    fn any_args(self) -> Method {
        Method { arity: (0, usize::MAX), ..self }
    }
}

/// The signature of a method or operator a built-in type has, for fitting it
/// to an interface: `abs` on an int, or `+` on text.
pub(crate) fn engine_signature(ty: &Type, name: &str) -> Option<Signature> {
    let param = |name: &str, ty: &Type, is_mut| ParamType {
        name: name.to_owned(),
        ty: ty.clone(),
        is_mut,
        default: None,
    };
    let (others, returns, is_mut) = if let Some(found) = method(ty, name) {
        (found.params, found.returns, found.changes)
    } else {
        let returns = match (ty, name) {
            (Type::Int | Type::Float, "+" | "-" | "*") | (Type::Str, "+") => ty.clone(),
            (Type::Int | Type::Float | Type::Str, "<") => Type::Bool,
            _ => return None,
        };
        (vec![ty.clone()], returns, false)
    };
    let mut params = vec![param("self", ty, is_mut)];
    params.extend(others.iter().map(|other| param("other", other, false)));
    Some(Signature { params, returns, can_fail: false, generator: false, generics: Vec::new() })
}

pub(crate) fn method(ty: &Type, name: &str) -> Option<Method> {
    // Every collection knows its length, and so does a tuple.
    let sized = matches!(
        ty,
        Type::List(_)
            | Type::Array(..)
            | Type::Set(_)
            | Type::Dict(..)
            | Type::Table(_)
            | Type::Str
            | Type::Bytes
            | Type::Tuple(_)
    );
    if sized && name == "len" {
        return Some(reads(&[], Type::Int));
    }
    if matches!(ty, Type::Int | Type::Float | Type::Sized(crate::types::Num::F32)) && name == "abs" {
        return Some(reads(&[], ty.clone()));
    }
    if matches!(ty, Type::Float) && name == "is_nan" {
        return Some(reads(&[], Type::Bool));
    }
    match ty {
        Type::List(item) => list_method(item, name),
        Type::Set(item) => set_method(item, name),
        Type::Dict(key, value) => dict_method(key, value, name),
        Type::Table(item) => id_map_method(item, name),
        Type::Str => str_method(name),
        Type::Bytes => bytes_method(name),
        Type::Named(type_name) => named_method(type_name, name),
        _ => None,
    }
}

fn list_method(item: &Type, name: &str) -> Option<Method> {
    let item = item.clone();
    Some(match name {
        "append" => changes(&[item], Type::Unit),
        "insert" => changes(&[Type::Int, item], Type::Unit),
        "clear" => changes(&[], Type::Unit),
        "remove_where" => changes(&[], Type::Unit).receiving(&item).any_args(),
        "sort" => changes(&[], Type::Unit).receiving(&item),
        "pop" => changes(&[Type::Int], Type::optional(item)).optional(1),
        "reserve" => changes(&[Type::Int], Type::Unit),
        "capacity" => reads(&[], Type::Int),
        _ => return None,
    })
}

fn set_method(item: &Type, name: &str) -> Option<Method> {
    Some(match name {
        "add" | "discard" => changes(std::slice::from_ref(item), Type::Unit),
        "clear" => changes(&[], Type::Unit),
        _ => return None,
    })
}

fn dict_method(key: &Type, value: &Type, name: &str) -> Option<Method> {
    let (key, value) = (key.clone(), value.clone());
    Some(match name {
        "pop" => changes(&[key], Type::optional(value)),
        "get" => reads(&[key, value.clone()], Type::optional(value)).optional(1),
        "keys" => reads(&[], Type::list(key)),
        "values" => reads(&[], Type::list(value)),
        "items" => reads(&[], Type::list(Type::Tuple(vec![key, value]))),
        "clear" => changes(&[], Type::Unit),
        _ => return None,
    })
}

/// `copy(x)` with no fields: every copy is a snapshot already, as a plain `=` or argument makes
/// one, so taking the call off changes nothing the program does.
fn plain_copy(call: Span, value: Span) -> Diagnostic {
    Diagnostic::new("there's no plain `copy(...)`: every copy is a snapshot already", call)
        .with_help("use the value itself, which `fennec fix` writes; `copy(x, field=new)` still changes fields as it copies")
        .with_fix(Span { start: call.start, end: value.start }, "")
        .with_fix(Span { start: value.end, end: call.end }, "")
}

fn id_map_method(item: &Type, name: &str) -> Option<Method> {
    let id = Type::Id(Box::new(item.clone()));
    let item = item.clone();
    Some(match name {
        "add" => changes(&[item], id),
        "remove" => changes(&[id], Type::optional(item)),
        "get" => reads(&[id], Type::optional(item)),
        "modify" => changes(&[id], Type::Bool).receiving(&item).any_args(),
        "remove_where" => changes(&[], Type::Unit).receiving(&item).any_args(),
        "values" => reads(&[], Type::list(item)),
        "ids" => reads(&[], Type::list(id)),
        "items" => reads(&[], Type::list(Type::Tuple(vec![id, item]))),
        "clear" => changes(&[], Type::Unit),
        _ => return None,
    })
}

fn str_method(name: &str) -> Option<Method> {
    let text = Type::Str;
    Some(match name {
        "upper" | "lower" => reads(&[], Type::Str),
        // White space, or any of the characters given, as Python's.
        "strip" | "lstrip" | "rstrip" => reads(std::slice::from_ref(&text), Type::Str).optional(1),
        "split" => reads(&[text], Type::list(Type::Str)).optional(1),
        "replace" => reads(&[text.clone(), text], Type::Str),
        "find" => reads(&[text], Type::optional(Type::Int)),
        "join" => reads(&[Type::list(Type::Str)], Type::Str),
        "encode" => reads(&[], Type::Bytes),
        "code" => reads(&[], Type::Int),
        "codes" => reads(&[], Type::list(Type::Int)),
        _ => return None,
    })
}

/// `data.decode()` reads UTF-8 text, and fails on bytes that aren't. `data.hex()` writes
/// each byte as two hex digits, with `sep` between bytes if it's given.
fn bytes_method(name: &str) -> Option<Method> {
    Some(match name {
        "decode" => reads(&[], Type::result(Type::Str, Type::named("InvalidValue"))),
        "hex" => reads(&[Type::Str], Type::Str).optional(1),
        _ => return None,
    })
}

/// The named arguments a method written in Rust takes, past its plain ones, like `sort`'s `key`.
pub(crate) fn named_arguments(ty: &Type, name: &str) -> &'static [&'static str] {
    match ty.type_name() {
        _ if name == "sort" => &["key", "reverse"],
        Some("Net") if name == "_connect" => &["timeout", "tls"],
        Some("Net") if name == "_listen" => &["tls"],
        // `crlf=True` takes a line as ending only at `\r\n`, as HTTP and SMTP do, and `max_line=` is
        // the most bytes a line may hold.
        Some("Connection") if name == "read_line" => &["crlf", "max_line", "timeout"],
        Some(owner) if waits_on_network(owner, name) => &["timeout"],
        // `durable=False` puts a whole file in its path's place without waiting for the disk.
        Some("Fs") if matches!(name, "write_text" | "write_bytes") => &["durable"],
        Some("Process") if name == "run" => &["cwd", "env", "input", "most_output", "timeout"],
        Some("Net") if matches!(name, "get" | "post" | "request") => {
            &["body", "headers", "json", "most_body", "params", "timeout"]
        }
        _ => &[],
    }
}

/// Whether a method waits on the network, so it takes `timeout=`, a `Duration`.
fn waits_on_network(type_name: &str, name: &str) -> bool {
    matches!(
        (type_name, name),
        ("Net", "_connect")
            | (
                "Connection",
                "read" | "_body" | "read_line" | "_read_head" | "start_tls" | "write" | "_write_parts"
            )
            | ("Server", "_accept")
            | ("UdpSocket", "receive")
    )
}

/// Methods of capabilities, and of standard library types that are written in Rust.
fn named_method(type_name: &str, name: &str) -> Option<Method> {
    Some(match (type_name, name) {
        ("Stdout", "print" | "write") => reads(&[], Type::Unit).any_args(),
        ("Stdout", "captured") => reads(&[], Type::Str),
        ("Clock", "now") => reads(&[], Type::named("Instant")),
        ("Clock", "time") => reads(&[], Type::named("Time")),
        ("Args", "len") | ("Entropy", "seed") => reads(&[], Type::Int),
        // A test's printed lines, sorted, since tasks print in no fixed order; and standard
        // input's lines.
        ("Stdout", "sorted_lines") | ("Stdin", "lines") => reads(&[], Type::list(Type::Str)),
        // The next line without its ending, `None` at the end, and up to `size` bytes, empty at
        // the end: what makes `Stdin` a `Reader`.
        ("Stdin", "read_line") => reads(&[], Type::result(Type::optional(Type::Str), Type::named("IoError"))),
        ("Stdin", "read_chunk") => reads(&[Type::Int], Type::result(Type::Bytes, Type::named("IoError"))),
        ("Clock", "sleep") => reads(&[Type::named("Duration")], Type::Unit),
        ("Entropy", "bytes") => reads(&[Type::Int], Type::Bytes),
        _ => return stdlib::method(type_name, name),
    })
}

/// Whether only a test's own body can call this method, on the fake capability it received.
#[must_use]
pub fn only_in_tests(owner: &str, name: &str) -> bool {
    test_only(&Type::named(owner), name).is_some()
}

/// What to say of a method only a test's own body can call, on the fake capability it received.
fn test_only(ty: &Type, name: &str) -> Option<&'static str> {
    let Type::Named(owner) = ty else { return None };
    Some(match (owner.as_str(), name) {
        ("Stdout", "captured" | "sorted_lines") => {
            "only a test's own body can read what it printed, from the `Stdout` it received"
        }
        ("Net", "script" | "requests") => {
            "only a test's own body can script or read the fake `Net` it received"
        }
        // Only a test's fake `Process` is scripted, and says what ran.
        ("Process", "script" | "ran") => {
            "only a test's own body can script or read the fake `Process` it received"
        }
        ("Env", "set") => "only a test's own body can set what the fake `Env` it received holds",
        ("Signals", "stop") => "only a test's own body can stop the fake `Signals` it received",
        ("Stderr", "captured") => {
            "only a test's own body can read what it wrote, from the `Stderr` it received"
        }
        _ => return None,
    })
}

/// Each method std declares and the compiler has, as `("Fs", "exists")`, with the type it's of. The
/// library a program is checked with leaves them out, so they're read from its source the first
/// time a mistake asks.
fn built_in_methods() -> &'static [(String, String)] {
    static FOUND: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    FOUND.get_or_init(|| {
        let declared = fennec_syntax::engine_declarations().unwrap_or_default();
        declared.into_iter().filter_map(|one| Some((one.owner?.0, one.def.name))).collect()
    })
}

/// A method a built-in type doesn't have, with the name it has now if it was renamed: a table's
/// `insert` is `add`. The name comes straight after the value and its dot, as `fennec fmt` writes it.
fn renamed_method(object: &Expr, ty: &Type, name: &str, span: Span) -> Diagnostic {
    let diagnostic = no_method(ty, name, span);
    if name != "insert" || !matches!(ty, Type::Table(_)) {
        return diagnostic;
    }
    let at = object.span.end + 1;
    diagnostic
        .with_help("a table's `insert` is called `add` now")
        .with_fix(Span { start: at, end: at + 6 }, "add")
}

/// A `_` method is its type's own, written in Rust for the standard library's code, as a `_`
/// field is: called from anywhere else, it's refused.
fn private_method(ty: &Type, name: &str, span: Span) -> Option<Diagnostic> {
    if !name.starts_with('_') || span.in_prelude() {
        return None;
    }
    let owner = ty.type_name().unwrap_or_default();
    let message = format!("`{name}` is private to `{owner}`");
    let help = format!(
        "only the standard library's own code can reach `_` names: go through one of `{owner}`'s other methods"
    );
    Some(Diagnostic::new(message, span).with_help(help))
}

impl FnCx<'_> {
    /// `process.run` takes a program and its arguments, or one template.
    fn process_run_given(&mut self, given: &[(Type, Span)], span: Span) {
        // A template with no values says nothing of what its values are, so this does.
        let text_template = Type::Generic("Template".to_owned(), vec![Type::Str]);
        let first = given.first().map(|(ty, _)| self.checker.settled(ty));
        if matches!(&first, Some(Type::Generic(name, _)) if name == "Template")
            && let [(ty, _)] = given
        {
            self.checker.fits(&text_template, ty);
        }
        let open = |ty: &Type| matches!(ty, Type::Unknown | Type::Var(_));
        let fits = match (first.as_ref(), given.len()) {
            (Some(Type::Str), 2) => true,
            (Some(ty), 1) => matches!(ty, Type::Generic(name, _) if name == "Template") || open(ty),
            (Some(ty), 2) => open(ty),
            _ => false,
        };
        if !fits {
            let message =
                "`run` takes the program, then its arguments as a list, never one string a shell would split";
            let help = "like `process.run(\"git\", [\"log\", \"--oneline\"])`, or `process.run(\"ls\", [])` for none, or a template, `process.run(t\"git log {name}\")`";
            self.error(Diagnostic::new(message, span).with_help(help));
        }
    }

    /// What to call instead of a method a built-in type doesn't have: the one of its methods
    /// spelled most like it, or, for a type with a few, each of them, as `Stderr`'s `write_line`
    /// for a `print` it hasn't got. Its methods are found among the built-in ones and every method
    /// name the standard library writes, asked of the type one by one.
    pub(crate) fn methods_like(&self, ty: &Type, name: &str) -> Option<String> {
        let program = &self.checker.program;
        let written = program.functions.keys().filter_map(|key| key.rsplit('.').next());
        let owner = ty.method_owner();
        let built_in = built_in_methods().iter().filter(|(of, _)| Some(of.as_str()) == owner);
        let mut has: Vec<&str> = built_in
            .map(|(_, name)| name.as_str())
            .chain(written)
            .filter(|candidate| !candidate.starts_with('_') && *candidate != name)
            .filter(|candidate| test_only(ty, candidate).is_none())
            .filter(|candidate| {
                let of_owner = |owner| program.method(owner, candidate);
                method(ty, candidate).is_some()
                    || ty.method_owner().and_then(of_owner).is_some_and(|(_, entry)| entry.def.takes_self())
            })
            // What an operator, `len(x)`, `str(x)` or a loop calls is never called by its name.
            .filter(|candidate| {
                candidate.starts_with(char::is_alphabetic)
                    && !matches!(*candidate, "len" | "str" | "iter" | "in" | "hash" | "serialize")
            })
            .collect();
        has.sort_unstable();
        has.dedup();
        if let Some(similar) = crate::messages::spelled_most_like(name, has.iter().copied()) {
            return Some(format!("did you mean `{similar}`?"));
        }
        let shown = ty.type_name().map_or_else(|| ty.to_string(), str::to_owned);
        match has.as_slice() {
            [] => None,
            [one] => Some(format!("`{shown}` has `{one}`")),
            listed if listed.len() <= 16 => {
                let (last, rest) = listed.split_last()?;
                let rest: Vec<String> = rest.iter().map(|method| format!("`{method}`")).collect();
                Some(format!("`{shown}`'s methods are {} and `{last}`", rest.join(", ")))
            }
            _ => None,
        }
    }

    /// Why a builtin method can't be called here, if it can't: it's private to the standard
    /// library, or it's for a test's own fakes and this isn't a test.
    fn refused_method(&self, ty: &Type, name: &str, span: Span) -> Option<Diagnostic> {
        if let Some(private) = private_method(ty, name, span) {
            return Some(private);
        }
        let help = test_only(ty, name).filter(|_| !self.in_a_test())?;
        Some(no_method(ty, name, span).with_help(help))
    }

    /// A method a builtin type hasn't got: the one another language's name means, or those like it.
    fn missing_method(&mut self, object: &Expr, ty: &Type, name: &str, span: Span) -> Diagnostic {
        let mut missing = renamed_method(object, ty, name, span);
        // `use append` is no help for a type that hasn't got one, as a `SortedSet`.
        let appends = method(ty, "append").is_some()
            || ty.method_owner().is_some_and(|owner| self.checker.program.method(owner, "append").is_some());
        if matches!(name, "push" | "add")
            && !appends
            && !matches!(ty, Type::Dict(..) | Type::Str | Type::LiteralStr)
        {
            missing.help = None;
        }
        if missing.help.is_none()
            && let Some(help) = self.methods_like(ty, name)
        {
            missing = missing.with_help(help);
        }
        missing
    }

    pub(crate) fn builtin_method(
        &mut self,
        object: &Expr,
        ty: &Type,
        name: &str,
        args: &[Arg],
        span: Span,
    ) -> Type {
        let Some(method) = method(ty, name) else {
            let missing = self.missing_method(object, ty, name, span);
            return self.unusable(missing, args);
        };
        if let Some(refused) = self.refused_method(ty, name, span) {
            return self.unusable(refused, args);
        }
        // What changes a `list[LiteralStr]` takes only text written in the source, as the list
        // does (`literal.rs`), though reading it gives a `list[str]`.
        let stored = if method.changes { self.stored_type(object) } else { None };
        let method = match stored.map(|stored| self.checker.settled(&stored)) {
            Some(stored) if stored.has_literal() => self::method(&stored, name).unwrap_or(method),
            _ => method,
        };
        self.note_capability_wait(ty, name, span);
        if method.changes {
            self.mut_place(object, &format!("`{name}` changes it, so call it on something held in a mut name, like `items.{name}(...)`"));
        }
        if ty.type_name() == Some("Net") && matches!(name, "get" | "post" | "request") {
            self.one_request_body(args, span);
        }
        let named = named_arguments(ty, name);
        let plain = self.builtin_args(name, args, named, (&method.params, &method.receives), span);
        // `items.sort()` compares the items with `<`, as `sorted(items)` does, unless `key=` says
        // what to compare.
        if let (Type::List(item), "sort") = (ty, name)
            && plain.is_empty()
            && !args.iter().any(|arg| arg.name.as_deref() == Some("key"))
        {
            self.needs_order(name, item, Some(object), span);
        }
        self.no_secret_printed(ty, name, &plain);
        if *ty == Type::named("Process") && name == "run" {
            self.process_run_given(&plain, span);
        }
        if (name == "write" && *ty == Type::named("Connection")
            || name == "send_to" && *ty == Type::named("UdpSocket"))
            && let [(data, at), ..] = plain.as_slice()
            && !matches!(data, Type::Str | Type::Bytes | Type::Unknown | Type::Var(_))
        {
            self.error(
                mismatch("what's written", &Type::Bytes, data, *at)
                    .with_help("a connection sends `bytes`, or a `str` as its UTF-8 bytes"),
            );
        }
        if name == "run" && *ty == Type::named("Process") {
            // Checked by `process_run_given`, above.
        } else if plain.len() < method.arity.0 || plain.len() > method.arity.1 {
            let signature = signature_of(&format!("{ty}.{name}"), &method.params, method.arity);
            let mut problem = wrong_count(name, &signature, method.arity, &plain, span);
            if plain.len() > method.arity.1
                && let Some(help) = crate::habits::extra_argument_help(ty, name)
            {
                problem.help = Some(help.to_owned());
            } else if plain.len() > method.arity.1 && !named.is_empty() {
                let by_name: Vec<String> = named.iter().map(|name| format!("`{name}=`")).collect();
                let help = format!("what else it takes goes by name: {}", crate::holds::joined(&by_name));
                problem.help = Some(help);
            }
            self.error(problem);
        }
        // `Fs` takes a file's path as a `Path` or as text.
        let path = *ty == Type::named("Fs");
        for ((actual, at), expected) in plain.iter().zip(&method.params) {
            let as_path = path && *expected == Type::Str && *actual == Type::named("Path");
            // A generator of text, which can fail: `join` loops over it here, which passes its
            // failure up.
            let generated = name == "join"
                && matches!(actual, Type::Iterator(item, _) if self.checker.fits(&Type::Str, item));
            if as_path || generated || self.checker.fits(expected, actual) {
                continue;
            }
            if path && *expected == Type::Str {
                let message =
                    format!("`{name}` takes a path, as a str or a `Path`, but this is {}", a(actual));
                let help = "pass the path as text, as `\"data/scores.txt\"`, or a `Path`";
                self.error(Diagnostic::new(message, *at).with_help(help));
                continue;
            }
            let expected = self.checker.settled(expected);
            self.mismatched(&format!("`{name}`'s argument"), &expected, actual, *at);
        }
        // `get` has no default of its own, since an optional's `else` says it.
        if let (Type::Dict(_, value), "get", [(_, key), (_, default)]) = (ty, name, plain.as_slice()) {
            self.error(get_with_default(object, args, span, (*key, *default)));
            return value.as_ref().clone();
        }
        method.returns
    }

    /// `name` takes no `key=`.
    fn takes_no_key(&mut self, name: &str, span: Span) {
        let help = if name == "sum" {
            "write what to add up in its brackets, as `sum(item.size for item in items)`"
        } else {
            "take `key=` off"
        };
        self.error(Diagnostic::new(format!("`{name}` doesn't take `key`"), span).with_help(help));
    }

    /// Refuses a call written as Python takes it, and gives the type to go on with.
    fn written_as_in_python(
        &mut self,
        name: &str,
        args: &[Arg],
        plain: &[(Type, Span)],
        span: Span,
    ) -> Option<Type> {
        if self.unnamed_key(name, plain) {
            return Some(Type::Unknown);
        }
        (name == "float" && self.named_float(args, span)).then_some(Type::Float)
    }

    /// Refuses `sorted(units, (unit) => unit.name)`, whose function to order by has no `key=`, and
    /// says whether it did.
    fn unnamed_key(&mut self, name: &str, plain: &[(Type, Span)]) -> bool {
        let function = |ty: &Type| matches!(ty, Type::Function(_) | Type::Arrow(..));
        let [(items, _), (by, at)] = plain else { return false };
        if !matches!(name, "min" | "max" | "sorted") || !function(by) || function(items) {
            return false;
        }
        let start = Span { start: at.start, end: at.start };
        self.error(
            Diagnostic::new(format!("`{name}` takes what to order by with its name"), *at)
                .with_help(format!("write `key=` before it, as `{name}(items, key=(item) => item.name)`"))
                .with_fix(start, "key="),
        );
        true
    }

    /// Refuses `float("inf")`, with the name std has for it, and says whether it did. std's own code
    /// reads text so, and one with an `except` is told of `parse`.
    fn named_float(&mut self, args: &[Arg], span: Span) -> bool {
        let by_hand = !span.in_prelude() && !crate::lend_lowering::not_written_by_hand(span);
        if !by_hand || self.failure_taken.contains(&(span.start, span.end)) {
            return false;
        }
        let Some((constant, at)) = args.first().and_then(|arg| endless(&arg.value)) else { return false };
        let message = "`float(...)` converts a number, and this is one the library has a name for";
        let help = format!("write `{constant}`, after `from std import math` at the top of the file");
        self.error(Diagnostic::new(message, at).with_help(help));
        true
    }

    /// `{name}(other=...)`, where `name` takes only `named` by name.
    fn no_parameter(&mut self, name: &str, other: &str, named: &[&str], at: Span) {
        let help = if name == "enumerate" && other == "start" {
            format!("take `start=` off: {COUNTS_FROM_0}")
        } else if name == "print" && other == "end" {
            "write `stdout.write(text)`, which adds no new line after the text".to_owned()
        } else if name == "print" && other == "sep" {
            "write it as one f-string, as `f\"{first}, {second}\"`, or join a list of texts with `\", \".join(names)`"
                .to_owned()
        } else if named.is_empty() {
            format!("take `{other}=` off: `{name}` takes nothing by name")
        } else {
            match (name, other) {
                ("min" | "max", "default") => format!(
                    "see that there's something to look at first, as `{name}(items) if len(items) > 0 else 0`"
                ),
                _ => named_help(other, named, &format!("take `{other}=` off: `{name}` takes ")),
            }
        };
        let message = format!("`{name}` has no parameter called `{other}`");
        self.error(Diagnostic::new(message, at).with_help(help));
    }

    /// Checks a builtin's arguments: none is `mut`, and only those in `named` may be named.
    /// Returns the plain arguments' types and where they are.
    fn builtin_args(
        &mut self,
        name: &str,
        args: &[Arg],
        named: &[&str],
        (params, receives): (&[Type], &[Type]),
        span: Span,
    ) -> Vec<(Type, Span)> {
        let mut plain = Vec::new();
        let mut start = None;
        let mut position = 0;
        for arg in args {
            let reported = self.reported;
            let goes = cased_param(arg, params, &mut position);
            if goes.is_some() && !crate::expect::written_with_cases(&arg.value) {
                self.cases_may_be_named(&arg.value);
            }
            if name == "modify" {
                self.changer = Some((arg.value.span.start, arg.value.span.end));
            }
            let compares = compares_two(name, arg);
            let ty = self.called_as(name, arg, compares.as_deref().unwrap_or(receives), goes);
            match arg.name.as_deref() {
                Some("key") if !named.contains(&"key") => self.takes_no_key(name, span),
                // A key refused already, as one that changes a name around it, is said once.
                Some("key") if self.reported == reported => self.key_needs_order(name, &ty, arg.value.span),
                Some("key") => {}
                Some("start") if named.contains(&"start") => start = Some((ty, arg.value.span)),
                Some("timeout") if named.contains(&"timeout") => {
                    if !self.checker.fits(&Type::named("Duration"), &ty) {
                        self.error(mismatch("`timeout`", &Type::named("Duration"), &ty, arg.value.span));
                    }
                }
                Some("body") if named.contains(&"body") => {
                    if !matches!(self.checker.settled(&ty), Type::Str | Type::Bytes | Type::Unknown) {
                        self.error(
                            mismatch("what's sent", &Type::Bytes, &ty, arg.value.span)
                                .with_help("a request sends `bytes`, or a `str` as its UTF-8 bytes"),
                        );
                    }
                }
                Some("json") if named.contains(&"json") => self.json_body(&ty, arg.value.span),
                Some("input") if named.contains(&"input") => {
                    if !matches!(self.checker.settled(&ty), Type::Str | Type::Bytes | Type::Unknown) {
                        self.error(
                            mismatch("what the program reads", &Type::Str, &ty, arg.value.span)
                                .with_help("`input=` is what the program reads from its standard input, as a `str` or `bytes`"),
                        );
                    }
                }
                Some("cwd") if named.contains(&"cwd") => {
                    if !matches!(self.checker.settled(&ty), Type::Str)
                        && !self.checker.fits(&Type::named("Path"), &ty)
                    {
                        self.error(
                            mismatch("`cwd`", &Type::Str, &ty, arg.value.span).with_help(
                                "`cwd=` is the folder the program runs in, as a `Path` or a `str`",
                            ),
                        );
                    }
                }
                Some(option @ ("headers" | "params" | "env")) if named.contains(&option) => {
                    let wanted = Type::Dict(Box::new(Type::Str), Box::new(Type::Str));
                    if !self.checker.fits(&wanted, &ty) {
                        self.error(mismatch(&format!("`{option}`"), &wanted, &ty, arg.value.span));
                    }
                }
                Some("tls") if named.contains(&"tls") => self.tls_option(name, &ty, arg.value.span),
                Some(option @ ("crlf" | "durable" | "reverse")) if named.contains(&option) => {
                    self.option_is(option, &Type::Bool, &ty, arg.value.span);
                }
                Some(
                    option
                    @ ("indent" | "level" | "port" | "most_output" | "most_body" | "most" | "max_line"),
                ) if named.contains(&option) => self.option_is(option, &Type::Int, &ty, arg.value.span),
                Some(option @ ("names" | "extra")) if named.contains(&option) => {
                    self.json_option(option, &ty, arg.value.span);
                }
                Some(other) => self.no_parameter(name, other, named, arg.value.span),
                None => plain.push((ty, arg.value.span)),
            }
        }
        if args.iter().any(|arg| arg.is_mut) {
            self.error(needless_mut(name, span));
        }
        plain.extend(start);
        plain
    }

    fn one_request_body(&mut self, args: &[Arg], span: Span) {
        let given = |option: &str| args.iter().any(|arg| arg.name.as_deref() == Some(option));
        if given("body") && given("json") {
            let message = "a request sends `body=` or `json=`, not both";
            self.error(
                Diagnostic::new(message, span).with_help("`json=` sends a value as JSON, as its body"),
            );
        }
    }

    /// `tls=`: whether `connect` uses TLS, and the `Certificate` a server shows, if any.
    fn tls_option(&mut self, method: &str, ty: &Type, span: Span) {
        let wanted =
            if method == "_connect" { Type::Bool } else { Type::optional(Type::named("Certificate")) };
        if !self.checker.fits(&wanted, ty) {
            self.error(mismatch("`tls`", &wanted, ty, span));
        }
    }

    /// `ty` has to be what `option=` takes.
    fn option_is(&mut self, option: &str, wanted: &Type, ty: &Type, span: Span) {
        if !self.checker.fits(wanted, ty) {
            self.error(mismatch(&format!("`{option}`"), wanted, ty, span));
        }
    }

    /// `names=` and `extra=` take a case of `JsonNames` and `JsonExtra`, like `.CamelCase`.
    pub(crate) fn json_option(&mut self, option: &str, ty: &Type, span: Span) {
        let expected = Type::named(if option == "names" { "JsonNames" } else { "JsonExtra" });
        if !self.checker.fits(&expected, ty) {
            let cases = if option == "names" {
                "`.SnakeCase`, `.CamelCase`, `.PascalCase` or `.KebabCase`"
            } else {
                "`.Error` or `.Ignore`"
            };
            self.error(
                mismatch(&format!("`{option}`"), &expected, ty, span).with_help(format!("write {cases}")),
            );
        }
    }

    /// Checks that what `str` or `repr` is given has text.
    fn shown_as_text(&mut self, name: &str, plain: &[(Type, Span)]) {
        for (given, at) in plain {
            match name {
                "str" => self.shown(given, "`str` of this", *at),
                "repr" => {
                    if self.checker.settled(given) == Type::Unit {
                        self.shown(given, "`repr` of this", *at);
                    }
                    self.no_handle_shown(given, "`repr` of this", *at);
                }
                _ => {}
            }
        }
    }

    pub(crate) fn call_builtin(&mut self, name: &str, args: &[Arg], span: Span) -> Type {
        if name == "copy" && args.len() > 1 {
            return self.replace(args, span);
        }
        if let ("copy", [arg]) = (name, args)
            && arg.name.is_none()
        {
            let ty = self.expr(&arg.value);
            self.error(plain_copy(span, arg.value.span));
            return ty;
        }
        if name == "replace" {
            self.error(replace_called(span));
            return self.replace(args, span);
        }
        if let Some(problem) = several_with_a_key(name, args, span) {
            self.error(problem);
            return Type::Unknown;
        }
        // A `sum` adds the parts of `parallel(xs)` at once.
        if let ("sum", Some(first)) = (name, args.first()) {
            self.runs_rounds_of(&first.value);
        }
        // An arrow function passed as `key` receives the items of the first argument.
        let first = args
            .iter()
            .find(|arg| arg.name.is_none())
            .map_or(Type::Unknown, |arg| self.peek_type(&arg.value));
        let item = self.peek_item(&first, span);
        let named: &[&str] = match (name, stdlib::function(name)) {
            ("min" | "max", _) => &["key"],
            ("sorted", _) => &["key", "reverse"],
            ("sum", _) => &["start"],
            (_, Some((_, function))) => function.named,
            _ => &[],
        };
        let sized = self.sized_among(name, args);
        let plain = self.builtin_args(name, args, named, (&sized, std::slice::from_ref(&item)), span);
        let (low, high) = match stdlib::function(name) {
            Some((_, function)) => function.arity,
            None => BUILTINS
                .iter()
                .find(|builtin| builtin.name == name)
                .and_then(|builtin| builtin.arity)
                .unwrap_or((0, 0)),
        };
        if let Some(ty) = self.written_as_in_python(name, args, &plain, span) {
            return ty;
        }
        if plain.len() < low || plain.len() > high {
            let mut problem = wrong_count(name, &written(name, (low, high)), (low, high), &plain, span);
            if name == "enumerate" {
                problem.help = Some(COUNTS_FROM_0.to_owned());
            }
            self.error(problem);
            return Type::Unknown;
        }
        if name == "sum" {
            return self.sum(args, &plain, span);
        }
        // `u8(300)`: a number written out that can't fit is an error now, as `x: u8 = 300` is.
        if let Some(num) = crate::types::Num::named(name)
            && let Some(arg) = args.iter().find(|arg| arg.name.is_none())
        {
            self.literal_fits(num, &arg.value);
        }
        self.shown_as_text(name, &plain);
        let result = self.builtin_result(name, &plain, span);
        let keyed = args.iter().any(|arg| arg.name.as_deref() == Some("key"));
        // One argument holds the items: `max(scores)` or `sorted(scores)`, not `max(a, b)`.
        let holder = match plain.as_slice() {
            [_] => args.iter().find(|arg| arg.name.is_none()).map(|arg| &arg.value),
            _ => None,
        };
        if matches!(name, "min" | "max") && !keyed && !self.needs_order(name, &result, holder, span) {
            return Type::Unknown;
        }
        if name == "sorted"
            && !keyed
            && let Type::List(item) = self.checker.settled(&result)
        {
            self.needs_order(name, &item, holder, span);
        }
        result
    }

    /// What a loop over a value of this type gives, without reporting anything about it.
    fn peek_item(&mut self, ty: &Type, span: Span) -> Type {
        let report = std::mem::replace(&mut self.report, false);
        let item = self.item_type(ty, span);
        self.report = report;
        item
    }

    /// For `min` and `max` of two or more values, and `math.atan2` and `math.hypot`, the sized
    /// number one of them is, given for each, so a number literal among them takes that size:
    /// `max(speed, 0.0)` for an `f32` `speed`. Nothing for any other builtin.
    fn sized_among(&mut self, name: &str, args: &[Arg]) -> Vec<Type> {
        let plain: Vec<&Arg> = args.iter().filter(|arg| arg.name.is_none()).collect();
        if !matches!(name, "min" | "max" | "math.atan2" | "math.hypot") || plain.len() < 2 {
            return Vec::new();
        }
        let mut sized = plain.iter().any(|arg| crate::expect::floating(&arg.value)).then_some(Type::Float);
        for arg in &plain {
            if !crate::expect::number_literal(&arg.value) {
                let ty = self.peek_type(&arg.value);
                match self.checker.settled(&ty) {
                    // One of numbers written out, as `3.0 if fast else 4.0`, is a float until it's
                    // beside an `f32`.
                    Type::Float => sized = Some(Type::Float),
                    ty @ Type::Sized(_) => {
                        sized = Some(ty);
                        break;
                    }
                    _ => {}
                }
            }
        }
        sized.map_or_else(Vec::new, |ty| vec![ty; plain.len()])
    }

    /// A number written out, or one negated, given to `u8(...)`, `f32(...)` and the like, which has
    /// to fit.
    fn literal_fits(&mut self, num: crate::types::Num, value: &Expr) {
        use fennec_syntax::{ExprKind, UnaryOp};
        // `f32(1e39)`: a float written out past an `f32`'s largest, which would stop the program.
        let float = match &value.kind {
            ExprKind::Float(x) => Some(*x),
            ExprKind::Unary { op: UnaryOp::Neg, expr } if let ExprKind::Float(x) = expr.kind => Some(-x),
            _ => None,
        };
        if num.is_float() {
            if let Some(written) = float.filter(|x| crate::types::past_f32(*x)) {
                let message = format!("{written:e} doesn't fit in f32");
                let help =
                    "an f32 holds -3.4028235e+38 to 3.4028235e+38: write one in that range, or use `float`";
                self.error(Diagnostic::new(message, value.span).with_help(help));
            }
            return;
        }
        let written = match &value.kind {
            ExprKind::Int(n) => i128::from(*n),
            ExprKind::Unary { op: UnaryOp::Neg, expr } if let ExprKind::Int(n) = expr.kind => -i128::from(n),
            _ => return,
        };
        let Some((least, most)) = num.range() else { return };
        if written < least || written > most {
            let ty = Type::Sized(num);
            let message = format!("{written} doesn't fit in {ty}");
            let help = format!(
                "{} holds {least} to {most}: write one in that range, or use a wider type, as `int`",
                a(&ty)
            );
            self.error(Diagnostic::new(message, value.span).with_help(help));
        }
    }

    /// `min`, `max`, `sorted` and a list's `sort` compare the items with `<`, so the items need an
    /// order. `holder` is what holds them, when one argument or the list does, for the help.
    ///
    /// An item that might be None has none, but what it holds might: the help leaves the Nones out.
    /// Whether they have one.
    fn needs_order(&mut self, name: &str, item: &Type, holder: Option<&Expr>, span: Span) -> bool {
        let item = self.checker.settled(item);
        if let Type::Optional(inner) = &item
            && self.fits_bound(inner, "Ordered").is_ok()
        {
            let message = format!("`{name}` compares its items with `<`, but an item might be None");
            let help = match holder {
                Some(holder) => {
                    let place = crate::loops::place_text(holder);
                    format!("leave the Nones out first, as `[item for item in {place} if item is not None]`")
                }
                None => {
                    "give each that might be None a default with `else`, or check it with `is not None` first"
                        .to_owned()
                }
            };
            self.error(Diagnostic::new(message, span).with_help(help));
            return false;
        }
        let item = match item {
            Type::Optional(inner) => *inner,
            item => item,
        };
        self.asks_for_own_order(name, &item, false);
        self.note_run_inside(&item, "<", span);
        if item.is_known()
            && let Err((why, fix)) = self.fits_bound(&item, "Ordered")
        {
            let message = format!("`{name}` compares its items with `<`, but {why}");
            // Its own order has to be written; a key says it here alone.
            let fix = if holder.is_none() || fix.contains("key=") {
                fix
            } else {
                format!("{fix}, or say what to order by, as `key=(item) => item.name` does")
            };
            self.error(Diagnostic::new(message, span).with_help(fix));
            return false;
        }
        true
    }

    /// Has the standard library's functions that order by a type's own `<` checked, for what's
    /// ordered to be lowered to calls of, unless `ordered` is ordered without one. A type that
    /// isn't known yet, or that a type parameter stands for, may turn out to need them.
    fn asks_for_own_order(&mut self, name: &str, ordered: &Type, keyed: bool) {
        if plainly_ordered(ordered) {
            return;
        }
        let wanted: &[&str] = match name {
            "min" | "max" => &["list._best"],
            _ => &["list._order", "list._at"],
        };
        let keys = keyed.then_some(&"list._keys");
        for key in wanted.iter().chain(keys) {
            self.checker.signature(key);
        }
    }

    /// The type of a builtin's argument. A function it calls with each item is refused where it can
    /// fail and is passed by its name, as in `sorted(names, key=rank)`: the call has no place for a
    /// `?`, as an arrow's body has none.
    fn called_as(&mut self, name: &str, arg: &Arg, receives: &[Type], goes: Option<&Type>) -> Type {
        let reported = self.reported;
        let ty = self.arg_as(arg, receives, goes);
        let called = arg.name.as_deref() == Some("key") || !receives.is_empty();
        if called
            && self.reported == reported
            && let Type::Arrow(_, returns) = self.checker.with_function_types(&ty)
            && matches!(self.checker.settled(&returns), Type::Result(..))
        {
            let shown = crate::loops::shown_place(&arg.value);
            let message = format!("`{shown}` can fail, but `{name}` takes a function that can't");
            self.error(Diagnostic::new(message, arg.value.span).with_help(
                "pass one that handles the failure inside it with `except`, or write a loop, which can use `?`",
            ));
        }
        ty
    }

    /// `key=` says what `min`, `max`, `sorted` and a list's `sort` compare with `<`, so what it
    /// gives needs an order, as the items do without one, and there has to be something it gives.
    /// `at` is the key. A key that can fail is refused for that, and said once.
    fn key_needs_order(&mut self, name: &str, key: &Type, at: Span) {
        let gives = match self.checker.with_function_types(key) {
            Type::Arrow(_, gives) => self.checker.settled(&gives),
            // A generic function's type isn't known until it's called.
            Type::Unknown | Type::Var(_) | Type::Function(_) => return,
            other => {
                let message = format!("`{name}` calls its `key=` with each item, but this is {}", a(&other));
                let help = "give it a function of one item, as `key=(item) => item.name`";
                self.error(Diagnostic::new(message, at).with_help(help));
                return;
            }
        };
        if matches!(gives, Type::Result(..)) {
            return;
        }
        self.asks_for_own_order(name, &gives, true);
        self.note_run_inside(&gives, "<", at);
        if gives == Type::Unit {
            let message = format!("`{name}` compares what `key=` gives with `<`, but it gives nothing");
            let help = "give back what to compare, as `key=(item) => item.name`";
            self.error(Diagnostic::new(message, at).with_help(help));
            return;
        }
        if let Type::Optional(inner) = &gives
            && self.fits_bound(inner, "Ordered").is_ok()
        {
            let message = format!("`{name}` compares what `key=` gives with `<`, but it might be None");
            let help = "give the key a default with `else`, so it's never None";
            self.error(Diagnostic::new(message, at).with_help(help));
            return;
        }
        let gives = match gives {
            Type::Optional(inner) => *inner,
            gives => gives,
        };
        if gives.is_known()
            && let Err((why, fix)) = self.fits_bound(&gives, "Ordered")
        {
            let message = format!("`{name}` compares what `key=` gives with `<`, but {why}");
            self.error(Diagnostic::new(message, at).with_help(fix));
        }
    }

    fn builtin_result(&mut self, name: &str, plain: &[(Type, Span)], span: Span) -> Type {
        let needs_values =
            stdlib::function(name).map_or(NEEDS_VALUES.contains(&name), |(_, f)| f.needs_values);
        if needs_values && !plain.iter().all(|(ty, at)| self.usable(ty, *at)) {
            return Type::Unknown;
        }
        if let Some((module, _)) = stdlib::function(name) {
            return (module.result)(self, name, plain, span);
        }
        let types: Vec<Type> = plain.iter().map(|(ty, _)| ty.clone()).collect();
        let (first, at) = plain.first().cloned().unwrap_or((Type::Unit, span));
        match name {
            "copy" => first,
            "Ok" => {
                if crate::gone::written_by_hand(span) {
                    self.error(crate::gone::ok_call(span, plain.first().map(|(_, value)| *value)));
                }
                Type::result(first, self.checker.fresh(span, Hole::OkError))
            }
            "Err" => {
                if crate::gone::written_by_hand(span) {
                    let returned = self.returned_errs.get(&(span.start, span.end)).copied();
                    self.error(crate::gone::err_call(span, at, returned));
                } else if !self.checker.program.can_fail_with(&self.checker.settled(&first)) {
                    self.error(crate::program::not_an_error(
                        "`Err` holds an error, as `fail` does",
                        &first,
                        at,
                    ));
                }
                Type::result(self.checker.fresh(span, Hole::ErrValue), first)
            }
            "range" => {
                for (ty, at) in plain {
                    if !self.checker.fits(&Type::Int, ty) {
                        self.error(mismatch("`range`'s argument", &Type::Int, ty, *at));
                    }
                }
                Type::list(Type::Int)
            }
            // The value as it shows inside another, a failure as what it holds rather than its
            // words, and text in quotes.
            "str" | "repr" => Type::Str,
            "bytes" => {
                if let Some((items, at)) = plain.first()
                    && !self.checker.fits(&Type::list(Type::Int), items)
                {
                    self.error(mismatch("`bytes`'s argument", &Type::list(Type::Int), items, *at));
                }
                Type::Bytes
            }
            name if let Some(num) = crate::types::Num::named(name) => self.sized_conversion(num, &first, at),
            "int" | "float" | "i64" | "f64" => self.number_conversion(name, &first, span, at),
            "round" => self.math(name, &types, span),
            _ => self.collection_builtin(name, plain, span),
        }
    }

    /// `int(x)` or `float(x)`, `i64` and `f64` among them: a number of another kind as this one.
    /// Text isn't converted: it's read with `.parse`, which can fail.
    fn number_conversion(&mut self, name: &str, first: &Type, span: Span, at: Span) -> Type {
        // `i64` is `int` and `f64` is `float`, so they're their conversions, and what's built
        // from them is written as theirs.
        let plain = if matches!(name, "int" | "i64") { "int" } else { "float" };
        if plain != name {
            self.checker.std_calls.insert((span.start, span.end), plain.to_owned());
        }
        if !matches!(
            *first,
            Type::Sized(_) | Type::Int | Type::Float | Type::Str | Type::Bool | Type::Unknown
        ) {
            let message = format!("`{name}` converts a number, not {}", a(first));
            let help = match self.checker.settled(first) {
                Type::List(item) | Type::Set(item) if *item == Type::Str => {
                    format!("read each item with `.parse`, as `[{plain}.parse(item)? for item in items]`")
                }
                Type::List(_) | Type::Set(_) => {
                    format!("convert each item, as `[{name}(item) for item in items]`")
                }
                _ => format!("pass a number, as `{name}(2.5)`, or read text with `{plain}.parse(text)`"),
            };
            self.error(Diagnostic::new(message, at).with_help(help));
        }
        let number = if plain == "int" { Type::Int } else { Type::Float };
        // Text is read as a number with `.parse`, which can fail: a conversion never does.
        // std's own `parse` is written over this, so std's code may.
        if self.checker.settled(first) == Type::Str {
            if !span.in_prelude() && !crate::lend_lowering::not_written_by_hand(span) {
                let message = format!(
                    "`{name}(...)` converts a number, and never fails: text is read with `{plain}.parse(text)`, which can"
                );
                let named =
                    Span { start: span.start, end: span.start + u32::try_from(name.len()).unwrap_or(0) };
                // With nothing after it that takes a failure, it's a number to what goes on: that it
                // can fail too would be said beside "never fails".
                let taken = self.failure_taken.contains(&(span.start, span.end));
                let help = if taken {
                    format!("write `{plain}.parse(...)`, keeping the `?` or `except` after it")
                } else {
                    format!(
                        "write `{plain}.parse(...)?` to pass its failure up, or give it a line of its own with `except`"
                    )
                };
                self.error(
                    Diagnostic::new(message, at).with_help(help).with_fix(named, format!("{plain}.parse")),
                );
                if !taken {
                    return number;
                }
            }
            return Type::result(number, Type::named("InvalidValue"));
        }
        number
    }

    /// `f32(x)`, the `f32` nearest a number, or `u8(x)`, an integer of another size as this one,
    /// which stops the program if it doesn't fit. What comes from outside goes through
    /// `u8.from(x)?` or `u8.parse(s)?`.
    fn sized_conversion(&mut self, num: crate::types::Num, first: &Type, at: Span) -> Type {
        let name = num.name();
        if num.is_float() {
            // std's `f32.parse` reads text straight to the nearest `f32`, so it's rounded once:
            // written over this, as `int.parse` is over `int(text)`. A program writes `.parse`.
            if *first == Type::Str && at.in_prelude() {
                return Type::result(Type::Sized(num), Type::named("InvalidValue"));
            }
            if !matches!(first, Type::Int | Type::Float | Type::Sized(_) | Type::Unknown) {
                let message = format!("`{name}(...)` converts a number, not {}", a(first));
                let help = if *first == Type::Str {
                    format!("read the text with `{name}.parse`, as `{name}.parse(text)?`")
                } else {
                    format!("pass a number, as `{name}(1.5)`")
                };
                self.error(Diagnostic::new(message, at).with_help(help));
            }
            return Type::Sized(num);
        }
        let integer =
            matches!(first, Type::Int | Type::Unknown) || matches!(first, Type::Sized(n) if !n.is_float());
        if !integer {
            let message = format!("`{name}(...)` converts an integer, not {}", a(first));
            let help = match self.checker.settled(first) {
                Type::Str => format!("read the text with `{name}.parse`, as `{name}.parse(text)?`"),
                Type::Float => {
                    format!("make it a whole number first: `{name}(round(x))` or `{name}(int(x))`")
                }
                _ => format!("give `{name}` an integer"),
            };
            self.error(Diagnostic::new(message, at).with_help(help));
        }
        Type::Sized(num)
    }

    /// `round` and `std.math`'s functions, which take numbers. Given an `f32`, or two, one that
    /// gives a float gives an `f32`, computed in `f32`.
    pub(crate) fn math(&mut self, name: &str, types: &[Type], span: Span) -> Type {
        let first = types.first().cloned().unwrap_or(Type::Unknown);
        let whole = matches!(name, "round" | "math.floor" | "math.ceil");
        let half = |cx: &Self, ty: &Type| cx.checker.settled(ty) == Type::Sized(crate::types::Num::F32);
        if types.len() == 1 && half(self, &first) {
            return if whole { Type::Int } else { first };
        }
        if let [first, second] = types
            && !whole
        {
            return self.math_of_two(name, (first, second), span);
        }
        let number = matches!(first, Type::Int | Type::Float | Type::Unknown);
        if number
            && let Some(digits) = types.get(1)
            && !self.checker.fits(&Type::Int, digits)
        {
            self.error(mismatch(&format!("how many digits `{name}` keeps"), &Type::Int, digits, span));
        }
        if !number {
            // An f32 or a u8 is a number, so what's said is the two kinds that go here.
            let sized = matches!(self.checker.settled(&first), Type::Sized(_));
            let takes = if sized { "a float or an int" } else { "a number" };
            // `round` of an `f32` to an int is fine, so what's refused is said.
            let places = if types.len() == 2 && half(self, &first) { " to places" } else { "" };
            let message = format!("`{name}`{places} takes {takes}, but this is {}", a(&first));
            let help = if sized {
                format!("make it a float first, as `{name}(float(x))`")
            } else if first == Type::Str {
                format!("read the text as a number with `float.parse`, as `{name}(float.parse(text)?)`")
            } else {
                format!("pass a number, as `{name}(2.5)`")
            };
            self.error(Diagnostic::new(message, span).with_help(help));
            return Type::Unknown;
        }
        if whole && types.len() == 1 { Type::Int } else { Type::Float }
    }

    /// `math.atan2` or `math.hypot`: two numbers of one size, a float for two floats or ints, and
    /// an `f32` for two `f32`s.
    fn math_of_two(&mut self, name: &str, (first, second): (&Type, &Type), span: Span) -> Type {
        let f32_type = Type::Sized(crate::types::Num::F32);
        let (left, right) = (self.checker.settled(first), self.checker.settled(second));
        if left == f32_type && right == f32_type {
            return f32_type;
        }
        for (ty, other) in [(&left, &right), (&right, &left)] {
            if *ty == f32_type && matches!(other, Type::Int | Type::Float) {
                let message = format!("`{name}` takes two numbers of one size, not an f32 and {}", a(other));
                let help = "make them the same: `f32(...)` round one, or `float(...)` round the other";
                self.error(Diagnostic::new(message, span).with_help(help));
                return Type::Unknown;
            }
        }
        match [left, right].iter().find(|ty| !matches!(ty, Type::Int | Type::Float | Type::Unknown)) {
            Some(wrong) if *wrong != f32_type => self.math(name, std::slice::from_ref(wrong), span),
            _ => Type::Float,
        }
    }

    /// Whether a generator that can fail goes into `enumerate` or `zip` anywhere but right in a
    /// `for` loop's own, as `for at, item in enumerate(made()?)`, reporting each that does. Only
    /// there does the loop own the generator and pass its failure up.
    fn failing_unlooped(&mut self, name: &str, plain: &[(Type, Span)]) -> bool {
        let mut found = false;
        for (ty, at) in plain {
            if self.checker.settled(ty).generator_failure().is_some() && !self.looped_here.contains(at) {
                let message = format!(
                    "a generator that can fail goes into `{name}` only in a `for` loop's own `{name}`"
                );
                let help = format!(
                    "loop over it there, as `for ... in {name}(...):`, or keep its items with `list(...)` first"
                );
                self.error(Diagnostic::new(message, *at).with_help(help));
                found = true;
            }
        }
        found
    }

    /// Whether `enumerate` or `zip` asks this argument for its items one at a time, so what they
    /// give is a generator: it's one itself, or in a loop's own `enumerate` or `zip`, its type has
    /// an `iter` that is. An `Inbox` gives its messages so, and collecting them first would wait
    /// for every sender to be done.
    fn gives_as_asked(&mut self, ty: &Type, at: Span) -> bool {
        let ty = self.checker.settled(ty);
        match &ty {
            Type::Iterator(..) => true,
            Type::Named(name) | Type::Generic(name, _) if self.gone_through.contains(&at) => {
                let Some((key, _)) = self.checker.program.method(name, "iter") else { return false };
                let gives = self.method_signature(&ty, &key).map(|signature| signature.returns);
                matches!(gives, Some(Type::Iterator(_, failure)) if failure.is_none())
            }
            _ => false,
        }
    }

    /// The builtins that work on the items of a collection.
    fn collection_builtin(&mut self, name: &str, plain: &[(Type, Span)], span: Span) -> Type {
        let types: Vec<Type> = plain.iter().map(|(ty, _)| ty.clone()).collect();
        let Some((first, at)) = plain.first().cloned() else {
            // Only `set()` takes nothing.
            return Type::Set(Box::new(self.checker.fresh(span, Hole::EmptySet)));
        };
        let items = |cx: &mut Self| cx.item_type(&first, at);
        match name {
            "min" | "max" if types.len() > 1 => {
                match plain.iter().find(|(ty, _)| matches!(self.checker.settled(ty), Type::Result(..))) {
                    Some((_, at)) => {
                        self.error(crate::messages::unhandled_result(*at));
                        Type::Unknown
                    }
                    None => self.join_or_report(&types, span, &format!("`{name}` is given")),
                }
            }
            "min" | "max" => items(self),
            "any" | "all" => {
                let item = items(self);
                if !self.checker.fits(&Type::Bool, &item) {
                    self.error(
                        Diagnostic::new(
                            format!("`{name}` needs bools, but got {}", article(&item.kind())),
                            span,
                        )
                        .with_help(
                            "Fennec has no truthiness: compare explicitly, like `any(x > 0 for x in xs)`",
                        ),
                    );
                }
                Type::Bool
            }
            "reversed" if first == Type::Str => Type::Str,
            "parallel" => {
                self.note_wait("`parallel`", span);
                if !self.rounds_run.contains(&(span.start, span.end)) {
                    self.error(crate::messages::parallel_with_no_rounds(span));
                }
                Type::list(items(self))
            }
            "sorted" | "list" | "reversed" => Type::list(items(self)),
            "set" => Type::Set(Box::new(items(self))),
            "enumerate" | "zip" if self.failing_unlooped(name, plain) => Type::Unknown,
            "enumerate" => {
                let pairs = Type::Tuple(vec![Type::Int, items(self)]);
                if plain.iter().any(|(ty, at)| self.gives_as_asked(ty, *at)) {
                    Type::iterator(pairs)
                } else {
                    Type::list(pairs)
                }
            }
            "zip" => {
                let first = items(self);
                let second = plain.get(1).map_or(Type::Unknown, |(ty, at)| self.item_type(ty, *at));
                let pairs = Type::Tuple(vec![first, second]);
                if plain.iter().any(|(ty, at)| self.gives_as_asked(ty, *at)) {
                    Type::iterator(pairs)
                } else {
                    Type::list(pairs)
                }
            }
            _ => Type::Unknown,
        }
    }

    /// `bytes.fromhex(text)`: the bytes that hex digits spell, which fails for text that isn't
    /// pairs of them.
    pub(crate) fn bytes_from_hex(&mut self, args: &[Arg], span: Span) -> Type {
        let plain = self.builtin_args("fromhex", args, &[], (&[], &[]), span);
        match plain.as_slice() {
            [(text, at)] => {
                if !self.checker.fits(&Type::Str, text) {
                    self.error(mismatch("the hex digits", &Type::Str, text, *at));
                }
            }
            _ => self.error(wrong_count("fromhex", "bytes.fromhex(str)", (1, 1), &plain, span)),
        }
        Type::result(Type::Bytes, Type::named("InvalidValue"))
    }

    /// `str.from_code(n)`: the character with a code, which fails for a number that isn't one.
    pub(crate) fn char_from_code(&mut self, args: &[Arg], span: Span) -> Type {
        let plain = self.builtin_args("from_code", args, &[], (&[], &[]), span);
        match plain.as_slice() {
            [(code, at)] => {
                if !self.checker.fits(&Type::Int, code) {
                    self.error(mismatch("the code", &Type::Int, code, *at));
                }
            }
            _ => self.error(wrong_count("from_code", "str.from_code(int)", (1, 1), &plain, span)),
        }
        Type::result(Type::Str, Type::named("InvalidValue"))
    }

    /// `copy(value, field=new, ...)`: a copy of a struct with some fields changed, each new
    /// value the type its field is.
    fn replace(&mut self, args: &[Arg], span: Span) -> Type {
        let Some((copied, changes)) = args.split_first() else {
            self.error(
                Diagnostic::new("`copy` with fields takes a struct value, then the fields to change", span)
                    .with_help("like `copy(enemy, health=50)`"),
            );
            return Type::Unknown;
        };
        let mut ty = self.arg_value(copied, &[]);
        if args.iter().any(|arg| arg.is_mut) {
            self.error(needless_mut("copy", span));
        }
        if let Type::Optional(held) = &ty
            && held.type_name().is_some()
        {
            self.error(crate::messages::might_be_none(copied.value.span));
            ty = (**held).clone();
        }
        let settled = self.checker.settled(&ty);
        if self.outside_lock(&copied.value, &settled, copied.value.span) {
            ty = Type::Unknown;
        }
        let Some(type_name) = ty.type_name() else {
            for arg in changes {
                self.arg_value(arg, &[]);
            }
            if ty.is_known() {
                let message = format!("`copy` with fields copies a struct, but this is {}", a(&ty));
                let help = "write the new value itself, as `count = 5`: `copy` with fields is for structs, as `copy(point, x=1)`";
                self.error(Diagnostic::new(message, copied.value.span).with_help(help));
            }
            return ty;
        };
        for arg in changes {
            // The new value goes where the field's does, so `level=8` is a `u8` for a `u8` field.
            let field = self.changed_field(&ty, type_name, arg);
            let actual = self.arg_as(arg, &[], field.as_ref().map(|(_, expected)| expected));
            if let Some((name, expected)) = field
                && !self.checker.fits(&expected, &actual)
            {
                self.error(mismatch(&format!("`{name}`"), &expected, &actual, arg.value.span));
            }
        }
        ty
    }

    /// The field of a `ty`, a `type_name`, that `arg` changes in `copy(value, field=new)`, and its
    /// type. `None`, having said why, where it names no field.
    fn changed_field(&mut self, ty: &Type, type_name: &str, arg: &Arg) -> Option<(String, Type)> {
        let Some(name) = &arg.name else {
            self.error(Diagnostic::new("name the field to change, like `health=50`", arg.value.span));
            return None;
        };
        self.private_member(type_name, name, arg.value.span);
        let info = self.checker.program.type_info(type_name);
        let fields: Vec<String> = info
            .map(|info| info.def.fields.iter().map(|field| field.name.clone()).collect())
            .unwrap_or_default();
        if !fields.contains(name) {
            // What std's own types hold, as a `Secret`'s `_value`, isn't a program's to change.
            let hidden = |field: &str| info.is_some_and(|info| info.prelude) && field.starts_with('_');
            let fields: Vec<&str> =
                fields.iter().map(String::as_str).filter(|field| !hidden(field)).collect();
            let is_enum = info.is_some_and(|info| !info.def.cases.is_empty());
            let help = if fields.is_empty() && !is_enum {
                format!("`{type_name}` has no fields a program can change: make a new one instead")
            } else if fields.is_empty() {
                "`copy` changes a struct's fields: `match` an enum's value, and make its case again"
                    .to_owned()
            } else {
                named_help(name, &fields, "change one of its fields: ")
            };
            let message = format!("`{type_name}` has no field called `{name}`");
            self.error(Diagnostic::new(message, arg.value.span).with_help(help));
            return None;
        }
        let given = self.checker.program.type_args(ty);
        Some((name.clone(), self.checker.field_type(type_name, None, name).substitute(&given)))
    }
}

/// Whether values of a type are ordered with no type's own `<`: numbers, text, bytes, and tuples
/// and lists of those.
fn plainly_ordered(ty: &Type) -> bool {
    match ty {
        Type::Int | Type::Float | Type::Sized(_) | Type::Str | Type::Bytes | Type::Bool => true,
        Type::List(item) => plainly_ordered(item),
        Type::Tuple(items) => items.iter().all(plainly_ordered),
        _ => false,
    }
}

/// The help for `given=` where only `options` can be given by name: the one it's spelled most
/// like, or `otherwise` and then each of them.
fn named_help(given: &str, options: &[&str], otherwise: &str) -> String {
    if let Some(similar) = crate::messages::spelled_most_like(given, options.iter().copied()) {
        return format!("did you mean `{similar}=`?");
    }
    let shown: Vec<String> = options.iter().map(|option| format!("`{option}=`")).collect();
    format!("{otherwise}{}", shown.join(", "))
}

/// The parameter's type a builtin method's argument is given, for a leading-dot case or a
/// collection written with one, which is a case of the enum that type says, as `.Broken("bulb")`
/// is for a `list[Light]`'s `append`; for any other collection or tuple written out, whose numbers
/// take their sizes from it, as `[1, 2]` does for a `list[list[u8]]`'s; for a generic type built, as
/// `Box(value=1)` for a `list[Box[int?]]`'s; and for an arrow function, which is a value kept, as an
/// item a `list[() -> int fails Shut]`'s `append` keeps, and fails as that type says (#2730). A
/// function a builtin calls, as `remove_where`'s, isn't among its parameters: it's what the method
/// `receiving`. Counts `position` along the positional arguments.
fn cased_param<'p>(arg: &Arg, params: &'p [Type], position: &mut usize) -> Option<&'p Type> {
    if arg.name.is_some() {
        return None;
    }
    *position += 1;
    let cased = crate::expect::leading_dot(&arg.value) || crate::expect::written_with_cases(&arg.value);
    let sized =
        |param: &&Type| crate::expect::sizes_literals(param) && crate::expect::number_literal(&arg.value);
    let arrow = matches!(arg.value.kind, ExprKind::Lambda { .. });
    // Text written in the source stays a `LiteralStr` where one is asked for, as what goes in a
    // `list[LiteralStr]` (`literal.rs`).
    let whole = !crate::expect::parts_written_out(&arg.value).is_empty();
    // `Box(value=1)`, a generic type built, takes its types from the parameter's.
    let built = |param: &&Type| {
        matches!(param, Type::Generic(..))
            && matches!(&arg.value.kind, ExprKind::Call { callee, .. }
                if matches!(callee.kind, ExprKind::Name(_) | ExprKind::Attr { .. }))
    };
    params
        .get(*position - 1)
        .filter(|param| cased || whole || arrow || sized(param) || built(param) || param.has_literal())
}

/// `counts.get("a", 0)`: `get` takes only a key, and an optional's `else` gives the default. In
/// brackets, as the fix writes it: `else` takes all that follows it, so `counts.get("a") else 0 + 1`
/// would add the 1 only to the default.
fn get_with_default(object: &Expr, args: &[Arg], span: Span, (key, default): (Span, Span)) -> Diagnostic {
    let written = match (fennec_syntax::short_text(object), args) {
        (Some(table), [key, default]) => fennec_syntax::short_text(&key.value)
            .zip(fennec_syntax::short_text(&default.value))
            .map(|(key, default)| format!("({table}.get({key}) else {default})")),
        _ => None,
    };
    let written = written.unwrap_or_else(|| "(table.get(key) else default)".to_owned());
    Diagnostic::new("`get` takes only a key", default)
        .with_help(format!("write `{written}`, in brackets: `fennec fix` makes this change"))
        .with_fix(Span { start: span.start, end: span.start }, "(")
        .with_fix(Span { start: key.end, end: default.start }, ") else ")
}

/// `replace(value, field=new)`, which `copy` does now: the callee is the name the call starts with.
fn replace_called(span: Span) -> Diagnostic {
    let callee = Span { start: span.start, end: span.start + 7 };
    Diagnostic::new("`replace` is called `copy` now: `copy(value, field=new)`", callee)
        .with_help("`fennec fix` writes `copy`")
        .with_fix(callee, "copy")
}

/// `max(low, high, key=...)`, which has a list to go through written instead: a `key=` is for what
/// one value holds.
fn several_with_a_key(name: &str, args: &[Arg], span: Span) -> Option<Diagnostic> {
    let plain: Vec<&Arg> = args.iter().filter(|arg| arg.name.is_none()).collect();
    let keyed = args.iter().any(|arg| arg.name.as_deref() == Some("key"));
    if !matches!(name, "min" | "max") || !keyed || plain.len() < 2 {
        return None;
    }
    let shown: Option<Vec<String>> = plain.iter().map(|arg| fennec_syntax::short_text(&arg.value)).collect();
    let listed = shown.map_or_else(|| "[a, b]".to_owned(), |shown| format!("[{}]", shown.join(", ")));
    let message = format!("`{name}` with a `key=` goes through one value, and this gives it {}", plain.len());
    Some(
        Diagnostic::new(message, span)
            .with_help(format!("put them in a list, as `{name}({listed}, key=...)`")),
    )
}

/// What std calls the float that Python writes as `float("inf")` or `float("nan")`, if `value` is
/// the text of one.
fn endless(value: &Expr) -> Option<(&'static str, Span)> {
    let ExprKind::Str(text) = &value.kind else { return None };
    let named = match text.to_ascii_lowercase().as_str() {
        "inf" | "+inf" | "infinity" | "+infinity" => "math.INFINITY",
        "-inf" | "-infinity" => "-math.INFINITY",
        "nan" => "math.NAN",
        _ => return None,
    };
    Some((named, value.span))
}

/// What a way to compare two items is given, as other languages' sorts take one: `sort` has no
/// place for it, and nothing more is said of what it does.
fn compares_two(name: &str, arg: &Arg) -> Option<Vec<Type>> {
    match &arg.value.kind {
        ExprKind::Lambda { params, .. } if name == "sort" && arg.name.is_none() => {
            Some(vec![Type::Unknown; params.len()])
        }
        _ => None,
    }
}

#[cfg(test)]
mod declared {
    //! The built-in methods and functions std declares, held to the checker's tables, so a method's
    //! declaration, which hover and the docs show, says what the checker takes and gives.

    use fennec_syntax::{EngineDeclaration, FnDef, TypeExpr};

    use super::{Method, method, named_arguments};
    use crate::types::Type;

    /// Declarations that say what a program can write where the table says more, each with why.
    /// A declaration can't say an argument is given by position and can be left out: one with a
    /// default is passed by name. So each such method declares one form, and its doc the other,
    /// until the checker reads its signatures from the declarations (#2214).
    const AS_CALLED: [(&str, &str, &str); 16] = [
        (
            "list",
            "pop",
            "`pop()` gives `T?` and `pop(at)` gives `T`, which the checker works out from the call: the declaration says the first, and its doc both",
        ),
        (
            "str",
            "split",
            "`separator` is given by position and can be left out: the declaration says it's given, and its doc what's done without it",
        ),
        (
            "str",
            "strip",
            "`chars` is given by position and can be left out: the declaration says it's given, and its doc what's done without it",
        ),
        (
            "str",
            "lstrip",
            "`chars` is given by position and can be left out: the declaration says it's given, and its doc what's done without it",
        ),
        (
            "str",
            "rstrip",
            "`chars` is given by position and can be left out: the declaration says it's given, and its doc what's done without it",
        ),
        (
            "bytes",
            "hex",
            "`sep` is given by position and can be left out: the declaration says it's given, and its doc what's done without it",
        ),
        (
            "Router",
            "get",
            "a route, checked where it's written and written in as a call to `handle`: its handler takes the `Request` and the path's parameters by name, which no one type can say",
        ),
        (
            "Router",
            "post",
            "a route, checked where it's written and written in as a call to `handle`: its handler takes the `Request` and the path's parameters by name, which no one type can say",
        ),
        (
            "Router",
            "put",
            "a route, checked where it's written and written in as a call to `handle`: its handler takes the `Request` and the path's parameters by name, which no one type can say",
        ),
        (
            "Router",
            "patch",
            "a route, checked where it's written and written in as a call to `handle`: its handler takes the `Request` and the path's parameters by name, which no one type can say",
        ),
        (
            "Router",
            "delete",
            "a route, checked where it's written and written in as a call to `handle`: its handler takes the `Request` and the path's parameters by name, which no one type can say",
        ),
        (
            "File",
            "write",
            "`bytes` or a `str`, which the checker works out from the call: the table's one type for it is unknown",
        ),
        (
            "Connection",
            "write",
            "`bytes` or a `str`, which the checker works out from the call: the table's one type for it is unknown",
        ),
        (
            "UdpSocket",
            "send_to",
            "`bytes` or a `str`, which the checker works out from the call: the table's one type for it is unknown",
        ),
        (
            "Process",
            "run",
            "a program and its arguments, or one template that holds both, which the checker works out from the call: the declaration says the first, and its doc both",
        ),
        (
            "dict",
            "get",
            "the table takes a default only to refuse it with a fix, `get(key) else default`: `get` takes a key",
        ),
    ];

    /// A type as a declaration writes it, as the checker shows its own.
    fn written(ty: &TypeExpr) -> String {
        let args: Vec<String> = ty.args.iter().map(written).collect();
        let shown = match (ty.name.as_str(), args.split_last()) {
            ("|", _) => args.join(" | "),
            ("tuple", _) if args.len() == 1 => format!("({},)", args.join("")),
            ("tuple", _) => format!("({})", args.join(", ")),
            ("->", Some((returns, params))) => format!("({}) -> {returns}", params.join(", ")),
            ("fails", _) => args.join(" fails "),
            (name, _) if args.is_empty() => name.to_owned(),
            (name, _) => format!("{name}[{}]", args.join(", ")),
        };
        if ty.optional { format!("{shown}?") } else { shown }
    }

    /// The type a method declared on `owner` is called on: a built-in type with its parameters
    /// as written, or a type by its name.
    fn receiver(owner: &str, generics: &[fennec_syntax::Generic]) -> Type {
        let param = |at: usize| {
            Box::new(Type::Param(generics.get(at).map_or("T", |generic| &generic.name).to_owned()))
        };
        match owner {
            "str" => Type::Str,
            "bytes" => Type::Bytes,
            "int" => Type::Int,
            "float" => Type::Float,
            "list" => Type::List(param(0)),
            "set" => Type::Set(param(0)),
            "dict" => Type::Dict(param(0), param(1)),
            "Table" => Type::Table(param(0)),
            other => Type::named(other),
        }
    }

    /// The types an arrow among a declaration's parameters receives, as `remove_where`'s test does.
    fn received(def: &FnDef) -> Vec<String> {
        def.params
            .iter()
            .filter_map(|param| param.ty.as_ref())
            .find_map(|ty| {
                // `((T) -> K)?`, an arrow that can be left out, is held in parentheses.
                let arrow = if ty.name == "tuple" && ty.args.len() == 1 { &ty.args[0] } else { ty };
                let (_, params) = arrow.args.split_last().filter(|_| arrow.name == "->")?;
                Some(params.iter().map(written).collect())
            })
            .unwrap_or_default()
    }

    /// What's wrong with one declaration against the checker's table, if anything.
    fn mismatch(declared: &EngineDeclaration, found: &Method, ty: &Type) -> Option<String> {
        let def = &declared.def;
        let (taken_self, params) = def.params.split_first()?;
        if !taken_self.is_self {
            return Some("a method's declaration takes `self` first".to_owned());
        }
        if taken_self.is_mut != found.changes {
            let wanted = if found.changes {
                "`ref self`, since it changes it"
            } else {
                "`self`, since it doesn't change it"
            };
            return Some(format!("it should take {wanted}"));
        }
        let arrow_takes: Vec<String> = found.receives.iter().map(ToString::to_string).collect();
        if received(def) != arrow_takes {
            return Some(format!("its arrow should receive ({})", arrow_takes.join(", ")));
        }
        let returns = match &found.returns {
            Type::Result(value, error) => (value.as_ref(), Some(error.to_string())),
            other => (other, None),
        };
        let declared_returns = def.ret.as_ref().map_or_else(|| "nothing".to_owned(), written);
        let wanted_returns =
            if *returns.0 == Type::Unit { "nothing".to_owned() } else { returns.0.to_string() };
        if declared_returns != wanted_returns || def.fails.as_ref().map(written) != returns.1 {
            let fails = returns.1.map_or_else(String::new, |error| format!(" and fail with {error}"));
            return Some(format!("it should give back {wanted_returns}{fails}"));
        }
        // Any arguments at all, as an arrow and what goes with it: only what it receives is checked.
        if found.arity.1 == usize::MAX {
            return None;
        }
        let plain = found.params.len();
        let Some((positional, named)) = (plain <= params.len()).then(|| params.split_at(plain)) else {
            return Some(format!("it takes {plain} arguments before any named ones"));
        };
        for (param, wanted) in positional.iter().zip(&found.params) {
            // One with a default is passed by name, which none of the table's plain arguments is.
            if param.default.is_some() {
                return Some(format!(
                    "`{}` is given by position, so it's declared with no default",
                    param.name
                ));
            }
            let shown = param.ty.as_ref().map(written).unwrap_or_default();
            if shown != wanted.to_string() {
                return Some(format!("`{}` should be {wanted}, not {shown}", param.name));
            }
        }
        if found.arity.0 != plain {
            return Some(format!(
                "{} of its arguments can be left out by position, which a declaration can't say: list it in AS_CALLED",
                plain - found.arity.0
            ));
        }
        let mut declared_names: Vec<&str> = named.iter().map(|param| param.name.as_str()).collect();
        let mut wanted: Vec<&str> = named_arguments(ty, &def.name).to_vec();
        declared_names.sort_unstable();
        wanted.sort_unstable();
        if declared_names != wanted || named.iter().any(|param| param.default.is_none()) {
            return Some(format!("its named arguments should be {wanted:?}, each with a default"));
        }
        None
    }

    /// Each built-in method std declares is one the checker has, and says what the
    /// checker takes and gives: whether it changes what it's called on, its arguments' types,
    /// which can be left out, its named arguments, what an arrow it's given receives, and what it
    /// gives back and fails with.
    #[test]
    fn each_engine_method_std_declares_is_the_checkers() {
        let declared = fennec_syntax::engine_declarations().unwrap();
        let methods: Vec<&EngineDeclaration> =
            declared.iter().filter(|declaration| declaration.owner.is_some()).collect();
        assert!(methods.len() > 40, "only {} built-in methods are declared", methods.len());
        let mut wrong = Vec::new();
        for declaration in methods {
            let Some((owner, generics)) = &declaration.owner else { continue };
            let ty = receiver(owner, generics);
            let name = &declaration.def.name;
            if AS_CALLED.iter().any(|(called_on, called, _)| called_on == owner && called == name) {
                continue;
            }
            let problem = match method(&ty, name) {
                None => Some("the checker has no such method".to_owned()),
                Some(found) => mismatch(declaration, &found, &ty),
            };
            if let Some(problem) = problem {
                wrong.push(format!("{}.fen: {owner}.{name}: {problem}", declaration.file));
            }
        }
        assert!(wrong.is_empty(), "declarations that aren't what the checker has:\n{}", wrong.join("\n"));
    }

    /// Each built-in module function std declares, for its signature and its doc, is
    /// one the checker has by its full name, as `json.loads`: it takes as many arguments by
    /// position as the declaration has parameters with no default, and the rest by name.
    #[test]
    fn each_engine_function_std_declares_is_the_checkers() {
        let declared = fennec_syntax::engine_declarations().unwrap();
        let functions: Vec<&EngineDeclaration> =
            declared.iter().filter(|declaration| declaration.owner.is_none()).collect();
        assert!(functions.len() >= 36, "only {} built-in functions are declared", functions.len());
        let mut wrong = Vec::new();
        for declaration in functions {
            let name = format!("{}.{}", declaration.file, declaration.def.name);
            let Some((_, found)) = crate::stdlib::function(&name) else {
                wrong.push(format!("{name}: the checker has no such function"));
                continue;
            };
            let params = &declaration.def.params;
            let plain = params.iter().filter(|param| param.default.is_none()).count();
            let mut named: Vec<&str> = params
                .iter()
                .filter(|param| param.default.is_some())
                .map(|param| param.name.as_str())
                .collect();
            let mut wanted = found.named.to_vec();
            named.sort_unstable();
            wanted.sort_unstable();
            if found.arity != (plain, plain) {
                wrong.push(format!("{name}: it takes {:?} arguments by position, not {plain}", found.arity));
            } else if named != wanted {
                wrong.push(format!("{name}: its named arguments should be {wanted:?}, each with a default"));
            }
        }
        assert!(wrong.is_empty(), "declarations that aren't what the checker has:\n{}", wrong.join("\n"));
    }
}
