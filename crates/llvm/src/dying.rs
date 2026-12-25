//! Where each owned local is read for the last time: after an instruction that reads it, no way on
//! reads it again before it's written, so it's let go of there rather than when the function
//! leaves. A value read twice, like a `?`'s result, was held to the end otherwise, and each way out
//! after it let go of it: in a long function, every way out let go of every one before it.
//!
//! Only a local nothing else stands for is let go of this way: not one something borrows from,
//! takes from, or reads in its place, nor a lock's handle or a crash's cleanup, which a crash reads
//! where nothing here says so, nor anything in a generator, whose locals live across a pause.
//!
//! Nor is a value whose letting go runs code: a generator or a closure, whose cleanup may print or
//! fail, or anything holding one, or something the runtime holds for it. Those go when the
//! function leaves, as written, so what their cleanup does comes after the code before it.

use std::collections::{BTreeSet, HashMap, HashSet};

use fennec_ir::{Function, InstKind, LocalId, Operand, Terminator};
use fennec_layout::{Layouts, Ty, Word};

use crate::analysis::visit;
use crate::kinds::Kind;

/// Where locals are let go of before the function leaves.
#[derive(Default)]
pub(crate) struct Dying {
    /// After each instruction, by its block and place in it.
    pub(crate) after: HashMap<(usize, usize), Vec<LocalId>>,
    /// As each block starts: a dict or a `Table` a loop walks where it is, once a way out of the
    /// loop is taken. A slot let go of on one way to the block and not another is empty or not.
    pub(crate) entering: HashMap<usize, Vec<LocalId>>,
}

/// The locals `eligible` allows that `function` reads for the last time at each instruction, and
/// those `stands` gives that no way on from a block reads again. Reading what's in `stands` reads
/// the local it stands for: a list of a dict's keys never made is the dict.
pub(crate) fn dying(
    function: &Function,
    eligible: &dyn Fn(usize) -> bool,
    stands: &HashMap<usize, LocalId>,
) -> Dying {
    let blocks = &function.blocks;
    let reads_of = |inst: &InstKind| {
        let (mut reads, mut writes) = (BTreeSet::new(), BTreeSet::new());
        visit(
            inst,
            |operand| {
                if let Operand::Local(local) = operand {
                    let whole = stands.get(&local.0).filter(|whole| eligible(whole.0));
                    reads.extend(whole.map(|whole| whole.0));
                    if eligible(local.0) {
                        reads.insert(local.0);
                    }
                }
            },
            |local| {
                if eligible(local.0) {
                    writes.insert(local.0);
                }
            },
        );
        (reads, writes)
    };
    let end_reads = |end: &Terminator| -> BTreeSet<usize> {
        let operand = match end {
            Terminator::Branch { cond, .. } => Some(cond),
            Terminator::Return(value) => value.as_ref(),
            Terminator::NoMatch { value, .. } => Some(value),
            Terminator::Jump(_) | Terminator::Stop { .. } | Terminator::Unreachable => None,
        };
        match operand {
            Some(Operand::Local(local)) if eligible(local.0) => BTreeSet::from([local.0]),
            _ => BTreeSet::new(),
        }
    };
    // What each block reads before writing it, and what it writes.
    let mut gen_kill: Vec<(BTreeSet<usize>, BTreeSet<usize>)> = Vec::with_capacity(blocks.len());
    for block in blocks {
        let mut live = end_reads(&block.end);
        let mut written = BTreeSet::new();
        for inst in block.insts.iter().rev() {
            let (reads, writes) = reads_of(&inst.kind);
            for local in &writes {
                live.remove(local);
            }
            written.extend(writes);
            live.extend(reads);
        }
        gen_kill.push((live, written));
    }
    let mut before: Vec<Vec<usize>> = vec![Vec::new(); blocks.len()];
    for (at, block) in blocks.iter().enumerate() {
        for next in block.end.targets() {
            if let Some(theirs) = before.get_mut(next.0) {
                theirs.push(at);
            }
        }
    }
    // What's live as each block starts, worked out back from the ends.
    let mut live_in: Vec<BTreeSet<usize>> = gen_kill.iter().map(|(reads, _)| reads.clone()).collect();
    let mut waiting: BTreeSet<usize> = (0..blocks.len()).collect();
    while let Some(at) = waiting.pop_last() {
        let (Some(block), Some((reads, written))) = (blocks.get(at), gen_kill.get(at)) else { continue };
        let out = live_out(block, &live_in);
        let mut now: BTreeSet<usize> = out.difference(written).copied().collect();
        now.extend(reads.iter().copied());
        if live_in.get(at).is_some_and(|was| *was != now) {
            if let Some(was) = live_in.get_mut(at) {
                *was = now;
            }
            waiting.extend(before.get(at).into_iter().flatten().copied());
        }
    }
    let mut dying = Dying::default();
    let walked: BTreeSet<usize> =
        stands.values().map(|whole| whole.0).filter(|whole| eligible(*whole)).collect();
    if !walked.is_empty() {
        for (at, ways_in) in before.iter().enumerate() {
            let Some(needed) = live_in.get(at) else { continue };
            let given: BTreeSet<usize> = ways_in
                .iter()
                .filter_map(|from| blocks.get(*from))
                .flat_map(|from| live_out(from, &live_in))
                .collect();
            let left: Vec<LocalId> = walked
                .iter()
                .filter(|local| given.contains(local) && !needed.contains(local))
                .map(|local| LocalId(*local))
                .collect();
            if !left.is_empty() {
                dying.entering.insert(at, left);
            }
        }
    }
    for (at, block) in blocks.iter().enumerate() {
        let mut live = live_out(block, &live_in);
        live.extend(end_reads(&block.end));
        for (index, inst) in block.insts.iter().enumerate().rev() {
            let (reads, writes) = reads_of(&inst.kind);
            let last: Vec<LocalId> = reads
                .iter()
                .filter(|local| !live.contains(local) && !writes.contains(local))
                .map(|local| LocalId(*local))
                .collect();
            if !last.is_empty() {
                dying.after.insert((at, index), last);
            }
            for local in &writes {
                live.remove(local);
            }
            live.extend(reads);
        }
    }
    dying
}

