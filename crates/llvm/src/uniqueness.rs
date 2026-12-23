//! Which blocks under a local's fields are known to have no other owner, so a change through
//! them needn't check again. A check makes the block at a field path alone, and that holds
//! until something might give it another owner or put something else there: a read that owns
//! what it reads, a store, or a call that might do either with what it's given.
//!
//! Over the whole program, this works out which parameters each function leaves that way, so a
//! check before a call still holds after it, and which field paths of its `mut` parameters a
//! function changes through, so its callers can see to them once, where they may already know,
//! rather than it checking at every change.

use std::collections::{HashMap, HashSet};

use fennec_check::Type;
use fennec_ir::{Function, InstKind, LocalId, Operand, Program, Terminator};

use crate::analysis::{Analysis, gives_back, visit};

/// A field path from a local: the block it leads to. A step can be a list's item, at the index
/// a local holds (`#3`) or at a number (`#=3`); `#*` stands for any item, in what's unsettled.
pub(crate) type FieldPath = (LocalId, Vec<String>);

/// Any item of a list, in a path.
pub(crate) const ANY_ITEM: &str = "#*";

/// The step to a list's item at this index, if it's one a path can name.
pub(crate) fn item_step(index: &Operand) -> Option<String> {
    match index {
        Operand::Local(local) => Some(format!("#{}", local.0)),
        Operand::Int(number) => Some(format!("#={number}")),
        _ => None,
    }
}

/// Whether a path could go through what another leads to: step for step, each the same, or an item
/// at an index that may be the same one. Two locals can hold one index.
fn leads_to(under: &[String], path: &[String]) -> bool {
    path.len() >= under.len() && under.iter().zip(path).all(|(step, along)| may_be_one(step, along))
}

/// Whether two steps could be the same: only two indexes written as numbers, both counted from the
/// same end, are known apart.
fn may_be_one(step: &str, along: &str) -> bool {
    let number = |step: &str| step.strip_prefix("#=").and_then(|at| at.parse::<i64>().ok());
    if step == along {
        return true;
    }
    match (number(step), number(along)) {
        (Some(one), Some(other)) => (one < 0) != (other < 0),
        _ => step.starts_with('#') && along.starts_with('#'),
    }
}

/// What an instruction may give another owner, or replace.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Unsettled {
    /// What's at the path, and everything under it.
    Under(LocalId, Vec<String>),
    /// Only what's under the path: what's at it was taken out and put back.
    Below(LocalId, Vec<String>),
    /// Anything through an item at the index this local held.
    Index(LocalId),
    /// Anything under any local.
    Everything,
}

impl Unsettled {
    /// Whether a block known alone at this field path might not be any more.
    pub(crate) fn hits(&self, (root, path): &FieldPath) -> bool {
        match self {
            Unsettled::Under(local, under) => local == root && leads_to(under, path),
            Unsettled::Below(local, under) => {
                local == root && path.len() > under.len() && leads_to(under, path)
            }
            Unsettled::Index(index) => {
                let step = format!("#{}", index.0);
                path.contains(&step)
            }
            Unsettled::Everything => true,
        }
    }

    /// Whether this says all that `other` does: any path `other` hits, this hits too, and so
    /// for what a call gives, as [`Unsettled::given`] says it. Only what's under a path is asked,
    /// as nearly every one a summary holds is.
    fn covers(&self, other: &Unsettled) -> bool {
        match (self, other) {
            (Unsettled::Everything, _) => true,
            (Unsettled::Under(local, path), Unsettled::Under(its, along) | Unsettled::Below(its, along)) => {
                local == its
                    && along.len() >= path.len()
                    && path
                        .iter()
                        .zip(along)
                        .all(|(step, along)| step == along || (step == ANY_ITEM && along.starts_with('#')))
            }
            _ => self == other,
        }
    }

