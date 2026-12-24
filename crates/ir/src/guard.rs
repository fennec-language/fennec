//! The edge of a `shared` value's lock, for a backend running on threads. Everything a `shared`
//! value holds is in its own table of blocks, and nothing outside points into it, so a value crossing
//! the lock's edge is copied: what the body reads from outside goes in, what it leaves outside comes
//! out, and what it only used stays behind, let go of while the lock's still held.
//!
//! The IR has no other way to say so, so this writes it in as builtins:
//! `shared.in`, `shared.out` and `shared.drop`. A read lock copies nothing in: its body reads what's
//! outside as it is.
//!
//! A `ref` parameter's place is the caller's, so a crash inside the lock can't leave it holding what's
//! in the value's table. The backend empties one that's gone in while the lock's still held, and
//! `shared.keeps` tells it of one a read lock's body changes, which nothing copied in.

use std::collections::{HashMap, HashSet};

use fennec_check::Type;

use crate::costs::insts::reads;
use crate::{Function, Inst, InstKind, Local, LocalId, Operand, Program, Terminator};

/// A lock's region in a function: what it holds, and the instructions from taking it to giving it
/// back, by block.
struct Region {
    block: usize,
    at: usize,
    write: bool,
    /// How many of its locks are held to write.
    writing: i64,
    handles: Vec<Operand>,
    /// For each block the region reaches, the range of its instructions in the region.
    ranges: HashMap<usize, (usize, usize)>,
    /// Where it's given back: a block, and that instruction's place in it.
    exits: Vec<(usize, usize)>,
}

fn gives_back(kind: &InstKind, handles: &[Operand]) -> bool {
    match kind {
        InstKind::Unlock { handle } => handles.first() == Some(handle),
        InstKind::UnlockAll { handles: all } => all.first() == handles.first(),
        _ => false,
    }
}

fn region_at(function: &Function, (block, at): (usize, usize), plain: &HashSet<String>) -> Option<Region> {
    let kind = &function.blocks.get(block)?.insts.get(at)?.kind;
    let (handles, writes): (Vec<Operand>, Vec<bool>) = match kind {
        InstKind::Lock { handle, write } => (vec![handle.clone()], vec![*write]),
        InstKind::LockAll { handles } => handles.iter().cloned().unzip(),
        _ => return None,
    };
    // A value holding only numbers has no table: nothing crosses the edge of its lock.
    let has_table = |handle: &Operand| match function.type_of(handle) {
        Some(Type::Named(name)) => !plain.contains(name.as_str()),
        _ => true,
    };
    if !handles.iter().any(has_table) {
        return None;
    }
    let writing =
        handles.iter().zip(&writes).map(|(handle, write)| i64::from(has_table(handle) && *write)).sum();
    let mut region =
        Region { block, at, write: writing > 0, writing, handles, ranges: HashMap::new(), exits: Vec::new() };
    let mut left = vec![(block, at + 1)];
    while let Some((current, start)) = left.pop() {
        if region.ranges.get(&current).is_some_and(|(from, _)| *from <= start) {
            continue;
        }
        let held = function.blocks.get(current)?;
        let exit = held
            .insts
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, inst)| gives_back(&inst.kind, &region.handles))
            .map(|(place, _)| place);
        region.ranges.insert(current, (start, exit.unwrap_or(held.insts.len())));
        match exit {
            Some(place) => region.exits.push((current, place)),
            None => left.extend(held.end.targets().iter().map(|target| (target.0, 0))),
        }
    }
    Some(region)
}

/// The locals an instruction changes, not counting what it's given by `mut`.
fn writes(inst: &InstKind, mut_params: &HashMap<&str, Vec<usize>>) -> Vec<LocalId> {
    let mut written: Vec<LocalId> = inst.dest().into_iter().collect();
    match inst {
        InstKind::SetField { object, .. } | InstKind::SetIndex { object, .. } => written.push(*object),
        InstKind::Builtin { args, changes: true, .. } => {
            if let Some(Operand::Local(local)) = args.first() {
                written.push(*local);
            }
        }
        InstKind::Call { function, args, .. } => {
            for at in mut_params.get(function.as_str()).into_iter().flatten() {
                if let Some(Operand::Local(local)) = args.get(*at) {
                    written.push(*local);
                }
            }
        }
        _ => {}
    }
    written
}

