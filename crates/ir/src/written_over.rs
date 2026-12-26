//! A value read out of a place that's written over before anything reads it there again:
//!
//! ```text
//! match world.mode:
//!     case .Many(ref held): held.append(1)
//! ```
//!
//! That reads `world.mode`, reads `held` out of it, changes `held` and puts `.Many(held)` back in
//! `world.mode`. Until then `world.mode` holds the list too, so the change copied it, all of it,
//! each time. Nothing can read what `world.mode` holds from when `held` is read, so it's let go of
//! there: a [`GONE`] value is put in the place, which holds nothing, and `held` is the list's only
//! owner.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use fennec_check::Type;

use crate::costs::insts::{operands, reads, terminator_reads};
use crate::{
    BinOp, Block, FormatPart, Function, Inst, InstKind, Local, LocalId, Operand, Program, Terminator,
};

/// The built-in that gives a value of any type holding nothing, for a place nothing reads before
/// it's written again. A program never comes to read one.
pub const GONE: &str = "value.gone";

/// A place in a function: a local, a field of one, or an item of a list held in either.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    root: LocalId,
    path: Vec<String>,
    index: Option<Operand>,
}

/// What a value of a type holds, for whether to let go of it early.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Held {
    /// Numbers and the like, which cost nothing to copy.
    Plain,
    /// Text, a list, a set or a dict somewhere in it, which a change copies while it has two owners.
    Blocks,
    /// Something whose letting go a program can see, as a generator's is: that goes when it's
    /// written over, as written.
    Seen,
}

/// What each type of a program holds.
struct Holds<'p> {
    fields: HashMap<&'p str, Vec<&'p Type>>,
    /// What each named type looked at so far holds.
    known: RefCell<HashMap<String, Held>>,
}

impl<'p> Holds<'p> {
    fn new(program: &'p Program) -> Self {
        let structs = program.structs.iter().chain(&program.errors).filter(|def| !def.shared);
        let mut fields: HashMap<&str, Vec<&Type>> =
            structs.map(|def| (def.name.as_str(), def.fields.iter().map(|(_, ty)| ty).collect())).collect();
        for def in &program.enums {
            let held = def.cases.iter().flat_map(|case| &case.fields).map(|(_, ty)| ty);
            fields.insert(def.name.as_str(), held.collect());
        }
        Self { fields, known: RefCell::default() }
    }

    fn held(&self, ty: &Type) -> Held {
        let held = self.held_by(ty, &mut HashSet::new());
        if let Type::Named(name) = ty {
            self.known.borrow_mut().insert(name.clone(), held);
        }
        held
    }

    fn held_by<'t>(&self, ty: &'t Type, seen: &mut HashSet<&'t str>) -> Held
    where
        'p: 't,
    {
        let mut most = |held: &[&'t Type], least: Held| {
            held.iter().map(|ty| self.held_by(ty, seen)).fold(least, Ord::max)
        };
        match ty {
            Type::Unit | Type::None | Type::Bool | Type::Int | Type::Float | Type::Sized(_) | Type::Id(_) => {
                Held::Plain
            }
            Type::Str | Type::LiteralStr | Type::Bytes => Held::Blocks,
            Type::List(held) | Type::Set(held) | Type::Table(held) => most(&[held], Held::Blocks),
            Type::Dict(key, value) => most(&[key, value], Held::Blocks),
            Type::Optional(held) | Type::Array(held, _) => most(&[held], Held::Plain),
            Type::Result(value, error) => most(&[value, error], Held::Plain),
            Type::Tuple(held) | Type::Union(held) => most(&held.iter().collect::<Vec<_>>(), Held::Plain),
            Type::Named(name) => {
                if let Some(held) = self.known.borrow().get(name) {
                    return *held;
                }
                match self.fields.get(name.as_str()) {
                    Some(held) if seen.insert(name) => {
                        held.iter().map(|ty| self.held_by(ty, seen)).fold(Held::Plain, Ord::max)
                    }
                    Some(_) => Held::Plain,
                    None => Held::Seen,
                }
            }
            _ => Held::Seen,
        }
    }
}

/// Lets go of what each place holds from where nothing can read it there before it's written over,
/// where something read out of it is changed meanwhile.
pub(crate) fn let_go_of(program: &mut Program, left_out: &HashSet<String>) {
    for (at, (places, _)) in found(program, left_out) {
        if let Some(function) = program.functions.get_mut(at) {
            write_in(function, places);
        }
    }
}

/// The locals read out of a place and changed with nothing else holding what they do, as the place
/// is let go of first: each function's, by its place in the program. No change copies one.
pub(crate) fn alone_when_changed(program: &Program, left_out: &HashSet<String>) -> Vec<(String, LocalId)> {
    let named = |at: usize| program.functions.get(at).map(|function| function.name.clone());
    let found = found(program, left_out).into_iter();
    found.filter_map(|(at, (_, alone))| Some((named(at)?, alone))).flat_map(each_with).collect()
}

fn each_with((function, locals): (String, BTreeSet<LocalId>)) -> Vec<(String, LocalId)> {
    locals.into_iter().map(|local| (function.clone(), local)).collect()
}

/// What's found in each function, by its place in the program.
fn found(program: &Program, left_out: &HashSet<String>) -> Vec<(usize, Found)> {
    let changed_by: HashMap<String, Vec<usize>> = program
        .functions
        .iter()
        .filter(|function| !function.mut_params.is_empty())
        .map(|function| (function.name.clone(), function.mut_params.clone()))
        .collect();
    let holds = Holds::new(program);
    let resumes: HashSet<&str> = program.generators.iter().map(|def| def.resume.as_str()).collect();
    program
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| !left_out.contains(&function.name))
        .map(|(at, function)| {
            (at, to_let_go(function, &holds, &changed_by, resumes.contains(function.name.as_str())))
        })
        .filter(|(_, (places, _))| !places.is_empty())
        .collect()
}

/// Before an instruction: its block, and its place in it, which is after the last at the block's end.
type At = (usize, usize);

/// A place to let go of early, its type and where.
type Gone = (Place, Type, Vec<At>);

/// A function's places to let go of early, and of the locals changed out of one, those no change
/// copies: by each, whatever it was read out of is let go of.
type Found = (Vec<Gone>, BTreeSet<LocalId>);

