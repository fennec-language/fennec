//! What the compiler can prove of each block a program makes: whether it stays in the function that
//! makes it, whether it has one owner the whole time, and whether nothing on the heap is under it,
//! so it could be freed by its type without walking it. It's a measurement, for `fennec dev trace
//! --blocks`, of how much of the runtime's work on a block (its place in the block table, its owner
//! records, the walk that lets go of it) the compiler could leave out. Nothing is built from it.
//!
//! It's worked out on the typed IR, a function at a time, following the block through the locals
//! that hold it and the values it's put into. A call passes it on according to what the callee does
//! with that parameter, which is worked out over the whole program the same way. What a builtin
//! does with its arguments is guessed from its name: one that sends, launches, locks or shares
//! keeps them, one that changes its first argument puts the rest into it, and the rest only read.

use std::collections::{HashMap, HashSet};

use fennec_check::Type;
use fennec_syntax::Span;

use super::insts::{dest, local, reads, terminator_reads};
use crate::{Function, InstKind, LocalId, Operand, Program, Terminator};

/// Where a block goes once it's made: the first of these that holds, so each one after the first
/// three is a reason the block leaves the function that made it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Fate {
    /// It stays in its function with one owner the whole time, so it's freed where that owner is
    /// read for the last time.
    OneOwner,
    /// It stays in its function, held in another value made there.
    InALocalValue,
    /// It stays in its function, but two of its locals hold it at once.
    SharedByLocals,
    /// It's given back to the caller.
    Returned,
    /// It's passed to a function that keeps it, or one that isn't lowered.
    PassedOn,
    /// It's put into a value the caller handed in.
    IntoTheCallers,
    /// A closure or a generator captures it, or it's passed to a closure.
    Captured,
    /// It's shared between tasks, sent on a channel, or locked.
    CrossesTasks,
    /// It came from the caller, and is grown here.
    FromTheCaller,
    /// The runtime made it for what it was asked to do and gave none of it back.
    InTheRuntime,
}

impl Fate {
    /// Every fate, in order.
    pub const ALL: [Fate; 10] = [
        Fate::OneOwner,
        Fate::InALocalValue,
        Fate::SharedByLocals,
        Fate::Returned,
        Fate::PassedOn,
        Fate::IntoTheCallers,
        Fate::Captured,
        Fate::CrossesTasks,
        Fate::FromTheCaller,
        Fate::InTheRuntime,
    ];

    /// Whether the block never leaves the function that made it.
    pub fn stays(self) -> bool {
        self <= Fate::SharedByLocals
    }

    /// The fate, in a few words.
    pub fn words(self) -> &'static str {
        match self {
            Fate::OneOwner => "stays, one owner",
            Fate::InALocalValue => "stays, in a value made there",
            Fate::SharedByLocals => "stays, held twice",
            Fate::Returned => "returned",
            Fate::PassedOn => "passed to a call that keeps it",
            Fate::IntoTheCallers => "put into the caller's value",
            Fate::Captured => "captured by a closure",
            Fate::CrossesTasks => "crosses tasks or is locked",
            Fate::FromTheCaller => "the caller's, grown here",
            Fate::InTheRuntime => "made inside the runtime",
        }
    }
}

/// A place in a program that makes or grows a block, and what's known of the block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockSite {
    /// The function it's in.
    pub function: String,
    pub span: Span,
    /// What makes it, in a few words.
    pub what: String,
    pub fate: Fate,
    /// For a block that's returned, the worst fate it has in any caller, if anything calls its
    /// function.
    pub then: Option<Fate>,
    /// Whether nothing on the heap can be under it, so it could be freed by its type.
    pub leaf: bool,
    /// Whether it grows a block that's there already, rather than making one.
    pub grown: bool,
    /// Whether `fennec dev copies` says it may allocate. The others are what else may make a block,
    /// like a boxed value or a slice of a text, which may be made in place instead.
    pub primary: bool,
}

/// What a function does with what's passed in a parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Param {
    /// Only reads it.
    Read,
    /// Gives it back, or a value holding it.
    Returned,
    /// Keeps it, puts it where the caller can't see, or the function isn't known.
    Kept,
}

