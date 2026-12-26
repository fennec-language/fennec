//! A value given to a function that changes it, where nothing reads it again: `world = step(world)`,
//! where `step` starts with `mut next = world`. A parameter's value is still the caller's while the
//! call runs, so what `step` changed was copied first, all of it, on every call.
//!
//! Such a call is given a copy of the function that changes the caller's own value where it is, as a
//! `ref` parameter's is. The caller never reads that value again, so nothing sees it changed, and
//! what the function gives back is that same value.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use fennec_check::Type;

use crate::costs::insts::{reads, terminator_reads};
use crate::{
    Block, FormatPart, Function, Inst, InstKind, Local, LocalId, Operand, PlaceStep, Program, Terminator,
};

/// What marks the copy of a function that changes these parameters where they are, by position:
/// `step@taken0`. A function's shown name stops at the `@`.
const TAKEN: &str = "@taken";

/// Where an instruction is: its block, and its place in it.
type At = (usize, usize);

/// How a function comes to change a parameter's value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// `mut next = world`, the last read of `world`: the name it's changed under, and where it's
    /// given the value.
    Named(LocalId, At),
    /// Another function it's given on to changes it, and it's not read after that.
    GivenOn,
}

/// Has a program change where it is what nothing reads there again: what a call is given (see
/// `give_away`), and what's read out of a place that's written over next (see
/// `written_over`).
pub fn change_in_place(program: &mut Program) {
    let locked = locked(program);
    let steps = program.generators.iter().map(|def| def.resume.clone());
    give_away(program, &steps.chain(locked.iter().cloned()).collect());
    crate::written_over::let_go_of(program, &locked);
}

/// The locals a program changes with nothing else holding what they do, though they were read out
/// of a place that did: [`change_in_place`] lets go of what's there first. Each by its function.
pub fn alone_when_changed(program: &Program) -> HashSet<(String, LocalId)> {
    crate::written_over::alone_when_changed(program, &locked(program)).into_iter().collect()
}

/// The functions to leave as they are: what lets go of a generator, and those a `lock` or a crash's
/// cleanup is in.
fn locked(program: &Program) -> HashSet<String> {
    program
        .generators
        .iter()
        .filter_map(|def| def.abandon.clone())
        .chain(program.functions.iter().filter(|function| locks(function)).map(|held| held.name.clone()))
        .collect()
}

/// Gives each call whose argument is read for the last time there, and whose function changes that
/// value, a copy of the function that changes it where it is.
fn give_away(program: &mut Program, left_out: &HashSet<String>) {
    let plain = |function: &&Function| !left_out.contains(&function.name);
    let mut ways: HashMap<String, Vec<(usize, Way)>> = HashMap::new();
    for function in program.functions.iter().filter(plain) {
        let named: Vec<(usize, Way)> =
            (0..function.params).filter_map(|param| Some((param, named(function, param)?))).collect();
        if !named.is_empty() {
            ways.insert(function.name.clone(), named);
        }
    }
    if ways.is_empty() {
        return;
    }
    given_on(program.functions.iter().filter(plain), &mut ways);
    let at: HashMap<String, usize> =
        program.functions.iter().enumerate().map(|(at, function)| (function.name.clone(), at)).collect();
    let mut made: HashSet<String> = HashSet::new();
    // Each function whose calls are to look at, by its place, and the parameters that are its own to
    // change.
    let mut left: VecDeque<(usize, BTreeSet<usize>)> = program
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| plain(function))
        .map(|(at, _)| (at, BTreeSet::new()))
        .collect();
    while let Some((caller, own)) = left.pop_front() {
        let Some(function) = program.functions.get(caller) else { continue };
        let changes = to_give(function, &own, &ways);
        for (place, taken) in changes.into_iter().rev() {
            let Some(function) = program.functions.get_mut(caller) else { continue };
            let Some(called) = give(function, place, &taken) else { continue };
            let copy = taken_name(&called, &taken);
            if made.insert(copy.clone())
                && let Some(original) = at.get(&called).and_then(|at| program.functions.get(*at))
                && let Some(ways) = ways.get(&called)
            {
                let taking = taking(original, copy, &taken, ways);
                left.push_back((program.functions.len(), taken));
                program.functions.push(taking);
            }
        }
    }
}

