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

use crate::analysis::{Analysis, visit};
use crate::kinds::Kind;

/// Where locals are let go of before the function leaves.
#[derive(Default)]
pub(crate) struct Dying {
    /// After each instruction, by its block and place in it.
    pub(crate) after: HashMap<(usize, usize), Vec<LocalId>>,
    /// As each block starts: a collection a loop goes through where it is, once a way out of the
    /// loop is taken. A slot let go of on one way to the block and not another is empty or not.
    pub(crate) entering: HashMap<usize, Vec<LocalId>>,
}

/// What stands for a collection that a loop goes through where it is, with the collection: the list
/// of a dict's keys or of an `enumerate`'s pairs, never made, each pair of one, and what's read out
/// of those with no owner of its own. And the locals that something else leans on some other way: read
/// in its place, borrowed from or taken from.
///
/// What's looked into is gone through too, if `owned` says it's the function's to let go of: `bag` for
/// `len(bag.items)`, which is read again as long as `bag.items` is. And so is what a loop reads turn
/// after turn: the list of `for e in world.nums`, or what that was read out of.
pub(crate) fn standing(
    function: &Function,
    known: &Analysis,
    owned: &dyn Fn(usize) -> bool,
) -> (HashMap<usize, LocalId>, BTreeSet<usize>) {
    let mut stands: HashMap<usize, LocalId> =
        known.map_walks.iter().chain(&known.enumerated).map(|(made, held)| (*made, *held)).collect();
    let mut walked: BTreeSet<usize> = stands.values().map(|held| held.0).collect();
    for local in (0..function.locals.len()).map(LocalId) {
        let mut held = local;
        for _ in 0..function.locals.len() {
            let Some(whole) = known.lender(held).or_else(|| known.alias(held)) else { break };
            held = whole;
        }
        if owned(held.0) && (held != local || !known.read_once(local)) {
            walked.insert(held.0);
        }
    }
    // A loop over a local that is another one goes through that one.
    for held in walked.clone() {
        let mut held = LocalId(held);
        while let Some(whole) = known.alias(held).filter(|whole| *whole != held) {
            if stands.insert(held.0, whole).is_some() {
                break;
            }
            walked.insert(whole.0);
            held = whole;
        }
    }
    let whole_of = |stands: &HashMap<usize, LocalId>, local: LocalId| {
        let mut held = local;
        for _ in 0..stands.len() {
            let Some(whole) = stands.get(&held.0) else { break };
            held = *whole;
        }
        (held != local || walked.contains(&local.0)).then_some(held)
    };
    let steps: Vec<(LocalId, Vec<LocalId>)> = function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .flat_map(|inst| {
            let (mut reads, mut writes) = (Vec::new(), Vec::new());
            // An item read with no owner of its own leans on what holds it, not on its key.
            let holder = match &inst.kind {
                InstKind::GetIndex { dest, object, .. } if known.is_borrowed(*dest) => Some(object),
                _ => None,
            };
            visit(
                &inst.kind,
                |operand| {
                    if let Operand::Local(local) = operand
                        && holder.is_none_or(|holder| holder == operand)
                    {
                        reads.push(*local);
                    }
                },
                |local| writes.push(local),
            );
            writes.into_iter().map(move |dest| (dest, reads.clone()))
        })
        .filter(|(dest, _)| {
            known.is_borrowed(*dest)
                || known.is_taken(*dest)
                || known.alias(*dest).is_some()
                || known.unmade.contains(&dest.0)
                || known.enumerated.contains_key(&dest.0)
                || known.map_walks.contains_key(&dest.0)
                || known.walk_items.get(&dest.0).is_some_and(|(_, pair)| *pair)
                || known.pairs.contains_key(&dest.0)
        })
        .collect();
    let mut grown = true;
    while grown {
        grown = false;
        for (dest, reads) in &steps {
            if known.is_taken(*dest) || stands.contains_key(&dest.0) || walked.contains(&dest.0) {
                continue;
            }
            let wholes: BTreeSet<usize> =
                reads.iter().filter_map(|read| whole_of(&stands, *read)).map(|whole| whole.0).collect();
            if let [whole] = wholes.into_iter().collect::<Vec<_>>()[..] {
                stands.insert(dest.0, LocalId(whole));
                grown = true;
            }
        }
    }
    let mut leaned_on = BTreeSet::new();
    let mut lean = |dest: LocalId, read: LocalId| {
        let (theirs, whole) = (whole_of(&stands, dest), whole_of(&stands, read));
        if whole.is_none() || theirs != whole || known.is_taken(dest) {
            leaned_on.insert(read.0);
            leaned_on.extend(whole.map(|whole| whole.0));
        }
    };
    for (dest, reads) in &steps {
        for read in reads {
            lean(*dest, *read);
        }
    }
    for at in 0..function.locals.len() {
        let mut local = LocalId(at);
        while let Some(lender) = known.lender(local) {
            lean(LocalId(at), lender);
            local = lender;
        }
    }
    // What's gone through stands for itself, though nothing else may.
    let stands =
        stands.keys().chain(&walked).filter_map(|at| Some((*at, whole_of(&stands, LocalId(*at))?))).collect();
    (stands, leaned_on)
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
        let mut reads = BTreeSet::new();
        if let Some(Operand::Local(local)) = operand {
            reads.extend(stands.get(&local.0).map(|whole| whole.0).filter(|whole| eligible(*whole)));
            reads.extend(Some(local.0).filter(|local| eligible(*local)));
        }
        reads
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

#[cfg(all(test, not(windows)))]
mod tests {
    use fennec_check::Type;

    use super::*;

    const TYPES: &str = "struct Bag:\n    items: list[int]\n    full = False\n\nstruct Room:\n    bag: Bag\n    name = \"\"\n\ndef fresh(n: int) -> Bag:\n    return Bag(items=[n])\n\ndef mark(ref bag: Bag, n: int):\n    bag.full = n > 3\n\n";

    /// Where the named locals of a function called `go` are let go of before it leaves, as
    /// `name: line`, the line being the one that reads it last, or, after `name, before: `, the
    /// one that a block it isn't read in starts with.
    fn let_go(body: &str) -> Result<Vec<String>, String> {
        let mut said = every_let_go(body)?;
        said.retain(|one| !one.starts_with('_'));
        Ok(said)
    }

    /// [`let_go`], with what the program gave no name to as `_`.
    fn every_let_go(body: &str) -> Result<Vec<String>, String> {
        let source = format!("{TYPES}{body}");
        let mut module = fennec_syntax::parse(&source).map_err(|err| format!("{err:?}"))?;
        let checked = fennec_check::check_and_resolve(&mut module).map_err(|err| format!("{err:?}"))?;
        let program = fennec_ir::lower(&module, &checked);
        let function = program.functions.iter().find(|function| function.name == "go").ok_or("no `go`")?;
        let known = crate::analysis::analyzed_alone(&program, function);
        let named = |local: LocalId| {
            function.locals.get(local.0).and_then(|local| local.name.as_deref()).unwrap_or("_")
        };
        let owned = |at: usize| {
            let holds = function.locals.get(at).is_some_and(|local| {
                matches!(local.ty, Type::List(_) | Type::Dict(..) | Type::Named(_) | Type::Str)
            });
            let local = LocalId(at);
            let looks = known.is_borrowed(local) || known.is_taken(local) || known.alias(local).is_some();
            at >= function.params && holds && !looks
        };
        let (stands, leaned_on) = standing(function, &known, &owned);
        let found = dying(function, &|at| owned(at) && !leaned_on.contains(&at), &stands);
        let line = |block: usize, index: usize| {
            let Some(inst) = function.blocks.get(block).and_then(|block| block.insts.get(index)) else {
                return "an empty block".to_owned();
            };
            let start = inst.span.start as usize;
            let before = source.get(..start).unwrap_or_default().lines().count();
            source.lines().nth(before.saturating_sub(1)).unwrap_or_default().trim().to_owned()
        };
        let after = found.after.iter().flat_map(|(at, locals)| {
            locals.iter().map(|local| format!("{}: {}", named(*local), line(at.0, at.1)))
        });
        let entering = found.entering.iter().flat_map(|(at, locals)| {
            locals.iter().map(|local| format!("{}, before: {}", named(*local), line(*at, 0)))
        });
        let mut said: Vec<String> = after.chain(entering).collect();
        said.sort();
        Ok(said)
    }

    /// A value that's only looked into, a field of it, a field of that or an item's, is let go of
    /// at its last look. It was held until the function left, so once it was put somewhere too, the
    /// next change there copied it whole.
    #[test]
    fn whats_looked_into_goes_at_its_last_look() -> Result<(), String> {
        for (body, gone) in [
            (
                "def go(n: int) -> int:\n    got = fresh(n)\n    seen = len(got.items)\n    return seen + n\n",
                "got: seen = len(got.items)",
            ),
            (
                "def go(n: int) -> int:\n    got = fresh(n)\n    seen = len(got.items)\n    rows = [got]\n    more = n + 1\n    return seen + more + len(rows)\n",
                "got: rows = [got]",
            ),
            (
                "def go(n: int) -> int:\n    room = Room(bag=fresh(n))\n    seen = len(room.bag.items)\n    return seen + n\n",
                "room: seen = len(room.bag.items)",
            ),
            (
                "def go(n: int) -> int:\n    rows = [fresh(n)]\n    seen = len(rows[0].items)\n    return seen + n\n",
                "rows: seen = len(rows[0].items)",
            ),
            (
                "def go(n: int) -> int:\n    got = fresh(n)\n    if got.full: return 1\n    return n\n",
                "got: if got.full: return 1",
            ),
        ] {
            assert!(let_go(body)?.iter().any(|one| one == gone), "{body}{:?}", let_go(body)?);
        }
        Ok(())
    }

    /// One way on that looks no more lets go of it as it starts.
    #[test]
    fn a_way_on_that_looks_no_more_lets_go() -> Result<(), String> {
        let body = "def go(n: int, some: bool) -> int:\n    got = fresh(n)\n    more = n + 1\n    if some: return len(got.items)\n    more_yet = more + n\n    return more_yet\n";
        assert_eq!(let_go(body)?, ["got, before: an empty block", "got: if some: return len(got.items)"]);
        Ok(())
    }

    /// One nothing looks into, only put somewhere whole on one way on, is left to the function's end
    /// on the others: letting go of each as every block starts would be code for nothing.
    #[test]
    fn whats_only_put_somewhere_stays_on_the_other_ways() -> Result<(), String> {
        let body = "def go(n: int, some: bool) -> int:\n    got = fresh(n)\n    more = n + 1\n    if some: return len([got])\n    return more\n";
        assert_eq!(let_go(body)?, ["got: if some: return len([got])"]);
        Ok(())
    }

    /// What a loop reads turn after turn goes as it ends, with a name or without: here the owner the
    /// loop has of `bag.items`.
    #[test]
    fn what_a_loop_holds_without_a_name_goes_as_it_ends() -> Result<(), String> {
        let body = "def go(ref bag: Bag, n: int) -> int:\n    mut seen = 0\n    for item in bag.items:\n        seen += item\n        mark(ref bag, seen)\n    more = n + 1\n    return seen + more\n";
        let gone = every_let_go(body)?;
        assert!(gone.iter().any(|one| one == "_, before: more = n + 1"), "{gone:?}");
        Ok(())
    }

    /// The list a loop goes through, read again each turn, goes as the loop ends.
    #[test]
    fn a_loops_own_list_goes_as_it_ends() -> Result<(), String> {
        let body = "def go(n: int) -> int:\n    got = list(range(n))\n    mut seen = 0\n    for item in got: seen += item\n    more = n + 1\n    return seen + more\n";
        assert_eq!(let_go(body)?, ["got, before: more = n + 1"]);
        Ok(())
    }

    /// An item that's only looked at leans on what holds it, so its key goes at its last read. One
    /// taken out to be changed goes back by its key, which is held.
    #[test]
    fn a_key_goes_unless_an_item_goes_back_by_it() -> Result<(), String> {
        let looked = "def go(rows: dict[str, Bag], n: int) -> int:\n    key = f\"{n}\"\n    seen = len(rows[key].items)\n    return seen + n\n";
        assert_eq!(let_go(looked)?, ["key: seen = len(rows[key].items)"]);
        let changed = "def go(ref rows: dict[str, Bag], n: int) -> int:\n    key = f\"{n}\"\n    rows[key].items.append(n)\n    return n\n";
        assert_eq!(let_go(changed)?, Vec::<String>::new());
        Ok(())
    }
}
