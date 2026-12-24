//! Lowering a checked module to the IR, one function at a time. The types come from the
//! checker's typed tree, never from working them out again.

mod arrays;
pub(crate) mod calls;
mod closures;
mod collections;
mod constants;
mod consumers;
mod defaults;
mod failure;
mod generators;
mod generics;
mod imports;
mod layouts;
mod lists;
mod matching;
mod operators;
mod order;
mod parallel;
mod places;
mod positions;
mod reads;
mod sorting;
mod structs;
pub use structs::SHARED_IN_STD;
mod tuples;
mod words;

pub use words::MAIN_SHOWN;

use std::collections::{HashMap, HashSet};

use fennec_check::{Body, Signatures, Type};
use fennec_syntax::{Arg, BinOp, Expr, ExprKind, FnDef, Item, Module, Span, Stmt, StmtKind, UnaryOp, fuse};

use crate::{
    Block, BlockId, EnumDef, Function, Inst, InstKind, Local, LocalId, NotLowered, Operand, Program,
    Terminator, type_in,
};

/// How a backend wants a program lowered. The default is the plain lowering the analyses read.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Whether the body of each `parallel` loop, comprehension and sum is lifted into a function
    /// of its own, for a backend that runs them on threads (see `lower::parallel`).
    pub outline_parallel: bool,
    /// Whether `main`, if it can fail, ends the program itself rather than give its failure back
    /// to what started it, for a backend with nothing there to take one.
    pub stop_on_failed_main: bool,
    /// Whether `for conn in parallel(server)` goes through the connections in order, one at
    /// a time, rather than giving each a task: a test's servers are a fake network the
    /// runtime holds, which only answers in order.
    pub serve_in_order: bool,
}

/// Lowers a module's functions and methods, and the standard library's that they reach. The
/// module is one `check_and_resolve` has been over, which writes in what calls leave out.
pub fn lower(module: &Module, signatures: &Signatures) -> Program {
    lower_some(module, signatures, &|_| true)
}

/// Like `lower`, the way a backend asks.
pub fn lower_with(module: &Module, signatures: &Signatures, options: Options) -> Program {
    lower_from(module, signatures, &|_| true, options)
}

/// Like `lower`, starting only from the functions and constants `wanted` picks. What they call
/// in the module and `wanted` leaves out is listed in [`Program::external`]. Something that
/// runs a program every time it changes wants this, since lowering a big one takes a while.
pub fn lower_some(module: &Module, signatures: &Signatures, wanted: &dyn Fn(&str) -> bool) -> Program {
    lower_from(module, signatures, wanted, Options::default())
}

fn lower_from(
    module: &Module,
    signatures: &Signatures,
    wanted: &dyn Fn(&str) -> bool,
    options: Options,
) -> Program {
    let library = fennec_syntax::prelude_to_run().unwrap_or_default();
    let modules: Vec<&Module> = std::iter::once(module).chain(library).collect();
    let functions = definitions(module);
    // The library's functions the checker rewrote for this program stand in for its own.
    let rewritten = module.std_rewritten.iter().map(|(key, def)| (key.clone(), def));
    let mut every: HashMap<String, &FnDef> =
        library.iter().flat_map(definitions).chain(rewritten.clone()).collect();
    every.extend(functions.iter().map(|(key, def)| (key.clone(), *def)));
    let reachable_later: HashMap<String, &FnDef> = library
        .iter()
        .flat_map(definitions)
        .chain(rewritten)
        .filter(|(key, _)| !functions.iter().any(|(own, _)| own == key))
        .collect();
    let defs = structs::definitions(&modules, signatures);
    let enums = matching::definitions(&modules, signatures);
    let errors = failure::definitions(signatures);
    let context = Context {
        shared_types: shared_types(module),
        signatures,
        errors: errors.iter().map(|def| def.name.as_str()).collect(),
        enums: enums.iter().map(|def| (def.name.as_str(), def)).collect(),
        functions: every_key(&functions, &reachable_later),
        structs: defs.iter().map(|def| def.name.as_str()).collect(),
        constants: constants::written(module),
        defaults: defaults::written(module),
        rules: defaults::rules(module),
        imports: imports::written(module),
        library_imports: imports::of_library(library),
        library: reachable_later.keys().map(String::as_str).collect(),
        compilers: compilers(&functions),
        generic_types: generic_types(&modules),
        instances: generics::Instances::default(),
        generator_defs: std::cell::RefCell::default(),
        own_texts: std::cell::RefCell::default(),
        equals: std::cell::RefCell::default(),
        empties: std::cell::RefCell::default(),
        layouts: std::cell::RefCell::default(),
        layout_problems: std::cell::RefCell::default(),
        // A library's yield methods too, which a loop over one can copy in.
        generators: those_where(&every, |def| fuse::has_yield(&def.body)),
        mut_forms: those_where(&every, |def| def.name == "[]mut"),
        intrinsics: every.iter().filter(|(_, def)| is_intrinsic(def)).map(|(key, _)| key.clone()).collect(),
        options,
    };
    let mut program = Program::default();
    for (key, def) in &functions {
        // Something generic is only lowered as the copies a program uses.
        let generic = signatures.get(key).is_some_and(generics::is_generic);
        if !generic && def.generics.is_empty() && wanted(key) {
            lower_into(&mut program, &generics::FunctionInstance::plain(key), def, &context);
        }
    }
    let mut constants_so_far = constants::Constants::default();
    constants::lower_all(&context, &mut program, wanted, &mut constants_so_far);
    // Copies of generics, and the standard library's functions, come in as they're reached. What's
    // called and not lowered is followed as functions are added, so each one lowered costs what it
    // adds, not what the program has so far.
    let mut unlowered = calls::Unlowered::default();
    loop {
        let waiting = context.instances.waiting.borrow_mut().pop();
        let next = waiting.or_else(|| {
            unlowered.read(&program);
            unlowered
                .first(|key| reachable_later.contains_key(key))
                .map(|key| generics::FunctionInstance::plain(&key))
        });
        let Some(next) = next else { break };
        if let Some(def) = every.get(&next.base) {
            lower_into(&mut program, &next, def, &context);
            constants::lower_all(&context, &mut program, wanted, &mut constants_so_far);
        } else {
            let why = format!("it has no definition: `{}`", next.base);
            program.not_lowered.push(NotLowered { function: next.name, why });
        }
    }
    failure::stop_on_failed_main(&mut program, &functions, options);
    program.external = calls::external(&program);
    let (mut defs, mut enums) = (defs.clone(), enums.iter().map(|def| (*def).clone()).collect::<Vec<_>>());
    let mut errors = errors.clone();
    structs::add_copies(&context, (&mut defs, &mut errors), &mut enums);
    take_what_was_found(&mut program, &context);
    (program.structs, program.enums, program.errors) = (defs, enums, errors);
    crate::arrays::spill_big_arrays(&mut program);
    at_the_text(&mut program, module);
    program
}

/// Each step's place, where it's in a copy of the program's text the checker wrote in, as the
/// text it copies, so what goes wrong there says where it's written. Each copy was lowered with
/// the types found for its own spans (#2056); nothing after this finds anything by span. So is
/// the call each copy of the standard library's text a `with` wrote in is for.
fn at_the_text(program: &mut Program, module: &Module) {
    passed_through_sources(program, module);
    let copied = &module.copied;
    program.std_calls = module
        .std_calls
        .iter()
        .map(|copy| fennec_syntax::SourceCopy { call: copy.call.copied_from(copied), ..*copy })
        .collect();
    if copied.is_empty() {
        return;
    }
    let at_text = |spans: &mut [Span]| spans.iter_mut().for_each(|span| *span = span.copied_from(copied));
    let functions = program.functions.iter_mut().chain(&mut program.constants);
    for block in functions.flat_map(|function| &mut function.blocks) {
        for inst in &mut block.insts {
            inst.span = inst.span.copied_from(copied);
            at_text(&mut inst.through);
        }
        if let Terminator::NoMatch { span, through, .. } | Terminator::Stop { span, through, .. } =
            &mut block.end
        {
            *span = span.copied_from(copied);
            at_text(through);
        }
    }
}