/// The functions that only copies of them are called for, each of which changes what it's given
/// where it is, once [`change_in_place`] has gone through the program.
pub fn only_taken(program: &Program) -> HashSet<String> {
    let mut only: HashSet<String> = program
        .functions
        .iter()
        .filter_map(|function| function.name.rsplit_once(TAKEN))
        .map(|(name, _)| name.to_owned())
        .collect();
    for (_, inst) in program.functions.iter().flat_map(places) {
        if let InstKind::Call { function, .. } | InstKind::MakeClosure { function, .. } = &inst.kind {
            only.remove(function);
        }
    }
    only
}

fn taken_name(function: &str, taken: &BTreeSet<usize>) -> String {
    let at: Vec<String> = taken.iter().map(usize::to_string).collect();
    format!("{function}{TAKEN}{}", at.join("_"))
}

/// Whether a function takes a lock, or has what a crash runs: a value there crosses to where it's
/// changed in ways nothing here follows.
fn locks(function: &Function) -> bool {
    function.blocks.iter().flat_map(|block| &block.insts).any(|inst| {
        matches!(
            inst.kind,
            InstKind::Lock { .. }
                | InstKind::LockAll { .. }
                | InstKind::CrashCleanup { .. }
                | InstKind::CrashCleanupDone { .. }
        )
    })
}

/// Whether a value of a type can hold a block that changing it would copy.
fn holds_a_block(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Str
            | Type::Bytes
            | Type::List(_)
            | Type::Set(_)
            | Type::Dict(..)
            | Type::Table(_)
            | Type::Array(..)
            | Type::Tuple(_)
            | Type::Optional(_)
            | Type::Named(_)
            | Type::Generic(..)
            | Type::Union(_)
    )
}

/// The name a function changes `param` under, if that takes over the last read of it.
fn named(function: &Function, param: usize) -> Option<Way> {
    let own = LocalId(param);
    let held = function.locals.get(param)?;
    if function.mut_params.contains(&param) || !holds_a_block(&held.ty) {
        return None;
    }
    let mut copies = places(function).filter_map(|(at, inst)| match &inst.kind {
        InstKind::Copy { dest, value: Operand::Local(from) }
            if *from == own
                && dest.0 >= function.params
                && function.locals.get(dest.0).is_some_and(|local| local.ty == held.ty) =>
        {
            Some((*dest, at))
        }
        _ => None,
    });
    let (name, at) = copies.next()?;
    let changed = places(function).any(|(_, inst)| changes(&inst.kind, name));
    if copies.next().is_some() || !changed {
        return None;
    }
    let after = reached_from(function, at);
    let is_after = |place: At| after.contains(&place.0) || place.0 == at.0 && place.1 > at.1;
    // Run twice, the second would read what the first gave away.
    if is_after(at) {
        return None;
    }
    let touches =
        |inst: &InstKind, local: LocalId| inst.dest() == Some(local) || reads(inst).contains(&local);
    let apart = places(function).all(|(place, inst)| {
        place == at
            || !(is_after(place) && touches(&inst.kind, own))
                && (is_after(place) || !touches(&inst.kind, name))
    });
    let ends_apart = function.blocks.iter().enumerate().all(|(block, held)| {
        let read = terminator_reads(&held.end);
        let is_after = after.contains(&block) || block == at.0;
        !(is_after && read.contains(&own)) && (is_after || !read.contains(&name))
    });
    (apart && ends_apart).then_some(Way::Named(name, at))
}