    /// This as a function's summary says it of its parameter `at`: no deeper than [`DEEPEST`],
    /// and an item at an index a local of the function holds as any item, which is how its
    /// callers take it.
    fn of_param(self, at: LocalId) -> Unsettled {
        let kept = |path: Vec<String>| {
            let step = |step: String| {
                let of_a_local = step.starts_with('#') && !step.starts_with("#=");
                if of_a_local { ANY_ITEM.to_owned() } else { step }
            };
            path.into_iter().take(DEEPEST).map(step).collect()
        };
        match self {
            Unsettled::Below(_, path) if path.len() <= DEEPEST => Unsettled::Below(at, kept(path)),
            Unsettled::Under(_, path) | Unsettled::Below(_, path) => Unsettled::Under(at, kept(path)),
            other => other,
        }
    }

    /// What this says of a parameter, as said of what a call gives it.
    fn given(&self, known: &Analysis, arg: LocalId) -> Unsettled {
        let (Unsettled::Under(_, path) | Unsettled::Below(_, path)) = self else {
            return Unsettled::Everything;
        };
        let Some((root, mut base)) = reaches(known, arg, 8) else { return Unsettled::Everything };
        base.extend(path.iter().cloned());
        if base.len() > DEEPEST {
            base.truncate(DEEPEST);
            return Unsettled::Under(root, base);
        }
        match self {
            Unsettled::Below(..) => Unsettled::Below(root, base),
            _ => Unsettled::Under(root, base),
        }
    }
}

/// How deep a path a function's summary keeps: what's deeper counts as all of what's this
/// deep, so recursion through fields stops growing it.
const DEEPEST: usize = 4;

/// For each function, what it may give another owner, or replace, under each parameter.
pub(crate) type Summaries<'p> = HashMap<&'p str, Vec<Vec<Unsettled>>>;

/// Where [`unsettled`] finds what a function it calls may unsettle: the whole program's summaries
/// as they're worked out, or a unit's reads of them, which note each one (see `reads`).
pub(crate) trait Callees {
    fn summary(&self, name: &str) -> Option<&[Vec<Unsettled>]>;
}

impl Callees for Summaries<'_> {
    fn summary(&self, name: &str) -> Option<&[Vec<Unsettled>]> {
        self.get(name).map(Vec::as_slice)
    }
}

/// Whether a local's value can be a block, or hold one.
fn counted(function: &Function, local: LocalId) -> bool {
    function
        .locals
        .get(local.0)
        .is_none_or(|held| !matches!(held.ty, Type::Unit | Type::None | Type::Bool | Type::Int | Type::Float))
}

fn counted_operand(function: &Function, operand: &Operand) -> bool {
    match operand {
        Operand::Local(local) => counted(function, *local),
        Operand::Str(_) | Operand::Bytes(_) | Operand::None => true,
        Operand::Int(_) | Operand::Float(_) | Operand::Bool(_) => false,
    }
}

/// Whether a local looks at what another holds, or holds it for a while, without an owner
/// of its own.
fn leans(known: &Analysis, local: LocalId) -> bool {
    known.is_borrowed(local)
        || known.is_taken(local)
        || known.alias(local).is_some()
        || known.item_home(local).is_some()
        || known.path_home(local).is_some()
}

