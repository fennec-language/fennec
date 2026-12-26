//! Where changing a value may copy it. Copying a collection only bumps a count, and the buffer
//! is copied when one of its holders changes it while another may still read it. So this
//! follows who holds what through a function, and at each change looks for a holder that's
//! read afterwards.
//!
//! A value changed once has its own buffer, so it isn't reported again until it's shared again.
//! What a call gives back is taken to share nothing with what it's passed.

use std::collections::{BTreeSet, HashMap, HashSet};

use fennec_check::Type;
use fennec_syntax::Span;

use super::insts::{dest, local, operands, reads, terminator_reads};
use super::{Cost, Shared as Why, on_the_heap};
use crate::{Function, InstKind, LocalId, Operand};

/// A value, by the local it's in and the fields and items to go through to reach it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    local: usize,
    path: Vec<String>,
}

/// One local holding a value that's also somewhere else, and whether it holds it inside, as an
/// item or a field, rather than as another name for the same value.
type Shared = (usize, Place, bool);
type Held = BTreeSet<Shared>;

/// The program's functions by name, its `shared` types, and its structs' fields by the struct's
/// name.
pub(super) type Known<'k> =
    (&'k HashMap<&'k str, &'k Function>, &'k HashSet<&'k str>, &'k HashMap<String, &'k [(String, Type)]>);

/// How a list's item is written in a path, whichever item it is.
const ITEM: &str = "[]";

/// What holds nothing but a value being passed through: where a temporary read from a place
/// came from. Changing it changes that place, once it's written back.
fn places_of_temporaries(function: &Function) -> HashMap<usize, Place> {
    let mut set_times: HashMap<usize, usize> = HashMap::new();
    let insts = || function.blocks.iter().flat_map(|block| &block.insts);
    for inst in insts() {
        if let Some(id) = dest(&inst.kind) {
            *set_times.entry(id.0).or_default() += 1;
        }
    }
    let temporary = |id: usize| {
        id >= function.params
            && set_times.get(&id) == Some(&1)
            && function.locals.get(id).is_some_and(|local| local.name.is_none() && !local.copied)
    };
    let mut places: HashMap<usize, Place> = HashMap::new();
    for inst in insts() {
        let (id, from, step) = match &inst.kind {
            InstKind::Copy { dest, value } => (dest.0, value, None),
            InstKind::GetField { dest, object, field } => (dest.0, object, Some(field.clone())),
            InstKind::GetIndex { dest, object, .. } => (dest.0, object, Some(ITEM.to_owned())),
            _ => continue,
        };
        let Some(from) = local(from).filter(|_| temporary(id)) else { continue };
        let mut place = places.get(&from.0).cloned().unwrap_or(Place { local: from.0, path: Vec::new() });
        place.path.extend(step);
        places.insert(id, place);
    }
    places
}

/// How each temporary with a place reads in a message: `units[0].tags`. A place ignores which item
/// it's in, since an index could be any item, but a reader needs to see which one was meant.
fn places_as_written(function: &Function, places: &HashMap<usize, Place>) -> HashMap<usize, String> {
    let named = |id: usize| function.locals.get(id).and_then(|local| local.name.as_deref());
    let mut written: HashMap<usize, String> = HashMap::new();
    for inst in function.blocks.iter().flat_map(|block| &block.insts) {
        let (id, from, step) = match &inst.kind {
            InstKind::Copy { dest, value } => (dest.0, value, String::new()),
            InstKind::GetField { dest, object, field } => (dest.0, object, format!(".{field}")),
            InstKind::GetIndex { dest, object, index } => {
                let at = match index {
                    Operand::Int(at) => at.to_string(),
                    Operand::Str(key) => format!("{key:?}"),
                    Operand::Local(at) => named(at.0).unwrap_or("...").to_owned(),
                    _ => "...".to_owned(),
                };
                (dest.0, object, format!("[{at}]"))
            }
            _ => continue,
        };
        let Some(from) = local(from).filter(|_| places.contains_key(&id)) else { continue };
        let start =
            written.get(&from.0).map_or_else(|| named(from.0).unwrap_or("a value").to_owned(), Clone::clone);
        written.insert(id, start + &step);
    }
    written
}

/// Which locals are read after each instruction of each block, and from the start of each block.
fn live_after(function: &Function) -> (Vec<Vec<HashSet<usize>>>, Vec<HashSet<usize>>) {
    let count = function.blocks.len();
    let mut live_in: Vec<HashSet<usize>> = vec![HashSet::new(); count];
    let mut after: Vec<Vec<HashSet<usize>>> = vec![Vec::new(); count];
    let mut changed = true;
    while changed {
        changed = false;
        for (at, block) in function.blocks.iter().enumerate().rev() {
            let targets = block.end.targets();
            let mut live: HashSet<usize> =
                targets.iter().filter_map(|target| live_in.get(target.0)).flatten().copied().collect();
            live.extend(terminator_reads(&block.end).iter().map(|id| id.0));
            let mut each = vec![HashSet::new(); block.insts.len()];
            for (inst, slot) in block.insts.iter().zip(&mut each).rev() {
                slot.clone_from(&live);
                if let Some(id) = dest(&inst.kind) {
                    live.remove(&id.0);
                }
                live.extend(reads(&inst.kind).iter().map(|id| id.0));
            }
            if live_in.get(at) != Some(&live) {
                changed = true;
                if let Some(slot) = live_in.get_mut(at) {
                    *slot = live;
                }
            }
            if let Some(slot) = after.get_mut(at) {
                *slot = each;
            }
        }
    }
    (after, live_in)
}

/// One function's walk through its blocks.
struct Flow<'f> {
    function: &'f Function,
    places: HashMap<usize, Place>,
    written: HashMap<usize, String>,
    live: Vec<Vec<HashSet<usize>>>,
    /// The locals each block leaves that are read after it, with the places temporaries among
    /// them came from.
    left: Vec<HashSet<usize>>,
    /// The parameters that aren't `mut`, which the caller goes on holding.
    callers: HashSet<usize>,
    by_name: &'f HashMap<&'f str, &'f Function>,
    /// The locals that are `shared` handles: another name for the cell, never a holder of what's
    /// in it, so changing what's in the cell doesn't copy it for them.
    handles: HashSet<usize>,
    /// Each struct's fields, by the struct's name, to follow a path through.
    structs: &'f HashMap<String, &'f [(String, Type)]>,
}