/// Each instruction of a function, with its block and its place in it.
fn places(function: &Function) -> impl Iterator<Item = (At, &Inst)> {
    function
        .blocks
        .iter()
        .enumerate()
        .flat_map(|(block, held)| held.insts.iter().enumerate().map(move |(at, inst)| ((block, at), inst)))
}

/// Whether an instruction changes the value a local holds, where it is.
fn changes(inst: &InstKind, local: LocalId) -> bool {
    match inst {
        InstKind::SetField { object, .. } | InstKind::SetIndex { object, .. } => *object == local,
        InstKind::Builtin { args, changes: true, .. } => args.first() == Some(&Operand::Local(local)),
        // One it's given by `ref`, which the call says nothing of here, is read first.
        InstKind::Call { args, .. } => args.contains(&Operand::Local(local)),
        _ => false,
    }
}

/// The blocks control can come to after `at`.
fn reached_from(function: &Function, at: At) -> BTreeSet<usize> {
    let targets = |block: usize| {
        function
            .blocks
            .get(block)
            .map(|held| held.end.targets())
            .unwrap_or_default()
            .into_iter()
            .map(|to| to.0)
    };
    let mut reached = BTreeSet::new();
    let mut left: Vec<usize> = targets(at.0).collect();
    while let Some(block) = left.pop() {
        if reached.insert(block) {
            left.extend(targets(block));
        }
    }
    reached
}

/// Adds the parameters a function only gives on to one that changes them, until there are no more:
/// `def all(items, n)` that ends in `return all(grown(items, n), n - 1)`.
fn given_on<'f>(
    functions: impl Iterator<Item = &'f Function>,
    ways: &mut HashMap<String, Vec<(usize, Way)>>,
) {
    let functions: Vec<&Function> = functions.collect();
    let mut grown = true;
    while grown {
        grown = false;
        for function in &functions {
            let known: Vec<usize> =
                ways.get(&function.name).into_iter().flatten().map(|(param, _)| *param).collect();
            let own: BTreeSet<usize> = (0..function.params)
                .filter(|param| !function.mut_params.contains(param) && !known.contains(param))
                .collect();
            if own.is_empty() {
                continue;
            }
            for (place, taken) in to_give(function, &own, ways) {
                let Some(InstKind::Call { args, .. }) = inst_at(function, place) else { continue };
                for arg in taken.iter().filter_map(|at| args.get(*at)) {
                    let Operand::Local(LocalId(param)) = arg else { continue };
                    let held = ways.entry(function.name.clone()).or_default();
                    if own.contains(param) && held.iter().all(|(known, _)| known != param) {
                        held.push((*param, Way::GivenOn));
                        grown = true;
                    }
                }
            }
        }
    }
}

fn inst_at(function: &Function, (block, at): At) -> Option<&InstKind> {
    Some(&function.blocks.get(block)?.insts.get(at)?.kind)
}

/// The calls of `function` that can be given a copy that takes some of their arguments, with which.
/// `own` is the function's parameters that are its own to change.
fn to_give(
    function: &Function,
    own: &BTreeSet<usize>,
    ways: &HashMap<String, Vec<(usize, Way)>>,
) -> Vec<(At, BTreeSet<usize>)> {
    let could: Vec<(At, Vec<(usize, LocalId)>)> = places(function)
        .filter_map(|(place, inst)| {
            let InstKind::Call { function: called, args, .. } = &inst.kind else { return None };
            let taken: Vec<(usize, LocalId)> = ways
                .get(called)?
                .iter()
                .filter_map(|(at, _)| {
                    let Some(Operand::Local(given)) = args.get(*at) else { return None };
                    let once = args.iter().filter(|arg| **arg == Operand::Local(*given)).count() == 1;
                    (once && its_own(function, *given, own)).then_some((*at, *given))
                })
                .collect();
            (!taken.is_empty()).then_some((place, taken))
        })
        .collect();
    if could.is_empty() {
        return Vec::new();
    }
    let read_later = read_later(function);
    could
        .into_iter()
        .filter_map(|((block, at), given)| {
            let held = function.blocks.get(block)?;
            let mut live = read_later.get(block)?.clone();
            live.extend(terminator_reads(&held.end));
            for inst in held.insts.iter().skip(at + 1).rev() {
                step_back(&inst.kind, &mut live);
            }
            // What the call gives back is written after it, over what the name held.
            let dest = held.insts.get(at)?.kind.dest();
            let dies = |local: &LocalId| dest == Some(*local) || !live.contains(local);
            let taken: BTreeSet<usize> =
                given.into_iter().filter(|(_, local)| dies(local)).map(|(at, _)| at).collect();
            (!taken.is_empty()).then_some(((block, at), taken))
        })
        .collect()
}