/// Puts a value that holds nothing in each place where it's let go of.
fn write_in(function: &mut Function, places: Vec<Gone>) {
    let mut written: Vec<(At, Place, LocalId)> = Vec::new();
    for (place, ty, ats) in places {
        let gone = LocalId(function.locals.len());
        function.locals.push(Local { name: None, ty, copied: false });
        written.extend(ats.into_iter().map(|at| (at, place.clone(), gone)));
    }
    // Last first, so those before keep their places.
    written.sort_by_key(|(at, ..)| std::cmp::Reverse(*at));
    for ((block, at), Place { root, path, index }, gone) in written {
        let Some(held) = function.blocks.get_mut(block) else { continue };
        let Some((span, through)) =
            held.insts.get(at).or(held.insts.last()).map(|inst| (inst.span, inst.through.clone()))
        else {
            continue;
        };
        let value = Operand::Local(gone);
        let put = match index {
            Some(index) => InstKind::SetIndex { object: root, path, index, value },
            None if path.is_empty() => InstKind::Copy { dest: root, value },
            None => InstKind::SetField { object: root, path, value },
        };
        let name = GONE.to_owned();
        let made = InstKind::Builtin { dest: Some(gone), name, args: Vec::new(), changes: false };
        let insts = [made, put].map(|kind| Inst { kind, span, through: through.clone() });
        held.insts.splice(at..at, insts);
    }
}

/// The places of `function` to let go of early, each with its type and where.
///
/// In a function that `resumes` a generator, a local that isn't read again before it returns is one
/// too. The backend sees that by itself of a local with one value, but a name changed on the way,
/// as a `ref` case's is, has another out of the generator's block each time it goes on.
fn to_let_go(
    function: &Function,
    holds: &Holds<'_>,
    changed_by: &HashMap<String, Vec<usize>>,
    resumes: bool,
) -> Found {
    let writes = Writes::of(function, resumes);
    let mut places: Vec<(&Place, &Type)> = Vec::new();
    let mut of_root: HashMap<LocalId, Vec<&Place>> = HashMap::new();
    for (place, value, _) in &writes.all {
        let Some(ty) = function.locals.get(value.0).map(|local| &local.ty) else { continue };
        let others = of_root.entry(place.root).or_default();
        if !others.contains(&place) && holds.held(ty) == Held::Blocks {
            others.push(place);
            places.push((place, ty));
        }
    }
    if places.is_empty() {
        return Found::default();
    }
    let looked = Looked::at(function, &writes, changed_by, resumes);
    let (mut alone, mut copied) = (BTreeSet::new(), BTreeSet::new());
    let mut found = Vec::new();
    for (place, ty) in places {
        let Some(taken) = looked.taken_from(place, holds) else { continue };
        let (at, held) = looked.where_let_go(place, &taken, changed_by);
        // One that may have been read out of somewhere else too has that for an owner.
        let only_here = |local: &&LocalId| !held.contains(local) && looked.only_from(**local, &taken.reads);
        let (fine, not) = taken.changed.iter().partition::<Vec<&LocalId>, _>(only_here);
        alone.extend(fine);
        copied.extend(not);
        if !at.is_empty() {
            found.push((place.clone(), ty.clone(), at));
        }
    }
    (found, alone.difference(&copied).copied().collect())
}

fn insts(function: &Function) -> impl Iterator<Item = &Inst> {
    function.blocks.iter().flat_map(|block| &block.insts)
}

/// The places a function writes over whole, each with the local it's given and where.
struct Writes {
    all: Vec<(Place, LocalId, At)>,
    /// Those of each root, by where they are in `all`.
    of: HashMap<LocalId, Vec<usize>>,
}

impl Writes {
    fn of(function: &Function, resumes: bool) -> Self {
        // A local of the function's own is let go of where it's read last without this. What a
        // `ref` parameter holds is the caller's, and one put back somewhere stands for what's there.
        let mut kept: HashSet<LocalId> = function.mut_params.iter().copied().map(LocalId).collect();
        kept.extend(insts(function).filter_map(|inst| match &inst.kind {
            InstKind::SetField { value: Operand::Local(value), .. }
            | InstKind::SetIndex { value: Operand::Local(value), .. } => Some(*value),
            // One whose `ref` case a generator is in, which has a value out of its block too.
            InstKind::GetCaseField { value: Operand::Local(value), .. }
                if resumes && value.0 >= function.params =>
            {
                Some(*value)
            }
            _ => None,
        }));
        let mut writes = Self { all: Vec::new(), of: HashMap::new() };
        for (at, block) in function.blocks.iter().enumerate() {
            for (index, inst) in block.insts.iter().enumerate() {
                if let Some((place, value)) = written(&inst.kind, &kept) {
                    writes.of.entry(place.root).or_default().push(writes.all.len());
                    writes.all.push((place, value, (at, index)));
                }
            }
        }
        writes
    }

    /// Each time `place` is written over: with what, and where.
    fn over<'w>(&'w self, place: &'w Place) -> impl Iterator<Item = (LocalId, At)> + 'w {
        let of_root = self.of.get(&place.root).into_iter().flatten();
        of_root
            .filter_map(|at| self.all.get(*at))
            .filter(move |(to, ..)| to == place)
            .map(|(_, value, at)| (*value, *at))
    }
}

/// The place an instruction writes over whole, with the local it's given. `kept` are the locals
/// that stand for a place of their own.
fn written(inst: &InstKind, kept: &HashSet<LocalId>) -> Option<(Place, LocalId)> {
    let place = |root: LocalId, path: &[String], index: Option<&Operand>| Place {
        root,
        path: path.to_vec(),
        index: index.cloned(),
    };
    match inst {
        InstKind::SetField { object, path, value: Operand::Local(value) } => {
            Some((place(*object, path, None), *value))
        }
        InstKind::SetIndex { object, path, index, value: Operand::Local(value) } => {
            Some((place(*object, path, Some(index)), *value))
        }
        _ => inst.dest().filter(|dest| kept.contains(dest)).map(|dest| (place(dest, &[], None), dest)),
    }
}

/// The locals of a block that `object.field += text` goes by, whose text the backend grows where it
/// is, and those of `object.field += "a" + b` where nothing `b` is read out of could be the text.
fn text_grown_in_a_field(function: &Function, block: &Block) -> Vec<LocalId> {
    let given = |part: &FormatPart| match part {
        FormatPart::Value { value: Operand::Local(part), .. } => {
            part.0 < function.params && !function.mut_params.contains(&part.0)
        }
        _ => true,
    };
    let grown = |read: &Inst, joined: Option<LocalId>, grow: &Inst, put: &Inst| {
        let InstKind::GetField { dest, object: Operand::Local(from), field } = &read.kind else {
            return None;
        };
        let InstKind::Binary { dest: sum, op: BinOp::Add, lhs, rhs } = &grow.kind else { return None };
        let InstKind::SetField { object, path, value } = &put.kind else { return None };
        let text = Operand::Local(*dest);
        let same = sum == dest && *lhs == text && *value == text && object == from;
        let is_text = function.locals.get(dest.0).is_some_and(|local| local.ty == Type::Str);
        let added = joined.is_none_or(|joined| *rhs == Operand::Local(joined));
        (same && is_text && added && *path == [field.clone()]).then_some(*dest)
    };
    let by_one = block.insts.windows(3).filter_map(|insts| {
        let [read, grow, put] = insts else { return None };
        grown(read, None, grow, put)
    });
    let joined = block.insts.windows(4).filter_map(|insts| {
        let [read, join, grow, put] = insts else { return None };
        let InstKind::Format { dest, parts } = &join.kind else { return None };
        if parts.iter().all(given) { grown(read, Some(*dest), grow, put) } else { None }
    });
    by_one.chain(joined).collect()
}