/// Every place in a lowered program that makes or grows a block, with what's known of the block.
pub fn blocks(program: &Program) -> Vec<BlockSite> {
    let by_name: HashMap<&str, &Function> = program.functions.iter().map(|f| (f.name.as_str(), f)).collect();
    let handles: HashSet<&str> =
        program.structs.iter().filter(|def| def.shared).map(|def| def.name.as_str()).collect();
    let summaries = summaries(&by_name, &handles);
    let world = World { by_name: &by_name, handles: &handles, summaries: &summaries };
    let none = HashSet::new();
    let mut found = Vec::new();
    for function in &program.functions {
        for block in &function.blocks {
            for inst in &block.insts {
                let named = super::allocation(function, &inst.kind, (&none, &handles));
                let primary = named.is_some();
                let Some(what) = named.or_else(|| other_block(function, &inst.kind)) else { continue };
                let made = made(function, &inst.kind);
                let grown = matches!(made, Made::Grown(_));
                let (fate, start) = match made {
                    // A `shared` value's handle is made to be shared between tasks.
                    Made::New(start) if matches!(&inst.kind, InstKind::Make { type_name, .. } if handles.contains(type_name.as_str())) => {
                        (Fate::CrossesTasks, Some(start))
                    }
                    Made::Grown(grown) if grown.0 < function.params => (Fate::FromTheCaller, Some(grown)),
                    Made::Grown(start) | Made::New(start) => (world.fate(function, start), Some(start)),
                    Made::Inside => (Fate::InTheRuntime, None),
                };
                let ty = start.and_then(|start| function.locals.get(start.0)).map(|local| &local.ty);
                let leaf = ty.is_some_and(|ty| leaf(program, ty));
                found.push(BlockSite {
                    function: function.name.clone(),
                    span: inst.span,
                    what,
                    fate,
                    then: None,
                    leaf,
                    grown,
                    primary,
                });
            }
        }
    }
    let returned_to = returned_to(program, &world);
    for site in &mut found {
        if site.fate == Fate::Returned {
            site.then = returned_to.get(site.function.as_str()).copied();
        }
    }
    found
}

/// What else may make a block, in a few words: a value that may be boxed, a slice of a text, what a
/// closure, a generator or a builtin gives back, or a builtin's change to its first argument.
fn other_block(function: &Function, inst: &InstKind) -> Option<String> {
    let heap = |id: &LocalId| function.locals.get(id.0).is_some_and(|local| on_the_heap(&local.ty));
    match inst {
        InstKind::Make { dest, type_name, .. } if heap(dest) => Some(format!("this `{type_name}`")),
        InstKind::MakeCase { dest, type_name, case, .. } if heap(dest) => {
            Some(format!("`{type_name}.{case}`"))
        }
        InstKind::MakeErr { dest, .. } if heap(dest) => Some("this failure".to_owned()),
        InstKind::MakeOk { dest, .. }
        | InstKind::MakeSome { dest, .. }
        | InstKind::MakeMember { dest, .. }
            if heap(dest) =>
        {
            Some("this wrapped value".to_owned())
        }
        InstKind::Slice { dest, .. } if heap(dest) => Some("this slice".to_owned()),
        InstKind::Builtin { name, changes: true, args, .. }
            if matches!(args.first(), Some(Operand::Local(_))) =>
        {
            Some(format!("changing it with `{name}`"))
        }
        InstKind::Builtin { dest: Some(dest), name, .. } if heap(dest) => {
            Some(format!("what `{name}` gives back"))
        }
        InstKind::CallClosure { dest: Some(dest), .. } | InstKind::Resume { dest, .. } if heap(dest) => {
            Some("what a closure or a generator gives back".to_owned())
        }
        _ => None,
    }
}

/// What an allocating instruction makes the block of.
enum Made {
    /// A new block, in this local.
    New(LocalId),
    /// The block in this local, made bigger.
    Grown(LocalId),
    /// Blocks the runtime makes and keeps for itself, or a call's that it doesn't give back.
    Inside,
}

fn made(function: &Function, inst: &InstKind) -> Made {
    // A builtin that changes its first argument may make it bigger.
    if let InstKind::Builtin { changes: true, args, .. } = inst
        && let Some(Operand::Local(grown)) = args.first()
    {
        return Made::Grown(*grown);
    }
    match dest(inst) {
        Some(made) if function.locals.get(made.0).is_some_and(|local| on_the_heap(&local.ty)) => {
            Made::New(made)
        }
        _ => Made::Inside,
    }
}

/// Whether a value of this type is, or may be, a block of its own.
fn on_the_heap(ty: &Type) -> bool {
    !matches!(ty, Type::Unit | Type::None | Type::Bool | Type::Int | Type::Float | Type::Sized(_))
}

