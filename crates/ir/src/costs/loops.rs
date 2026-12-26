//! How many loops each block is in, and which functions are called from inside a loop.

use std::collections::{HashMap, HashSet};

use crate::{BlockId, Function, InstKind, Program};

/// How many loops each block of a function is in. A loop is a jump back to a block that every
/// path to the jump goes through, along with the blocks that can reach that jump without going
/// through that block.
pub(super) fn depths(function: &Function) -> Vec<usize> {
    let loops = bodies(function);
    (0..function.blocks.len()).map(|at| loops.values().filter(|body| body.contains(&at)).count()).collect()
}

/// Each loop of a function, by the block it jumps back to, with the blocks in it.
pub(super) fn bodies(function: &Function) -> HashMap<usize, HashSet<usize>> {
    let count = function.blocks.len();
    let successors: Vec<Vec<usize>> = function
        .blocks
        .iter()
        .map(|block| block.end.targets().into_iter().map(|BlockId(at)| at).collect())
        .collect();
    let mut predecessors = vec![Vec::new(); count];
    for (from, targets) in successors.iter().enumerate() {
        for to in targets {
            if let Some(list) = predecessors.get_mut(*to) {
                list.push(from);
            }
        }
    }
    let before = nearest_before(&successors, &predecessors);
    let mut loops: HashMap<usize, HashSet<usize>> = HashMap::new();
    for (from, targets) in successors.iter().enumerate() {
        for &head in targets {
            if goes_through(&before, from, head) {
                let body = loops.entry(head).or_insert_with(|| HashSet::from([head]));
                let mut pending = vec![from];
                while let Some(at) = pending.pop() {
                    if body.insert(at) {
                        pending.extend(predecessors.get(at).into_iter().flatten());
                    }
                }
            }
        }
    }
    loops
}

/// Whether every path from the first block to `at` goes through `head`, or `at` is `head`.
fn goes_through(before: &[Option<usize>], at: usize, head: usize) -> bool {
    let mut at = Some(at);
    while let Some(here) = at {
        if here == head {
            return true;
        }
        at = before.get(here).copied().flatten();
    }
    false
}

/// For each block, the nearest other one that every path to it from the first block goes through.
/// `None` for the first block, and for one that no path reaches. Each block's is found from those
/// before it, in an order that has a block after what leads to it but for the jumps back, so a
/// function of a thousand blocks takes a few passes. A set of blocks for each took the cube of how
/// many there are: a function with 400 `if`s took `fennec lint` 23 seconds.
fn nearest_before(successors: &[Vec<usize>], predecessors: &[Vec<usize>]) -> Vec<Option<usize>> {
    let count = successors.len();
    let mut before = vec![None; count];
    // Each block after all it leads to, then turned round. `place` is where each is in that order.
    let mut order = Vec::with_capacity(count);
    let mut seen = vec![false; count];
    let mut open = vec![(0, 0)];
    while let Some((at, next)) = open.pop() {
        if next == 0
            && let Some(seen) = seen.get_mut(at)
            && std::mem::replace(seen, true)
        {
            continue;
        }
        match successors.get(at).and_then(|targets| targets.get(next)) {
            Some(&target) => {
                open.push((at, next + 1));
                if seen.get(target).is_some_and(|seen| !seen) {
                    open.push((target, 0));
                }
            }
            None => order.push(at),
        }
    }
    order.reverse();
    let mut place = vec![usize::MAX; count];
    for (at, block) in order.iter().enumerate() {
        if let Some(place) = place.get_mut(*block) {
            *place = at;
        }
    }
    let place_of = |block: usize| place.get(block).copied().unwrap_or(usize::MAX);
    let mut changed = true;
    while changed {
        changed = false;
        for &block in order.iter().skip(1) {
            let mut nearest = None;
            for &from in predecessors.get(block).into_iter().flatten() {
                // One not reached yet this first time round, or at all, says nothing.
                if from != 0 && before.get(from).copied().flatten().is_none() {
                    continue;
                }
                nearest = Some(nearest.map_or(from, |other| shared_before(&before, &place_of, from, other)));
            }
            if let Some(slot) = before.get_mut(block)
                && *slot != nearest
            {
                *slot = nearest;
                changed = true;
            }
        }
    }
    before
}

/// The nearest block that both `one` and `other` go through, themselves included.
fn shared_before(
    before: &[Option<usize>],
    place_of: &dyn Fn(usize) -> usize,
    mut one: usize,
    mut other: usize,
) -> usize {
    while one != other {
        let further = if place_of(one) > place_of(other) { &mut one } else { &mut other };
        match before.get(*further).copied().flatten() {
            Some(nearer) => *further = nearer,
            None => return 0,
        }
    }
    one
}

/// Each function that some call chain reaches from inside a loop, with the function whose loop
/// it is. Making a closure counts as calling it, since whatever it's given to may.
pub(super) fn callers_in_loops(program: &Program) -> HashMap<&str, &str> {
    let mut found: HashMap<&str, &str> = HashMap::new();
    let mut calls: Vec<(&str, &str)> = Vec::new();
    for function in &program.functions {
        let depth = depths(function);
        for (block, depth) in function.blocks.iter().zip(depth) {
            for inst in &block.insts {
                let (InstKind::Call { function: callee, .. }
                | InstKind::MakeClosure { function: callee, .. }) = &inst.kind
                else {
                    continue;
                };
                if depth > 0 {
                    found.entry(callee).or_insert(&function.name);
                }
                calls.push((&function.name, callee));
            }
        }
    }
    loop {
        let more: Vec<(&str, &str)> = calls
            .iter()
            .filter(|(caller, callee)| !found.contains_key(callee) && found.contains_key(caller))
            .filter_map(|(caller, callee)| Some((*callee, *found.get(caller)?)))
            .collect();
        if more.is_empty() {
            return found;
        }
        found.extend(more);
    }
}

#[cfg(test)]
mod tests {
    use super::{goes_through, nearest_before};

    /// Which blocks every path to each block goes through, the slow way: those it can't be reached
    /// without.
    fn slowly(successors: &[Vec<usize>], at: usize, head: usize) -> Option<bool> {
        let reached = |without: Option<usize>| {
            let mut seen = vec![false; successors.len()];
            let mut open = if without == Some(0) { Vec::new() } else { vec![0] };
            while let Some(block) = open.pop() {
                if Some(block) != without && !std::mem::replace(&mut seen[block], true) {
                    open.extend(&successors[block]);
                }
            }
            seen[at]
        };
        reached(None).then(|| !reached(Some(head)))
    }

    /// Any way blocks lead to each other, jumps back into the middle of a loop included.
    #[test]
    fn the_blocks_before_each_are_those_it_cant_be_reached_without() {
        let mut state = 7_u64;
        let mut random = |below: usize| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 33).unwrap() % below
        };
        for _ in 0..3000 {
            let count = 1 + random(9);
            let successors: Vec<Vec<usize>> =
                (0..count).map(|_| (0..random(3)).map(|_| random(count)).collect()).collect();
            let mut predecessors = vec![Vec::new(); count];
            for (from, targets) in successors.iter().enumerate() {
                for to in targets {
                    predecessors[*to].push(from);
                }
            }
            let before = nearest_before(&successors, &predecessors);
            for at in 0..count {
                for head in 0..count {
                    if let Some(wanted) = slowly(&successors, at, head) {
                        assert_eq!(
                            goes_through(&before, at, head),
                            wanted,
                            "{head} before {at} in {successors:?}"
                        );
                    }
                }
            }
        }
    }
}