/// How a place stands before an instruction, going back from what comes after.
#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    /// It's written over before anything reads it.
    WrittenOver,
    /// Something may read it.
    Read,
}

/// What a function's instructions do, looked at once for every place, so that each place looks only
/// at the blocks it's in use in: a function can have thousands of both.
struct Looked<'f> {
    function: &'f Function,
    writes: &'f Writes,
    /// Whether it resumes a generator (see [`to_let_go`]).
    resumes: bool,
    /// The blocks that go on to each.
    before: Vec<Vec<usize>>,
    /// The locals read after each block, before they're written again.
    read_later: Vec<HashSet<LocalId>>,
    /// The blocks each local is in use in: named there, or read after.
    in_use: HashMap<LocalId, BTreeSet<usize>>,
    /// The instructions that name each local, by block.
    named: HashMap<LocalId, BTreeMap<usize, Vec<usize>>>,
    /// The blocks that end the function, or that hold a `lock` or a cleanup.
    ends: BTreeSet<usize>,
    /// The instructions that write each local, where it isn't a parameter.
    written_by: HashMap<LocalId, Vec<&'f InstKind>>,
    /// What's read out of each local, all of it or a part, and the instruction that does.
    out_of: HashMap<LocalId, Vec<(LocalId, &'f InstKind)>>,
    /// What each local was read out of.
    from: HashMap<LocalId, Vec<LocalId>>,
    /// The locals whose value is changed where it is.
    changed: HashSet<LocalId>,
    /// Those changed by an instruction that isn't seen to write them, as a call given one by `ref`
    /// does: an index that was moved so names another item after.
    moved: HashSet<LocalId>,
    /// Those text is read to out of a field, added to in and put straight back from, which the
    /// backend does where the text is.
    grown: HashSet<LocalId>,
    /// The locals a change to a place goes by, there and back (see [`crate::ChangedPlace`]), which
    /// the backend takes out and puts back together.
    together: HashSet<LocalId>,
}

/// The locals on the way to a place: how many steps along it each was read at, 1 for `world.modes`
/// on the way to `world.modes[2]`, and 2 for that item.
type Along = BTreeMap<LocalId, usize>;

/// What's read out of a place, where something read out of it is changed.
struct TakenFrom {
    /// Whether the place is a local, whole.
    whole: bool,
    /// The locals on the way to it, and those of them the backend doesn't take out itself.
    along: Along,
    steps: Along,
    /// The locals what's there is read to.
    reads: BTreeSet<LocalId>,
    /// What's changed of what's read out of it.
    changed: BTreeSet<LocalId>,
    /// What's changed, and what that was read out of: the place is let go of only while one of
    /// these is still to be read.
    leading: BTreeSet<LocalId>,
    /// The locals to be done with first, each an owner of what's there.
    waits_for: BTreeSet<LocalId>,
}

impl<'f> Looked<'f> {
    fn at(
        function: &'f Function,
        writes: &'f Writes,
        changed_by: &HashMap<String, Vec<usize>>,
        resumes: bool,
    ) -> Self {
        let mut looked = Self {
            function,
            writes,
            resumes,
            before: vec![Vec::new(); function.blocks.len()],
            read_later: crate::taken::read_later(function),
            in_use: HashMap::new(),
            named: HashMap::new(),
            ends: BTreeSet::new(),
            written_by: HashMap::new(),
            out_of: HashMap::new(),
            from: HashMap::new(),
            changed: insts(function).flat_map(|inst| changed(&inst.kind, changed_by)).collect(),
            moved: insts(function)
                .flat_map(|inst| {
                    let written = inst.kind.dest();
                    changed(&inst.kind, changed_by).into_iter().filter(move |local| Some(*local) != written)
                })
                .collect(),
            grown: HashSet::new(),
            together: HashSet::new(),
        };
        for place in &function.places {
            looked.together.extend(place.read.iter().chain(&place.back).chain([&place.value]));
        }
        for (at, block) in function.blocks.iter().enumerate() {
            for next in block.end.targets() {
                if let Some(ways) = looked.before.get_mut(next.0) {
                    ways.push(at);
                }
            }
            let mut used: HashSet<LocalId> = looked.read_later.get(at).cloned().unwrap_or_default();
            used.extend(terminator_reads(&block.end));
            if matches!(block.end, Terminator::Return(_)) {
                looked.ends.insert(at);
            }
            for (index, inst) in block.insts.iter().enumerate() {
                if locks_or_cleans(&inst.kind) {
                    looked.ends.insert(at);
                }
                let dest = inst.kind.dest();
                let mut names: BTreeSet<LocalId> = reads(&inst.kind).into_iter().chain(dest).collect();
                names.extend(inst_root(&inst.kind));
                for local in names {
                    used.insert(local);
                    looked.named.entry(local).or_default().entry(at).or_default().push(index);
                }
                if let Some(dest) = dest.filter(|dest| dest.0 >= function.params) {
                    looked.written_by.entry(dest).or_default().push(&inst.kind);
                }
                if let Some((dest, from)) = read_out(&inst.kind) {
                    looked.out_of.entry(from).or_default().push((dest, &inst.kind));
                    looked.from.entry(dest).or_default().push(from);
                }
            }
            #[expect(clippy::iter_over_hash_type, reason = "each goes in a set of its own")]
            for local in used {
                looked.in_use.entry(local).or_default().insert(at);
            }
        }
        let times =
            |text: &LocalId| looked.named.get(text).into_iter().flat_map(BTreeMap::values).flatten().count();
        looked.grown = function
            .blocks
            .iter()
            .flat_map(|block| text_grown_in_a_field(function, block))
            .filter(|text| times(text) == 3)
            .collect();
        looked
    }