/// Whether a function may change what a local holds with no one else seeing it, where it's not read
/// again: not a parameter, whose value is the caller's, unless it's among `own`. One that only ever
/// holds a part of something else has another owner anyway, so taking it saves nothing.
fn its_own(function: &Function, local: LocalId, own: &BTreeSet<usize>) -> bool {
    if local.0 < function.params {
        return own.contains(&local.0);
    }
    places(function).any(|(_, inst)| {
        inst.kind.dest() == Some(local)
            && !matches!(
                inst.kind,
                InstKind::GetField { .. }
                    | InstKind::GetIndex { .. }
                    | InstKind::GetTupleItem { .. }
                    | InstKind::GetCaseField { .. }
                    | InstKind::GetSlot { .. }
                    | InstKind::Constant { .. }
                    | InstKind::ConstantList { .. }
            )
    })
}

/// The locals read after each block, before they're written again.
pub(crate) fn read_later(function: &Function) -> Vec<HashSet<LocalId>> {
    crate::read_after(function, uses)
}

/// What a block reads that it hasn't written by then, and what it writes.
pub(crate) fn uses(block: &Block) -> (HashSet<LocalId>, HashSet<LocalId>) {
    let mut read: HashSet<LocalId> = terminator_reads(&block.end).into_iter().collect();
    for inst in block.insts.iter().rev() {
        step_back(&inst.kind, &mut read);
    }
    (read, block.insts.iter().filter_map(|inst| inst.kind.dest()).collect())
}

/// What's read later before an instruction, given what is after it.
pub(crate) fn step_back(inst: &InstKind, live: &mut HashSet<LocalId>) {
    if let Some(dest) = inst.dest() {
        live.remove(&dest);
    }
    live.extend(reads(inst));
}

/// Has the call at `place` call the copy of its function that takes `taken`, and gives what it
/// called. What it gives back goes to a name of its own first, where that's what it takes too, and
/// what it took is let go of: held any longer, it would be a second owner of what came back, which
/// the next change would copy.
fn give(function: &mut Function, (block, at): At, taken: &BTreeSet<usize>) -> Option<String> {
    let new = LocalId(function.locals.len());
    let held = function.blocks.get_mut(block)?;
    let written_next = held.insts.get(at + 1).and_then(|next| next.kind.dest());
    let inst = held.insts.get_mut(at)?;
    let after = |kind: InstKind| Inst { kind, span: inst.span, through: inst.through.clone() };
    let InstKind::Call { dest, function: called, args } = &mut inst.kind else { return None };
    let name = std::mem::take(called);
    *called = taken_name(&name, taken);
    let to = *dest;
    let mut left: Vec<Inst> = taken
        .iter()
        .filter_map(|at| args.get(*at))
        .filter(|arg| {
            let given = |local: Option<LocalId>| local.is_some_and(|local| **arg == Operand::Local(local));
            !given(to) && !given(written_next)
        })
        .map(|arg| {
            let args = vec![arg.clone()];
            after(InstKind::Builtin { dest: None, name: "value.let_go".to_owned(), args, changes: false })
        })
        .collect();
    if let Some(to) = to
        && args.contains(&Operand::Local(to))
        && let Some(local) = function.locals.get(to.0)
    {
        let ty = local.ty.clone();
        *dest = Some(new);
        left.insert(0, after(InstKind::Copy { dest: to, value: Operand::Local(new) }));
        function.locals.push(Local { name: None, ty, copied: false });
    }
    let after_it = held.insts.split_off(at + 1);
    held.insts.extend(left.into_iter().chain(after_it));
    Some(name)
}