/// Where what a local holds is: itself, if it owns it, or a field path from the local that
/// does. `None` when that isn't known.
fn reaches(known: &Analysis, local: LocalId, depth: usize) -> Option<FieldPath> {
    if !leans(known, local) {
        return Some((local, Vec::new()));
    }
    let deeper = depth.checked_sub(1)?;
    if let Some((home, along)) = known.place_path(local) {
        let (root, mut path) = reaches(known, *home, deeper)?;
        path.extend(along.iter().cloned());
        return Some((root, path));
    }
    if let Some((from, field)) = known.field_of(local) {
        let (root, mut path) = reaches(known, *from, deeper)?;
        path.push(field.clone());
        return Some((root, path));
    }
    if let Some((home, list)) = known.item_home(local) {
        let (root, mut path) = reaches(known, *home, deeper)?;
        path.extend(list.iter().cloned());
        path.push(ANY_ITEM.to_owned());
        return Some((root, path));
    }
    if let Some((home, list, _)) = known.path_home(local) {
        let (root, mut path) = reaches(known, *home, deeper)?;
        path.extend(list.iter().cloned());
        path.push(ANY_ITEM.to_owned());
        return Some((root, path));
    }
    if let Some(whole) = known.alias(local) {
        return reaches(known, whole, deeper);
    }
    if let Some((from, step)) = known.step_into(local) {
        let (root, mut path) = reaches(known, *from, deeper)?;
        path.push(step.clone());
        return Some((root, path));
    }
    reaches(known, known.lender(local)?, deeper)
}

/// The path from a local that owns it to the list a local holds, when it names one list. A list
/// borrowed from an item no path can name is itself: nothing changes it while it's borrowed.
pub(crate) fn list_place(known: &Analysis, local: LocalId) -> Option<FieldPath> {
    let named = reaches(known, local, 8).filter(|(_, path)| !path.iter().any(|step| step == ANY_ITEM));
    named.or_else(|| (known.is_borrowed(local) && !known.is_taken(local)).then(|| (local, Vec::new())))
}

/// What a read that owns what it reads leaves with another owner.
fn owned(function: &Function, known: &Analysis, operand: &Operand, out: &mut Vec<Unsettled>) {
    if let Operand::Local(local) = operand
        && counted(function, *local)
    {
        out.push(
            reaches(known, *local, 8)
                .map_or(Unsettled::Everything, |(root, path)| Unsettled::Under(root, path)),
        );
    }
}

/// Which facts: that a block has no other owner, or that an index is inside a list, which only
/// changing the list's length, replacing it, or writing the index ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tracked {
    Owners,
    Lengths,
}