    /// What's read out of a place, where something read out of it is changed.
    fn taken_from(&self, place: &Place, holds: &Holds<'_>) -> Option<TakenFrom> {
        // Once its index has moved, what's written over is another item.
        if matches!(&place.index, Some(Operand::Local(index)) if self.moved.contains(index)) {
            return None;
        }
        // What's read out of the place, and the steps on the way to it.
        let whole = place.path.is_empty() && place.index.is_none();
        let along = if whole { Along::new() } else { self.steps_towards(place) };
        let steps: Along = along
            .iter()
            .filter(|(local, _)| !self.together.contains(local))
            .map(|(local, along)| (*local, *along))
            .collect();
        let far = place.path.len() + usize::from(place.index.is_some());
        let reads: BTreeSet<LocalId> = if whole {
            BTreeSet::from([place.root])
        } else {
            let there = steps.iter().filter(|(_, along)| **along == far).map(|(local, _)| *local);
            there.filter(|local| !self.grown.contains(local)).collect()
        };
        // One put straight back is taken out and put back by the backend, which costs less, where
        // the local it's in is given nothing else.
        let once = |local: &LocalId| self.written_by.get(local).is_some_and(|by| by.len() == 1);
        let mut over = self.writes.over(place);
        if reads.is_empty() || !whole && over.any(|(value, _)| reads.contains(&value) && once(&value)) {
            return None;
        }
        // What the backend itself takes out of a whole local and puts back works on what's in the
        // local, up to the end: let go of before that, `shelf[1].append(6)` put a `None` back.
        let itself: HashSet<LocalId> = self
            .function
            .places
            .iter()
            .filter(|changed| whole && changed.root == place.root)
            .flat_map(|changed| changed.read.iter().chain(&changed.back).chain([&changed.value]))
            .copied()
            .collect();
        let from_it = self.read_out_of(&reads, &itself);
        let changed: BTreeSet<LocalId> = from_it
            .iter()
            .copied()
            .filter(|local| *local != place.root && self.changed.contains(local))
            .filter(|local| {
                let ty = self.function.locals.get(local.0).map(|local| &local.ty);
                ty.is_some_and(|ty| holds.held(ty) == Held::Blocks)
            })
            .collect();
        if changed.is_empty() {
            return None;
        }
        let mut leading = self.on_the_way_to(&changed, &from_it);
        leading.extend(reads.iter().filter(|local| !whole && !once(local)));
        // While something reads what was there from where it was read to, that's an owner, and the
        // change would copy it. A list the place is in is one too, unless it is when the place is
        // written over anyway, as a loop's is all along. So is a loop's list over what the place is
        // in, which the backend goes through where it is.
        let nearer: BTreeSet<LocalId> = steps
            .iter()
            .filter(|(_, along)| **along != far)
            .map(|(local, _)| *local)
            .chain(self.all_of(place.root).filter(|local| !leading.contains(local)))
            .collect();
        let all_along = self.read_after_written(place, &nearer);
        let waits_for: BTreeSet<LocalId> = reads
            .iter()
            .filter(|local| !whole && once(local))
            .chain(nearer.difference(&all_along))
            .copied()
            .collect();
        Some(TakenFrom { whole, along, steps, reads, changed, leading, waits_for })
    }

    /// Where a place is let go of, and the locals read out of it that are changed somewhere while
    /// it isn't.
    fn where_let_go(
        &self,
        place: &Place,
        taken: &TakenFrom,
        changed_by: &HashMap<String, Vec<usize>>,
    ) -> (Vec<At>, BTreeSet<LocalId>) {
        let after = self.what_comes_after(place);
        let there = Steps { looked: self, place, taken, changed_by };
        let starts = there.at_starts();
        let (mut found, mut held) = (Vec::new(), BTreeSet::new());
        // Whether it's let go of by then, at each block's start and end.
        let mut gone_at: BTreeMap<usize, (bool, bool)> = BTreeMap::new();
        let used: BTreeSet<usize> =
            taken.leading.iter().filter_map(|local| self.in_use.get(local)).flatten().copied().collect();
        let to_change = self.still_to_change(place, taken, &used, changed_by);
        for at in used {
            let Some(block) = self.function.blocks.get(at) else { continue };
            // Whether something read out of the place still holds what's there, before each
            // instruction and at the block's end.
            let mut now = starts.get(&at).cloned().unwrap_or_default();
            let holds_it =
                |now: &BTreeSet<LocalId>| taken.whole || now.iter().any(|step| taken.reads.contains(step));
            let mut read_there = vec![holds_it(&now)];
            for inst in &block.insts {
                there.step(&inst.kind, &mut now);
                read_there.push(holds_it(&now));
            }
            let watched = |local: &LocalId| taken.waits_for.contains(local) || taken.leading.contains(local);
            let mut live = self.live_at_end(at, watched);
            let mut stands =
                at_end(after.get(at).copied().unwrap_or(After::Read), &block.end, place, self.dies(place));
            let mut ahead = to_change.contains(&at);
            let is_gone = |stands: After, ahead: bool, live: &BTreeSet<LocalId>, there: Option<bool>| {
                stands == After::WrittenOver
                    && ahead
                    && there == Some(true)
                    && !live.iter().any(|local| taken.waits_for.contains(local))
                    && live.iter().any(|local| taken.leading.contains(local))
            };
            // From the block's end back to its start.
            let mut next = is_gone(stands, ahead, &live, read_there.pop());
            let at_end = next;
            for (index, inst) in block.insts.iter().enumerate().rev() {
                stands = self.stand_before(&inst.kind, place, stands);
                live_before(&inst.kind, &mut live, watched);
                ahead = self.change_ahead(&inst.kind, place, taken, changed_by, ahead);
                let gone = is_gone(stands, ahead, &live, read_there.pop());
                if next && !gone {
                    found.push((at, index + 1));
                }
                if !gone {
                    held.extend(changed(&inst.kind, changed_by));
                }
                next = gone;
            }
            gone_at.insert(at, (next, at_end));
        }
        for (at, (at_start, _)) in &gone_at {
            let ways = self.before.get(*at).map(Vec::as_slice).unwrap_or_default();
            let gone = |way: &usize| gone_at.get(way).is_some_and(|(_, at_end)| *at_end);
            if *at_start && (ways.is_empty() || !ways.iter().all(gone)) {
                found.push((*at, 0));
            }
        }
        (found, held)
    }

    /// Whether a local can only have been read out of one of `reads`, step by step.
    fn only_from(&self, local: LocalId, reads: &BTreeSet<LocalId>) -> bool {
        let (mut at, mut steps) = (local, 0);
        while !reads.contains(&at) {
            let made = self.written_by.get(&at).map(Vec::as_slice).unwrap_or_default();
            let Some(&[from]) = self.from.get(&at).map(Vec::as_slice) else { return false };
            let grown = |inst: &&InstKind| matches!(inst, InstKind::Binary { .. });
            steps += 1;
            if made.iter().filter(|inst| !grown(inst)).count() != 1 || steps > self.from.len() {
                return false;
            }
            at = from;
        }
        true
    }