/// A copy of a function that changes the parameters `taken` where they are.
fn taking(original: &Function, name: String, taken: &BTreeSet<usize>, ways: &[(usize, Way)]) -> Function {
    let mut function = original.clone();
    function.name = name;
    function.mut_params.extend(taken);
    function.mut_params.sort_unstable();
    let mut renamed = Vec::new();
    let mut gone = Vec::new();
    for (param, way) in ways.iter().filter(|(param, _)| taken.contains(param)) {
        if let Way::Named(name, at) = way {
            renamed.push((*name, LocalId(*param)));
            gone.push(*at);
        }
    }
    // Last first, so those before keep their places.
    gone.sort_unstable();
    for (block, at) in gone.into_iter().rev() {
        if let Some(held) = function.blocks.get_mut(block) {
            held.insts.remove(at);
        }
    }
    let to = |local: &mut LocalId| {
        if let Some((_, param)) = renamed.iter().find(|(name, _)| name == local) {
            *local = *param;
        }
    };
    each_local(&mut function, &to);
    function
}

/// Calls `to` on every local a function's body names.
fn each_local(function: &mut Function, to: &dyn Fn(&mut LocalId)) {
    let operand = |value: &mut Operand| {
        if let Operand::Local(local) = value {
            to(local);
        }
    };
    for block in &mut function.blocks {
        for inst in &mut block.insts {
            locals_of(&mut inst.kind, to);
        }
        match &mut block.end {
            Terminator::Branch { cond: value, .. }
            | Terminator::Return(Some(value))
            | Terminator::NoMatch { value, .. } => operand(value),
            Terminator::Return(None)
            | Terminator::Jump(_)
            | Terminator::Stop { .. }
            | Terminator::Unreachable => {}
        }
    }
    for count in &mut function.counts {
        to(&mut count.count);
        to(&mut count.stop);
    }
    for place in &mut function.places {
        to(&mut place.root);
        to(&mut place.value);
        place.read.iter_mut().chain(&mut place.back).for_each(to);
        for step in &mut place.steps {
            if let PlaceStep::Item(value) = step {
                operand(value);
            }
        }
    }
}