/// What fails in a copy of a `with` source the program writes, and leaves it, passes up through
/// the `with`'s call, as it would out of the source's own function. Each step in a copy notes the
/// calls it's in (`Inst::through`), out to the function's own text, for what crashes there; each
/// place in one an error is raised or passed at is followed by those calls'. A step in a copy of
/// the standard library's text is where its `with` is. What fails in a function lifted out of the
/// copy, as an arrow written in the source, leaves only that function, so it takes no call's
/// place: a lifted function, named with a `#`, with none of the program's text but the copy's.
fn passed_through_sources(program: &mut Program, module: &Module) {
    let calls = &module.own_calls;
    if calls.is_empty() {
        return;
    }
    let inside =
        |copy: &fennec_syntax::SourceCopy, span: Span| (copy.at..copy.at + copy.len).contains(&span.start);
    for function in program.functions.iter_mut().chain(&mut program.constants) {
        let lifted = function.name.contains('#');
        // The program's own text the function's steps are at: not the library's, nor written in.
        let own: Vec<Span> = function
            .blocks
            .iter()
            .flat_map(|block| &block.insts)
            .map(|inst| inst.span)
            .filter(|span| *span != Span::default() && span.start < Span::WRITTEN)
            .collect();
        let through_of = |span: Span| -> Box<[Span]> {
            let mut at = if span.in_std_copy() { span.called_at(&module.std_calls) } else { span };
            let mut through = Vec::new();
            while let Some(copy) = at.copy_in(calls) {
                if lifted && own.iter().all(|span| inside(copy, *span)) {
                    break;
                }
                through.push(copy.call);
                at = copy.call;
            }
            through.into()
        };
        for block in &mut function.blocks {
            let mut insts = Vec::with_capacity(block.insts.len());
            for mut inst in std::mem::take(&mut block.insts) {
                inst.through = through_of(inst.span);
                let passed = match &inst.kind {
                    InstKind::Builtin { name, args, .. }
                        if name == "error.raised" || name == "error.passed" =>
                    {
                        Some(args.clone())
                    }
                    _ => None,
                };
                let through = inst.through.clone();
                insts.push(inst);
                let Some(args) = passed else { continue };
                for call in through {
                    let name = "error.passed".to_owned();
                    let kind = InstKind::Builtin { dest: None, name, args: args.clone(), changes: true };
                    insts.push(Inst::at(kind, call));
                }
            }
            block.insts = insts;
            if let Terminator::NoMatch { span, through, .. } | Terminator::Stop { span, through, .. } =
                &mut block.end
            {
                *through = through_of(*span);
            }
        }
    }
}

/// The functions in `every` that `keep` picks.
/// The program's types whose `def serialize` it writes itself: one the checker generated is in
/// the prelude's spans.
/// The keys of the program's functions and of the library's it may reach later.
fn every_key<'a>(functions: &'a [(String, &FnDef)], later: &'a HashMap<String, &FnDef>) -> HashSet<&'a str> {
    functions.iter().map(|(key, _)| key.as_str()).chain(later.keys().map(String::as_str)).collect()
}

/// The functions the checker wrote into the program, like a type's saving functions.
fn compilers<'a>(functions: &'a [(String, &FnDef)]) -> HashSet<&'a str> {
    let written = functions.iter().filter(|(_, def)| fennec_check::compiler_written(def.span));
    written.map(|(key, _)| key.as_str()).collect()
}

/// What lowering the functions found along the way: the generators passed as values, the types
/// with their own text, and the layouts `std.pack` saves.
fn take_what_was_found(program: &mut Program, context: &Context<'_>) {
    program.generators = context.generator_defs.take();
    program.own_texts = context.own_texts.take();
    program.constants.extend(context.empties.take());
    program.constants.sort_by(|first, second| first.name.cmp(&second.name));
    program.layouts = context.layouts.take();
    program.layout_problems = context.layout_problems.take();
}

fn those_where<'a>(
    every: &HashMap<String, &'a FnDef>,
    keep: impl Fn(&FnDef) -> bool,
) -> HashMap<String, &'a FnDef> {
    every.iter().filter(|(_, def)| keep(def)).map(|(key, def)| (key.clone(), *def)).collect()
}

/// Whether a function is one of the standard library's `@intrinsic` ones, which have no body.
fn is_intrinsic(def: &FnDef) -> bool {
    def.body.is_empty() && def.annotations.iter().any(|annotation| annotation.name == "intrinsic")
}

fn lower_into(
    program: &mut Program,
    instance: &generics::FunctionInstance,
    def: &FnDef,
    context: &Context<'_>,
) {
    match Lowering::function(instance, def, context, closures::Around::default()) {
        Ok(functions) => program.functions.extend(functions),
        Err(why) => program.not_lowered.push(NotLowered { function: instance.name.clone(), why }),
    }
}

/// The generic structs and enums of a module and the standard library.
fn generic_types<'a>(modules: &[&'a Module]) -> HashMap<&'a str, &'a fennec_syntax::TypeDef> {
    let mut found = HashMap::new();
    for item in modules.iter().rev().flat_map(|module| &module.items) {
        if let Item::Struct(def) | Item::Enum(def) = item
            && !def.generics.is_empty()
        {
            found.insert(def.name.as_str(), def);
        }
    }
    found
}

/// Every function and method in a module, by its key in the typed tree.
fn definitions<'m>(module: &'m Module) -> Vec<(String, &'m FnDef)> {
    let mut found = Vec::new();
    // The first of each name a type has, as the checker keys a method defined again.
    let mut first: HashMap<String, &'m FnDef> = HashMap::new();
    let mut methods = |owner: &str, defs: &'m [FnDef]| -> Vec<String> {
        defs.iter()
            .map(|def| {
                let plain = format!("{owner}.{}", def.name);
                let key = fennec_check::method_key(owner, def, first.get(&plain).copied());
                first.entry(plain).or_insert(def);
                key
            })
            .collect()
    };
    for item in &module.items {
        match item {
            Item::Function(def) => found.push((def.name.clone(), def)),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                found.extend(methods(&def.name, &def.methods).into_iter().zip(&def.methods));
            }
            Item::Extend(extension) => {
                found
                    .extend(methods(&extension.name, &extension.methods).into_iter().zip(&extension.methods));
            }
            _ => {}
        }
    }
    found
}

/// What stopped a function being lowered.
type Lowered<T> = Result<T, String>;

/// A block being built. It has no terminator until it's finished.
#[derive(Default)]
struct Open {
    insts: Vec<Inst>,
    end: Option<Terminator>,
}

/// What becomes of the value of the last statement of a block.
#[derive(Clone, Copy)]
enum Tail {
    /// Nothing keeps it.
    Drop,
    /// The function gives it back.
    Return,
    /// It's the value of a `match`, kept in this local.
    Into(LocalId),
}

/// Where `break` and `continue` go.
struct Loop {
    next: BlockId,
    exit: BlockId,
    /// How many things to undo on leaving the function there were outside the loop.
    depth: usize,
}

/// The capabilities, whose methods the runtime provides.
pub(crate) const CAPABILITIES: [&str; 11] =
    ["Stdout", "Fs", "Clock", "Args", "Stdin", "Process", "Entropy", "Net", "Env", "Signals", "Stderr"];

/// What's known about the whole program.
struct Context<'a> {
    /// The program's `shared` types, whose values are handles.
    shared_types: Vec<String>,
    signatures: &'a Signatures,
    /// The program's enums that the IR can hold.
    enums: HashMap<&'a str, &'a EnumDef>,
    /// The error types that the IR can hold.
    errors: HashSet<&'a str>,
    /// The keys of the program's functions and methods.
    functions: HashSet<&'a str>,
    /// The names of the program's structs that the IR can hold.
    structs: HashSet<&'a str>,
    /// The values of the constants the program can read, the standard library's included.
    constants: HashMap<&'a str, constants::Written<'a>>,
    /// The fields with defaults, the standard library's included.
    defaults: HashMap<defaults::FieldKey<'a>, &'a Expr>,
    /// The `where` rules of each struct, the standard library's included, in field order.
    rules: HashMap<&'a str, Vec<(&'a str, &'a Expr)>>,
    /// What each of the module's files imports from the standard library.
    imports: imports::ByFile,
    /// What the standard library's own code imports.
    library_imports: imports::Imports,
    /// The keys of the standard library's functions and methods.
    library: HashSet<&'a str>,
    /// The keys of the functions the checker wrote into the program, like a type's saving
    /// functions: the compiler's, as std's are, which any code reaches by name.
    compilers: HashSet<&'a str>,
    /// The generic structs and enums, the standard library's included.
    generic_types: HashMap<&'a str, &'a fennec_syntax::TypeDef>,
    /// The copies of generics a program uses.
    instances: generics::Instances,
    /// The yield functions of the module, which a loop over one can take a copy of.
    generators: HashMap<String, &'a FnDef>,
    /// The `mut` forms of `def []`, whose places a position lowers to.
    mut_forms: HashMap<String, &'a FnDef>,
    /// The generators lowered so far.
    generator_defs: std::cell::RefCell<Vec<crate::GeneratorDef>>,
    /// The types whose own text is asked for by printing something that holds them.
    own_texts: std::cell::RefCell<Vec<crate::OwnText>>,
    /// The structs and enums a function comparing two of them part by part is made for, or is
    /// being made for: by its name, `Tree.equal`.
    equals: std::cell::RefCell<HashSet<String>>,
    /// The empty lists, dicts and sets that fields default to, each a constant: the function
    /// giving it, which a value built with the default reads rather than make one of its own.
    empties: std::cell::RefCell<Vec<Function>>,
    /// The layout of each type `std.pack` saves, as `layout[T]()` gives them.
    layouts: std::cell::RefCell<Vec<crate::SavedLayout>>,
    /// Why a type can't load a layout its kit's `pack.lock` holds for it.
    layout_problems: std::cell::RefCell<Vec<String>>,
    /// The standard library's `@intrinsic` functions, which have no body: a call to one is an
    /// [`InstKind::Builtin`] of its key, which the backend provides.
    intrinsics: HashSet<String>,
    /// How the backend wants the program lowered.
    options: Options,
}