    /// The blocks, of those `used`, after which something read out of a place is changed before the
    /// place is written over.
    fn still_to_change(
        &self,
        place: &Place,
        taken: &TakenFrom,
        used: &BTreeSet<usize>,
        changed_by: &HashMap<String, Vec<usize>>,
    ) -> BTreeSet<usize> {
        let (mut starts, mut ends) = (BTreeSet::new(), BTreeSet::new());
        let mut left = used.clone();
        while let Some(at) = left.pop_last() {
            let Some(block) = self.function.blocks.get(at) else { continue };
            let mut ahead = block.end.targets().iter().any(|to| starts.contains(&to.0));
            if ahead {
                ends.insert(at);
            }
            for inst in block.insts.iter().rev() {
                ahead = self.change_ahead(&inst.kind, place, taken, changed_by, ahead);
            }
            if ahead && starts.insert(at) {
                let ways = self.before.get(at).into_iter().flatten();
                left.extend(ways.filter(|way| used.contains(way)));
            }
        }
        ends
    }

    /// Whether something read out of a place is changed before the place is written over, from
    /// before an instruction, given whether it is from after it.
    fn change_ahead(
        &self,
        inst: &InstKind,
        place: &Place,
        taken: &TakenFrom,
        changed_by: &HashMap<String, Vec<usize>>,
        ahead: bool,
    ) -> bool {
        if changed(inst, changed_by).iter().any(|local| taken.changed.contains(local)) {
            return true;
        }
        ahead && self.stand_before(inst, place, After::Read) == After::Read
    }

    /// The locals on the way to a place, those of [`Looked::together`] with them.
    fn steps_towards(&self, place: &Place) -> Along {
        let far = place.path.len() + usize::from(place.index.is_some());
        let mut found = Along::new();
        let mut left = VecDeque::from([(place.root, 0)]);
        while let Some((from, along)) = left.pop_front() {
            for (local, inst) in self.out_of.get(&from).into_iter().flatten() {
                let Some(along) = self.step_from(*local, along, inst, place) else { continue };
                // Only the item or field itself can be in a local given something else later.
                let by = self.written_by.get(local).map_or(0, Vec::len);
                if (by == 1 || by > 1 && along == far) && !found.contains_key(local) {
                    found.insert(*local, along);
                    if *local != place.root {
                        left.push_back((*local, along));
                    }
                }
            }
        }
        found
    }

    /// How many steps along the way to a place an instruction reads to `local`, from one that's
    /// `along` steps there.
    fn step_from(&self, local: LocalId, along: usize, inst: &InstKind, place: &Place) -> Option<usize> {
        let from = read_out(inst)?.1;
        let next = match inst {
            InstKind::GetField { field, .. } => (place.path.get(along) == Some(field)).then_some(along + 1),
            InstKind::GetIndex { index, .. } => {
                let listed = self.function.locals.get(from.0).map(|local| &local.ty);
                // Finding a dict's value again takes a lookup, and one there is known only by its key.
                let list = matches!(listed, Some(Type::List(_) | Type::Array(..)))
                    || self.resumes && matches!(listed, Some(Type::Table(_)));
                (list && along == place.path.len() && place.index.as_ref() == Some(index))
                    .then_some(along + 1)
            }
            // A loop over a list goes through a copy of what it read.
            InstKind::Copy { .. } => (along > 0 && !self.changed.contains(&local)).then_some(along),
            _ => None,
        };
        next.filter(|_| from != local)
    }

    /// The locals given all of another, as a loop's list is.
    fn all_of(&self, root: LocalId) -> impl Iterator<Item = LocalId> {
        let out = self.out_of.get(&root).into_iter().flatten();
        out.filter(|(_, inst)| matches!(inst, InstKind::Copy { .. })).map(|(local, _)| *local)
    }

    /// Every local that may hold part of what `reads` hold, but `not_through` and what's read out of
    /// those alone.
    fn read_out_of(&self, reads: &BTreeSet<LocalId>, not_through: &HashSet<LocalId>) -> BTreeSet<LocalId> {
        let mut found = reads.clone();
        let mut left: Vec<LocalId> = reads.iter().copied().collect();
        while let Some(from) = left.pop() {
            let out = self.out_of.get(&from).into_iter().flatten().map(|(local, _)| *local);
            left.extend(out.filter(|local| !not_through.contains(local) && found.insert(*local)));
        }
        found
    }

    /// `changed`, and the locals among `from_it` that those are read out of.
    fn on_the_way_to(&self, changed: &BTreeSet<LocalId>, from_it: &BTreeSet<LocalId>) -> BTreeSet<LocalId> {
        let mut found = changed.clone();
        let mut left: Vec<LocalId> = changed.iter().copied().collect();
        while let Some(local) = left.pop() {
            let from = self.from.get(&local).into_iter().flatten().copied();
            left.extend(from.filter(|from| from_it.contains(from) && found.insert(*from)));
        }
        found
    }

    /// Those of `among` read after somewhere a place is written over.
    fn read_after_written(&self, place: &Place, among: &BTreeSet<LocalId>) -> BTreeSet<LocalId> {
        let mut read = BTreeSet::new();
        if among.is_empty() {
            return read;
        }
        for (_, (at, index)) in self.writes.over(place) {
            let Some(block) = self.function.blocks.get(at) else { continue };
            let watched = |local: &LocalId| among.contains(local);
            let mut live = self.live_at_end(at, watched);
            for inst in block.insts.iter().skip(index + 1).rev() {
                live_before(&inst.kind, &mut live, watched);
            }
            read.extend(live);
        }
        read
    }

    /// Those of the locals watched that are read by what ends a block, or later.
    fn live_at_end(&self, at: usize, watched: impl Fn(&LocalId) -> bool) -> BTreeSet<LocalId> {
        let later = self.read_later.get(at).into_iter().flatten().copied();
        let end = self.function.blocks.get(at).map(|block| terminator_reads(&block.end)).unwrap_or_default();
        later.chain(end).filter(watched).collect()
    }

    /// Whether a place is a local that nothing reads once the function returns, where that counts.
    fn dies(&self, place: &Place) -> bool {
        self.resumes && place.path.is_empty() && place.index.is_none() && place.root.0 >= self.function.params
    }

