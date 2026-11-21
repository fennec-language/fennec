//! What a free routine the compiler makes for a struct's or an enum's type asks of the runtime.
//!
//! Such a routine knows from its type which of a block's words hold other blocks, so it lets go of
//! them itself, counting each down inline, where [`super::free_block`] finds them in the shape's
//! plan at run time. The block's own way out stays the runtime's:
//! - [`free_take`] takes the block out of the table and holds it aside while the routine reads it;
//! - [`free_recycle`] keeps it for reuse once the routine is done with it;
//! - [`free_child`] frees a child the routine counted down to no owners and has no routine for,
//!   like a string or a list, by the runtime's own loop.
//!
//! A routine frees what `free_block` would, in the same order:
//! 1. each child in its plan's order, as [`plans::routine_words`] gives it, taking each that has
//!    no owner left out of the table at once;
//! 2. then the block;
//! 3. then those children, the last let go of first, each all the way down before the next.
//!
//! So a run gives the same blocks back to be kept for reuse in the same order either way, and
//! makes the same blocks from them after. `FENNEC_FREE_TRACE` says each block given back, and
//! `FENNEC_FREE_BY_PLAN` makes every routine leave its block to `free_block`, so the two traces can
//! be compared. In a debug build, which tests and fuzzing run, each block's children are checked
//! against its plan as the routine lets go of them ([`free_shadow`]), and each routine's words
//! against the plan as the program starts ([`free_plan_is`]).
//!
//! Nothing here runs program code, and nothing can fail.

use super::super::{HEADER_WORDS, SHAPE_BITS, is_handle_block, runtime_bug, shape_word};
use super::{free_block, free_waiting, is_abandoned};
use crate::embed::plans::{self, Plan};
use crate::embed::{State, threads, with};

/// What a heap keeps for free routines.
#[derive(Default)]
pub(in crate::embed::heap) struct Routines {
    /// The blocks routines took out of the table and are reading, until each is given back.
    freeing: Vec<Box<[u64]>>,
    /// In a debug build, what each block a routine took has to let go of, by its plan, and how
    /// much of that it has.
    shadows: Vec<Shadow>,
    /// Whether every routine leaves its block to the runtime's own free, under
    /// `FENNEC_FREE_BY_PLAN`, for a trace of what's freed to be compared with theirs.
    by_plan: bool,
}

impl Routines {
    /// What a heap starts with, as the run's environment asks.
    pub(in crate::embed::heap) fn asked() -> Routines {
        Routines { by_plan: std::env::var_os("FENNEC_FREE_BY_PLAN").is_some(), ..Routines::default() }
    }
}

/// What a block a free routine took has to let go of, by its plan, and how much of it it has.
struct Shadow {
    address: u64,
    children: Vec<u64>,
    let_go: usize,
}

/// `fennec_free_take(address)`: takes the block of a struct or an enum whose last owner let it go
/// out of the table, for its free routine to let go of what it holds, and gives back its address.
/// The block is held aside until the routine gives it back with [`free_recycle`].
///
/// The first take of a free is the one a routine's caller starts it with. That take frees what
/// other threads gave back first, as every free does. Then it decides whether the routine may let
/// go of children at all: only while this thread alone counts every block it can reach, as
/// `free_block` lets go of them directly then. A take a routine makes for a child it took to no
/// owners comes while that holds, so it asks neither.
///
/// It gives back 0, having freed the block by its plan as `free_plain` would, when the routine
/// mustn't: another thread may count a block, this thread reads blocks it doesn't hold (a range's
/// lent blocks, a lock's), the run is under `FENNEC_FREE_BY_PLAN`, or the block isn't a planned
/// struct's or enum's. The routine then does nothing more.
pub extern "C" fn free_take(address: i64) -> i64 {
    let address = address.cast_unsigned();
    let taken = with(|state| take(state, address));
    taken.cast_signed()
}

fn take(state: &mut State, address: u64) -> u64 {
    if state.heap.routines.freeing.is_empty() {
        if threads::any_waiting() {
            free_waiting(state);
        }
        if state.heap.routines.by_plan || threads::counted_elsewhere() || !state.heap.holds_all() {
            free_block(state, address);
            return 0;
        }
    }
    let Some(block) = usize::try_from(address).ok().and_then(|at| state.heap.blocks.remove_any(at)) else {
        // Not in this thread's table: a `shared` value's handle, which `free_block` lets go of, or
        // no block at all, which it says.
        free_block(state, address);
        return 0;
    };
    if !routine_frees(state, &block) {
        state.heap.blocks.insert(block);
        free_block(state, address);
        return 0;
    }
    if cfg!(debug_assertions) {
        let children = plan_of(state, &block).map(|plan| children(plan, &block)).unwrap_or_default();
        state.heap.routines.shadows.push(Shadow { address, children, let_go: 0 });
    }
    state.heap.routines.freeing.push(block);
    address
}

/// Whether a block's children are a free routine's to let go of: a struct's or an enum's, by a
/// plan with no enum inside to walk, that isn't a `shared` value's handle or a generator stopped
/// partway with something to close. Anything else is `free_block`'s.
fn routine_frees(state: &State, block: &[u64]) -> bool {
    let shape = shape_word(block).unwrap_or(u64::MAX);
    shape < state.tables.str_shape
        && !is_handle_block(block)
        && !is_abandoned(state, block)
        && plan_of(state, block).is_some_and(plans::has_routine)
}