/// Whether a block of this type can have nothing on the heap under it.
fn leaf(program: &Program, ty: &Type) -> bool {
    let mut seen = HashSet::new();
    match ty {
        Type::Str | Type::LiteralStr | Type::Bytes => true,
        Type::List(item) | Type::Buffer(item) | Type::Set(item) | Type::Array(item, _) => {
            !holds_heap(program, item, &mut seen)
        }
        Type::Dict(key, value) => {
            !holds_heap(program, key, &mut seen) && !holds_heap(program, value, &mut seen)
        }
        Type::Tuple(items) => !items.iter().any(|item| holds_heap(program, item, &mut seen)),
        Type::Named(_) | Type::Generic(..) => !fields_hold_heap(program, ty, &mut seen),
        _ => false,
    }
}

/// Whether a value of this type, held in another, may keep something on the heap.
fn holds_heap<'a>(program: &'a Program, ty: &'a Type, seen: &mut HashSet<&'a Type>) -> bool {
    match ty {
        Type::Unit
        | Type::None
        | Type::Bool
        | Type::Int
        | Type::Float
        | Type::Sized(_)
        | Type::Function(_) => false,
        Type::Array(item, _) | Type::Optional(item) => holds_heap(program, item, seen),
        Type::Tuple(items) | Type::Union(items) => items.iter().any(|item| holds_heap(program, item, seen)),
        Type::Result(ok, err) => holds_heap(program, ok, seen) || holds_heap(program, err, seen),
        Type::Named(_) | Type::Generic(..) => fields_hold_heap(program, ty, seen),
        _ => true,
    }
}

/// Whether a named type's fields, or any of its cases', may keep something on the heap. A shared
/// one always does, and one not found is taken to.
fn fields_hold_heap<'a>(program: &'a Program, ty: &'a Type, seen: &mut HashSet<&'a Type>) -> bool {
    if !seen.insert(ty) {
        return false;
    }
    let name = match ty {
        Type::Named(name) => name.clone(),
        other => other.to_string(),
    };
    let def = program.structs.iter().chain(&program.errors).find(|def| def.name == name);
    if let Some(def) = def {
        return def.shared || def.fields.iter().any(|(_, field)| holds_heap(program, field, seen));
    }
    let Some(def) = program.enums.iter().find(|def| def.name == name) else { return true };
    def.cases.iter().flat_map(|case| &case.fields).any(|(_, field)| holds_heap(program, field, seen))
}

/// The builtins that keep what they're given beyond the call: they send it, launch with it, lock
/// it or share it.
fn keeps(name: &str) -> bool {
    [
        "send", "launch", "spawn", "parallel", "serve", "channel", "share", "lock", "lend", "keeper", "task",
        "with",
    ]
    .iter()
    .any(|word| name.contains(word))
}

/// The builtins that give back a value that may be the block they're given, or a part of it.
fn shares(name: &str) -> bool {
    [
        "text_part",
        "slice",
        "view",
        "part",
        "copy",
        "get",
        "pop",
        "first",
        "last",
        "next",
        "iter",
        "values",
        "keys",
    ]
    .iter()
    .any(|word| name.contains(word))
}

/// What's needed of the whole program to follow a block through a function.
struct World<'a> {
    by_name: &'a HashMap<&'a str, &'a Function>,
    handles: &'a HashSet<&'a str>,
    summaries: &'a HashMap<String, Vec<Param>>,
}