    /// How a place stands at the end of each block, by what comes after it.
    fn what_comes_after(&self, place: &Place) -> Vec<After> {
        let blocks = &self.function.blocks;
        // Going round for good, nothing reads it.
        let mut starts = vec![After::WrittenOver; blocks.len()];
        let mut ends = starts.clone();
        let named = self.named.get(&place.root);
        let index = match &place.index {
            Some(Operand::Local(index)) => self.named.get(index),
            _ => None,
        };
        let ended_by = |at: usize| {
            blocks.get(at).is_some_and(|block| terminator_reads(&block.end).contains(&place.root))
        };
        // The blocks that do something with it, as every other leaves it as it's after.
        let mut left: BTreeSet<usize> = self.ends.clone();
        left.extend(named.into_iter().chain(index).flat_map(BTreeMap::keys));
        left.extend(self.in_use.get(&place.root).into_iter().flatten().filter(|at| ended_by(**at)));
        while let Some(at) = left.pop_last() {
            let Some(block) = blocks.get(at) else { continue };
            let read = block.end.targets().iter().any(|next| starts.get(next.0) == Some(&After::Read));
            let end = if read { After::Read } else { After::WrittenOver };
            let mut stands = at_end(end, &block.end, place, self.dies(place));
            if self.ends.contains(&at) || index.is_some_and(|index| index.contains_key(&at)) {
                for inst in block.insts.iter().rev() {
                    stands = self.stand_before(&inst.kind, place, stands);
                }
            } else if let Some(names) = named.and_then(|named| named.get(&at)) {
                for inst in names.iter().rev().filter_map(|index| block.insts.get(*index)) {
                    stands = self.stand_before(&inst.kind, place, stands);
                }
            }
            if let (Some(start), Some(kept)) = (starts.get_mut(at), ends.get_mut(at)) {
                *kept = end;
                if *start != stands {
                    *start = stands;
                    left.extend(self.before.get(at).into_iter().flatten());
                }
            }
        }
        ends
    }

    /// How a place stands before an instruction that `after` comes after.
    fn stand_before(&self, inst: &InstKind, place: &Place, after: After) -> After {
        let root = Operand::Local(place.root);
        let given = operands(inst).contains(&&root);
        let index_written =
            matches!(&place.index, Some(Operand::Local(index)) if inst.dest() == Some(*index));
        match inst {
            InstKind::SetField { value: Operand::Local(value), .. }
            | InstKind::SetIndex { value: Operand::Local(value), .. }
                if self.together.contains(value) && inst_root(inst) == Some(place.root) =>
            {
                After::Read
            }
            _ if locks_or_cleans(inst) => After::Read,
            // A field beside it.
            InstKind::GetField { field, .. }
                if given && !index_written && place.path.first().is_some_and(|first| first != field) =>
            {
                after
            }
            _ if given => After::Read,
            InstKind::SetField { object, path, .. } if *object == place.root => {
                if path.len() <= place.path.len()
                    && !apart(path, &place.path)
                    && (path.len() < place.path.len() || place.index.is_none())
                {
                    // It, or what it's in.
                    After::WrittenOver
                } else if apart(path, &place.path) {
                    after
                } else {
                    After::Read
                }
            }
            InstKind::SetIndex { object, path, index, .. } if *object == place.root => {
                if *path == place.path && place.index.as_ref() == Some(index) {
                    After::WrittenOver
                } else if apart(path, &place.path) {
                    after
                } else {
                    After::Read
                }
            }
            _ if inst.dest() == Some(place.root) => After::WrittenOver,
            _ if index_written || reads(inst).contains(&place.root) => After::Read,
            _ => after,
        }
    }
}

/// What's read after, before an instruction, of the locals watched.
fn live_before(inst: &InstKind, live: &mut BTreeSet<LocalId>, watched: impl Fn(&LocalId) -> bool) {
    if let Some(dest) = inst.dest() {
        live.remove(&dest);
    }
    live.extend(reads(inst).into_iter().filter(watched));
}

/// Follows which of the steps towards a place still hold what's there: an item read before is one
/// that's in its list until another is put in its place.
struct Steps<'l, 'f> {
    looked: &'l Looked<'f>,
    place: &'l Place,
    taken: &'l TakenFrom,
    changed_by: &'l HashMap<String, Vec<usize>>,
}

impl Steps<'_, '_> {
    /// The steps that hold what's there as each block starts, whichever way it was come to, for the
    /// blocks where one does.
    fn at_starts(&self) -> BTreeMap<usize, BTreeSet<LocalId>> {
        // The blocks where each step matters: where it's in use, or something read out of it is.
        let mut matters: BTreeMap<LocalId, BTreeSet<usize>> = BTreeMap::new();
        for step in self.taken.steps.keys() {
            let out = self.looked.read_out_of(&BTreeSet::from([*step]), &HashSet::new());
            let used = out.iter().filter_map(|local| self.looked.in_use.get(local)).flatten();
            matters.insert(*step, used.copied().collect());
        }
        let blocks: BTreeSet<usize> = matters.values().flatten().copied().collect();
        // What holds it as each block ends, once it's known.
        let mut ends: BTreeMap<usize, BTreeSet<LocalId>> = BTreeMap::new();
        let start = |at: usize, ends: &BTreeMap<usize, BTreeSet<LocalId>>| {
            let ways = self.looked.before.get(at).map(Vec::as_slice).unwrap_or_default();
            if at == 0 || ways.iter().any(|way| !blocks.contains(way)) {
                return Some(BTreeSet::new());
            }
            // A way not looked at yet, as from a loop's end, is left till it is.
            let mut held = ways.iter().filter_map(|way| ends.get(way));
            let mut there = held.next()?.clone();
            for other in held {
                there.retain(|step| other.contains(step));
            }
            there.retain(|step| matters.get(step).is_some_and(|used| used.contains(&at)));
            Some(there)
        };
        let mut left = blocks.clone();
        while let Some(at) = left.pop_first() {
            let (Some(block), Some(mut now)) = (self.looked.function.blocks.get(at), start(at, &ends)) else {
                continue;
            };
            for inst in &block.insts {
                self.step(&inst.kind, &mut now);
            }
            if ends.get(&at) != Some(&now) {
                ends.insert(at, now);
                left.extend(block.end.targets().iter().map(|to| to.0).filter(|to| blocks.contains(to)));
            }
        }
        blocks.iter().filter_map(|at| Some((*at, start(*at, &ends)?))).collect()
    }

