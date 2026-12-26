//! What a program may cost at run time that its source doesn't spell out: where a large value
//! may be copied because something still refers to it, and where memory may be allocated. A
//! game engine has to be able to show that its hot paths do neither.
//!
//! These are findings for tools: `fennec dev copies` prints them, and a lint can read them. It's
//! worked out from the typed IR, where each allocation and each change is its own instruction
//! and generics are gone. Everything here is what *may* happen: a short string fits in its
//! header, and a list with room doesn't grow.

mod flow;
pub(crate) mod insts;
mod loops;

use std::collections::{HashMap, HashSet};

use fennec_check::Type;
use fennec_syntax::{BinOp, Span};

use crate::{Function, InstKind, Operand, Program};

/// What may cost something at one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cost {
    /// Changing `value` may copy it, since something else may still read it: `why` says what.
    Copy { value: String, why: Shared },
    /// `what` may allocate.
    Allocation { what: String },
}

/// Why a value being changed may still be shared, so changing it copies it first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shared {
    /// Another name holds it, and reads it again at `later`.
    HeldBy { name: String, later: Option<Span> },
    /// It was put into `container`, which is read again at `later`.
    PutInto { container: String, later: Option<Span> },
    /// It came from the caller, who still holds it.
    Caller,
}

/// A place in a program that may copy or allocate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// The function it's in, by its key: `name`, or `Type.name`.
    pub function: String,
    pub span: Span,
    pub cost: Cost,
    /// How many loops it's inside in its own function.
    pub loops: usize,
    /// A function that calls this one from inside a loop, however many calls away, if any does.
    pub called_from_loop: Option<String>,
    /// For a copy in a loop, whether it happens each time round, rather than once the first
    /// time with the value its own after that.
    pub every_time: bool,
}

impl Finding {
    /// Whether it runs inside a loop, here or further up the calls.
    pub fn is_hot(&self) -> bool {
        self.loops > 0 || self.called_from_loop.is_some()
    }

    /// Whether it happens each time round a loop: one it's in, or one that calls its function,
    /// however many calls away. A copy of something shared before the loop happens once.
    pub fn per_iteration(&self) -> bool {
        match self.cost {
            // What the caller goes on holding depends on the caller, so it's only a maybe.
            Cost::Copy { why: Shared::Caller, .. } => self.loops > 0 && self.every_time,
            Cost::Copy { .. } => (self.loops > 0 && self.every_time) || self.called_from_loop.is_some(),
            Cost::Allocation { .. } => self.is_hot(),
        }
    }

    /// What it costs, in a few words, without where it is.
    pub fn message(&self) -> String {
        match &self.cost {
            Cost::Copy { value, why: Shared::HeldBy { name, .. } } => {
                let (value, name) = (shown_value(value), shown_value(name));
                format!("{value} is copied here, since {name} still holds it and is used again")
            }
            Cost::Copy { value, why: Shared::PutInto { container, .. } } => {
                let (value, container) = (shown_value(value), shown_value(container));
                format!("{value} is copied here, since it was put into {container}, which is used again")
            }
            Cost::Copy { value, why: Shared::Caller } => {
                format!("{} is copied here, since the caller still holds it", shown_value(value))
            }
            Cost::Allocation { what } => format!("{what} may allocate"),
        }
    }
}

/// Everything in a lowered program's own code that may copy or allocate, hot code first: code
/// in the most loops, then code called from a loop. What the standard library does counts at
/// the call to it, since that's what a program can change.
pub fn costs(program: &Program) -> Vec<Finding> {
    costs_as_built(program, &Built::default())
}

/// What native code makes of a program, where that isn't what the program's text says.
#[derive(Default)]
pub struct Built {
    /// Where each function says to make something that's never made, by the function's name: the
    /// block, and the place in it.
    pub unmade: HashMap<String, HashSet<(usize, usize)>>,
    /// The structs each of whose values is a block of its own, as one that holds itself is. Any
    /// other is held in place.
    pub blocks: HashSet<String>,
}

impl Built {
    /// Whether what's at a place in a function is never made.
    fn never_makes(&self, function: &Function, at: (usize, usize)) -> bool {
        self.unmade.get(&function.name).is_some_and(|places| places.contains(&at))
    }
}