impl Context<'_> {
    /// Whether a value of this type is a `shared` handle. Every `shared T` is a copy of one generic
    /// type, so it's told by the type it's a copy of.
    fn is_handle(&self, ty: &Type) -> bool {
        let Type::Named(name) = ty else { return false };
        let base = self.type_instance(name).map_or_else(|| name.clone(), |copy| copy.base);
        self.shared_types.contains(&base)
    }

    /// Whether it's the type a `shared` value is made with.
    fn is_shared_value(&self, ty: &Type) -> bool {
        let Type::Named(name) = ty else { return false };
        let base = self.type_instance(name).map_or_else(|| name.clone(), |copy| copy.base);
        base == fennec_syntax::SHARED_DECLARATION
    }

    /// The type of a function as a value, when the IR holds it.
    fn arrow_of(&self, key: &str) -> Option<Type> {
        let signature = self.signatures.get(key)?;
        let params = signature.params.iter().map(|param| param.ty.clone()).collect();
        // A generic type it takes or gives, as `Cell[str]`, is its copy.
        let written = Type::Arrow(params, Box::new(signature.returns.clone()));
        let ty = self.concrete(&written, &generics::Subst::new());
        self.holds(&ty).then_some(ty)
    }

    /// Whether the IR holds values of this type yet.
    fn holds(&self, ty: &Type) -> bool {
        match ty {
            // A sized number is held in a word, as an `int` or a `float` is.
            Type::Int | Type::Float | Type::Sized(_) | Type::Bool | Type::Str | Type::Bytes | Type::None => {
                true
            }
            Type::List(item)
            | Type::Iterator(item, _)
            | Type::Set(item)
            | Type::Optional(item)
            | Type::Table(item)
            | Type::Id(item)
            | Type::Array(item, _) => self.holds(item),
            Type::Dict(key, value) => self.holds(key) && self.holds(value),
            Type::Tuple(items) | Type::Union(items) => items.iter().all(|item| self.holds(item)),
            Type::Arrow(params, returns) => {
                params.iter().all(|param| self.holds(param))
                    && (**returns == Type::Unit || self.holds(returns))
            }
            Type::Function(key) => self.arrow_of(key).is_some(),
            Type::Result(ok, error) => (**ok == Type::Unit || self.holds(ok)) && self.holds(error),
            // An error with cases is held as an enum.
            Type::Errors(names) => names
                .iter()
                .all(|name| self.errors.contains(name.as_str()) || self.enums.contains_key(name.as_str())),
            Type::Named(name) => {
                self.structs.contains(name.as_str())
                    || self.instances.types.borrow().contains_key(name.as_str())
                    || self.enums.contains_key(name.as_str())
                    || self.errors.contains(name.as_str())
                    || CAPABILITIES.contains(&name.as_str())
            }
            _ => false,
        }
    }
}

struct Lowering<'a> {
    /// The function's name in the IR.
    name: String,
    /// The function's key in the typed tree.
    base: String,
    /// What its type parameters stand for.
    subst: generics::Subst,
    context: &'a Context<'a>,
    body: &'a Body,
    returns: Type,
    /// The kind of each function lifted out of this one, in the order they're lowered: one's place
    /// among those of its kind is the number in its name.
    lifted_kinds: Vec<&'static str>,
    locals: Vec<Local>,
    blocks: Vec<Open>,
    current: BlockId,
    /// The names in each block being lowered, innermost last.
    scopes: Vec<HashMap<String, LocalId>>,
    /// The middle of each chain of comparisons being lowered, as `f()` in `0 < f() < 5`, innermost
    /// last, with what it gave once it has.
    middles: Vec<(Expr, Option<Operand>)>,
    loops: Vec<Loop>,
    /// The `for mut` loops being lowered, innermost last.
    leaving: Vec<places::Leaving>,
    /// Whether this is `enumerate`'s or `zip`'s generator over one the loop it's made for owns
    /// (`lists::Owned`): a failure of that one partway through ends this, and the loop passes it up.
    owner_passes_up: bool,
    /// Whether what's being left is left by a failure, which a `lock ... as ref` block doesn't keep
    /// the changes of.
    failing_out: bool,
    /// The failure leaving, while a loop over a generator lets go of it on the way out: a
    /// failure of its cleanup goes on this as a note.
    failing_with: Option<LocalId>,
    /// The `shared` handles the `with` blocks being lowered hold the locks of.
    locked: Vec<LocalId>,
    /// The locals changed so far, for operands read before one of those changes (see `order`).
    changed: Vec<LocalId>,
    /// The closures' functions lifted out of this one.
    lifted: Vec<Function>,
    /// What a generator being lowered knows.
    generating: Option<generators::Generating>,
    /// The `for` loops that count.
    counts: Vec<crate::Count>,
    /// The places calls change.
    places: Vec<crate::ChangedPlace>,
    /// What's making the collections of comprehensions over stages, innermost last.
    fills: Vec<collections::Fill>,
    /// The types of the yield functions whose copies are being lowered, innermost last.
    copied: Vec<(String, &'a Body, Option<generics::Subst>)>,
    /// The types of the hidden names a copied yield function's parameters are bound to.
    bound: HashMap<String, Type>,
    /// The names each stage being lowered gives its items in, innermost last, with what it yields
    /// when it's a yield function's copy.
    yielded: Vec<(Vec<String>, Option<Type>)>,
    /// How much code the outermost loop being fused has been fused into so far.
    fused_size: usize,
    /// The types written in brackets at the call being lowered.
    written_types: Vec<Type>,
    /// Set while lowering a `list.pop()` whose list is known not to be empty.
    popping: bool,
    /// The arguments of the builtin call being lowered, already worked out, as a `pop(at)` tested
    /// before its call has its argument.
    given_args: Option<Vec<Operand>>,
    /// What the `with` blocks being lowered run when a failure leaves from inside what they
    /// call, innermost last.
    on_failure: Vec<failure::OnFailure<'a>>,
    /// How many `parallel` loops being lowered as ordinary loops hold this statement. A failure
    /// in one hasn't had its block's cleanup written in.
    plain_rounds: usize,
    /// Types that stand in for what the typed tree says, innermost last: a union's receiver,
    /// read as one member while that member's method is called.
    retyped: Vec<(Span, Type)>,
    /// The failures `except name:` blocks being lowered name, innermost last: a new failure raised
    /// in one carries that one's words as a note.
    excepts: Vec<(String, LocalId)>,
    /// Nested functions with a `ref` parameter, which a closure's type can't say, so each is called
    /// by name rather than held as a closure: newest last.
    nested_direct: Vec<closures::NestedDirect>,
}

/// The name a place is reached from: `text` for `text`, `self` for `self._text` or `self.parts[0]`.
fn root_name(target: &Expr) -> Option<&str> {
    match &target.kind {
        ExprKind::Name(name) => Some(name),
        ExprKind::Attr { object, optional: false, .. } | ExprKind::Index { object, .. } => root_name(object),
        _ => None,
    }
}

/// Whether `+` on this type makes what `+=` does, which grows the target where it is: text, a
/// list, or bytes.
fn grows_by_adding(ty: &Type) -> bool {
    matches!(ty, Type::Str | Type::Bytes | Type::List(_))
}

/// The pieces of `a + b + c`, left to right.
fn added_pieces(value: &Expr) -> Vec<Expr> {
    match &value.kind {
        ExprKind::Binary { op: BinOp::Add, lhs, rhs } => {
            let mut pieces = added_pieces(lhs);
            pieces.push((**rhs).clone());
            pieces
        }
        _ => vec![value.clone()],
    }
}

/// Whether an expression can leave the function partway, by a `?` anywhere in it. A piece after
/// the first that can isn't split off, since the pieces before it would be added already, and
/// `text += "," + f()?` failing must leave the text as it was.
fn leaves_early(piece: &Expr) -> bool {
    let mut found = matches!(&piece.kind, ExprKind::Try { .. });
    let mut looked = piece.clone();
    fennec_syntax::visit::in_expr(&mut looked, &mut |inner| {
        found |= matches!(&inner.kind, ExprKind::Try { .. });
    });
    found
}

/// Whether an expression reads a name anywhere in it.
fn mentions(piece: &Expr, name: &str) -> bool {
    let mut found = matches!(&piece.kind, ExprKind::Name(held) if held == name);
    let mut looked = piece.clone();
    fennec_syntax::visit::in_expr(&mut looked, &mut |inner| {
        found |= matches!(&inner.kind, ExprKind::Name(held) if held == name);
    });
    found
}

/// What `name = value` adds to `name`'s text, in order, when `value` is `name + a + b ...` or an
/// f-string that starts with `name` as it is: the pieces, or the rest of the f-string. Each is
/// worked out after the ones before it, as the whole would be.
fn grown_by(name: &str, value: &Expr) -> Option<Vec<Expr>> {
    let pieces = pieces_grown_by(name, value)?;
    // A piece after the first that reads the text itself would see it grown by the ones before.
    (!pieces.iter().skip(1).any(|piece| mentions(piece, name) || leaves_early(piece))).then_some(pieces)
}