/// What an instruction may give another owner, or replace, given what each function it calls
/// may do so to under its parameters. For lengths, an owner more changes nothing.
pub(crate) fn unsettled(
    function: &Function,
    known: &Analysis,
    inst: &InstKind,
    (summaries, facts): (&dyn Callees, Tracked),
) -> Vec<Unsettled> {
    let mut out = Vec::new();
    let owned = |function: &Function, known: &Analysis, operand: &Operand, out: &mut Vec<Unsettled>| {
        if facts == Tracked::Owners {
            owned(function, known, operand, out);
        }
    };
    let put_back = |value: &Operand| known.goes_back_to_a_field(value);
    match inst {
        InstKind::SetField { object, path, value } => {
            if counted_operand(function, value) {
                match reaches(known, *object, 8) {
                    Some((root, mut under)) => {
                        under.extend(path.iter().cloned());
                        out.push(if put_back(value) {
                            Unsettled::Below(root, under)
                        } else {
                            Unsettled::Under(root, under)
                        });
                    }
                    None => out.push(Unsettled::Everything),
                }
                if !put_back(value) {
                    owned(function, known, value, &mut out);
                }
            }
        }
        // An item put back where it was taken from is what was there. Another in its place
        // leaves the list as long as it was.
        InstKind::SetIndex { object, path, value, .. } => {
            let item_back = matches!(value, Operand::Local(local)
                if known.item_home(*local).is_some() || known.place_holder(*local).is_some());
            if counted_operand(function, value) && !item_back {
                owned(function, known, value, &mut out);
                match reaches(known, *object, 8) {
                    Some((root, mut under)) => {
                        under.extend(path.iter().cloned());
                        under.push(ANY_ITEM.to_owned());
                        // The index is still inside this list, but another's own items may not
                        // reach as far as the ones it had.
                        out.push(match facts {
                            Tracked::Owners => Unsettled::Under(root, under),
                            Tracked::Lengths => Unsettled::Below(root, under),
                        });
                    }
                    None => out.push(Unsettled::Everything),
                }
            }
        }
        InstKind::GetIndex { dest, object, .. } => {
            if let Operand::Local(object) = object
                && facts == Tracked::Owners
                && counted(function, *dest)
                && !leans(known, *dest)
            {
                match reaches(known, *object, 8) {
                    Some((root, mut path)) => {
                        path.push(ANY_ITEM.to_owned());
                        out.push(Unsettled::Under(root, path));
                    }
                    None => out.push(Unsettled::Everything),
                }
            }
        }
        InstKind::GetField { dest, object, field } => {
            if let Operand::Local(object) = object
                && facts == Tracked::Owners
                && counted(function, *dest)
                && !leans(known, *dest)
            {
                match reaches(known, *object, 8) {
                    Some((root, mut path)) => {
                        path.push(field.clone());
                        out.push(Unsettled::Under(root, path));
                    }
                    None => out.push(Unsettled::Everything),
                }
            }
        }
        InstKind::Format { .. }
        | InstKind::IsNone { .. }
        | InstKind::IsCase { .. }
        | InstKind::IsErr { .. }
        | InstKind::IsError { .. }
        | InstKind::IsMember { .. }
        | InstKind::Binary { .. }
        | InstKind::Unary { .. }
        | InstKind::Constant { .. } => {}
        InstKind::Copy { dest, value } => {
            if !leans(known, *dest) {
                owned(function, known, value, &mut out);
            }
        }
        InstKind::Call { function: callee, args, .. } => {
            let theirs = summaries.summary(callee.as_str());
            // An index it's given to change is a different index from here.
            for arg in args {
                if let Operand::Local(local) = arg
                    && known.is_given_mut(*local)
                {
                    out.push(Unsettled::Index(*local));
                }
            }
            for (position, arg) in args.iter().enumerate() {
                match (theirs.and_then(|params| params.get(position)), arg) {
                    (Some(hits), Operand::Local(local)) => {
                        out.extend(hits.iter().map(|hit| hit.given(known, *local)));
                    }
                    (Some(_), _) => {}
                    (None, Operand::Local(local)) if facts == Tracked::Lengths => {
                        out.push(
                            reaches(known, *local, 8)
                                .map_or(Unsettled::Everything, |(root, path)| Unsettled::Below(root, path)),
                        );
                    }
                    (None, _) => owned(function, known, arg, &mut out),
                }
            }
        }
        InstKind::Builtin { name, args, changes, .. } => {
            let gives = gives_back(name);
            for (position, arg) in args.iter().enumerate() {
                if position > 0 || gives {
                    owned(function, known, arg, &mut out);
                }
            }
            // Changed in place, a list's items can move along or go, and a block inside can be
            // replaced by a bigger one.
            if *changes && let Some(Operand::Local(changed)) = args.first() {
                out.push(
                    reaches(known, *changed, 8)
                        .map_or(Unsettled::Everything, |(root, path)| Unsettled::Below(root, path)),
                );
            }
        }
        other => visit(other, |operand| owned(function, known, operand, &mut out), |_| {}),
    }
    visit(
        inst,
        |_| {},
        |dest| {
            out.push(Unsettled::Under(dest, Vec::new()));
            out.push(Unsettled::Index(dest));
        },
    );
    out
}

/// What a block's end may give another owner: what it hands back.
pub(crate) fn unsettled_by_end(
    function: &Function,
    known: &Analysis,
    end: &Terminator,
    facts: Tracked,
) -> Vec<Unsettled> {
    let mut out = Vec::new();
    if let Terminator::Return(Some(value)) = end
        && facts == Tracked::Owners
    {
        owned(function, known, value, &mut out);
    }
    out
}