/// [`costs`], by what native code was `built` to make.
pub fn costs_as_built(program: &Program, built: &Built) -> Vec<Finding> {
    let allocating =
        Allocating { library: library_allocating(program, built), ..Allocating::new(program, built) };
    let by_name: HashMap<&str, &Function> = program.functions.iter().map(|f| (f.name.as_str(), f)).collect();
    let handles = &allocating.handles;
    let structs: HashMap<String, &[(String, Type)]> =
        program.structs.iter().map(|def| (def.name.clone(), def.fields.as_slice())).collect();
    let callers = loops::callers_in_loops(program);
    let mut findings = Vec::new();
    for function in program.functions.iter().filter(|function| is_own(function)) {
        let depths = loops::depths(function);
        let mut found: Vec<(Span, Cost, usize)> =
            flow::copies(function, (&by_name, handles, &structs), &depths);
        let every_time = flow::every_time(function, (&by_name, handles, &structs));
        for (block_at, (block, depth)) in function.blocks.iter().zip(&depths).enumerate() {
            for (at, inst) in block.insts.iter().enumerate() {
                if built.never_makes(function, (block_at, at)) {
                    continue;
                }
                let what = allocation(function, &inst.kind, &allocating);
                found.extend(what.map(|what| (inst.span, Cost::Allocation { what }, *depth)));
            }
        }
        findings.extend(found.into_iter().filter(|(span, ..)| !span.in_prelude()).map(
            |(span, cost, loops)| {
                let called_from_loop = callers.get(function.name.as_str()).map(|caller| (*caller).to_owned());
                let every_time = loops > 0 && every_time.contains(&(span.start, span.end));
                Finding { function: function.name.clone(), span, cost, loops, called_from_loop, every_time }
            },
        ));
    }
    findings.sort_by_key(|finding| {
        (std::cmp::Reverse(finding.loops), finding.called_from_loop.is_none(), finding.span.start)
    });
    findings.dedup();
    findings
}

/// What `@hot` functions reach by calling, which has to be shown not to allocate or copy.
#[derive(Debug, Default)]
pub struct HotReach {
    /// Each function reached, itself included, by its name here, with the `@hot` one it's
    /// reached from, by its key.
    pub reached: Vec<(String, String)>,
    /// Each call to a function that isn't lowered, so can't be shown to cost nothing: where the
    /// call is, the function it calls, and the `@hot` one it's reached from.
    pub unlowered: Vec<(Span, String, String)>,
}

/// The functions each `@hot` function reaches by calling, which `hot` names by key: `name` or
/// `Type.name`. Every copy of a generic function counts.
pub fn reached_from_hot(program: &Program, hot: &[String]) -> HotReach {
    let by_name: HashMap<&str, &Function> = program.functions.iter().map(|f| (f.name.as_str(), f)).collect();
    let unlowered: HashSet<&str> =
        program.not_lowered.iter().map(|missing| missing.function.as_str()).collect();
    let mut waiting: Vec<(&str, &str)> = program
        .functions
        .iter()
        .filter_map(|function| {
            let key = hot.iter().find(|key| is_copy_of(&function.name, key))?;
            Some((function.name.as_str(), key.as_str()))
        })
        .collect();
    let mut found = HotReach::default();
    let mut seen = HashSet::new();
    while let Some((name, root)) = waiting.pop() {
        if !seen.insert(name) {
            continue;
        }
        found.reached.push((name.to_owned(), root.to_owned()));
        let Some(function) = by_name.get(name) else { continue };
        for inst in function.blocks.iter().flat_map(|block| &block.insts) {
            let InstKind::Call { function: callee, .. } = &inst.kind else { continue };
            if by_name.contains_key(callee.as_str()) {
                waiting.push((callee.as_str(), root));
            } else if unlowered.contains(callee.as_str()) {
                found.unlowered.push((inst.span, callee.clone(), root.to_owned()));
            }
        }
    }
    found
}

/// Whether the function called `name` is the one keyed `key`, or its copy for the types a generic one
/// is given: `f` and `f[int]` for `f`. The rest of a name can't be told from its key alone, since an
/// operator's can hold a bracket too, as `Grid.[]` does.
#[must_use]
pub fn is_copy_of(name: &str, key: &str) -> bool {
    name.strip_prefix(key).is_some_and(|types| types.is_empty() || types.starts_with('['))
}