impl Flow<'_> {
    fn is_heap(&self, id: usize) -> bool {
        self.function.locals.get(id).is_some_and(|local| holds_heap(&local.ty))
    }

    fn place(&self, id: usize) -> Place {
        self.places.get(&id).cloned().unwrap_or(Place { local: id, path: Vec::new() })
    }

    /// What one step of a path reaches from a value of this type: a field, or an item.
    fn step_type(&self, ty: &Type, step: &str) -> Option<Type> {
        match ty {
            Type::Optional(inner) => self.step_type(inner, step),
            Type::List(item) | Type::Array(item, _) | Type::Set(item) | Type::Table(item) if step == ITEM => {
                Some((**item).clone())
            }
            Type::Dict(_, value) if step == ITEM => Some((**value).clone()),
            Type::Tuple(items) => {
                step.trim_start_matches('_').parse::<usize>().ok().and_then(|at| items.get(at)).cloned()
            }
            Type::Named(_) | Type::Generic(..) => {
                let fields = self.structs.get(&ty.to_string())?;
                fields.iter().find(|(field, _)| field == step).map(|(_, field)| field.clone())
            }
            _ => None,
        }
    }

    /// A place cut short where its path comes back to a type it has gone through, or takes a step
    /// that can't be followed, and whether it was cut: what's left is the place the rest is
    /// somewhere inside. A path joined to another going round a loop, as `node =
    /// node.children[0]` does, would grow each time round, and the walk would never settle. With
    /// no type twice, no path is longer than there are types.
    fn bounded(&self, mut place: Place) -> (Place, bool) {
        let Some(root) = self.function.locals.get(place.local) else { return (place, false) };
        let mut seen = vec![root.ty.clone()];
        for at in 0..place.path.len() {
            let next = seen.last().zip(place.path.get(at)).and_then(|(ty, step)| self.step_type(ty, step));
            match next {
                Some(next) if !seen.contains(&next) => seen.push(next),
                _ => {
                    place.path.truncate(at);
                    return (place, true);
                }
            }
        }
        (place, false)
    }

    /// How a place reads in a message, by the names it goes through.
    fn shown(&self, place: &Place) -> String {
        let name = self.function.locals.get(place.local).and_then(|local| local.name.as_deref());
        let mut shown = name.unwrap_or(super::UNNAMED).to_owned();
        for step in place.path.iter().filter(|step| *step != ITEM) {
            shown.push('.');
            shown.push_str(step);
        }
        shown
    }

    /// Who may still read `place` once it's changed, and why it still holds it. `at` is the
    /// block and instruction doing the change.
    fn still_shared(
        &self,
        held: &Held,
        place: &Place,
        live: &HashSet<usize>,
        at: (usize, usize),
    ) -> Option<Why> {
        let alive = |id: usize| self.callers.contains(&id) || live.contains(&id);
        // Changing what's held copies it while its holder may still read it. Changing a holder
        // copies only what it shares as another name: changing a list doesn't copy its items.
        let (holder, inside) = held.iter().find_map(|(holder, value, inside)| {
            if value.local == place.local
                && place.path.starts_with(&value.path)
                && *holder != place.local
                && !self.handles.contains(holder)
                && alive(*holder)
            {
                return Some((*holder, *inside));
            }
            (*holder == place.local
                && !inside
                && value.local != place.local
                && !self.handles.contains(&value.local)
                && alive(value.local))
            .then_some((value.local, false))
        })?;
        if self.callers.contains(&holder) {
            return Some(Why::Caller);
        }
        let name = self.shown(&Place { local: holder, path: Vec::new() });
        let later = self.next_read(holder, at);
        if inside {
            return Some(Why::PutInto { container: name, later });
        }
        Some(Why::HeldBy { name, later })
    }

    /// Where `id` is next read after instruction `at`, following the blocks that come after.
    fn next_read(&self, id: usize, (block, inst): (usize, usize)) -> Option<Span> {
        let reads_it = |kind: &InstKind| reads(kind).iter().any(|read| read.0 == id);
        let here = self.function.blocks.get(block)?;
        if let Some(found) = here.insts.iter().skip(inst + 1).find(|candidate| reads_it(&candidate.kind)) {
            return Some(found.span);
        }
        let mut seen = HashSet::from([block]);
        let mut next: Vec<usize> = here.end.targets().iter().map(|target| target.0).collect();
        while let Some(at) = next.pop() {
            if !seen.insert(at) {
                continue;
            }
            let Some(found) = self.function.blocks.get(at) else { continue };
            if let Some(found) = found.insts.iter().find(|candidate| reads_it(&candidate.kind)) {
                return Some(found.span);
            }
            next.extend(found.end.targets().iter().map(|target| target.0));
        }
        None
    }

    /// Follows one instruction: what it changes, then what it makes shared.
    fn step(
        &self,
        held: &mut Held,
        kind: &InstKind,
        (live, at): (&HashSet<usize>, (usize, usize)),
    ) -> Option<Cost> {
        let mut cost = None;
        for written in self.written(kind) {
            let place = self.place(written.0);
            if let Some(why) = self.still_shared(held, &place, live, at) {
                let value = self.written.get(&written.0).cloned().unwrap_or_else(|| self.shown(&place));
                cost = Some(Cost::Copy { value, why });
            }
            // Whichever holder changes it, the two don't share it any more. What's held from
            // elsewhere in the same value, like another field, stays shared.
            held.retain(|(holder, value, _)| {
                let changed = value.local == place.local && place.path.starts_with(&value.path);
                let holds_it = *holder == place.local && place.path.is_empty();
                !changed && !holds_it
            });
        }
        if let Some(id) = dest(kind) {
            held.retain(|(holder, value, _)| *holder != id.0 && value.local != id.0);
        }
        for (holder, value, inside) in self.shares(kind) {
            self.share(held, (holder, value), inside);
        }
        cost
    }

    /// The locals an instruction changes in place, buffers and all. Writing a whole field
    /// replaces what's there, so it copies nothing.
    fn written(&self, kind: &InstKind) -> Vec<LocalId> {
        match kind {
            InstKind::SetIndex { object, .. } => vec![*object],
            InstKind::Builtin { args, changes: true, .. } => {
                args.first().and_then(local).into_iter().filter(|id| self.is_heap(id.0)).collect()
            }
            InstKind::Call { function, args, .. } => {
                let mutable = self.by_name.get(function.as_str()).map(|callee| callee.mut_params.as_slice());
                mutable
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|at| args.get(*at).and_then(local))
                    .filter(|id| self.is_heap(id.0))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// The locals that hold another value after an instruction, with that value.
    fn shares(&self, kind: &InstKind) -> Vec<(usize, usize, bool)> {
        let stores = |dest: &LocalId, items: Vec<&Operand>, inside: bool| -> Vec<(usize, usize, bool)> {
            items.into_iter().filter_map(local).map(|item| (dest.0, item.0, inside)).collect()
        };
        match kind {
            // An explicit `copy(...)` is a separate value on purpose.
            InstKind::Copy { dest, .. }
                if self.function.locals.get(dest.0).is_some_and(|local| local.copied) =>
            {
                Vec::new()
            }
            InstKind::Copy { dest, value } if self.is_heap(dest.0) && !self.places.contains_key(&dest.0) => {
                stores(dest, vec![value], false)
            }
            InstKind::Make { dest, .. }
            | InstKind::MakeCase { dest, .. }
            | InstKind::MakeList { dest, .. }
            | InstKind::ConstantList { dest, .. }
            | InstKind::MakeSet { dest, .. }
            | InstKind::MakeDict { dest, .. }
            | InstKind::MakeTuple { dest, .. }
            | InstKind::MakeClosure { dest, .. }
            | InstKind::MakeSome { dest, .. }
            | InstKind::MakeOk { dest, .. } => stores(dest, operands(kind), true),
            InstKind::Builtin { args, changes: true, .. } => {
                let Some(holder) = args.first().and_then(local) else { return Vec::new() };
                args.iter().skip(1).filter_map(local).map(|item| (holder.0, item.0, true)).collect()
            }
            InstKind::SetField { object, value, .. } | InstKind::SetIndex { object, value, .. } => {
                let holder = self.place(object.0).local;
                local(value)
                    .filter(|value| !self.places.contains_key(&value.0))
                    .map(|value| (holder, value.0, true))
                    .into_iter()
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// Records that `holder` holds `value`, and so whatever `value` holds too.
    fn share(&self, held: &mut Held, (holder, value): (usize, usize), inside: bool) {
        if !self.is_heap(value) {
            return;
        }
        let place = self.place(value);
        // Taking part of what another name holds holds only that part: `team = medic.team`
        // holds the unit's `team`, not the whole unit. What's held inside, as an item or a field,
        // is somewhere in the holder, so the part taken may be it or hold it, not a part of it:
        // `first = units[at]`, with a unit put into `units`, holds that unit, not an item of it.
        let inherited: Vec<(Place, bool)> = held
            .iter()
            .filter(|(by, ..)| *by == place.local)
            .map(|(_, value, deeper)| {
                if *deeper {
                    return (value.clone(), true);
                }
                let mut path = value.path.clone();
                path.extend(place.path.iter().cloned());
                let (joined, cut) = self.bounded(Place { local: value.local, path });
                (joined, inside || cut)
            })
            .collect();
        for (value, inside) in std::iter::once((place, inside)).chain(inherited) {
            if value.local != holder {
                held.insert((holder, value, inside));
            }
        }
    }
}

/// Whether a value of this type may hold a shared buffer, directly or inside.
fn holds_heap(ty: &Type) -> bool {
    match ty {
        Type::Optional(inner) => holds_heap(inner),
        Type::Tuple(items) => items.iter().any(holds_heap),
        Type::Named(_) | Type::Generic(..) => true,
        other => on_the_heap(other),
    }
}

/// The places in a function where changing a value may copy it, with how many loops each is
/// in: `depths` has a count for each block.
pub(super) fn copies(function: &Function, known: Known<'_>, depths: &[usize]) -> Vec<(Span, Cost, usize)> {
    let every: Vec<usize> = (0..function.blocks.len()).collect();
    walk(&Flow::of(function, known), &every, depths, None)
}

/// Where a copy in a loop happens each time round: what's still shared when the loop comes
/// back to its start. What was shared before the loop is copied once, the first time.
pub(super) fn every_time(function: &Function, known: Known<'_>) -> HashSet<(u32, u32)> {
    let mut found = HashSet::new();
    let loops = super::loops::bodies(function);
    if loops.is_empty() {
        return found;
    }
    let flow = Flow::of(function, known);
    #[expect(clippy::iter_over_hash_type, reason = "what each loop finds goes in one set, in any order")]
    for (head, body) in loops {
        // Only the loop's own blocks: a loop is entered at its start alone, where nothing is shared
        // yet, so nothing outside it says anything of what's shared inside. Following the whole
        // function for each took the square of how many loops it had.
        let mut body: Vec<usize> = body.into_iter().collect();
        body.sort_unstable();
        let again = walk(&flow, &body, &[], Some(head));
        found.extend(again.into_iter().map(|(span, ..)| (span.start, span.end)));
    }
    found
}

impl<'f> Flow<'f> {
    fn of(function: &'f Function, (by_name, handles, structs): Known<'f>) -> Self {
        // A `shared` handle passed in is the caller's cell itself, not a copy the caller still holds.
        let handle = |at: &usize| {
            let ty = function.locals.get(*at).map(|local| &local.ty);
            matches!(ty, Some(Type::Named(name)) if handles.contains(name.as_str()))
        };
        let places = places_of_temporaries(function);
        let (live, live_in) = live_after(function);
        let left = function.blocks.iter().map(|block| {
            let targets = block.end.targets();
            let read = targets.iter().filter_map(|target| live_in.get(target.0)).flatten();
            read.flat_map(|id| [Some(*id), places.get(id).map(|place| place.local)]).flatten().collect()
        });
        let left = left.collect();
        Flow {
            function,
            written: places_as_written(function, &places),
            places,
            live,
            left,
            callers: (0..function.params)
                .filter(|at| !function.mut_params.contains(at) && !handle(at))
                .collect(),
            by_name,
            handles: (0..function.locals.len()).filter(|at| handle(at)).collect(),
            structs,
        }
    }
}

/// Follows some of a function's `blocks` to where changing a value may copy it. With `fresh`,
/// they're a loop's, and its start, `fresh`, sees only what they share, coming back round.
fn walk(
    flow: &Flow<'_>,
    blocks: &[usize],
    depths: &[usize],
    fresh: Option<usize>,
) -> Vec<(Span, Cost, usize)> {
    let function = flow.function;
    let within = |block: usize| fresh.is_none() || blocks.binary_search(&block).is_ok();
    let mut entry: HashMap<usize, Held> = HashMap::new();
    let mut found = Vec::new();
    let mut changed = true;
    while changed {
        changed = false;
        found.clear();
        for &at in blocks {
            let Some(block) = function.blocks.get(at) else { continue };
            let mut held = entry.get(&at).cloned().unwrap_or_default();
            let live = flow.live.get(at).map_or(&[][..], Vec::as_slice);
            for (index, (inst, live)) in block.insts.iter().zip(live).enumerate() {
                if let Some(cost) = flow.step(&mut held, &inst.kind, (live, (at, index))) {
                    found.push((inst.span, cost, depths.get(at).copied().unwrap_or(0)));
                }
            }
            // What's never read again matters to nothing after: a function that makes one value
            // after another would carry them all to its end.
            let left = flow.left.get(at);
            let kept = |id: usize| flow.callers.contains(&id) || left.is_some_and(|left| left.contains(&id));
            held.retain(|(holder, value, _)| kept(*holder) && kept(value.local));
            for target in block.end.targets().into_iter().filter(|target| within(target.0)) {
                let slot = entry.entry(target.0).or_default();
                let before = slot.len();
                slot.extend(held.iter().cloned());
                changed |= slot.len() != before;
            }
        }
    }
    found
}