impl World<'_> {
    /// What a function does with the block that's in `start` once that instruction has run.
    fn fate(&self, function: &Function, start: LocalId) -> Fate {
        let (fate, held, moves) = self.follow(function, start);
        match fate {
            Some(fate) => fate,
            None if held => Fate::InALocalValue,
            None if moves.iter().any(|&(block, at, from)| read_after(function, block, at, from)) => {
                Fate::SharedByLocals
            }
            None => Fate::OneOwner,
        }
    }

    /// Follows the block in `start` through a function: the first way it leaves, if it does,
    /// whether a value made there holds it, and each place one local that is the block is copied to
    /// another, by its block, its place in it and the local copied from.
    fn follow(
        &self,
        function: &Function,
        start: LocalId,
    ) -> (Option<Fate>, bool, Vec<(usize, usize, LocalId)>) {
        // The locals that are the block, and those that hold it somewhere inside them.
        let (mut same, mut holders) = (HashSet::from([start]), HashSet::new());
        let mut worst: Option<Fate> = None;
        let mut leaves = |fate: Fate| worst = Some(worst.map_or(fate, |worst| worst.max(fate)));
        let mut moves = Vec::new();
        loop {
            let before = (same.len(), holders.len());
            moves.clear();
            for (b, block) in function.blocks.iter().enumerate() {
                for (i, inst) in block.insts.iter().enumerate() {
                    let is = |operand: &Operand| local(operand).is_some_and(|id| same.contains(&id));
                    let has = |operand: &Operand| local(operand).is_some_and(|id| holders.contains(&id));
                    let either = |operand: &Operand| is(operand) || has(operand);
                    let heap =
                        |id: &LocalId| function.locals.get(id.0).is_some_and(|local| on_the_heap(&local.ty));
                    let mut to_same = Vec::new();
                    let mut to_holders = Vec::new();
                    match &inst.kind {
                        InstKind::Copy { dest, value } => {
                            if let Some(from) = local(value).filter(|_| is(value)) {
                                to_same.push(*dest);
                                moves.push((b, i, from));
                            }
                            if has(value) {
                                to_holders.push(*dest);
                            }
                        }
                        InstKind::GetField { dest, object: value, .. }
                        | InstKind::GetCaseField { dest, value, .. }
                        | InstKind::GetTupleItem { dest, value, .. }
                        | InstKind::GetIndex { dest, object: value, .. }
                        | InstKind::GetSome { dest, value }
                        | InstKind::GetMember { dest, value, .. }
                        | InstKind::GetOk { dest, value }
                        | InstKind::GetErr { dest, value }
                        | InstKind::AsError { dest, value }
                        | InstKind::Slice { dest, object: value, .. } => {
                            // What's read out of a value holding the block may be the block, or
                            // another value holding it.
                            if has(value) && heap(dest) {
                                to_same.push(*dest);
                                to_holders.push(*dest);
                            }
                        }
                        InstKind::Make { dest, type_name, fields } => {
                            if fields.iter().any(either) {
                                if self.handles.contains(type_name.as_str()) {
                                    leaves(Fate::CrossesTasks);
                                }
                                to_holders.push(*dest);
                            }
                        }
                        InstKind::MakeCase { dest, fields: items, .. }
                        | InstKind::MakeList { dest, items }
                        | InstKind::ConstantList { dest, items }
                        | InstKind::MakeSet { dest, items }
                        | InstKind::MakeTuple { dest, items } => {
                            if items.iter().any(either) {
                                to_holders.push(*dest);
                            }
                        }
                        InstKind::MakeDict { dest, pairs } => {
                            if pairs.iter().any(|(key, value)| either(key) || either(value)) {
                                to_holders.push(*dest);
                            }
                        }
                        InstKind::MakeSome { dest, value }
                        | InstKind::MakeMember { dest, value, .. }
                        | InstKind::MakeErr { dest, error: value } => {
                            if either(value) {
                                to_holders.push(*dest);
                            }
                        }
                        InstKind::MakeOk { dest, value: Some(value) } => {
                            if either(value) {
                                to_holders.push(*dest);
                            }
                        }
                        InstKind::SetField { object, value, .. }
                        | InstKind::SetIndex { object, value, .. } => {
                            if either(value) {
                                if object.0 < function.params {
                                    leaves(Fate::IntoTheCallers);
                                }
                                to_holders.push(*object);
                            }
                        }
                        InstKind::MakeClosure { captures: items, .. }
                        | InstKind::CallClosure { args: items, .. } => {
                            if items.iter().any(either) {
                                leaves(Fate::Captured);
                            }
                        }
                        InstKind::MakeGenerator { args, .. } => {
                            if args.iter().any(|(_, value)| either(value)) {
                                leaves(Fate::Captured);
                            }
                        }
                        InstKind::SetSlot { value, .. } => {
                            if either(value) {
                                leaves(Fate::Captured);
                            }
                        }
                        InstKind::Lock { handle, .. } => {
                            if either(handle) {
                                leaves(Fate::CrossesTasks);
                            }
                        }
                        InstKind::LockAll { handles } => {
                            if handles.iter().any(|(handle, _)| either(handle)) {
                                leaves(Fate::CrossesTasks);
                            }
                        }
                        InstKind::Builtin { dest, name, args, changes } => {
                            if args.iter().any(either) {
                                if keeps(name) {
                                    leaves(Fate::CrossesTasks);
                                }
                                // A change to the first argument may put the rest into it.
                                if *changes
                                    && args.iter().skip(1).any(either)
                                    && let Some(Operand::Local(object)) = args.first()
                                {
                                    if object.0 < function.params {
                                        leaves(Fate::IntoTheCallers);
                                    }
                                    to_holders.push(*object);
                                }
                                if let Some(dest) = dest.filter(heap) {
                                    if args.iter().any(has) {
                                        to_same.push(dest);
                                        to_holders.push(dest);
                                    } else if shares(name) {
                                        to_holders.push(dest);
                                    }
                                }
                            }
                        }
                        InstKind::Call { dest, function: callee, args } => {
                            let summary = self.summaries.get(callee.as_str());
                            for (at, arg) in args.iter().enumerate().filter(|(_, arg)| either(arg)) {
                                match summary
                                    .and_then(|params| params.get(at))
                                    .copied()
                                    .unwrap_or(Param::Kept)
                                {
                                    Param::Read => {}
                                    Param::Returned => {
                                        if let Some(dest) = dest.filter(heap) {
                                            if is(arg) {
                                                to_same.push(dest);
                                                if let Some(from) = local(arg) {
                                                    moves.push((b, i, from));
                                                }
                                            } else {
                                                to_holders.push(dest);
                                            }
                                        }
                                    }
                                    Param::Kept => leaves(Fate::PassedOn),
                                }
                            }
                        }
                        _ => {}
                    }
                    same.extend(to_same);
                    holders.extend(to_holders);
                }
                if let Terminator::Return(Some(value)) = &block.end
                    && local(value).is_some_and(|id| same.contains(&id) || holders.contains(&id))
                {
                    leaves(Fate::Returned);
                }
            }
            if (same.len(), holders.len()) == before {
                break;
            }
        }
        (worst, !holders.is_empty(), moves)
    }

    /// What a function does with each of its parameters, as far as `follow` can tell.
    fn param(&self, function: &Function, at: usize) -> Param {
        match self.follow(function, LocalId(at)).0 {
            None => Param::Read,
            Some(Fate::Returned) => Param::Returned,
            Some(_) => Param::Kept,
        }
    }
}