/// What's done at a region's edges, each local once, by what crosses.
#[derive(Default)]
struct Edge {
    /// Copied in, and given back as it was.
    read: Vec<LocalId>,
    /// Copied in if it's held by then, and copied out.
    changed: Vec<(LocalId, bool)>,
    /// Only used inside, and let go of there.
    inside: Vec<LocalId>,
}

fn edge_of(
    function: &Function,
    region: &Region,
    (handles, mut_params): (&HashSet<&str>, &HashMap<&str, Vec<usize>>),
) -> Edge {
    let crosses = |local: LocalId| {
        function.locals.get(local.0).is_some_and(|held| match &held.ty {
            Type::Int | Type::Float | Type::Bool | Type::None | Type::Unit => false,
            Type::Named(name) => !handles.contains(name.as_str()),
            _ => true,
        })
    };
    let (mut read, mut written, mut read_out, mut written_out) =
        (HashSet::new(), HashSet::new(), HashSet::new(), HashSet::new());
    for (at, block) in function.blocks.iter().enumerate() {
        let range = region.ranges.get(&at);
        for (place, inst) in block.insts.iter().enumerate() {
            let inside = range.is_some_and(|(from, to)| *from <= place && place < *to);
            let (reading, writing) =
                if inside { (&mut read, &mut written) } else { (&mut read_out, &mut written_out) };
            reading.extend(reads(&inst.kind));
            writing.extend(writes(&inst.kind, mut_params));
        }
        if let Terminator::Branch { cond: Operand::Local(local), .. }
        | Terminator::Return(Some(Operand::Local(local))) = &block.end
        {
            read_out.insert(*local);
        }
    }
    let params = |local: LocalId| local.0 < function.params;
    let mut edge = Edge::default();
    let mut every: Vec<LocalId> =
        read.iter().chain(&written).copied().filter(|local| crosses(*local)).collect();
    every.sort_by_key(|local| local.0);
    every.dedup();
    for local in every {
        let elsewhere = params(local) || read_out.contains(&local) || written_out.contains(&local);
        let before = params(local) || written_out.contains(&local);
        if !elsewhere {
            edge.inside.push(local);
        } else if written.contains(&local) {
            edge.changed.push((local, before));
        } else {
            edge.read.push(local);
        }
    }
    edge
}

fn builtin(name: &str, dest: Option<LocalId>, local: LocalId, span: fennec_syntax::Span) -> Inst {
    let args = vec![Operand::Local(local)];
    Inst::at(InstKind::Builtin { dest, name: name.to_owned(), args, changes: false }, span)
}

/// Writes in what crosses one region's edges.
/// Writes in what crosses `region`'s edges, and gives back where it wrote each run of
/// instructions: a block, the place in it, and how many.
fn guard(function: &mut Function, region: &Region, edge: &Edge) -> Vec<(usize, usize, usize)> {
    let span = function
        .blocks
        .get(region.block)
        .and_then(|block| block.insts.get(region.at))
        .map(|inst| inst.span)
        .unwrap_or_default();
    let mut saved = Vec::new();
    for local in &edge.read {
        if region.write {
            let ty = function.locals.get(local.0).map_or(Type::Unit, |held| held.ty.clone());
            let keep = LocalId(function.locals.len());
            function.locals.push(Local { name: None, ty, copied: false });
            saved.push((*local, keep));
        }
    }
    // After the lock's taken: what's kept outside first, then what the body works on.
    let mut entering = Vec::new();
    for (local, keep) in &saved {
        entering.push(Inst::at(InstKind::Copy { dest: *keep, value: Operand::Local(*local) }, span));
        entering.push(builtin("shared.in", Some(*local), *local, span));
    }
    for (local, before) in &edge.changed {
        if *before && region.write {
            entering.push(builtin("shared.in", Some(*local), *local, span));
        } else if function.mut_params.contains(&local.0) {
            entering.push(builtin("shared.keeps", None, *local, span));
        }
    }
    let mut leaving = Vec::new();
    for (local, _) in &saved {
        leaving.push(builtin("shared.drop", None, *local, span));
    }
    for (local, _) in &edge.changed {
        let args = vec![Operand::Local(*local), Operand::Int(region.writing)];
        let kind =
            InstKind::Builtin { dest: Some(*local), name: "shared.out".to_owned(), args, changes: false };
        leaving.push(Inst::at(kind, span));
    }
    for local in &edge.inside {
        leaving.push(builtin("shared.drop", None, *local, span));
    }
    let mut after = Vec::new();
    for (local, keep) in &saved {
        after.push(Inst::at(InstKind::Copy { dest: *local, value: Operand::Local(*keep) }, span));
        after.push(builtin("shared.drop", None, *keep, span));
    }
    // From the end of each block back, so places found earlier stay right.
    let mut places: Vec<(usize, usize, Vec<Inst>)> = Vec::new();
    for (block, place) in &region.exits {
        places.push((*block, *place + 1, after.clone()));
        places.push((*block, *place, leaving.clone()));
    }
    places.push((region.block, region.at + 1, entering));
    places.sort_by_key(|(block, place, _)| std::cmp::Reverse((*block, *place)));
    let mut written = Vec::new();
    for (at, place, insts) in places {
        if let Some(block) = function.blocks.get_mut(at) {
            written.push((at, place, insts.len()));
            block.insts.splice(place..place, insts);
        }
    }
    written
}