/// What's live as `block` ends: what any block after it reads before writing.
fn live_out(block: &fennec_ir::Block, live_in: &[BTreeSet<usize>]) -> BTreeSet<usize> {
    block.end.targets().iter().filter_map(|next| live_in.get(next.0)).flatten().copied().collect()
}

/// Whether letting go of a value of `kind` only frees memory: it holds no generator or closure,
/// whose cleanup runs code, and nothing the runtime holds for it.
pub(crate) fn lets_go_quietly(layouts: &Layouts, kind: &Kind) -> bool {
    let ty = match kind {
        Kind::Gen | Kind::Closure(..) => return false,
        Kind::Struct(id) | Kind::Enum(id) | Kind::Boxed(id) => Ty::Struct(*id),
        Kind::List(item) => Ty::List(*item),
        Kind::Dict(key, value) => Ty::Dict(*key, *value),
        Kind::Maybe(inner) => return lets_go_quietly(layouts, inner),
        _ => return true,
    };
    quiet(layouts, ty, &mut HashSet::new())
}

/// [`lets_go_quietly`] for a layout's type, `seen` the layouts already looked through.
fn quiet(layouts: &Layouts, ty: Ty, seen: &mut HashSet<u32>) -> bool {
    match ty {
        Ty::Gen | Ty::Obj => false,
        Ty::Struct(id) | Ty::Boxed(id) => {
            if !seen.insert(id) {
                return true;
            }
            let Some(layout) = layouts.get(id) else { return false };
            let cases = layout.cases.iter().flatten().flat_map(|case| &case.fields);
            layout.fields.iter().chain(cases).all(|field| quiet(layouts, field.ty, seen))
        }
        Ty::List(item) => quiet(layouts, item.ty(), seen),
        Ty::Maybe(block) => quiet(layouts, block.ty(), seen),
        Ty::Block(number) => layouts.block(number).is_some_and(|held| quiet(layouts, held, seen)),
        Ty::Dict(key, value) => [key, value].into_iter().all(|word| match word {
            Word::Plain(id) => quiet(layouts, Ty::Struct(id), seen),
            // A value held in the entry: what the struct or string it is holds.
            Word::InPlace(number) => {
                layouts.dict_value(number).is_none_or(|value| quiet(layouts, value, seen))
            }
            Word::Block(number) => quiet(layouts, Ty::Block(number), seen),
            _ => true,
        }),
        _ => true,
    }
}