/// The plan of a block's shape.
fn plan_of<'s>(state: &'s State, block: &[u64]) -> Option<&'s Plan> {
    let shape = usize::try_from(shape_word(block)?).ok()?;
    state.heap.plans.get(shape)
}

/// The blocks a block holds, as its plan finds them, in that order: what its routine lets go of.
fn children(plan: &Plan, block: &[u64]) -> Vec<u64> {
    let mut found = Vec::new();
    plans::addresses(plan, block.get(HEADER_WORDS..).unwrap_or_default(), &mut found);
    found
}

/// `fennec_free_recycle(address)`: keeps the block at `address`, which a free routine took and has
/// let go of everything in, for reuse, or gives it back to the allocator, as every freed block is.
/// In a debug build it stops if the routine let go of less than the block's plan says it holds.
pub extern "C" fn free_recycle(address: i64) {
    recycle(address.cast_unsigned());
}

/// [`free_recycle`], which a test can see stop.
fn recycle(address: u64) {
    with(|state| {
        let held = state
            .heap
            .routines
            .freeing
            .iter()
            .rposition(|block| u64::try_from(block.as_ptr().addr()).is_ok_and(|at| at == address));
        let Some(at) = held else {
            runtime_bug(&format!("a free routine gave back the block at {address:#x}, which it never took"));
        };
        let block = state.heap.routines.freeing.remove(at);
        if cfg!(debug_assertions) {
            let Some(at) = state.heap.routines.shadows.iter().rposition(|shadow| shadow.address == address)
            else {
                runtime_bug(&format!(
                    "a free routine gave back the block at {address:#x} with no record of it"
                ));
            };
            let shadow = state.heap.routines.shadows.remove(at);
            if shadow.let_go != shadow.children.len() {
                let shape = shape_word(&block).unwrap_or(u64::MAX);
                runtime_bug(&format!(
                    "the free routine for shape {shape} let go of {} of the {} blocks its plan says the block at {address:#x} holds: {:#x?}",
                    shadow.let_go,
                    shadow.children.len(),
                    shadow.children,
                ));
            }
        }
        state.heap.recycle(block);
    });
}

/// `fennec_free_child(address)`: frees a block a free routine took to no owners and has no routine
/// for, like a string or a list, and all it holds, as `free_block` would have from its own loop.
/// It doesn't free what other threads gave back first, as a free's first take did that.
pub extern "C" fn free_child(address: i64) {
    with(|state| free_block(state, address.cast_unsigned()));
}

/// `fennec_free_shadow(block, child)`: in a debug build, notes that the free routine reading the
/// block at `block` let go of `child`, and stops if that isn't the next block its plan says it
/// holds. A routine in a debug build makes one of these for each block it lets go of, zero left
/// out, and a release build's makes none. It does nothing in a release build.
pub extern "C" fn free_shadow(block: i64, child: i64) {
    if cfg!(debug_assertions) {
        shadow(block.cast_unsigned(), child.cast_unsigned());
    }
}

/// [`free_shadow`] in a debug build, which a test can see stop.
fn shadow(address: u64, child: u64) {
    with(|state| {
        let Some(shadow) =
            state.heap.routines.shadows.iter_mut().rev().find(|shadow| shadow.address == address)
        else {
            runtime_bug(&format!(
                "a free routine let go of {child:#x} from the block at {address:#x}, which it never took"
            ));
        };
        match shadow.children.get(shadow.let_go) {
            Some(next) if *next == child => shadow.let_go += 1,
            next => runtime_bug(&format!(
                "a free routine let go of {child:#x} from the block at {address:#x}, where its plan says {}",
                next.map_or_else(|| "nothing more".to_owned(), |next| format!("{next:#x} is next")),
            )),
        }
    });
}

/// `fennec_free_plan_is(shape, at, word)`: stops the program unless word `at` of what the runtime
/// knows of shape `shape`'s blocks ([`plans::routine_words`]) is `word`, or `word` is -1 and there
/// are only `at` words. A program in a debug or an audit build says each of its routines' words
/// as it starts, and then that there are no more: so a routine made from a layout other than the
/// one the runtime was given stops the first run that has it, naming its shape.
pub extern "C" fn free_plan_is(shape: i64, at: i64, word: i64) {
    plan_is(shape, at, word);
}

/// [`free_plan_is`], which a test can see stop.
fn plan_is(shape: i64, at: i64, word: i64) {
    let shape = shape.cast_unsigned() & SHAPE_BITS;
    let known = with(|state| {
        let plan = usize::try_from(shape).ok().and_then(|shape| state.heap.plans.get(shape));
        plan.and_then(plans::routine_words)
    });
    let Some(known) = known else {
        runtime_bug(&format!("a free routine was made for shape {shape}, whose blocks the runtime walks"));
    };
    let found = usize::try_from(at).ok().map(|at| known.get(at).copied().unwrap_or(-1));
    if found != Some(word) {
        runtime_bug(&format!(
            "the free routine for shape {shape} was made from another layout than the runtime's: its word {at} is {word}, where the runtime's words are {known:?}"
        ));
    }
}

#[cfg(test)]
mod tests;