fn pieces_grown_by(name: &str, value: &Expr) -> Option<Vec<Expr>> {
    match &value.kind {
        ExprKind::Binary { op: BinOp::Add, lhs, rhs } => {
            if matches!(&lhs.kind, ExprKind::Name(held) if held == name) {
                return Some(vec![(**rhs).clone()]);
            }
            let mut pieces = grown_by_adding(name, lhs)?;
            pieces.push((**rhs).clone());
            Some(pieces)
        }
        ExprKind::FStr(parts) => match parts.split_first() {
            Some((fennec_syntax::FStrPart::Expr { expr, spec: None }, rest))
                if !rest.is_empty() && matches!(&expr.kind, ExprKind::Name(held) if held == name) =>
            {
                Some(vec![Expr { kind: ExprKind::FStr(rest.to_vec()), span: value.span }])
            }
            _ => None,
        },
        _ => None,
    }
}

/// The pieces of `name + a + b ...` after `name`, when that's what it is.
fn grown_by_adding(name: &str, value: &Expr) -> Option<Vec<Expr>> {
    let ExprKind::Binary { op: BinOp::Add, lhs, rhs } = &value.kind else { return None };
    let mut pieces = if matches!(&lhs.kind, ExprKind::Name(held) if held == name) {
        Vec::new()
    } else {
        grown_by_adding(name, lhs)?
    };
    pieces.push((**rhs).clone());
    Some(pieces)
}

impl<'a> Lowering<'a> {
    /// The name of a function lifted out of this one: this one's name, its kind, and its number
    /// among those of its kind here, as `main.parallel#0`. Not where it is in the source: text
    /// added above it would rename it, and every function that names it, which a build then
    /// compiles again for nothing. It's new each time, even from the same place in the source: a
    /// loop's body is lowered once for each `yield` of what it goes over, and an arrow in it takes
    /// what that copy holds.
    fn lifted_name(&mut self, kind: &'static str) -> String {
        let number = self.lifted_kinds.iter().filter(|known| **known == kind).count();
        self.lifted_kinds.push(kind);
        format!("{}.{kind}#{number}", self.name)
    }

    /// The lowering of a function lifted out of this one. It's written here, so it reads the types
    /// this one does, those of the yield functions copied in among them, and calls the nested
    /// functions this one can.
    fn lifting(&self, instance: &generics::FunctionInstance, returns: Type) -> Self {
        Lowering {
            copied: self.copied.clone(),
            nested_direct: self.nested_direct.clone(),
            ..Lowering::new(instance, self.context, self.body, returns)
        }
    }

    fn new(
        instance: &generics::FunctionInstance,
        context: &'a Context<'a>,
        body: &'a Body,
        returns: Type,
    ) -> Self {
        Lowering {
            name: instance.name.clone(),
            base: instance.base.clone(),
            subst: instance.subst.clone(),
            context,
            body,
            returns,
            lifted_kinds: Vec::new(),
            locals: Vec::new(),
            blocks: vec![Open::default()],
            current: BlockId(0),
            scopes: vec![HashMap::new()],
            owner_passes_up: false,
            loops: Vec::new(),
            leaving: Vec::new(),
            failing_out: false,
            failing_with: None,
            locked: Vec::new(),
            changed: Vec::new(),
            lifted: Vec::new(),
            generating: None,
            counts: Vec::new(),
            places: Vec::new(),
            fills: Vec::new(),
            copied: Vec::new(),
            bound: HashMap::new(),
            yielded: Vec::new(),
            middles: Vec::new(),
            fused_size: 0,
            written_types: Vec::new(),
            popping: false,
            given_args: None,
            on_failure: Vec::new(),
            plain_rounds: 0,
            retyped: Vec::new(),
            excepts: Vec::new(),
            nested_direct: Vec::new(),
        }
    }

    /// A function, and those lifted out of it. A nested function's first parameters are what
    /// it captures, and it's given its own type if it names itself.
    fn function(
        instance: &generics::FunctionInstance,
        def: &FnDef,
        context: &'a Context<'a>,
        around: closures::Around<'_>,
    ) -> Lowered<Vec<Function>> {
        let closures::Around { held: captures, itself, by_name } = around;
        let key = instance.name.as_str();
        if left_unbuilt(key) {
            return Err("`FENNEC_UNBUILT` names it".to_owned());
        }
        let raw = context.signatures.get(&instance.base).ok_or("it has no signature")?;
        let signature = context.instantiate(raw, &instance.subst);
        #[cfg(test)]
        let signature = tests::as_if_checked(key, signature);
        let body = context.signatures.types().body(&instance.base).ok_or("it has no types")?;
        if signature.returns != Type::Unit && !context.holds(&signature.returns) {
            return Err(format!("it gives back {}", signature.returns));
        }
        if signature.generator {
            if itself.is_some() {
                return Err("a nested generator names itself".to_owned());
            }
            return Lowering::generator(instance, def, context, around, &signature);
        }
        let itself_named = itself.map(|_| def.name.as_str());
        let (stmts, apart) = own_apart(def, body, (captures, itself_named), &signature.params)?;
        let mut lowering = Lowering::new(instance, context, body, signature.returns.clone());
        let held: Vec<LocalId> = captures
            .iter()
            .map(|(name, ty)| lowering.declare(&declared_as(name, &apart), ty.clone()))
            .collect();
        lowering.nested_direct = by_name.to_vec();
        if let Some(own) = by_name.iter().find(|nested| nested.key == key) {
            lowering.name_captures(own, &held);
        }
        for param in &signature.params {
            if !context.holds(&param.ty) {
                return Err(format!("`{}` is {}", param.name, param.ty));
            }
            lowering.declare(&declared_as(&param.name, &apart), param.ty.clone());
        }
        if let Some(ty) = itself {
            lowering.bind_itself(key, &declared_as(&def.name, &apart), ty, captures.len(), def.span);
        }
        // A failure that ends the program is shown, so a `Secret` in it has to stay hidden.
        if key == "main" {
            for name in context.signatures.error_types() {
                let error = Type::Named(name.to_owned());
                if lowering.holds_secret(&error, &mut Vec::new()) {
                    lowering.own_texts_within(&error, &mut Vec::new(), def.span)?;
                }
            }
        }
        // How what it fails with is shown, its words first, when that ends the program.
        if key == "main"
            && let Type::Result(_, error) = &signature.returns
        {
            lowering.main_shown(error, def.span)?;
        }
        let plain = lowering.returns == Type::Unit;
        // A `shared` value is shown by its declaration's `str`, or `within` for one inside another
        // value, which the runtime's code calls too: it takes the lock itself.
        let shown = signature.params.first().filter(|param| {
            (def.name == "str" && context.is_handle(&param.ty))
                || (def.name == fennec_syntax::SHARED_WITHIN && context.is_shared_value(&param.ty))
        });
        let shown = shown.map(|_| Operand::Local(LocalId(captures.len())));
        if let Some(handle) = &shown {
            lowering.emit(InstKind::Lock { handle: handle.clone(), write: false }, def.span);
        }
        lowering.stmts(&stmts, if plain { Tail::Drop } else { Tail::Return })?;
        if let Some(handle) = shown {
            lowering.emit(InstKind::Unlock { handle }, def.span);
        }
        lowering.end_function(def.span)?;
        // A `shared` handle is never copied back: it's the same handle after the call.
        let mut_params = signature
            .params
            .iter()
            .enumerate()
            .filter(|(_, param)| param.is_mut && !context.is_handle(&param.ty))
            .map(|(at, _)| at + captures.len())
            .collect();
        Ok(lowering.finished(captures.len() + signature.params.len(), mut_params))
    }