    /// The steps that still hold what's there, after an instruction.
    fn step(&self, inst: &InstKind, there: &mut BTreeSet<LocalId>) {
        let place = self.place;
        let dest = inst.dest().filter(|dest| self.taken.steps.contains_key(dest));
        if there.is_empty() && dest.is_none() {
            return;
        }
        let writes =
            |local: LocalId| inst.dest() == Some(local) || changed(inst, self.changed_by).contains(&local);
        let moved = matches!(&place.index, Some(Operand::Local(index)) if writes(*index));
        // An item put in a list leaves the list as long as it was, which is all that's asked of one
        // an item was read out of.
        let item_put = matches!(inst, InstKind::SetIndex { object, path, .. }
            if *object == place.root && *path == place.path && place.index.is_some());
        let over = match inst {
            _ if item_put => false,
            InstKind::SetField { object, path, .. } | InstKind::SetIndex { object, path, .. } => {
                *object == place.root && !apart(path, &place.path)
            }
            _ => writes(place.root),
        };
        if over {
            there.clear();
        } else if moved || item_put {
            there.retain(|step| self.taken.steps.get(step) != Some(&(place.path.len() + 1)));
        }
        let Some(dest) = dest else { return };
        let read = read_out(inst).is_some_and(|(_, from)| {
            let along = if from == place.root { Some(0) } else { self.taken.along.get(&from).copied() };
            (from == place.root || there.contains(&from))
                && along.is_some_and(|along| self.looked.step_from(dest, along, inst, place).is_some())
        });
        if read {
            there.insert(dest);
        } else {
            there.remove(&dest);
        }
    }
}

/// Whether an instruction takes or gives back a `lock`, or a cleanup a crash runs: either may read
/// any place.
fn locks_or_cleans(inst: &InstKind) -> bool {
    matches!(
        inst,
        InstKind::Lock { .. }
            | InstKind::Unlock { .. }
            | InstKind::LockAll { .. }
            | InstKind::UnlockAll { .. }
            | InstKind::CrashCleanup { .. }
            | InstKind::CrashCleanupDone { .. }
    )
}

/// The local an instruction reads a part of another out to, or all of it, and that other.
fn read_out(inst: &InstKind) -> Option<(LocalId, LocalId)> {
    match inst {
        InstKind::Copy { dest, value: Operand::Local(from) }
        | InstKind::GetCaseField { dest, value: Operand::Local(from), .. }
        | InstKind::GetTupleItem { dest, value: Operand::Local(from), .. }
        | InstKind::GetSome { dest, value: Operand::Local(from) }
        | InstKind::GetMember { dest, value: Operand::Local(from), .. }
        | InstKind::GetField { dest, object: Operand::Local(from), .. }
        | InstKind::GetIndex { dest, object: Operand::Local(from), .. } => Some((*dest, *from)),
        _ => None,
    }
}

/// The local an instruction sets a field or an item in.
fn inst_root(inst: &InstKind) -> Option<LocalId> {
    match inst {
        InstKind::SetField { object, .. } | InstKind::SetIndex { object, .. } => Some(*object),
        _ => None,
    }
}

/// Whether two paths of fields from a local lead to places with nothing in common.
fn apart(one: &[String], other: &[String]) -> bool {
    one.iter().zip(other).any(|(one, other)| one != other)
}

/// The locals whose value an instruction changes where it is.
fn changed(inst: &InstKind, changed_by: &HashMap<String, Vec<usize>>) -> Vec<LocalId> {
    let local = |value: &Operand| match value {
        Operand::Local(local) => Some(*local),
        _ => None,
    };
    match inst {
        InstKind::SetField { object, .. } | InstKind::SetIndex { object, .. } => vec![*object],
        InstKind::Builtin { args, changes: true, .. } => args.first().and_then(local).into_iter().collect(),
        // Text and lists grow where they are.
        InstKind::Binary { dest, op: BinOp::Add, lhs, .. } if *lhs == Operand::Local(*dest) => vec![*dest],
        InstKind::Call { function, args, .. } => {
            let at = changed_by.get(function).into_iter().flatten();
            at.filter_map(|at| args.get(*at)).filter_map(local).collect()
        }
        // What a function value changes isn't known here.
        InstKind::CallClosure { args, .. } => args.iter().filter_map(local).collect(),
        _ => Vec::new(),
    }
}

/// How a place stands at a block's end, before what ends it.
fn at_end(after: After, end: &Terminator, place: &Place, dies: bool) -> After {
    // A crash leaves nothing to read it: what a `lock` holds is put back as it was.
    match end {
        Terminator::Return(_) if dies && !terminator_reads(end).contains(&place.root) => After::WrittenOver,
        Terminator::Return(_) => After::Read,
        _ if terminator_reads(end).contains(&place.root) => After::Read,
        _ => after,
    }
}

#[cfg(test)]
mod tests {
    use crate::{lower, validate};

    /// What `main` lets go of early: the places it puts a value in that holds nothing, and whether
    /// that's after a print in the same block.
    fn let_go(source: &str) -> Vec<String> {
        let_go_in(source, "main")
    }

    fn let_go_in(source: &str, name: &str) -> Vec<String> {
        let mut module = fennec_syntax::parse(source).unwrap();
        let checked = fennec_check::check_and_resolve(&mut module).unwrap();
        let mut program = lower(&module, &checked);
        assert!(program.not_lowered.is_empty(), "{:?}", program.not_lowered);
        crate::change_in_place(&mut program);
        validate(&program).unwrap();
        let main = program.functions.iter().find(|function| function.name == name).unwrap();
        let mut found = Vec::new();
        for block in &main.blocks {
            let mut prints = 0;
            for pair in block.insts.windows(2) {
                match &pair[0].kind {
                    crate::InstKind::Builtin { name, .. } if name == super::GONE => {}
                    crate::InstKind::Builtin { name, .. } if name == "Stdout.print" => {
                        prints += 1;
                        continue;
                    }
                    _ => continue,
                }
                let place = match &pair[1].kind {
                    crate::InstKind::SetField { path, .. } => path.join("."),
                    crate::InstKind::SetIndex { path, .. } => format!("{}[]", path.join(".")),
                    crate::InstKind::Copy { dest, .. } => {
                        format!("local {}", main.locals[dest.0].name.as_deref().unwrap_or(""))
                    }
                    other => format!("{other:?}"),
                };
                found.push(format!("{place}{}", " after a print".repeat(prints)));
            }
        }
        found
    }

    const WORLD: &str = "enum Mode:\n    Empty\n    Many(held: list[int])\n\nstruct World:\n    mode: Mode\n    modes: list[Mode]\n    nums: list[int]\n    count: int\n\ndef shown(mode: Mode) -> int:\n    match mode:\n        case .Many(held): return len(held)\n        case _: return 0\n\ndef main(stdout: Stdout):\n    mut world = World(.Many([1]), [.Many([2])], [3], 0)\n";

    fn in_world(body: &str) -> Vec<String> {
        let body = body.replace('\n', "\n    ");
        let_go(&format!("{WORLD}    {body}\n    stdout.print(world)\n"))
    }

