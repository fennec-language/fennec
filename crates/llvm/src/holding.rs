//! Which of a function's locals may hold a value where, so a way out lets go of only those.
//!
//! A local starts empty. Writing it may fill it, and [`Emit::let_go_of`] empties it, which
//! stores zero into its slot. That goes for a struct or an enum held in place as for a block: its
//! slot is every word of it. Where every way to a point last emptied a local, the local is
//! empty there, and letting go of it would only check that.
//!
//! Without this, a return and the failure exit `prop` let go of every local, so every slot was
//! read at the end of the function. After `mem2reg`, that's a phi for each local at each join
//! and at each of `prop`'s many ways in: a long `main` of short-lived values grew without
//! bound, and `opt` ran for a day on one (coverage-opt-hang in the notes).
//!
//! A local held at only a few places is short-lived. In a function with many of them, each
//! failure while one may hold lets go of it before going to `prop`, and `prop` leaves it.
//!
//! In a function with many of the others, each goes in a block of its own on the way to `prop`,
//! one after another, the last filled first. A failure starts at the last filled that may hold
//! something, so where it joins the way, what's still to go is held the same as from any other
//! failure further on, and takes no phi. All let go of at `prop`, each took one, with a value
//! from every place that can fail, and `llc`'s time grew with the cube of a `main`'s length: a
//! minute for 450 lines. In a function with few they go at `prop`, as before.
//!
//! A local this misses would be left, not freed twice. A build that checks proofs checks that
//! every local a return leaves is empty.

use std::collections::BTreeSet;

use fennec_ir::{InstKind, LocalId, Terminator};

use crate::analysis::visit;
use crate::emit::{Emit, lock_handles};

/// Held at no more than this many instructions, a local is let go of where a failure leaves,
/// rather than at `prop`.
const SHORT: usize = 8;

/// How many short-lived locals a function needs before failures let go of them where they leave.
/// With fewer, `prop`'s phis for them are few, and the blocks each way out would add only weigh
/// on what LLVM does with the hot code around them: written for a `main` with a handful, they
/// were enough for it to unswitch one loop fewer, and `generics` ran 2.4% more instructions.
const MANY_SHORT: usize = 100;

/// How many followed locals that aren't short-lived a function needs before each goes in a block
/// of its own on the way to `prop`.
const MANY_LONG: usize = 32;

/// How many followed locals a function's returns let go of, over all of them, before they do it in
/// blocks they share. A loader has a few ways out for each field, each of which let go of every
/// field read before it: one of 50 fields came to 110,000 lines of LLVM, too many to optimize.
const MANY_AT_RETURNS: usize = 256;

/// What's worked out for one function.
#[derive(Debug, Default)]
pub(crate) struct Holding {
    /// The locals that may hold something as each block starts, or `None` for a block nothing
    /// reaches.
    coming_in: Vec<Option<BTreeSet<usize>>>,
    /// The locals followed: the function owns them, and only its instructions fill them.
    tracked: Vec<bool>,
    /// The locals followed only as far as the way out on a failure: a list a loop fills with its
    /// length kept aside, which a return lets go of whatever's known. Once filled, it's held.
    filling: Vec<bool>,
    /// The followed locals a failure lets go of where it leaves.
    short: Vec<bool>,
    /// The followed locals a failure lets go of one after another on the way to `prop`, each in a
    /// block of its own, in the order they're first filled, which is the reverse of the one they
    /// go in.
    in_turn: Vec<usize>,
    /// Those of `in_turn` that a return lets go of the same way, in the same order, in blocks the
    /// function's returns share. Empty in a function whose returns let go of few.
    at_returns: Vec<usize>,
}

impl Holding {
    /// The locals that may hold something as block `at` starts, when it's reached.
    pub(crate) fn coming_in(&self, at: usize) -> BTreeSet<usize> {
        match self.coming_in.get(at) {
            Some(Some(set)) => set.clone(),
            // Nothing reaches it, so nothing runs there, but nothing is assumed of it either.
            _ => (0..self.tracked.len()).filter(|local| self.follows(*local)).collect(),
        }
    }

    fn follows(&self, local: usize) -> bool {
        self.tracked(local) || self.filling.get(local).copied().unwrap_or(false)
    }

    pub(crate) fn tracked(&self, local: usize) -> bool {
        self.tracked.get(local).copied().unwrap_or(false)
    }

    pub(crate) fn short(&self, local: usize) -> bool {
        self.short.get(local).copied().unwrap_or(false)
    }

    pub(crate) fn in_turn(&self) -> &[usize] {
        &self.in_turn
    }

    pub(crate) fn at_returns(&self) -> &[usize] {
        &self.at_returns
    }

    /// The block a return goes to while `held` may hold something, or `None` when nothing it
    /// holds is let go of in the shared blocks.
    pub(crate) fn way_to_return(&self, held: &BTreeSet<usize>) -> Option<String> {
        self.at_returns.iter().rposition(|local| held.contains(local)).map(return_block)
    }

    /// The block a failure goes to while `held` may hold something: the one that lets go of the
    /// last filled of them, or `prop` when none goes in a block of its own.
    pub(crate) fn way_to_prop(&self, held: impl Iterator<Item = usize>) -> String {
        let held: BTreeSet<usize> = held.collect();
        let last = self.in_turn.iter().rposition(|local| held.contains(local));
        last.map_or_else(|| "prop".to_owned(), in_turn_block)
    }
}