    fn declare(&mut self, name: &str, ty: Type) -> LocalId {
        let id = LocalId(self.locals.len());
        self.locals.push(Local { name: Some(name.to_owned()), ty, copied: false });
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_owned(), id);
        }
        id
    }

    fn local_type(&self, local: LocalId) -> Type {
        self.locals.get(local.0).map_or(Type::Unknown, |held| held.ty.clone())
    }

    /// An operator's two sides, each a number written out, in an operation of a sized number, as
    /// `16.0 / 9.0` where an `f32` goes: the left one is put in a local of that size first, so
    /// it's worked out in that size, as one beside a sized number is. Any other two as they are.
    fn sized_sides(&mut self, (lhs, rhs): (Operand, Operand), ty: &Type, span: Span) -> (Operand, Operand) {
        let literal = |side: &Operand| matches!(side, Operand::Int(_) | Operand::Float(_));
        if !matches!(ty, Type::Sized(_)) || !literal(&lhs) || !literal(&rhs) {
            return (lhs, rhs);
        }
        let sized = self.temporary(ty.clone());
        self.emit(InstKind::Copy { dest: sized, value: lhs }, span);
        (Operand::Local(sized), rhs)
    }

    fn temporary(&mut self, ty: Type) -> LocalId {
        self.locals.push(Local { name: None, ty, copied: false });
        LocalId(self.locals.len() - 1)
    }

    fn lookup(&self, name: &str) -> Option<LocalId> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name).copied())
    }

    fn new_block(&mut self) -> BlockId {
        self.blocks.push(Open::default());
        BlockId(self.blocks.len() - 1)
    }

    /// Whether the current block can still take instructions.
    fn is_open(&self) -> bool {
        self.blocks.get(self.current.0).is_some_and(|block| block.end.is_none())
    }

    /// Ends the current block, unless it's ended already.
    fn finish(&mut self, end: Terminator) {
        if let Some(block) = self.blocks.get_mut(self.current.0)
            && block.end.is_none()
        {
            block.end = Some(end);
        }
    }

    /// Adds an instruction to the block being built. One that reads what a `shared` handle
    /// holds takes the handle's lock to read, around just that instruction.
    fn emit(&mut self, kind: InstKind, span: Span) {
        self.note_change(&kind);
        let handle = self.read_through(&kind);
        let Some(block) = self.blocks.get_mut(self.current.0) else { return };
        if let Some(handle) = &handle {
            let lock = InstKind::Lock { handle: handle.clone(), write: false };
            block.insts.push(Inst::at(lock, span));
        }
        block.insts.push(Inst::at(kind, span));
        if let Some(handle) = handle {
            block.insts.push(Inst::at(InstKind::Unlock { handle }, span));
        }
    }

    /// The `shared` handle an instruction reads the cell of, if its lock isn't held already. A
    /// builtin given a handle, as `rooms.append(room)` or `stdout.print(room)` is, reads nothing it
    /// holds: showing one is its declaration's `str`, which takes the lock.
    fn read_through(&self, kind: &InstKind) -> Option<Operand> {
        let InstKind::GetField { object, .. } = kind else { return None };
        let is_handle = type_in(&self.locals, object).is_some_and(|ty| self.context.is_handle(&ty));
        (is_handle && !self.locked_already(object)).then(|| object.clone())
    }

    /// Whether a handle's lock is held already: it's `self`, in one of its own methods, which
    /// are only called with the lock taken.
    fn locked_already(&self, handle: &Operand) -> bool {
        if matches!(handle, Operand::Local(local) if self.locked.contains(local)) {
            return true;
        }
        let itself = self.lookup("self").map(Operand::Local);
        itself.as_ref() == Some(handle)
            && type_in(&self.locals, handle).is_some_and(|ty| self.context.is_handle(&ty))
    }

    /// The type the typed tree has for an expression, when the IR can hold it.
    fn ty(&self, expr: &Expr) -> Lowered<Type> {
        let ty = self.type_at(expr.span).ok_or("an expression has no type")?;
        self.held(&ty).ok_or_else(|| format!("it uses a value of type {ty}"))
    }

    /// A type as the IR holds it, when it does: a function as a value is a closure.
    fn held(&self, ty: &Type) -> Option<Type> {
        let ty = self.closures_for_functions(ty)?;
        self.context.holds(&ty).then_some(ty)
    }

    /// A type with each function named in it, as in `(add, 4)`'s, the closure it's held as.
    pub(super) fn closures_for_functions(&self, ty: &Type) -> Option<Type> {
        let each = |items: &[Type]| {
            items.iter().map(|item| self.closures_for_functions(item)).collect::<Option<Vec<_>>>()
        };
        Some(match ty {
            Type::Function(key) => self.context.arrow_of(key)?,
            Type::Tuple(items) => Type::Tuple(each(items)?),
            Type::List(item) => Type::List(Box::new(self.closures_for_functions(item)?)),
            Type::Optional(item) => Type::Optional(Box::new(self.closures_for_functions(item)?)),
            // A dict's values, as `{"double": doubled}`'s: its keys are never functions.
            Type::Dict(key, value) => Type::Dict(key.clone(), Box::new(self.closures_for_functions(value)?)),
            other => other.clone(),
        })
    }

    /// Lowers statements in order. Code after leaving early never runs, so it's skipped.
    /// `tail` says what becomes of the value of the last one.
    fn stmts(&mut self, stmts: &[Stmt], tail: Tail) -> Lowered<()> {
        for (at, stmt) in stmts.iter().enumerate() {
            if !self.is_open() {
                break;
            }
            self.stmt(stmt, if at + 1 == stmts.len() { tail } else { Tail::Drop })?;
        }
        Ok(())
    }

    fn block(&mut self, stmts: &[Stmt], tail: Tail) -> Lowered<()> {
        self.scopes.push(HashMap::new());
        let lowered = self.stmts(stmts, tail);
        self.scopes.pop();
        lowered
    }

    fn stmt(&mut self, stmt: &Stmt, tail: Tail) -> Lowered<()> {
        match &stmt.kind {
            StmtKind::Expr(expr) => self.tail_expr(expr, tail)?,
            StmtKind::Assign { .. } if fennec_check::only_checked(stmt) => {}
            StmtKind::Assign { target, op, value, ty: _, declare_mut } => {
                self.assign(target, (*op, *declare_mut), value, stmt.span)?;
            }
            StmtKind::If { branches, otherwise } => self.if_stmt(branches, otherwise.as_deref(), tail)?,
            StmtKind::While { cond, body } => self.while_stmt(cond, body)?,
            StmtKind::Return(Some(value)) => self.return_value(value)?,
            StmtKind::Return(None) => self.return_nothing(stmt.span)?,
            // The checker writes each `lend` in where its source is used.
            StmtKind::Lend { .. } => return Err("a `lend` outside a `with` source".into()),
            StmtKind::Break | StmtKind::Continue => {
                let target = self.loops.last().ok_or("`break` outside a loop")?;
                let depth = target.depth;
                let target = if matches!(stmt.kind, StmtKind::Break) { target.exit } else { target.next };
                self.undo_since(depth, stmt.span)?;
                self.finish(Terminator::Jump(target));
            }
            StmtKind::Pass => {}
            StmtKind::For { names, is_mut: false, iter, body }
                if fennec_check::fields_of(iter).is_some() && self.lookup("fields").is_none() =>
            {
                self.each_field(names, iter, body)?;
            }
            StmtKind::For { names, is_mut, iter, body } => {
                let lifted = self
                    .parallel_for((names, *is_mut), iter, body, stmt.span)
                    .or_else(|| self.parallel_serve(names, iter, body, stmt.span));
                if let Some(outlined) = lifted {
                    outlined?;
                } else {
                    let rounds = usize::from(parallel::parallel_items(iter).is_some());
                    self.plain_rounds += rounds;
                    let lowered = self.for_stmt((names, *is_mut), iter, body, stmt.span);
                    self.plain_rounds -= rounds;
                    lowered?;
                }
            }
            StmtKind::OnFailure { name, cleanup, body } => {
                self.on_failure.push(failure::OnFailure {
                    name: name.clone(),
                    cleanup: cleanup.clone(),
                    scopes: self.scopes.clone(),
                    body: self.body,
                    subst: self.subst.clone(),
                    leaving: self.leaving.len(),
                });
                let lowered = self.block(body, tail);
                self.on_failure.pop();
                lowered?;
            }
            StmtKind::Fail(error) => self.fail(error, stmt.span)?,
            StmtKind::Yield(value) => self.yield_value(value, stmt.span)?,
            // What a `with` written in holds its block's value in says so for the check alone. For a
            // type parameter that stands for an optional, the value it holds can be `None`.
            StmtKind::Assert(cond) if fennec_check::held_by_a_with(cond) => {}
            StmtKind::Assert(cond) => self.assert(cond)?,
            StmtKind::With { value, names, body, .. } => {
                self.with_block(value, names, body, tail, stmt.span)?;
            }
            StmtKind::Def(def) => self.nested(def, stmt.span)?,
        }
        Ok(())
    }

    /// An expression statement, with what becomes of its value. Each case of a `match`
    /// passes its own value on the same way.
    fn tail_expr(&mut self, expr: &Expr, tail: Tail) -> Lowered<()> {
        if collections::is_fill_marker(expr) {
            return self.fill_marker(expr.span);
        }
        if let ExprKind::Match { subject, arms } = &expr.kind {
            return self.match_expr(subject, arms, tail);
        }
        match tail {
            Tail::Drop => self.effect(expr)?,
            Tail::Return => self.return_value(expr)?,
            Tail::Into(dest) => {
                let value = self.expr(expr)?;
                let ty = self.local_type(dest);
                let value = self.coerce(value, &ty, expr.span)?;
                self.emit(InstKind::Copy { dest, value }, expr.span);
            }
        }
        Ok(())
    }

    fn assign(
        &mut self,
        target: &Expr,
        (op, declares): (Option<BinOp>, bool),
        value: &Expr,
        span: Span,
    ) -> Lowered<()> {
        if let ExprKind::Tuple(targets) = &target.kind {
            // What a `yield` copied into a loop gives, whose names are new.
            return if declares && target.span == value.span {
                self.bind_yielded(targets, value, span)
            } else {
                self.assign_unpacking(targets, value, span)
            };
        }
        if op.is_none() && !declares && self.replaces_its_source(target, value, span)? {
            return Ok(());
        }
        // `text = text + piece` and `text = f"{text}..."` make the same text `text += ...` does,
        // so they're that: the text grows where it is, rather than being copied into a new one. So
        // do `items = items + more` for a list and `data = data + more` for bytes.
        if op.is_none()
            && !declares
            && let ExprKind::Name(name) = &target.kind
            && self.lookup(name).is_some_and(|held| grows_by_adding(&self.local_type(held)))
            && let Some(pieces) = grown_by(name, value)
        {
            for piece in &pieces {
                self.assign(target, (Some(BinOp::Add), false), piece, span)?;
            }
            return Ok(());
        }
        let ExprKind::Name(name) = &target.kind else {
            return self.assign_place(target, op, value, span);
        };
        // `text += a + b + c` adds each piece in turn, as `text += a`, `text += b`, `text += c`,
        // with no texts made to join first, and a list or bytes the same. A piece that reads the
        // text isn't split off, since it would see it grown already, and nor is one that can fail
        // with `?`, since the pieces before it would be added already.
        if op == Some(BinOp::Add)
            && let Some(pieces) = self.pieces_added(target, value)
            && !pieces.iter().any(|piece| mentions(piece, name))
            && !pieces.iter().skip(1).any(leaves_early)
        {
            for piece in &pieces {
                self.assign(target, (Some(BinOp::Add), false), piece, span)?;
            }
            return Ok(());
        }
        // `_ = save(path) except why:` keeps nothing: what it gives is let go of right away, not at
        // the block's end, so a list that `_ = groups.setdefault(key, [])` gives has one owner again.
        let discarded =
            name.strip_prefix('_').is_some_and(|rest| rest.starts_with(fennec_syntax::visit::HIDDEN));
        if discarded && op.is_none() {
            return self.discard(value, span);
        }
        // A name made while fusing a stage is new, and holds what it's first given.
        let binds_item = declares && target.span == value.span && op.is_none();
        if binds_item || (name.starts_with('\0') && self.lookup(name).is_none()) {
            // One a yield function declares holds what the checker has it hold, as `mut last: str? =
            // None` does, not what it's first given.
            let held = if binds_item { None } else { self.copied_name_at(target.span) };
            let ty = match self.bound.get(name).cloned().or(held) {
                Some(ty) => ty,
                None => self.yielded_as(name, self.fused_type(value)?),
            };
            let value = self.expr(value)?;
            let value = self.coerce(value, &ty, span)?;
            let dest = self.declare(name, ty);
            self.emit(InstKind::Copy { dest, value }, span);
            return Ok(());
        }
        // What's added to is read first, left to right, if the value can change it by `ref`.
        let before = match (op, self.lookup(name)) {
            (Some(_), Some(held)) if places::calls_in(value).1 => {
                let copy = self.temporary(self.local_type(held));
                self.emit(InstKind::Copy { dest: copy, value: Operand::Local(held) }, span);
                Some(Operand::Local(copy))
            }
            _ => None,
        };
        let value = self.expr(value)?;
        let dest = self.named_target(target, name)?;
        if let Some(op) = op {
            let left = before.unwrap_or(Operand::Local(dest));
            return self.assign_operated(target, (dest, op), (left, value), span);
        }
        let ty = self.local_type(dest);
        let value = self.coerce(value, &ty, span)?;
        self.emit(InstKind::Copy { dest, value }, span);
        Ok(())
    }

    /// The pieces of `a + b + c` when it's added to a text, a list or bytes, each of the same type
    /// as `target`: adding them in turn gives what adding their sum would.
    fn pieces_added(&self, target: &Expr, value: &Expr) -> Option<Vec<Expr>> {
        let grown = self.type_at(target.span).filter(grows_by_adding)?;
        let pieces = added_pieces(value);
        (pieces.len() > 1 && pieces.iter().all(|piece| self.type_at(piece.span).as_ref() == Some(&grown)))
            .then_some(pieces)
    }

    /// `name op= value`, `left` being what `name` held, read first when `value` can change it.
    fn assign_operated(
        &mut self,
        target: &Expr,
        (dest, op): (LocalId, BinOp),
        (left, value): (Operand, Operand),
        span: Span,
    ) -> Lowered<()> {
        let ty = self.local_type(dest);
        // A name a check has shown holds something, as `name += "!"` after `if name is not
        // None:`, is added to as what it holds, and the sum goes back as the name's type has
        // it (#2833).
        let left = self.narrowed(left, target)?;
        let read = type_in(&self.locals, &left).ok_or("a value has no type")?;
        if read != ty {
            let sum = self.operate(op, (left, value), &read, span)?;
            let value = self.coerce(sum, &ty, span)?;
            self.emit(InstKind::Copy { dest, value }, span);
            return Ok(());
        }
        if self.check_operands(op, &left, &value).is_ok() {
            let kind = InstKind::Binary { dest, op, lhs: left, rhs: value };
            self.emit(kind, span);
        } else {
            let value = self.operate(op, (left, value), &ty, span)?;
            self.emit(InstKind::Copy { dest, value }, span);
        }
        Ok(())
    }

    /// The local a name being assigned to holds its value in, declared if it's new.
    fn named_target(&mut self, target: &Expr, name: &str) -> Lowered<LocalId> {
        if let Some(dest) = self.lookup(name) {
            return Ok(dest);
        }
        // A name given another apart from a `with` source's (`own_apart`) has its type by the
        // name it was checked with.
        let checked = fennec_syntax::sight::checked_as(name);
        let ty = self.body.name(target.span, checked).ok_or_else(|| format!("`{name}` has no type"))?;
        let ty = self.concrete(ty);
        let held = self.held(&ty).ok_or_else(|| format!("`{name}` is {ty}"))?;
        Ok(self.declare(name, held))
    }

    fn if_stmt(
        &mut self,
        branches: &[(Expr, Vec<Stmt>)],
        otherwise: Option<&[Stmt]>,
        tail: Tail,
    ) -> Lowered<()> {
        let join = self.new_block();
        for (cond, body) in branches {
            match self.side_taken(cond) {
                Some(false) => continue,
                Some(true) => {
                    self.block(body, tail)?;
                    self.finish(Terminator::Jump(join));
                    self.current = join;
                    return Ok(());
                }
                None => {}
            }
            let cond = self.expr(cond)?;
            let then = self.new_block();
            let next = self.new_block();
            self.finish(Terminator::Branch { cond, then, otherwise: next });
            self.current = then;
            self.block(body, tail)?;
            self.finish(Terminator::Jump(join));
            self.current = next;
        }
        self.block(otherwise.unwrap_or_default(), tail)?;
        self.finish(Terminator::Jump(join));
        self.current = join;
        Ok(())
    }

    fn while_stmt(&mut self, cond: &Expr, body: &[Stmt]) -> Lowered<()> {
        let head = self.new_block();
        let then = self.new_block();
        let exit = self.new_block();
        self.finish(Terminator::Jump(head));
        self.current = head;
        // `while True:` leaves only by `break`.
        if matches!(cond.kind, ExprKind::Bool(true)) {
            self.finish(Terminator::Jump(then));
        } else {
            let cond = self.expr(cond)?;
            self.finish(Terminator::Branch { cond, then, otherwise: exit });
        }
        self.current = then;
        self.loops.push(Loop { next: head, exit, depth: self.leaving.len() });
        let lowered = self.block(body, Tail::Drop);
        self.loops.pop();
        lowered?;
        self.finish(Terminator::Jump(head));
        self.current = exit;
        Ok(())
    }

    /// `_ = value`: works the value out and lets go of it, unless it's in a name of the program's.
    fn discard(&mut self, value: &Expr, span: Span) -> Lowered<()> {
        if self.type_at(value.span) == Some(Type::Unit) {
            return self.tail_expr(value, Tail::Drop);
        }
        let made_from = self.locals.len();
        if let Operand::Local(given) = self.expr(value)?
            && given.0 >= made_from
        {
            let name = "value.let_go".to_owned();
            let args = vec![Operand::Local(given)];
            self.emit(InstKind::Builtin { dest: None, name, args, changes: false }, span);
        }
        Ok(())
    }

    /// An expression whose value nothing keeps.
    fn effect(&mut self, expr: &Expr) -> Lowered<()> {
        if let ExprKind::Call { callee, args } = &expr.kind
            && self.constructs(callee, expr.span).is_none()
            && self.built_case(expr).is_none()
        {
            return self.call(callee, args, None, expr.span).map(|_| ());
        }
        if let ExprKind::Try { value, context } = &expr.kind {
            return self.try_value(value, context.as_deref(), expr.span).map(|_| ());
        }
        // `conn.write(line) except IoError(): continue`: what fails gives nothing back otherwise.
        if let ExprKind::Else { value, default, .. } = &expr.kind
            && self.type_at(expr.span) == Some(Type::Unit)
        {
            return self.else_effect(value, default, expr.span);
        }
        // `log.append(line) if keep else out.print(line)`: each side is only run.
        if let ExprKind::Cond { then, cond, otherwise } = &expr.kind
            && self.type_at(expr.span) == Some(Type::Unit)
        {
            return self.either_side(cond, [then, otherwise], |body, side| body.tail_expr(side, Tail::Drop));
        }
        self.expr(expr).map(|_| ())
    }

    /// Runs one of two expressions by what `cond` is, and goes on after either.
    fn either_side(
        &mut self,
        cond: &Expr,
        sides: [&Expr; 2],
        run: impl Fn(&mut Self, &Expr) -> Lowered<()>,
    ) -> Lowered<()> {
        let cond = self.expr(cond)?;
        let (yes, no, join) = (self.new_block(), self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond, then: yes, otherwise: no });
        for (block, side) in [yes, no].into_iter().zip(sides) {
            self.current = block;
            run(self, side)?;
            self.finish(Terminator::Jump(join));
        }
        self.current = join;
        Ok(())
    }

    /// A duration literal: `30s` is `Duration(nanos=30_000_000_000)`.
    fn duration(&mut self, nanos: i64, expr: &Expr) -> Lowered<Operand> {
        let dest = self.temporary(self.ty(expr)?);
        let fields = vec![Operand::Int(nanos)];
        self.emit(InstKind::Make { dest, type_name: "Duration".to_owned(), fields }, expr.span);
        Ok(Operand::Local(dest))
    }

    /// A call that makes its value itself rather than calling a function: `copy(x, field=...)`, a
    /// consumer like `sum(...)`, or `Ok(...)` or `Err(...)` written out.
    fn made_by_name(&mut self, expr: &Expr, callee: &Expr, args: &[Arg]) -> Lowered<Option<Operand>> {
        // `list[int]()`, `dict[str, int]()` or `set[str]()`: an empty one, its type the call's.
        if let Some(empty) = typed_empty(expr) {
            return self.expr(&empty).map(Some);
        }
        // `array[int, 8]()` still as written, where the checker hasn't written its zero in.
        if let Some(filled) = self.filled_array(expr, callee, args) {
            return self.expr(&filled).map(Some);
        }
        // `copy(value, field=new)` copies with fields changed. `replace` was its old name.
        if let ExprKind::Name(name) = &callee.kind
            && (name == "replace" || name == "copy" && args.len() > 1)
            && self.lookup(name).is_none()
            && !self.own_function(name)
        {
            return self.replace(args, expr.span).map(Some);
        }
        if let Some(value) = self.consumer(expr, callee, args)? {
            return Ok(Some(value));
        }
        self.written_result(expr, callee, args)
    }

    /// Whether `name`, written bare at `span`, is one of the program's own functions this code
    /// reaches. A program's function of the same name as a builtin is its own: std's code and a
    /// dependency's still mean the builtin.
    pub(super) fn own_function(&self, name: &str) -> bool {
        let compilers = self.context.library.contains(name) || self.context.compilers.contains(name);
        self.context.functions.contains(name)
            && fennec_check::reaches(&self.name, self.in_library(), name, compilers)
    }

    /// Whether the function being lowered is the standard library's code: one of std's functions
    /// or methods, a constant's value, or what's lifted out of one, as an arrow or a nested `def`.
    /// What the checker wrote into a program's function is the program's, though its text was
    /// parsed as std's is.
    pub(super) fn in_library(&self) -> bool {
        let base = self.context.base_key(&self.name);
        fennec_check::std_code(&base, &|name| {
            if self.context.library.contains(name) {
                Some(true)
            } else if self.context.functions.contains(name) {
                Some(false)
            } else {
                self.context.constants.get(name).map(constants::Written::prelude)
            }
        })
    }

    /// A name's value: its local as what's known of it here, or else a constant.
    fn read_name(&mut self, name: &str, expr: &Expr) -> Lowered<Operand> {
        let Some(local) = self.lookup(name) else { return self.read_constant(name, expr) };
        self.narrowed(Operand::Local(local), expr)
    }

    /// Lowers an expression. One that always leaves partway, like a `sum` of a generator copied
    /// in that always fails, ends its block: what's lowered after it goes in a block nothing
    /// reaches, which goes, so none of it runs before the leaving does.
    fn expr(&mut self, expr: &Expr) -> Lowered<Operand> {
        let middle = self.middles.iter().rposition(|(middle, _)| middle.span == expr.span && middle == expr);
        if let Some((_, Some(given))) = middle.and_then(|at| self.middles.get(at)) {
            return Ok(given.clone());
        }
        let lowered = match builtin_as_method(expr) {
            Some(method) => self.expr_as_written(&method),
            None => self.expr_as_written(expr),
        };
        if !self.is_open() {
            self.current = self.new_block();
        }
        if let (Some((_, given)), Ok(value)) = (middle.and_then(|at| self.middles.get_mut(at)), &lowered) {
            *given = Some(value.clone());
        }
        lowered
    }

    /// Lowers an expression whose `len(x)` or `abs(x)`, if it is one, is already the method it calls.
    fn expr_as_written(&mut self, expr: &Expr) -> Lowered<Operand> {
        let span = expr.span;
        if let Some((owner, case, args)) = self.built_case(expr) {
            return self.make_case(&owner, case, args, span);
        }
        match &expr.kind {
            ExprKind::Int(value) => Ok(Operand::Int(*value)),
            ExprKind::Float(value) => Ok(Operand::Float(*value)),
            ExprKind::Duration(nanos) => self.duration(*nanos, expr),
            ExprKind::Bytes(data) => Ok(Operand::Bytes(data.clone())),
            ExprKind::Folder(files) => Ok(self.folder(files, expr.span)),
            ExprKind::Bool(value) => Ok(Operand::Bool(*value)),
            ExprKind::Str(value) => Ok(Operand::Str(value.clone())),
            ExprKind::None => Ok(Operand::None),
            ExprKind::Name(name) => self.read_name(name, expr),
            ExprKind::Binary { op: op @ (BinOp::Is | BinOp::IsNot), lhs, rhs } => {
                self.is_none(*op, lhs, rhs, span)
            }
            ExprKind::Else { value, default, .. } => self.else_value(expr, value, default),
            ExprKind::Try { value, context } => self
                .try_value(value, context.as_deref(), span)?
                .ok_or_else(|| "it uses the nothing `?` gives back".to_owned()),
            ExprKind::Unary { op, expr: inner } => self.unary(*op, inner, expr),
            ExprKind::Binary { op: op @ (BinOp::And | BinOp::Or), lhs, rhs } => {
                self.short_circuit(expr, *op, lhs, rhs)
            }
            ExprKind::Binary { op: op @ (BinOp::In | BinOp::NotIn), lhs, rhs } => {
                self.contains(*op, lhs, rhs, span)
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let ty = self.ty(expr)?;
                let lhs = self.expr(lhs)?;
                let sides = self.both(lhs, |lowering| lowering.expr(rhs), span)?;
                let sides = self.sized_sides(sides, &ty, span);
                self.operate(*op, sides, &ty, span)
            }
            ExprKind::Cond { then, cond, otherwise } => self.conditional(expr, (then, cond, otherwise)),
            ExprKind::Attr { object, name, optional: false } => self.get_field(expr, object, name),
            ExprKind::Attr { object, name, optional: true } => self.optional_field(expr, object, name),
            ExprKind::Match { subject, arms } => {
                let dest = self.temporary(self.ty(expr)?);
                self.match_expr(subject, arms, Tail::Into(dest))?;
                Ok(Operand::Local(dest))
            }
            ExprKind::Call { callee, args } => {
                if let Some(type_name) = self.constructs(callee, span) {
                    return self.make(&type_name, args, span);
                }
                if let Some(copied) = self.copy_call(expr, callee, args)? {
                    return Ok(copied);
                }
                if let Some(made) = self.made_by_name(expr, callee, args)? {
                    return Ok(made);
                }
                let collected = self.collected_args(callee, args);
                let args = collected.as_deref().unwrap_or(args);
                let dest = self.call(callee, args, Some(self.ty(expr)?), span)?;
                dest.map(Operand::Local).ok_or_else(|| "a call kept nothing".to_owned())
            }
            ExprKind::List(items) => self.list(expr, items),
            ExprKind::Set(items) => self.set(expr, items),
            ExprKind::Dict(pairs) => self.dict(expr, pairs),
            ExprKind::Tuple(items) => self.tuple(expr, items),
            ExprKind::Comprehension { kind, elem, value, names, iter, cond } => {
                if let (fennec_syntax::CompKind::List, None) = (kind, value)
                    && let Some(outlined) =
                        self.parallel_value(expr, (elem, names, iter, cond.as_deref()), parallel::Gives::List)
                {
                    return outlined;
                }
                let parts = collections::Parts { elem, value: value.as_deref(), cond: cond.as_deref() };
                self.comprehension(expr, *kind, &parts, (names, iter))
            }
            ExprKind::Lambda { params, body } => self.arrow(expr, params, body, false),
            ExprKind::Index { object, index } => self.get_index(expr, object, index),
            ExprKind::Slice { object, start, end } => {
                self.slice(expr, object, (start.as_deref(), end.as_deref()))
            }
            ExprKind::FStr(parts) => self.format(parts, span),
            other => Err(format!("it uses {}", describe(other))),
        }
    }

    /// `copy(value)`: values are copies here, so it's the value in a local of its own.
    fn copy_call(&mut self, expr: &Expr, callee: &Expr, args: &[Arg]) -> Lowered<Option<Operand>> {
        let (ExprKind::Name(name), [arg]) = (&callee.kind, args) else { return Ok(None) };
        if name != "copy" || self.lookup(name).is_some() || self.own_function(name) {
            return Ok(None);
        }
        let value = self.expr(&arg.value)?;
        let dest = self.temporary(self.ty(expr)?);
        if let Some(local) = self.locals.get_mut(dest.0) {
            local.copied = true;
        }
        self.emit(InstKind::Copy { dest, value }, expr.span);
        Ok(Some(Operand::Local(dest)))
    }

    fn unary(&mut self, op: UnaryOp, inner: &Expr, expr: &Expr) -> Lowered<Operand> {
        let ty = self.ty(expr)?;
        let value = self.expr(inner)?;
        let dest = self.temporary(ty);
        self.emit(InstKind::Unary { dest, op, value }, expr.span);
        Ok(Operand::Local(dest))
    }

    /// `and` and `or`: the right side only runs when the left doesn't settle it.
    fn short_circuit(&mut self, expr: &Expr, op: BinOp, lhs: &Expr, rhs: &Expr) -> Lowered<Operand> {
        let chained = self.middles.len();
        self.middles.extend(expr.chained_middle().map(|middle| (middle.clone(), None)));
        let value = self.one_then_other(op, lhs, rhs, expr.span);
        self.middles.truncate(chained);
        value
    }

    /// Lowers `lhs`, then `rhs` where `lhs` doesn't decide what `op` gives.
    fn one_then_other(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, span: Span) -> Lowered<Operand> {
        let dest = self.temporary(Type::Bool);
        let value = self.expr(lhs)?;
        self.emit(InstKind::Copy { dest, value }, span);
        let right = self.new_block();
        let join = self.new_block();
        let cond = Operand::Local(dest);
        self.finish(if op == BinOp::And {
            Terminator::Branch { cond, then: right, otherwise: join }
        } else {
            Terminator::Branch { cond, then: join, otherwise: right }
        });
        self.current = right;
        let value = self.expr(rhs)?;
        self.emit(InstKind::Copy { dest, value }, span);
        self.finish(Terminator::Jump(join));
        self.current = join;
        Ok(Operand::Local(dest))
    }

    /// `then if cond else otherwise`.
    fn conditional(
        &mut self,
        expr: &Expr,
        (then, cond, otherwise): (&Expr, &Expr, &Expr),
    ) -> Lowered<Operand> {
        let dest = self.temporary(self.ty(expr)?);
        self.either_side(cond, [then, otherwise], |body, side| {
            let value = body.expr(side)?;
            let ty = body.local_type(dest);
            let value = body.coerce(value, &ty, side.span)?;
            body.emit(InstKind::Copy { dest, value }, side.span);
            Ok(())
        })?;
        Ok(Operand::Local(dest))
    }
}