    #[test]
    fn a_place_written_over_next_is_let_go_of() {
        let case =
            |of: &str| format!("match {of}:\n    case .Many(ref held): held.append(1)\n    case _: pass");
        assert_eq!(in_world(&case("world.mode")), ["mode"]);
        assert_eq!(in_world(&case("world.modes[0]")), ["modes[]"]);
        assert_eq!(
            in_world("mut nums = world.nums\nif world.count > 1:\n    nums.append(1)\nworld.nums = nums"),
            ["nums"]
        );
        // Read once more before the change, it's let go of after that.
        assert_eq!(
            in_world(
                "match world.mode:\n    case .Many(ref held): held.append(shown(world.mode))\n    case _: pass"
            ),
            ["mode"]
        );
    }

    /// Text put straight back once it's added to grows where it is without this, which costs more:
    /// `json` writes each field so. What's added may be read out of the text itself, or not.
    #[test]
    fn text_that_grows_in_a_field_stays() {
        let source = |added: &str| {
            format!(
                "struct Page:\n    text = \"\"\n    first = True\n    def field(ref self, name: str):\n        other = self.text\n        self.text += {added}\n        self.text += \"b\"\n\ndef main(stdout: Stdout):\n    mut page = Page()\n    page.field(\"a\")\n    stdout.print(page.text)\n"
            )
        };
        assert_eq!(let_go_in(&source("\"<\" + name + \">\""), "Page.field"), Vec::<String>::new());
        assert_eq!(let_go_in(&source("\"<\" + name + str(len(name)) + \">\""), "Page.field"), ["text"]);
    }

    /// An item of what an optional holds, changed where it is: the backend takes it out of the
    /// loop's name and puts it back, so that keeps what it holds. Let go of on the way, every
    /// shelf came out as `None`.
    #[test]
    fn what_the_backend_takes_out_and_puts_back_stays() {
        for body in [
            "for ref shelf in shelves:\n        if shelf is not None:\n            ref books = shelf[1]\n            books.append(6)",
            "for ref shelf in shelves:\n        if shelf is not None:\n            shelf[1].append(6)",
        ] {
            let source = format!(
                "def main(stdout: Stdout):\n    mut shelves: list[list[list[int]]?] = [[[1], [2]], None]\n    {body}\n    stdout.print(shelves)\n"
            );
            assert_eq!(let_go(&source), Vec::<String>::new(), "{body}");
        }
    }

    /// A loop's list over what a place is in reads the place too: it's let go of once the loop is
    /// done, and stays where nothing's changed after. Let go of on the way to the loop, which goes
    /// through the list where it is, the loop read what was gone.
    #[test]
    fn a_place_in_a_list_a_loop_goes_through_waits_for_it() {
        let changed = |after: &str| {
            let_go(&format!(
                "def main(stdout: Stdout):\n    mut rows = [[1], [2]]\n    for i in range(len(rows)):\n        \
                 mut row = rows[i]\n        for other in rows: row.append(len(other))\n{after}        \
                 rows[i] = row\n    stdout.print(rows)\n"
            ))
        };
        assert_eq!(changed(""), Vec::<String>::new());
        assert_eq!(changed("        row.append(3)\n"), ["[]"]);
        // One taken before, held under another name, is an owner of its own all along.
        let whole = "mut nums = world.nums\nfor n in world.nums: nums.append(n)\nworld.nums = nums";
        assert_eq!(in_world(whole), Vec::<String>::new());
    }

    /// An index a call is given by `ref` may be another after it: the item it went back to isn't the
    /// one it came from, which was gone from the list for good.
    #[test]
    fn an_item_whose_index_a_call_moves_stays() {
        let changed = |between: &str| {
            let_go(&format!(
                "def moved(ref at: int):\n    at += 1\n\ndef main(stdout: Stdout):\n    mut rows = [[1], [2]]\n    \
                 mut at = 0\n    mut row = rows[at]\n    {between}\n    row.append(3)\n    rows[at] = row\n    \
                 stdout.print(rows, at)\n"
            ))
        };
        assert_eq!(changed("moved(ref at)"), Vec::<String>::new());
        assert_eq!(changed("at += 1"), Vec::<String>::new());
        assert_eq!(changed("stdout.print(at)"), ["[]"]);
    }

    /// A generator that goes on reads what it kept out of its block, so a name has two values. A
    /// loop's item, read again after the `yield`, is let go of in its list, and what a `ref` case is
    /// of once its name is read, as nothing reads it before the function returns.
    #[test]
    fn a_generator_lets_go_of_what_it_reads_again_after_a_yield() {
        let steps = |body: &str| {
            let source = format!(
                "enum Mode:\n    Empty\n    Many(held: list[int])\n\ndef steps(count: int) -> Iterator[int]:\n    {}\n\n\
                 def main(stdout: Stdout):\n    for at in steps(3): stdout.print(at)\n",
                body.replace('\n', "\n    ")
            );
            let_go_in(&source, "steps.resume")
        };
        let after = "for ref row in rows:\n    yield len(row)\n    row.append(1)";
        assert_eq!(steps(&format!("mut rows = [[1], [2]]\n{after}")), ["[]"]);
        // Nothing's changed after it.
        let before = "for ref row in rows:\n    yield 1\n    yield len(row)";
        assert_eq!(steps(&format!("mut rows = [[1], [2]]\n{before}")), Vec::<String>::new());
        let case = "mut mode: Mode = .Many([1])\nfor at in range(count):\n    match mode:\n        \
                    case .Many(ref held):\n            held.append(at)\n            yield len(held)\n            \
                    held.append(at)\n        case .Empty: yield 0";
        // Once before each change.
        assert_eq!(steps(case), ["local mode", "local mode"]);
    }

    /// Read before it's written over, on any way there, a place keeps what it holds till then.
    #[test]
    fn a_place_read_again_first_keeps_its_value() {
        let change = "mut nums = world.nums\nnums.append(1)\n";
        for kept in [
            // Printed after the change, in what it's in or on one way of two.
            format!("{change}stdout.print(world)\nworld.nums = nums"),
            format!("{change}if world.count > 1:\n    stdout.print(world.nums)\nworld.nums = nums"),
            // Never written over on one way of two.
            format!("{change}if world.count > 1:\n    world.nums = nums"),
            // Another owner under another name, so letting go of the place would save no copy.
            format!("old = world.nums\n{change}world.nums = nums\nstdout.print(old)"),
        ] {
            assert_eq!(in_world(&kept), Vec::<String>::new(), "{kept}");
        }
        // Changed again after it's printed, it's let go of between the two.
        let twice = format!("{change}stdout.print(world)\nnums.append(2)\nworld.nums = nums");
        assert_eq!(in_world(&twice), ["nums after a print"]);
    }
}