/// A function's name as the program writes it: `f` for `f[int]`, `Grid.[]` for `Grid.[][int]`,
/// `Mat4.*` whatever that one takes on its right, and a type's or a kit's name as it was given.
#[must_use]
pub fn shown_name(name: &str) -> String {
    let operator = name.find(".[]").map_or(0, |at| at + ".[]".len());
    let types =
        name.get(operator..).and_then(|rest| rest.find(['[', '@'])).map_or(name.len(), |at| operator + at);
    let written = name.get(..types).unwrap_or(name);
    fennec_syntax::rename::shown_key(written).replace(fennec_syntax::KIT_MARK, ".")
}

/// A value as a message says it: its name as the program writes it, in backticks, or a few words
/// for one the program gives no name, as what a generator in brackets goes over.
#[must_use]
pub fn shown_value(name: &str) -> String {
    if name.starts_with("\0source") {
        "a generator".to_owned()
    } else if name.starts_with('\0') || name.starts_with(UNNAMED) {
        UNNAMED.to_owned()
    } else {
        format!("`{}`", fennec_check::place_as_written(name))
    }
}

/// What a value with no name is called.
const UNNAMED: &str = "a value";

/// Whether a function is the program's rather than the standard library's: some of it is the
/// program's own text. A `with` the program writes takes in the standard library's code for its
/// source, as `with launch(...)` and `with net.listen(...)` do, so a function of the program's
/// can hold the library's spans too. A copy of a generic is the program's where the generic is.
fn is_own(function: &Function) -> bool {
    function.blocks.iter().flat_map(|block| &block.insts).any(|inst| inst.span.start < Span::WRITTEN)
}

/// Every instruction of a function.
fn insts(function: &Function) -> impl Iterator<Item = &InstKind> {
    function.blocks.iter().flat_map(|block| &block.insts).map(|inst| &inst.kind)
}

/// What a program declares that allocates where it's made or called, by name.
struct Allocating<'p> {
    /// The standard library's functions that may allocate.
    library: HashSet<&'p str>,
    /// The `shared` types, whose values are handles.
    handles: HashSet<&'p str>,
    generators: HashSet<&'p str>,
    /// See [`Built::blocks`].
    blocks: HashSet<&'p str>,
}

impl<'p> Allocating<'p> {
    /// All of it but what the library's functions may allocate, which is worked out from this.
    fn new(program: &'p Program, built: &'p Built) -> Allocating<'p> {
        Allocating {
            library: HashSet::new(),
            handles: program.structs.iter().filter(|def| def.shared).map(|def| def.name.as_str()).collect(),
            generators: program.generators.iter().map(|def| def.name.as_str()).collect(),
            blocks: built.blocks.iter().map(String::as_str).collect(),
        }
    }
}