/// Whether a dev compiler was asked to take this function as one it can't build, by its key, so a
/// test can see what's said of one: no program known passes the check and can't be built.
fn left_unbuilt(key: &str) -> bool {
    cfg!(debug_assertions) && std::env::var("FENNEC_UNBUILT").is_ok_and(|named| named == key)
}

/// What an expression that isn't lowered yet is, for saying why.
fn describe(kind: &ExprKind) -> &'static str {
    match kind {
        ExprKind::FStr(_) => "an f-string",
        ExprKind::None => "`None`",
        ExprKind::Variant(_) => "an enum case",
        ExprKind::Else { .. } => "`else`",
        ExprKind::Try { .. } => "`?`",
        ExprKind::Attr { .. } => "a field or method",
        _ => "something that isn't lowered yet",
    }
}

/// A function's body as it's lowered. Where it names a `with` source's own function, constant or
/// module that something in sight there names too, those are given other names first
/// (`sight::outer_apart`): its captures, its own name where a nested function names itself, and its
/// parameters among them. The names given others come back with it.
fn own_apart<'d>(
    def: &'d FnDef,
    body: &Body,
    (captures, itself): (&[(String, Type)], Option<&str>),
    params: &[fennec_check::ParamType],
) -> Lowered<(std::borrow::Cow<'d, [Stmt]>, Vec<String>)> {
    if !body.names_outer() {
        return Ok((std::borrow::Cow::Borrowed(def.body.as_slice()), Vec::new()));
    }
    let names: Vec<String> = captures
        .iter()
        .map(|(name, _)| name.clone())
        .chain(itself.map(str::to_owned))
        .chain(params.iter().map(|param| param.name.clone()))
        .collect();
    let mut stmts = def.body.clone();
    let apart = fennec_syntax::sight::outer_apart(&mut stmts, &names).map_err(|meant| {
        format!("it writes in a `with` source's `{meant}` where another `{meant}` is in sight")
    })?;
    Ok((std::borrow::Cow::Owned(stmts), apart))
}