/// Calls `to` on every local an instruction names.
#[expect(
    clippy::too_many_lines,
    reason = "a line or two for each kind of instruction, so a new one is asked for"
)]
fn locals_of(inst: &mut InstKind, to: &dyn Fn(&mut LocalId)) {
    let mut values: Vec<&mut Operand> = Vec::new();
    match inst {
        InstKind::Copy { dest, value }
        | InstKind::Unary { dest, value, .. }
        | InstKind::IsCase { dest, value, .. }
        | InstKind::GetCaseField { dest, value, .. }
        | InstKind::GetTupleItem { dest, value, .. }
        | InstKind::MakeSome { dest, value }
        | InstKind::IsNone { dest, value }
        | InstKind::GetSome { dest, value }
        | InstKind::MakeMember { dest, value, .. }
        | InstKind::IsMember { dest, value, .. }
        | InstKind::GetMember { dest, value, .. }
        | InstKind::IsErr { dest, value }
        | InstKind::GetOk { dest, value }
        | InstKind::GetErr { dest, value }
        | InstKind::IsError { dest, value, .. }
        | InstKind::AsError { dest, value }
        | InstKind::MakeErr { dest, error: value }
        | InstKind::GetField { dest, object: value, .. }
        | InstKind::GetSlot { dest, generator: value, .. }
        | InstKind::Resume { dest, generator: value, .. } => {
            to(dest);
            values.push(value);
        }
        InstKind::Binary { dest, lhs, rhs, .. } => {
            to(dest);
            values.extend([lhs, rhs]);
        }
        InstKind::GetIndex { dest, object, index, .. } => {
            to(dest);
            values.extend([object, index]);
        }
        InstKind::Slice { dest, object, start, end, .. } => {
            to(dest);
            values.push(object);
            values.extend(start);
            values.extend(end);
        }
        InstKind::Make { dest, fields: items, .. }
        | InstKind::MakeCase { dest, fields: items, .. }
        | InstKind::MakeList { dest, items }
        | InstKind::ConstantList { dest, items }
        | InstKind::MakeSet { dest, items }
        | InstKind::MakeTuple { dest, items }
        | InstKind::MakeClosure { dest, captures: items, .. } => {
            to(dest);
            values.extend(items);
        }
        InstKind::MakeDict { dest, pairs } => {
            to(dest);
            values.extend(pairs.iter_mut().flat_map(|(key, value)| [key, value]));
        }
        InstKind::MakeGenerator { dest, args, .. } => {
            to(dest);
            values.extend(args.iter_mut().map(|(_, value)| value));
        }
        InstKind::Format { dest, parts } => {
            to(dest);
            values.extend(parts.iter_mut().filter_map(|part| match part {
                FormatPart::Value { value, .. } => Some(value),
                FormatPart::Text(_) => None,
            }));
        }
        InstKind::MakeOk { dest, value } => {
            to(dest);
            values.extend(value);
        }
        InstKind::Constant { dest, .. } => to(dest),
        InstKind::Builtin { dest, args, .. } | InstKind::Call { dest, args, .. } => {
            dest.iter_mut().for_each(to);
            values.extend(args);
        }
        InstKind::CallClosure { dest, closure, args } => {
            dest.iter_mut().for_each(to);
            values.push(closure);
            values.extend(args);
        }
        InstKind::SetField { object, value, .. } => {
            to(object);
            values.push(value);
        }
        InstKind::SetIndex { object, index, value, .. } => {
            to(object);
            values.extend([index, value]);
        }
        InstKind::SetSlot { generator, value, .. } => values.extend([generator, value]),
        InstKind::Lock { handle, .. }
        | InstKind::Unlock { handle }
        | InstKind::CrashCleanup { cleanup: handle, .. }
        | InstKind::CrashCleanupDone { cleanup: handle } => values.push(handle),
        InstKind::LockAll { handles } => values.extend(handles.iter_mut().map(|(handle, _)| handle)),
        InstKind::UnlockAll { handles } => values.extend(handles),
    }
    for value in values {
        if let Operand::Local(local) = value {
            to(local);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Program, lower, validate};

    /// A program's calls to copies that take an argument, as each function that makes one and what
    /// it calls, once its calls are changed.
    fn taken(source: &str) -> Vec<String> {
        let mut module = fennec_syntax::parse(source).unwrap();
        let checked = fennec_check::check_and_resolve(&mut module).unwrap();
        let mut program = lower(&module, &checked);
        assert!(program.not_lowered.is_empty(), "{:?}", program.not_lowered);
        super::change_in_place(&mut program);
        validate(&program).unwrap();
        calls(&program)
    }

    fn calls(program: &Program) -> Vec<String> {
        let in_function = |function: &crate::Function| {
            let shown = function.to_string();
            let called: Vec<&str> = shown
                .lines()
                .filter_map(|line| line.split_once("call ")?.1.split_once('('))
                .map(|(called, _)| called)
                .filter(|called| called.contains(super::TAKEN))
                .collect();
            called.iter().map(|called| format!("{}: {called}", function.name)).collect::<Vec<_>>()
        };
        program.functions.iter().flat_map(in_function).collect()
    }

    const GROWN: &str = "def grown(items: list[int], n: int) -> list[int]:\n    mut out = items\n    out.append(n)\n    return out\n\n";

    #[test]
    fn a_value_not_read_again_is_changed_where_it_is() {
        let again = "def main(stdout: Stdout):\n    mut items = [1]\n    for n in range(3):\n        items = grown(items, n)\n    stdout.print(items)\n";
        assert_eq!(taken(&format!("{GROWN}{again}")), ["main: grown@taken0"]);
        let once = "def main(stdout: Stdout):\n    first = [1]\n    second = grown(first, 2)\n    stdout.print(grown(second, 3))\n";
        assert_eq!(taken(&format!("{GROWN}{once}")), ["main: grown@taken0", "main: grown@taken0"]);
        // The method of a value the call makes, and a field changed in it.
        let made = "struct Row:\n    marks: list[int]\n\n    def marked(self, n: int) -> Row:\n        mut out = self\n        out.marks.append(n)\n        return out\n\ndef main(stdout: Stdout):\n    row = Row([1]).marked(2).marked(3)\n    stdout.print(row.marks)\n";
        assert_eq!(taken(made), ["main: Row.marked@taken0", "main: Row.marked@taken0"]);
    }

    /// Given on, by the copy that took it and by one that changes it no other way.
    #[test]
    fn what_a_function_took_it_can_give_on() {
        let on = "def twice(items: list[int]) -> list[int]:\n    return grown(grown(items, 1), 2)\n\ndef all(items: list[int], n: int) -> list[int]:\n    if n == 0:\n        return items\n    return all(grown(items, n), n - 1)\n\ndef main(stdout: Stdout):\n    items = twice([1])\n    stdout.print(all(items, 3))\n";
        assert_eq!(
            taken(&format!("{GROWN}{on}")),
            [
                "twice: grown@taken0",
                "all: all@taken0",
                "main: twice@taken0",
                "main: all@taken0",
                "all@taken0: grown@taken0",
                "all@taken0: all@taken0",
                "twice@taken0: grown@taken0",
                "twice@taken0: grown@taken0",
            ]
        );
    }

    #[test]
    fn a_value_read_again_is_the_callers_still() {
        let left = [
            // Read after the call, on the next round, or as the call's other argument.
            "def main(stdout: Stdout):\n    items = [1]\n    more = grown(items, 2)\n    stdout.print(items, more)\n",
            "def main(stdout: Stdout):\n    items = [1]\n    for n in range(3):\n        stdout.print(grown(items, n))\n",
            // A parameter's is its own caller's.
            "def shown(items: list[int]) -> int:\n    return len(grown(items, 2))\n\ndef main(stdout: Stdout):\n    items = [1]\n    stdout.print(shown(items), items)\n",
            // Read where the call fails.
            "error Odd:\n    n: int\n\ndef even(items: list[int], n: int) -> list[int] fails Odd:\n    mut out = items\n    out.append(n)\n    if n % 2 == 1:\n        fail Odd(n)\n    return out\n\ndef main(stdout: Stdout):\n    items = [1]\n    more = even(items, 3) except Odd(): items\n    stdout.print(more)\n",
        ];
        for main in left {
            assert_eq!(taken(&format!("{GROWN}{main}")), Vec::<String>::new(), "{main}");
        }
    }

    /// One that reads what it was given once it has changed its own, or never changes it.
    #[test]
    fn a_function_that_needs_both_values_keeps_both() {
        let needs = [
            "def both(items: list[int]) -> list[int]:\n    mut out = items\n    out.append(len(items))\n    return out if len(out) > 1 else items\n",
            "def both(items: list[int]) -> list[int]:\n    mut out = [0]\n    for n in range(3):\n        out = items\n        out.append(n)\n    return out\n",
            "def both(items: list[int]) -> list[int]:\n    mut out = items\n    if len(items) > 9:\n        out = [1]\n    return out\n",
        ];
        let main = "\ndef main(stdout: Stdout):\n    stdout.print(both([1]))\n";
        for both in needs {
            assert_eq!(taken(&format!("{both}{main}")), Vec::<String>::new(), "{both}");
        }
    }
}