impl Region {
    /// Moves the places this region knows along by what was written in before them: `count`
    /// instructions at `place` in `block`. A lock inside another's region, as the read lock taken
    /// around a builtin is, has its edges written in first, and the outer region's end is past
    /// them: without this, its last instructions would count as outside the lock.
    fn moved(&mut self, (block, place, count): (usize, usize, usize)) {
        let along = |at: &mut usize| {
            if *at >= place {
                *at += count;
            }
        };
        if self.block == block {
            along(&mut self.at);
        }
        if let Some((from, to)) = self.ranges.get_mut(&block) {
            along(from);
            along(to);
        }
        for (exit_block, exit) in &mut self.exits {
            if *exit_block == block {
                along(exit);
            }
        }
    }
}

/// `len(box.items)`, read under a lock of its own just for the field, needs no copy of the list if
/// the lock's held for the length too.
fn keep_lock_for_len(function: &mut Function) {
    let mut uses: HashMap<LocalId, usize> = HashMap::new();
    for block in &function.blocks {
        for inst in &block.insts {
            for local in reads(&inst.kind) {
                *uses.entry(local).or_default() += 1;
            }
        }
    }
    for block in &mut function.blocks {
        for at in 1..block.insts.len().saturating_sub(1) {
            let (Some(field), Some(lock), Some(next)) =
                (block.insts.get(at - 1), block.insts.get(at), block.insts.get(at + 1))
            else {
                continue;
            };
            let asked = matches!(&lock.kind, InstKind::Unlock { .. })
                && match (&field.kind, &next.kind) {
                    (InstKind::GetField { dest, .. }, InstKind::Builtin { name, args, .. }) => {
                        matches!(name.as_str(), "list.len" | "str.len" | "dict.len")
                            && args.as_slice() == [Operand::Local(*dest)]
                            && uses.get(dest) == Some(&1)
                    }
                    _ => false,
                };
            if asked {
                block.insts.swap(at, at + 1);
            }
        }
    }
}

/// Whether a type, in place, holds only numbers and bools.
fn only_numbers(ty: &Type, program: &Program) -> bool {
    match ty {
        Type::Int | Type::Float | Type::Bool => true,
        Type::Named(name) => program.structs.iter().any(|def| {
            def.name == *name
                && !def.shared
                && def.fields.iter().all(|(_, field)| only_numbers(field, program))
        }),
        _ => false,
    }
}