/// What each function may give another owner, or replace, under each parameter. Worked out
/// over every function at once, from each doing nothing of the kind, as calls go both ways.
///
/// Each parameter keeps only what nothing else it keeps covers. A few functions that call each
/// other and hold values that hold their own kind, as a parser does, otherwise had thousands of
/// paths each, and the build of a 300-line program spent ten seconds here.
pub(crate) fn summarized<'p>(
    functions: &HashMap<&'p str, &'p Function>,
    analyses: &HashMap<&'p str, std::sync::Arc<Analysis>>,
    facts: Tracked,
) -> Summaries<'p> {
    let mut summaries: Summaries<'p> =
        functions.iter().map(|(name, function)| (*name, vec![Vec::new(); function.params])).collect();
    // The functions a round goes over: after the first, only those that call one whose summary
    // the last round changed.
    let mut round: Vec<&'p str> = functions.keys().copied().collect();
    while !round.is_empty() {
        let mut more = Vec::new();
        for name in round {
            let (Some(function), Some(known)) = (functions.get(name), analyses.get(name)) else { continue };
            more.push((name, found_for_params(function, known, (&summaries, facts))));
        }
        let mut changed = HashSet::new();
        for (name, found) in more {
            for (at, unsettled) in found {
                if let Some(hits) = summaries.get_mut(name).and_then(|params| params.get_mut(at))
                    && !hits.iter().any(|hit| hit.covers(&unsettled))
                {
                    hits.retain(|hit| !unsettled.covers(hit));
                    hits.push(unsettled);
                    changed.insert(name);
                }
            }
        }
        let calls_changed = |function: &Function| {
            function.blocks.iter().flat_map(|block| &block.insts).any(
                |inst| matches!(&inst.kind, InstKind::Call { function, .. } if changed.contains(function.as_str())),
            )
        };
        round =
            functions.iter().filter(|(_, function)| calls_changed(function)).map(|(name, _)| *name).collect();
    }
    summaries
}

/// What a function may give another owner, or replace, under its parameters, given the summaries
/// so far of what it calls: each with the parameter's place, in the function's order.
fn found_for_params(
    function: &Function,
    known: &Analysis,
    (summaries, facts): (&Summaries<'_>, Tracked),
) -> Vec<(usize, Unsettled)> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |hits: Vec<Unsettled>| {
        for unsettled in hits {
            let params = match &unsettled {
                Unsettled::Under(local, _) | Unsettled::Below(local, _) if local.0 < function.params => {
                    local.0..local.0 + 1
                }
                Unsettled::Under(..) | Unsettled::Below(..) | Unsettled::Index(_) => 0..0,
                Unsettled::Everything => 0..function.params,
            };
            for at in params {
                let unsettled = unsettled.clone().of_param(LocalId(at));
                if seen.insert((at, unsettled.clone())) {
                    found.push((at, unsettled));
                }
            }
        }
    };
    for block in &function.blocks {
        for inst in &block.insts {
            add(unsettled(function, known, &inst.kind, (summaries, facts)));
        }
        add(unsettled_by_end(function, known, &block.end, facts));
    }
    found
}

/// Every path from the root to a field path, the root's own included.
fn prefixes(path: &[String]) -> impl Iterator<Item = Vec<String>> + '_ {
    (0..=path.len()).map(|end| path.iter().take(end).cloned().collect())
}