/// What a capture, parameter or nested function's own name is declared as: the name `own_apart`
/// gave it, if any.
fn declared_as(name: &str, apart: &[String]) -> String {
    if apart.iter().any(|named| named == name) { fennec_syntax::sight::own(name) } else { name.to_owned() }
}

/// The blocks control can reach, in order, with their targets renumbered. A join that every
/// branch left early never gets used, so it goes.
fn reachable(blocks: Vec<Open>) -> Vec<Block> {
    let ends = |block: &Open| block.end.as_ref().map_or_else(Vec::new, Terminator::targets);
    let mut seen = vec![false; blocks.len()];
    let mut waiting = vec![BlockId(0)];
    while let Some(block) = waiting.pop() {
        if let Some(slot) = seen.get_mut(block.0)
            && !*slot
        {
            *slot = true;
            waiting.extend(blocks.get(block.0).map(ends).unwrap_or_default());
        }
    }
    let mut renumbered = HashMap::new();
    for (at, _) in seen.iter().enumerate().filter(|(_, seen)| **seen) {
        renumbered.insert(at, BlockId(renumbered.len()));
    }
    let moved = |block: BlockId| renumbered.get(&block.0).copied().unwrap_or(block);
    blocks
        .into_iter()
        .zip(seen)
        .filter(|(_, seen)| *seen)
        .map(|(block, _)| Block {
            insts: block.insts,
            end: match block.end {
                Some(Terminator::Jump(target)) => Terminator::Jump(moved(target)),
                Some(Terminator::Branch { cond, then, otherwise }) => {
                    Terminator::Branch { cond, then: moved(then), otherwise: moved(otherwise) }
                }
                Some(other) => other,
                None => Terminator::Unreachable,
            },
        })
        .collect()
}