/// The standard library's functions that may allocate, or call one that does.
fn library_allocating<'p>(program: &'p Program, built: &Built) -> HashSet<&'p str> {
    let allocating = Allocating::new(program, built);
    let library: Vec<&Function> = program.functions.iter().filter(|function| !is_own(function)).collect();
    let mut found: HashSet<&str> = HashSet::new();
    for function in &library {
        let mut allocates = function.blocks.iter().enumerate().flat_map(|(block_at, block)| {
            block.insts.iter().enumerate().map(move |(at, inst)| ((block_at, at), &inst.kind))
        });
        if allocates.any(|(at, kind)| {
            !built.never_makes(function, at) && allocation(function, kind, &allocating).is_some()
        }) {
            found.insert(&function.name);
        }
    }
    loop {
        let before = found.len();
        for function in &library {
            let calls_one = insts(function).any(|kind| match kind {
                InstKind::Call { function: callee, .. } => found.contains(callee.as_str()),
                _ => false,
            });
            if calls_one {
                found.insert(&function.name);
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

/// Whether a value keeps something on the heap.
fn on_the_heap(ty: &Type) -> bool {
    matches!(ty, Type::Str | Type::Bytes | Type::List(_) | Type::Set(_) | Type::Dict(..))
}

/// The methods that may make a collection bigger.
const GROWS: [&str; 7] = ["append", "insert", "extend", "add", "update", "set", "push"];

/// Whether a builtin gives back what's there already, or a text short enough to be held with no
/// block: one more name for an item, one taken out of where it was, or a single character.
fn gives_what_is_there(function: &Function, name: &str, args: &[Operand]) -> bool {
    match name {
        "str.char_at_byte" | "Table.at_slot" | "list.pop" | "dict.pop" | "max" | "min" | "max.key"
        | "min.key" => true,
        // Any of these given what it would make is one more name for it, until one changes.
        "list" | "parallel" => {
            matches!(args.first().and_then(|given| function.type_of(given)), Some(Type::List(_)))
        }
        "set" => matches!(args.first().and_then(|given| function.type_of(given)), Some(Type::Set(_))),
        "str" => args.first().and_then(|given| function.type_of(given)) == Some(Type::Str),
        _ => false,
    }
}

/// Whether a `key=` gives a number.
fn gives_a_number(function: &Function, key: Option<&Operand>) -> bool {
    matches!(
        key.and_then(|key| function.type_of(key)),
        Some(Type::Arrow(_, gives)) if matches!(*gives, Type::Int | Type::Float | Type::Bool | Type::Sized(_))
    )
}

/// What an instruction may allocate, in a few words.
fn allocation(function: &Function, inst: &InstKind, known: &Allocating<'_>) -> Option<String> {
    let of = |id: &crate::LocalId| function.locals.get(id.0).map(|local| &local.ty);
    match inst {
        InstKind::Make { type_name, .. } if known.handles.contains(type_name.as_str()) => {
            // `shared T` is made as a hidden `Shared__[T]`.
            let held = type_name.strip_prefix(fennec_syntax::SHARED_DECLARATION);
            match held.and_then(|held| held.strip_prefix('[')?.strip_suffix(']')) {
                Some(held) => Some(format!("this `shared {held}`")),
                None => Some(format!("this `shared` {type_name}")),
            }
        }
        InstKind::Make { type_name, .. } if known.blocks.contains(type_name.as_str()) => {
            Some(format!("this `{type_name}`, which can hold another,"))
        }
        // A generator's function only makes its block: the call to it is what a program can change.
        InstKind::Call { function: callee, .. } if known.generators.contains(callee.as_str()) => {
            Some("this generator".to_owned())
        }
        InstKind::MakeList { .. } | InstKind::ConstantList { .. } => Some("this list".to_owned()),
        InstKind::MakeSet { .. } => Some("this set".to_owned()),
        InstKind::MakeDict { .. } => Some("this dict".to_owned()),
        InstKind::MakeTuple { .. } => Some("this tuple".to_owned()),
        InstKind::Format { .. } => Some("this f-string".to_owned()),
        InstKind::MakeClosure { captures, .. } if !captures.is_empty() => Some("this closure".to_owned()),
        InstKind::MakeCase { type_name, case, fields, .. } if !fields.is_empty() => {
            Some(format!("`{type_name}.{case}`"))
        }
        InstKind::Binary { dest, op: BinOp::Add, .. } if of(dest).is_some_and(on_the_heap) => {
            Some(format!("joining these to make a {}", of(dest)?))
        }
        InstKind::Slice { dest, .. } => match of(dest) {
            Some(Type::List(_)) => Some("this slice of a list".to_owned()),
            Some(Type::Bytes) => Some("this slice of bytes".to_owned()),
            _ => None,
        },
        InstKind::Builtin { name, changes: true, .. }
            if GROWS.contains(&name.rsplit('.').next().unwrap_or(name)) =>
        {
            Some(format!("growing it with `{name}`"))
        }
        // A part of a split taken where it is in the text, by a loop over the split or by `[place]`.
        InstKind::Builtin { name, .. } if name == "intrinsics.text_part" => {
            Some("this part of a split".to_owned())
        }
        // By a key that's a number only the best so far is kept, not a list of every key.
        InstKind::Builtin { name, args, .. }
            if matches!(name.as_str(), "max.key" | "min.key") && !gives_a_number(function, args.get(1)) =>
        {
            Some(format!("the list of keys `{}` compares", name.trim_end_matches(".key")))
        }
        InstKind::Builtin { dest: Some(dest), name, args, .. }
            if of(dest).is_some_and(on_the_heap) && !gives_what_is_there(function, name, args) =>
        {
            // Sorting, and picking, by a key is written with the function's own name.
            let written = name.strip_suffix(".key").unwrap_or(name);
            Some(format!("what `{written}` gives back"))
        }
        InstKind::Call { function: callee, .. } if known.library.contains(callee.as_str()) => {
            let shown = shown_name(callee);
            // One the library keeps to itself, as what `<` calls on two lists, isn't a name the
            // program has written.
            let private = shown.rsplit('.').next().is_some_and(|name| name.starts_with('_'));
            Some(if private { "what this calls".to_owned() } else { format!("the call to `{shown}`") })
        }
        _ => None,
    }
}

pub(crate) use insts::{operands, reads as inst_reads, terminator_reads};