/// What each function does with each of its parameters, over the whole program: each starts out
/// read only, and a parameter found kept or returned stays so, until nothing changes.
fn summaries(by_name: &HashMap<&str, &Function>, handles: &HashSet<&str>) -> HashMap<String, Vec<Param>> {
    let mut summaries: HashMap<String, Vec<Param>> = by_name
        .values()
        .map(|function| (function.name.clone(), vec![Param::Read; function.params]))
        .collect();
    // Each round can only move a parameter from read to returned to kept, so it settles.
    for _ in 0..64 {
        let mut changed = false;
        for function in by_name.values() {
            let world = World { by_name, handles, summaries: &summaries };
            let found: Vec<Param> = (0..function.params).map(|at| world.param(function, at)).collect();
            let rank = |param: Param| match param {
                Param::Read => 0,
                Param::Returned => 1,
                Param::Kept => 2,
            };
            let was = &summaries[&function.name];
            let merged: Vec<Param> = was
                .iter()
                .zip(&found)
                .map(|(was, now)| if rank(*now) > rank(*was) { *now } else { *was })
                .collect();
            if &merged != was {
                summaries.insert(function.name.clone(), merged);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    summaries
}

/// For each function, the worst fate what it gives back has in any of its callers.
fn returned_to<'a>(program: &'a Program, world: &World<'_>) -> HashMap<&'a str, Fate> {
    let mut found: HashMap<&str, Fate> = HashMap::new();
    for function in &program.functions {
        for inst in function.blocks.iter().flat_map(|block| &block.insts) {
            let InstKind::Call { dest: Some(dest), function: callee, .. } = &inst.kind else { continue };
            if !world.by_name.contains_key(callee.as_str()) {
                continue;
            }
            if !function.locals.get(dest.0).is_some_and(|local| on_the_heap(&local.ty)) {
                continue;
            }
            let fate = world.fate(function, *dest);
            let worst = found.entry(callee.as_str()).or_insert(fate);
            *worst = (*worst).max(fate);
        }
    }
    found
}

/// Whether `local` may be read after instruction `at` of block `block`, before it's written again.
fn read_after(function: &Function, block: usize, at: usize, local: LocalId) -> bool {
    let mut waiting = vec![(block, at + 1)];
    let mut seen = HashSet::new();
    while let Some((b, from)) = waiting.pop() {
        let Some(current) = function.blocks.get(b) else { continue };
        let mut written = false;
        for inst in current.insts.iter().skip(from) {
            if reads(&inst.kind).contains(&local) {
                return true;
            }
            if dest(&inst.kind) == Some(local) {
                written = true;
                break;
            }
        }
        if written {
            continue;
        }
        if terminator_reads(&current.end).contains(&local) {
            return true;
        }
        let next: Vec<usize> = match &current.end {
            Terminator::Jump(to) => vec![to.0],
            Terminator::Branch { then, otherwise, .. } => vec![then.0, otherwise.0],
            _ => Vec::new(),
        };
        for to in next {
            if seen.insert(to) {
                waiting.push((to, 0));
            }
        }
    }
    false
}