/// Writes in what crosses the edge of every lock in a program whose `shared` values run on threads.
pub fn guard_shared(program: &mut Program) {
    let plain: HashSet<String> = program
        .structs
        .iter()
        .filter(|def| def.shared && def.fields.iter().all(|(_, field)| only_numbers(field, program)))
        .map(|def| def.name.clone())
        .collect();
    let handles: HashSet<String> =
        program.structs.iter().filter(|def| def.shared).map(|def| def.name.clone()).collect();
    let handles: HashSet<&str> = handles.iter().map(String::as_str).collect();
    let mut_params: HashMap<String, Vec<usize>> = program
        .functions
        .iter()
        .map(|function| (function.name.clone(), function.mut_params.clone()))
        .collect();
    let mut_params: HashMap<&str, Vec<usize>> =
        mut_params.iter().map(|(name, params)| (name.as_str(), params.clone())).collect();
    for function in &mut program.functions {
        keep_lock_for_len(function);
        let mut regions = Vec::new();
        for (block, held) in function.blocks.iter().enumerate() {
            for at in 0..held.insts.len() {
                regions.extend(region_at(function, (block, at), &plain));
            }
        }
        // The latest place first. What's written in for one moves along the places of those still
        // to write that come after it, as the end of a region the first is inside.
        regions.sort_by_key(|region| (region.block, region.at));
        while let Some(region) = regions.pop() {
            let edge = edge_of(function, &region, (&handles, &mut_params));
            for written in guard(function, &region, &edge) {
                for other in &mut regions {
                    other.moved(written);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use fennec_check::Type;
    use fennec_syntax::Span;

    use crate::{Block, Function, Inst, InstKind, Local, LocalId, Operand, Program, StructDef, Terminator};

    fn inst(kind: InstKind) -> Inst {
        Inst::at(kind, Span::default())
    }

    fn local(name: &str, ty: Type) -> Local {
        Local { name: Some(name.to_owned()), ty, copied: false }
    }

    /// A lock inside another's region, as the read lock lowering takes around a builtin that
    /// reads a `shared` value, has what crosses its edges written in first. The outer lock's
    /// edge is still past every instruction of its block: here the store of `name`, its last,
    /// comes before what's given back as it ends (finding 1 of the 2026-11-29 concurrency audit: it came after, and the
    /// store wrote what the lock had let go of).
    #[test]
    fn a_lock_inside_another_leaves_the_outer_ones_end_where_it_was() {
        let (hub, room, name, shown) = (LocalId(0), LocalId(1), LocalId(2), LocalId(3));
        let shared = |name: &str, field: &str| StructDef {
            name: name.to_owned(),
            fields: vec![(field.to_owned(), Type::Str)],
            shared: true,
        };
        let function = Function {
            name: "joined".to_owned(),
            params: 3,
            mut_params: Vec::new(),
            returns: Type::Unit,
            locals: vec![
                local("hub", Type::Named("Hub".to_owned())),
                local("room", Type::Named("Room".to_owned())),
                local("name", Type::Str),
                local("shown", Type::Str),
            ],
            blocks: vec![Block {
                insts: vec![
                    inst(InstKind::Lock { handle: Operand::Local(hub), write: true }),
                    inst(InstKind::Lock { handle: Operand::Local(room), write: false }),
                    inst(InstKind::Builtin {
                        dest: Some(shown),
                        name: "str".to_owned(),
                        args: vec![Operand::Local(room)],
                        changes: false,
                    }),
                    inst(InstKind::Unlock { handle: Operand::Local(room) }),
                    inst(InstKind::SetField {
                        object: hub,
                        path: vec!["last".to_owned()],
                        value: Operand::Local(name),
                    }),
                    inst(InstKind::Unlock { handle: Operand::Local(hub) }),
                ],
                end: Terminator::Return(None),
            }],
            counts: Vec::new(),
            places: Vec::new(),
        };
        let mut program = Program {
            structs: vec![shared("Hub", "last"), shared("Room", "name")],
            functions: vec![function],
            ..Program::default()
        };
        super::guard_shared(&mut program);
        let insts = &program.functions[0].blocks[0].insts;
        let at = |wanted: &dyn Fn(&InstKind) -> bool| insts.iter().position(|inst| wanted(&inst.kind));
        let stored = at(&|kind| matches!(kind, InstKind::SetField { .. })).unwrap();
        let ends = at(&|kind| matches!(kind, InstKind::Unlock { handle } if *handle == Operand::Local(hub)))
            .unwrap();
        let between: Vec<&InstKind> = insts[stored + 1..ends].iter().map(|inst| &inst.kind).collect();
        assert!(
            !between.is_empty()
                && between.iter().all(
                    |kind| matches!(kind, InstKind::Builtin { name, .. } if name.starts_with("shared."))
                ),
            "what the outer lock gives back as it ends comes after its last store: {insts:#?}"
        );
    }
}
