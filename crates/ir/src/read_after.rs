//! What each block of a function leaves to be read after it.

use std::collections::{BTreeSet, HashSet};
use std::hash::Hash;

use crate::{Block, Function};

/// What a block reads that it hasn't written by then, and what it writes.
type Uses<L> = (HashSet<L>, HashSet<L>);

/// Which locals are read after each block, before they're written again. `uses` gives what a block
/// reads that it hasn't written by then, and what it writes.
///
/// Each block comes after those it goes on to, and again only where one of those changed, so a
/// function of thousands of blocks takes one look at most of them.
pub fn read_after<L: Copy + Eq + Hash>(
    function: &Function,
    uses: impl Fn(&Block) -> Uses<L>,
) -> Vec<HashSet<L>> {
    let blocks = &function.blocks;
    let order = last_first(function);
    let mut place = vec![0; blocks.len()];
    for (nth, at) in order.iter().enumerate() {
        if let Some(place) = place.get_mut(*at) {
            *place = nth;
        }
    }
    let mut before = vec![Vec::new(); blocks.len()];
    for (at, block) in blocks.iter().enumerate() {
        for next in block.end.targets() {
            if let Some(ways) = before.get_mut(next.0) {
                ways.push(at);
            }
        }
    }
    let of_blocks: Vec<Uses<L>> = blocks.iter().map(uses).collect();
    let mut starts: Vec<HashSet<L>> = vec![HashSet::new(); blocks.len()];
    let mut ends = starts.clone();
    let mut left: BTreeSet<usize> = (0..order.len()).collect();
    while let Some(at) = left.pop_first().and_then(|nth| order.get(nth).copied()) {
        let (Some(block), Some((reads, writes))) = (blocks.get(at), of_blocks.get(at)) else { continue };
        let targets = block.end.targets();
        let later: HashSet<L> = targets.iter().filter_map(|to| starts.get(to.0)).flatten().copied().collect();
        let start: HashSet<L> = reads.iter().chain(later.difference(writes)).copied().collect();
        if let (Some(held), Some(end)) = (starts.get_mut(at), ends.get_mut(at)) {
            *end = later;
            // It only ever grows.
            if held.len() != start.len() {
                *held = start;
                let ways = before.get(at).into_iter().flatten();
                left.extend(ways.filter_map(|way| place.get(*way)));
            }
        }
    }
    ends
}

/// The blocks of a function, each after those it goes on to, but for a loop's way back.
fn last_first(function: &Function) -> Vec<usize> {
    let count = function.blocks.len();
    let mut order = Vec::with_capacity(count);
    let mut met = vec![false; count];
    // From the start, and then those nothing goes on to.
    for first in 0..count {
        let mut path: Vec<(usize, Vec<usize>)> = Vec::new();
        let mut next = Some(first);
        loop {
            if let Some(at) = next.take()
                && let Some(seen) = met.get_mut(at)
                && !std::mem::replace(seen, true)
            {
                let block = function.blocks.get(at);
                let targets = block.map(|block| block.end.targets()).unwrap_or_default();
                path.push((at, targets.iter().map(|to| to.0).collect()));
            }
            let Some((at, targets)) = path.last_mut() else { break };
            next = targets.pop();
            if next.is_none() {
                order.push(*at);
                path.pop();
            }
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashSet};

    use crate::{Block, Function, lower};

    fn uses(block: &Block) -> (HashSet<crate::LocalId>, HashSet<crate::LocalId>) {
        crate::taken::uses(block)
    }

    /// The same, asked of every block again until nothing changes.
    fn slowly(function: &Function) -> Vec<BTreeSet<usize>> {
        let count = function.blocks.len();
        let (mut starts, mut ends) = (vec![BTreeSet::new(); count], vec![BTreeSet::new(); count]);
        for _ in 0..=count {
            for (at, block) in function.blocks.iter().enumerate() {
                let (reads, writes) = uses(block);
                let later: BTreeSet<usize> =
                    block.end.targets().iter().flat_map(|to| starts[to.0].clone()).collect();
                let kept = later.iter().copied().filter(|local| !writes.contains(&crate::LocalId(*local)));
                starts[at] = kept.chain(reads.iter().map(|local| local.0)).collect();
                ends[at] = later;
            }
        }
        ends
    }

    /// Loops in loops, ways out of them and code after a `return`: each block leaves what asking
    /// all of them again and again finds.
    #[test]
    fn what_is_read_after_each_block_is_found_round_loops() {
        let source = "def total(rows: list[list[int]], most: int) -> int:\n    mut added = 0\n    mut seen = 0\n    for row in rows:\n        mut held = 1\n        for cell in row:\n            if cell < 0:\n                continue\n            if cell > most:\n                break\n            held += cell\n            seen += 1\n        while held > most:\n            held -= seen + 1\n            if held == 3:\n                return added\n        added += held\n    match rows:\n        case []: added = most\n        case [first]: added += len(first)\n        case _: seen = 0\n    return added + seen\n\ndef main(stdout: Stdout):\n    stdout.print(total([[1, 2], [3]], 5))\n";
        let mut module = fennec_syntax::parse(source).unwrap();
        let checked = fennec_check::check_and_resolve(&mut module).unwrap();
        let program = lower(&module, &checked);
        assert!(program.not_lowered.is_empty(), "{:?}", program.not_lowered);
        for function in &program.functions {
            let found: Vec<BTreeSet<usize>> = super::read_after(function, uses)
                .iter()
                .map(|locals| locals.iter().map(|local| local.0).collect())
                .collect();
            assert_eq!(found, slowly(function), "{function}");
        }
    }
}