/// The `shared` types a module declares that take a lock. One the standard library ships, like a
/// connection, is a resource: lowered like a struct around what it holds, with no lock, and a
/// `with` on it runs its `del` when the block ends. std's `HeldListener` is the one that isn't
/// (`structs::laid_out_shared`).
fn shared_types(module: &Module) -> Vec<String> {
    module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Struct(def) if structs::laid_out_shared(def) => Some(def.name.clone()),
            _ => None,
        })
        .collect()
}

/// `list[int]()`, `dict[str, int]()` or `set[str]()` as the empty one it makes, with the call's
/// span, whose type the checker gave: the checker leaves the call as written, so a check of
/// the program again still knows what it holds.
fn typed_empty(expr: &Expr) -> Option<Expr> {
    let ExprKind::Call { callee, args } = &expr.kind else { return None };
    let ExprKind::Index { object, .. } = &callee.kind else { return None };
    let ExprKind::Name(name) = &object.kind else { return None };
    if !args.is_empty() || !matches!(name.as_str(), "list" | "dict" | "set") {
        return None;
    }
    let mut empty = expr.clone();
    fennec_syntax::visit::empty_collection(&mut empty);
    Some(empty)
}

/// `len(x)` and `abs(x)` call `x`'s own method, which the checker writes in when it resolves a
/// module: one lowered as it was checked reads them so too. The call as that method, if it's one.
fn builtin_as_method(expr: &Expr) -> Option<Expr> {
    let ExprKind::Call { callee, args } = &expr.kind else { return None };
    let ExprKind::Name(name) = &callee.kind else { return None };
    let [arg] = args.as_slice() else { return None };
    if !matches!(name.as_str(), "len" | "abs") || arg.name.is_some() || arg.is_mut {
        return None;
    }
    let mut method = expr.clone();
    fennec_syntax::visit::method_of_call(&mut method);
    Some(method)
}

#[cfg(test)]
pub(super) mod tests {
    use std::cell::RefCell;

    use fennec_check::{Signature, Type};

    thread_local! {
        /// A function to lower as if the checker had said it can't fail, what only a bug in the
        /// checker could hand lowering: no program can, so only these tests can (#2149).
        pub(in crate::lower) static CANT_FAIL: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    /// `signature`, giving back what it gives back without its failure when it's `CANT_FAIL`'s.
    pub(super) fn as_if_checked(key: &str, mut signature: Signature) -> Signature {
        let named = CANT_FAIL.with(|named| named.borrow().as_deref() == Some(key));
        if named && let Type::Result(value, _) = &signature.returns {
            signature.returns = (**value).clone();
        }
        signature
    }
}