/// The field paths of its `mut` parameters a function changes through, itself or in what it
/// calls, before anything there can say otherwise: those its callers see to, so it needn't.
/// None for a function called any other way than by name, where a call hands it, beside
/// the parameter, something leaning on what's in it, or that may change what a lock holds.
pub(crate) fn needed<'p>(
    program: &'p Program,
    functions: &HashMap<&'p str, &'p Function>,
    analyses: &HashMap<&'p str, std::sync::Arc<Analysis>>,
    under_locks: &HashSet<&'p str>,
) -> HashMap<&'p str, Vec<FieldPath>> {
    let mut needs: HashMap<&str, HashSet<FieldPath>> = HashMap::new();
    #[expect(clippy::iter_over_hash_type, reason = "each function's needs go into its own set")]
    for (name, function) in functions {
        let Some(known) = analyses.get(name) else { continue };
        let mut found = HashSet::new();
        let mutable = |local: LocalId| function.mut_params.contains(&local.0) && local.0 < function.params;
        for inst in function.blocks.iter().flat_map(|block| &block.insts) {
            let mut paths: Vec<(LocalId, &[String])> = Vec::new();
            match &inst.kind {
                InstKind::SetIndex { object, path, .. } => paths.push((*object, path)),
                InstKind::SetField { object, path, .. } => {
                    paths.push((*object, path.split_last().map_or(&[][..], |(_, rest)| rest)));
                }
                InstKind::GetIndex { dest, .. } => {
                    if let Some((home, path)) = known.item_home(*dest) {
                        paths.push((*home, path));
                    }
                }
                _ => {}
            }
            for (root, path) in paths {
                if mutable(root) {
                    found.extend(prefixes(path).map(|prefix| (root, prefix)));
                }
            }
        }
        needs.insert(name, found);
    }
    // What a callee needs of a parameter, its caller needs of what it passes there.
    loop {
        let mut more = Vec::new();
        #[expect(
            clippy::iter_over_hash_type,
            reason = "a round reads what the last one left and only adds to sets, so it settles the same in any order"
        )]
        for (name, function) in functions {
            for inst in function.blocks.iter().flat_map(|block| &block.insts) {
                let InstKind::Call { function: callee, args, .. } = &inst.kind else { continue };
                let Some(theirs) = needs.get(callee.as_str()) else { continue };
                #[expect(
                    clippy::iter_over_hash_type,
                    reason = "what's found goes into a list only added to sets"
                )]
                for (param, path) in theirs {
                    if let Some(Operand::Local(local)) = args.get(param.0)
                        && function.mut_params.contains(&local.0)
                        && local.0 < function.params
                        && needs.get(name).is_none_or(|mine| !mine.contains(&(*local, path.clone())))
                    {
                        more.push((*name, (*local, path.clone())));
                    }
                }
            }
        }
        if more.is_empty() {
            break;
        }
        for (name, path) in more {
            needs.entry(name).or_default().insert(path);
        }
    }
    // Only a call by name can see to what's needed. And one that may change what a lock's log
    // marked has nothing seen to for it: making a marked block alone copies all of it, where the
    // function asking the log at each change leaves it where it is.
    let mut other_ways: HashSet<&str> = HashSet::from(["main"]);
    other_ways.extend(under_locks.iter().copied());
    for def in &program.generators {
        other_ways.insert(def.name.as_str());
        other_ways.insert(def.resume.as_str());
        other_ways.extend(def.abandon.as_deref());
    }
    for function in &program.constants {
        other_ways.insert(function.name.as_str());
    }
    #[expect(clippy::iter_over_hash_type, reason = "what's found goes into a set")]
    for (name, function) in functions {
        let Some(known) = analyses.get(name) else { continue };
        for inst in function.blocks.iter().flat_map(|block| &block.insts) {
            match &inst.kind {
                InstKind::MakeClosure { function: made, .. } => {
                    other_ways.insert(made.as_str());
                }
                InstKind::Call { function: callee, args, .. } => {
                    // What leans on a `mut` argument's insides could see it change unchecked.
                    let Some(target) = functions.get(callee.as_str()) else { continue };
                    for &param in &target.mut_params {
                        let Some(Operand::Local(given)) = args.get(param) else { continue };
                        let clash = args.iter().enumerate().any(|(position, arg)| {
                            position != param
                                && matches!(arg, Operand::Local(other)
                                    if counted(function, *other) && (other == given || leans(known, *other)))
                        });
                        if clash {
                            other_ways.insert(callee.as_str());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    needs
        .into_iter()
        .map(|(name, paths)| {
            let mut paths: Vec<FieldPath> =
                if other_ways.contains(name) { Vec::new() } else { paths.into_iter().collect() };
            paths.sort();
            (name, paths)
        })
        .collect()
}

/// The blocks a block's successors are.
fn after(function: &Function, at: usize) -> Vec<usize> {
    function
        .blocks
        .get(at)
        .map_or_else(Vec::new, |block| block.end.targets().iter().map(|next| next.0).collect())
}

/// The order to write blocks in so each comes after every block leading to it, but for the
/// ways back round loops: from the start, each after what it comes from. Blocks nothing leads
/// to go last.
pub(crate) fn written_order(function: &Function) -> Vec<usize> {
    let count = function.blocks.len();
    let mut seen = vec![false; count];
    let mut finished = Vec::with_capacity(count);
    let mut stack: Vec<(usize, usize)> = Vec::new();
    if let Some(start) = seen.first_mut() {
        *start = true;
        stack.push((0, 0));
    }
    while let Some((block, next)) = stack.pop() {
        let targets = after(function, block);
        if let Some(target) = targets.get(next) {
            stack.push((block, next + 1));
            if let Some(slot) = seen.get_mut(*target)
                && !*slot
            {
                *slot = true;
                stack.push((*target, 0));
            }
        } else {
            finished.push(block);
        }
    }
    finished.reverse();
    finished.extend((0..count).filter(|block| !seen.get(*block).copied().unwrap_or(true)));
    finished
}

/// What's known alone coming into a block: what every way in leaves known, a way in being a
/// block written already, or a way back round a loop through here that nothing in the loop
/// unsettles, when the loop has no other way in.
pub(crate) fn coming_in(
    function: &Function,
    known: &Analysis,
    summaries: (&dyn Callees, Tracked),
    (at, before, done): (usize, &HashMap<usize, Vec<usize>>, &HashSet<usize>),
    (on_entry, left): (&[FieldPath], &HashMap<usize, Vec<FieldPath>>),
) -> Vec<FieldPath> {
    let ways_in = before.get(&at).map_or(&[][..], Vec::as_slice);
    let mut sides: Vec<&[FieldPath]> = Vec::new();
    if at == 0 {
        sides.push(on_entry);
    }
    let mut back = false;
    for from in ways_in {
        if done.contains(from) {
            sides.push(left.get(from).map_or(&[][..], Vec::as_slice));
        } else {
            back = true;
        }
    }
    let Some((first, rest)) = sides.split_first() else { return Vec::new() };
    let mut kept: Vec<FieldPath> =
        first.iter().filter(|path| rest.iter().all(|side| side.contains(path))).cloned().collect();
    if !back || kept.is_empty() {
        return kept;
    }
    // The loop: what's reached from here and gets back here.
    let mut reached = HashSet::from([at]);
    let mut todo = vec![at];
    while let Some(block) = todo.pop() {
        for next in after(function, block) {
            if reached.insert(next) {
                todo.push(next);
            }
        }
    }
    let mut returns = HashSet::from([at]);
    let mut todo = vec![at];
    while let Some(block) = todo.pop() {
        for from in before.get(&block).map_or(&[][..], Vec::as_slice) {
            if reached.contains(from) && returns.insert(*from) {
                todo.push(*from);
            }
        }
    }
    let one_way_in = ways_in.iter().all(|from| done.contains(from) || returns.contains(from))
        && returns.iter().filter(|block| **block != at).all(|block| {
            before.get(block).is_none_or(|froms| froms.iter().all(|from| returns.contains(from)))
        });
    if !one_way_in {
        return Vec::new();
    }
    #[expect(
        clippy::iter_over_hash_type,
        reason = "each block only drops paths, so what's left is the same in any order"
    )]
    for block in &returns {
        let Some(insts) = function.blocks.get(*block).map(|block| &block.insts) else { continue };
        for inst in insts {
            let hit = unsettled(function, known, &inst.kind, summaries);
            kept.retain(|path| !hit.iter().any(|unsettled| unsettled.hits(path)));
        }
    }
    kept
}