/// The block that lets go of the local at `at` of [`Holding::in_turn`].
pub(crate) fn in_turn_block(at: usize) -> String {
    format!("gone{at}")
}

/// The block that lets go of the local at `at` of [`Holding::at_returns`].
pub(crate) fn return_block(at: usize) -> String {
    format!("left{at}")
}

/// The followed locals `inst` may fill.
pub(crate) fn filled(holding: &Holding, inst: &InstKind) -> Vec<usize> {
    let mut written = Vec::new();
    visit(inst, |_| {}, |local: LocalId| written.push(local.0));
    written.retain(|local| holding.follows(*local));
    written
}

/// Steps over one instruction: what it writes may hold after, and what it lets go of doesn't.
pub(crate) fn step(
    emit: &Emit<'_, '_, '_>,
    holding: &Holding,
    place: (usize, usize),
    inst: &InstKind,
    set: &mut BTreeSet<usize>,
) {
    set.extend(filled(holding, inst));
    for local in emit.let_go_of(place, inst) {
        set.remove(&local.0);
    }
}

/// Works it out for the function `emit` is writing. `untracked` are the locals `prop` lets go of
/// whatever's known, and `filling` the lists loops fill.
pub(crate) fn holding(
    emit: &Emit<'_, '_, '_>,
    untracked: &BTreeSet<usize>,
    filling: &BTreeSet<usize>,
) -> Holding {
    let function = emit.function;
    let locals = function.locals.len();
    let owned =
        |at: usize| at >= function.params && (emit.owns(LocalId(at)) || emit.owns_inline(LocalId(at)));
    let tracked: Vec<bool> = (0..locals).map(|at| owned(at) && !untracked.contains(&at)).collect();
    let filling: Vec<bool> = (0..locals).map(|at| owned(at) && filling.contains(&at)).collect();
    let mut holding = Holding {
        coming_in: vec![None; function.blocks.len()],
        tracked,
        filling,
        short: vec![false; locals],
        in_turn: Vec::new(),
        at_returns: Vec::new(),
    };
    let Some(first) = holding.coming_in.first_mut() else { return holding };
    *first = Some(BTreeSet::new());
    // Blocks to go over again, each once at a time, lowest first, which is mostly the order
    // they run in.
    let mut waiting: BTreeSet<usize> = BTreeSet::from([0]);
    while let Some(at) = waiting.pop_first() {
        let (Some(block), Some(Some(start))) = (function.blocks.get(at), holding.coming_in.get(at)) else {
            continue;
        };
        let mut set = start.clone();
        for (index, inst) in block.insts.iter().enumerate() {
            step(emit, &holding, (at, index), &inst.kind, &mut set);
        }
        for next in block.end.targets() {
            let Some(theirs) = holding.coming_in.get_mut(next.0) else { continue };
            match theirs {
                Some(known) if set.is_subset(known) => {}
                Some(known) => {
                    known.extend(set.iter().copied());
                    waiting.insert(next.0);
                }
                None => {
                    *theirs = Some(set.clone());
                    waiting.insert(next.0);
                }
            }
        }
    }
    if emit.lets_go_after_crash() {
        let mut places = vec![0_usize; locals];
        let (mut seen, mut first_filled) = (BTreeSet::new(), Vec::new());
        let mut at_returns = 0;
        for (at, block) in function.blocks.iter().enumerate() {
            let Some(Some(start)) = holding.coming_in.get(at) else { continue };
            let mut set = start.clone();
            for (index, inst) in block.insts.iter().enumerate() {
                for local in filled(&holding, &inst.kind) {
                    if seen.insert(local) {
                        first_filled.push(local);
                    }
                }
                for local in set.iter().copied().chain(filled(&holding, &inst.kind)) {
                    if let Some(count) = places.get_mut(local) {
                        *count += 1;
                    }
                }
                step(emit, &holding, (at, index), &inst.kind, &mut set);
            }
            if matches!(block.end, Terminator::Return(_)) {
                at_returns += set.len();
            }
        }
        holding.short =
            holding.tracked.iter().zip(&places).map(|(tracked, count)| *tracked && *count <= SHORT).collect();
        // `prop` gives back the locks and runs the cleanups a crash left, then lets go of these.
        let mut last: BTreeSet<usize> = lock_handles(function).into_iter().collect();
        last.extend(emit.on_crash.iter().copied());
        for local in &last {
            if let Some(short) = holding.short.get_mut(*local) {
                *short = false;
            }
        }
        if holding.short.iter().filter(|short| **short).count() < MANY_SHORT {
            holding.short = vec![false; locals];
        }
        first_filled.retain(|local| !holding.short(*local) && !last.contains(local));
        if first_filled.len() >= MANY_LONG {
            holding.in_turn = first_filled;
            if at_returns > MANY_AT_RETURNS && emit.returns_through_blocks() {
                holding.at_returns =
                    holding.in_turn.iter().copied().filter(|local| holding.tracked(*local)).collect();
            }
        }
    }
    holding
}
