//! Generators that are passed around, as state machines. A yield function's body is lowered as
//! usual, then each `yield` becomes a place to stop: what's needed afterward goes into the
//! generator's block, and resuming puts it back and carries on from there.
//!
//! So a yield function `g` makes two functions. `g` makes the block. `g.resume` takes the block
//! and gives back whether there's another item, which is in the block's item slot.

use std::collections::{BTreeSet, HashMap};

use fennec_check::Type;
use fennec_syntax::{BinOp, Expr, ExprKind, FnDef, Span, Stmt, StmtKind};

use super::generics::FunctionInstance;
use super::lists::Over;
use super::places::Leaving;
use super::{Context, Loop, Lowered, Lowering, Tail};
use crate::costs::{inst_reads, terminator_reads};
use crate::{Function, GeneratorDef, Inst, InstKind, Local, LocalId, Operand, Terminator, slot};

/// A `yield` in a body being lowered: the block it ends, what it gives, and what comes next.
pub(super) struct Yield {
    block: crate::BlockId,
    value: Operand,
    next: crate::BlockId,
    /// Whether `intrinsics.abandoning()` is asked right after it: a `with` source's block is open
    /// here, and a generator let go here goes on once more, told to leave, so the source's cleanup
    /// runs.
    abandonable: bool,
}

/// What a yield function being lowered knows.
pub(super) struct Generating {
    item: Type,
    yields: Vec<Yield>,
    /// What `intrinsics.abandoning()` reads: set where the generator goes on, and true only when
    /// it was let go and goes on just to leave.
    abandoning: Option<LocalId>,
}

/// Where a generator can go on from: its `pc`, the block, what it kept, by slot, whether it goes
/// on there to leave, and the crash cleanups marked there, outermost first.
type Place = (i64, crate::BlockId, Vec<(LocalId, usize)>, bool, Vec<LocalId>);

/// What a generator's `pc` holds when it isn't where to go on from.
const FINISHED: i64 = -1;
const RUNNING: i64 = -2;
const FAILED: i64 = slot::FAILED;

/// The `pc` that has a generator let go at its `yield` numbered `pc` go on there just to leave.
fn leaving_from(pc: i64) -> i64 {
    FAILED - pc
}

/// A generator's type's item, and the error it can fail with, from what its call gives back.
fn parts(returns: &Type) -> Lowered<(Type, Option<Type>)> {
    match returns {
        Type::Iterator(item, _) => Ok(((**item).clone(), None)),
        Type::Result(ok, error) => match &**ok {
            Type::Iterator(item, _) => Ok(((**item).clone(), Some((**error).clone()))),
            other => Err(format!("it's a generator giving back {other}")),
        },
        other => Err(format!("it's a generator giving back {other}")),
    }
}

/// The name of the function that resumes a generator.
/// The help under the error for a generator used twice.
const USED_ONCE: &str = "a generator can be used once: `list(...)` keeps its items to use again";

pub(super) fn resume_name(generator: &str) -> String {
    format!("{generator}.resume")
}

impl<'a> Lowering<'a> {
    /// A yield function, as the function that makes its block and the one that resumes it.
    pub(super) fn generator(
        instance: &FunctionInstance,
        def: &FnDef,
        context: &'a Context<'a>,
        around: super::closures::Around<'_>,
        signature: &fennec_check::Signature,
    ) -> Lowered<Vec<Function>> {
        let captures = around.held;
        let (item, error) = parts(&signature.returns)?;
        let body = context.signatures.types().body(&instance.base).ok_or("it has no types")?;
        let returns = error.map_or(Type::Unit, |error| Type::Result(Box::new(Type::Unit), Box::new(error)));
        let (stmts, apart) = super::own_apart(def, body, (captures, None), &signature.params)?;
        let mut lowering = Lowering::new(instance, context, body, returns);
        lowering.begin_generator(item);
        lowering.nested_direct = around.by_name.to_vec();
        let mut params = Vec::new();
        for (name, ty) in captures {
            params.push(lowering.declare(&super::declared_as(name, &apart), ty.clone()));
        }
        for param in &signature.params {
            if param.is_mut {
                return Err("a generator has a `ref` parameter".to_owned());
            }
            params.push(lowering.declare(&super::declared_as(&param.name, &apart), param.ty.clone()));
        }
        lowering.stmts(&stmts, Tail::Drop)?;
        lowering.end_function(def.span)?;
        lowering.finish_generator(&params, &signature.returns, def.span)
    }

    /// Starts lowering a generator: its block is the first local, and the first block is left
    /// for choosing where to go on from.
    pub(super) fn begin_generator(&mut self, item: Type) {
        self.declare("\0self", Type::iterator(item.clone()));
        self.generating = Some(Generating { item, yields: Vec::new(), abandoning: None });
        let body = self.new_block();
        self.finish(Terminator::Jump(body));
        self.current = body;
    }

    /// `yield value`: stops here, to go on from the next block.
    pub(super) fn yield_value(&mut self, value: &Expr, span: Span) -> Lowered<()> {
        let item = self.generating.as_ref().ok_or("it has `yield` outside a generator")?.item.clone();
        if self.leaving.iter().any(|entered| matches!(entered, Leaving::Unlock { .. })) {
            return Err("it yields while a `with` block holds a lock".into());
        }
        let lowered = self.expr(value)?;
        let lowered = self.coerce(lowered, &item, span)?;
        self.yield_operand(lowered, span)
    }

    pub(super) fn yield_operand(&mut self, value: Operand, span: Span) -> Lowered<()> {
        let waiting = self.put_back_to_wait(span)?;
        let block = self.current;
        let next = self.new_block();
        self.finish(Terminator::Jump(next));
        self.current = next;
        if let Some(generating) = &mut self.generating {
            generating.yields.push(Yield { block, value, next, abandonable: false });
        }
        self.read_after_waiting(&waiting, span)
    }

    /// `intrinsics.abandoning()`, asked right after a `yield` inside a `with` source's block:
    /// whether the generator was let go there, and goes on only to leave. Outside a generator,
    /// nothing can let it go, so it's false.
    pub(super) fn abandoning(&mut self, dest: LocalId, span: Span) -> Lowered<()> {
        let Some(asked) = self.generating.as_ref().map(|generating| generating.abandoning) else {
            self.emit(InstKind::Copy { dest, value: Operand::Bool(false) }, span);
            return Ok(());
        };
        let flag = match asked {
            Some(flag) => flag,
            None => self.temporary(Type::Bool),
        };
        let generating = self.generating.as_mut().ok_or("a generator with nothing yielded")?;
        generating.abandoning = Some(flag);
        let stop = generating.yields.last_mut().ok_or("it asks whether it's let go before a `yield`")?;
        stop.abandonable = true;
        self.emit(InstKind::Copy { dest, value: Operand::Local(flag) }, span);
        Ok(())
    }

    /// Turns the finished body into the function that resumes it, and adds the one that makes
    /// the block. `params` are what the block starts with, and `returns` is what the call gives.
    pub(super) fn finish_generator(
        mut self,
        params: &[LocalId],
        returns: &Type,
        span: Span,
    ) -> Lowered<Vec<Function>> {
        let generating = self.generating.take().ok_or("a generator with nothing yielded")?;
        let name = self.name.clone();
        // What it fails with is what it was lowered to pass up: a yield function's error, or a
        // kept generator's, whose call gives back the generator itself.
        let failure = match &self.returns {
            Type::Result(_, error) => Some((**error).clone()),
            _ => None,
        };
        // What each `yield` gives back is read there, so a value read nowhere else, like a name
        // the generator was given, is kept across every stop too.
        let live = self.live_in(&generating.yields);
        let live_at = |block: crate::BlockId| live.get(block.0).cloned().unwrap_or_default();
        let body = crate::BlockId(1);
        // The first local is the block itself, which is always there.
        let mut saved: BTreeSet<LocalId> = live_at(body);
        for stop in &generating.yields {
            saved.extend(live_at(stop.next));
        }
        saved.remove(&LocalId(0));
        // Where it goes on says whether it's leaving, so that isn't kept.
        if let Some(flag) = generating.abandoning {
            saved.remove(&flag);
        }
        let slots: HashMap<LocalId, usize> =
            saved.iter().enumerate().map(|(at, local)| (*local, slot::LOCALS + at)).collect();
        let types: Vec<Type> = saved.iter().map(|local| self.local_type(*local)).collect();
        let saved_at = |block: crate::BlockId| -> Vec<(LocalId, usize)> {
            live_at(block)
                .into_iter()
                .filter_map(|local| slots.get(&local).map(|slot| (local, *slot)))
                .collect()
        };
        let abandon = abandon_function(&name, &generating, failure.clone(), span);
        let marked = self.marked_at_yields(&generating.yields);
        let mut places = vec![(0, body, saved_at(body), false, Vec::new())];
        for (at, stop) in generating.yields.iter().enumerate() {
            let pc = i64::try_from(at).map_err(|_| "too many yields")? + 1;
            let kept = saved_at(stop.next);
            // A cleanup's closure is kept across the stop: it's read where its block ends.
            let marks: Vec<LocalId> = marked
                .get(at)
                .into_iter()
                .flatten()
                .copied()
                .filter(|cleanup| kept.iter().any(|(local, _)| local == cleanup))
                .collect();
            self.stop_here(stop, pc, &kept, span);
            places.push((pc, stop.next, kept.clone(), false, marks.clone()));
            if stop.abandonable {
                places.push((leaving_from(pc), stop.next, kept, true, marks));
            }
        }
        self.finish_returns(span);
        self.choose_where_to_go_on(&places, generating.abandoning, span);
        self.returns = Type::Bool;
        self.counts.clear();
        // One changed with no `yield` on the way is read out and put back in one go, as in any
        // function. What's kept across one is in its slot meanwhile, so that isn't.
        self.places.retain(|place| {
            let mut on_the_way = place.read.iter().chain(&place.back).chain([&place.value]);
            !on_the_way.any(|local| slots.contains_key(local))
        });
        let context = self.context;
        let mut functions = self.finished(1, Vec::new());
        if let Some(resume) = functions.first_mut() {
            resume.name = resume_name(&name);
        }
        let maker = make_block_function(&name, params, &slots, (returns, &types), &functions, span);
        context.generator_defs.borrow_mut().push(GeneratorDef {
            name: name.clone(),
            item: generating.item,
            slots: types,
            resume: resume_name(&name),
            abandon: abandon.as_ref().map(|function| function.name.clone()),
            failure,
        });
        functions.extend(abandon);
        functions.insert(0, maker);
        Ok(functions)
    }

    /// The crash cleanups marked where each `yield` stops, outermost first: a `with` source's
    /// `lend x except:`, whose block is open there on every way in. What marks one is the resume's
    /// own, and a resume starts with none marked, so each place the generator goes on from marks
    /// these again. Otherwise a crash or a stop after the first `yield`, while it waits on a
    /// channel say, would skip the cleanup.
    fn marked_at_yields(&self, yields: &[Yield]) -> Vec<Vec<LocalId>> {
        // What's marked as each block starts, on every way in. `None` is a block not yet reached.
        let mut marked: Vec<Option<Vec<LocalId>>> = vec![None; self.blocks.len()];
        for start in marked.iter_mut().take(2) {
            *start = Some(Vec::new());
        }
        let after = |at: usize, marked: &[Option<Vec<LocalId>>]| -> Option<Vec<LocalId>> {
            let mut here = marked.get(at)?.clone()?;
            for inst in self.blocks.get(at).into_iter().flat_map(|block| &block.insts) {
                match &inst.kind {
                    InstKind::CrashCleanup { cleanup: Operand::Local(local), .. }
                        if !here.contains(local) =>
                    {
                        here.push(*local);
                    }
                    InstKind::CrashCleanupDone { cleanup: Operand::Local(local) } => {
                        here.retain(|held| held != local);
                    }
                    _ => {}
                }
            }
            Some(here)
        };
        loop {
            let mut changed = false;
            for at in 0..self.blocks.len() {
                let Some(out) = after(at, &marked) else { continue };
                let targets =
                    self.blocks.get(at).and_then(|block| block.end.as_ref()).map(Terminator::targets);
                for target in targets.into_iter().flatten() {
                    let Some(slot) = marked.get_mut(target.0) else { continue };
                    let joined = match slot {
                        None => out.clone(),
                        Some(before) => before.iter().copied().filter(|held| out.contains(held)).collect(),
                    };
                    if slot.as_ref() != Some(&joined) {
                        *slot = Some(joined);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        yields.iter().map(|stop| after(stop.block.0, &marked).unwrap_or_default()).collect()
    }

    /// Which locals each block needs from before it.
    fn live_in(&self, yields: &[Yield]) -> Vec<BTreeSet<LocalId>> {
        let yielded: HashMap<usize, &Operand> =
            yields.iter().map(|stop| (stop.block.0, &stop.value)).collect();
        let mut live: Vec<BTreeSet<LocalId>> = vec![BTreeSet::new(); self.blocks.len()];
        loop {
            let mut changed = false;
            for (at, block) in self.blocks.iter().enumerate().rev() {
                let mut here: BTreeSet<LocalId> = BTreeSet::new();
                if let Some(end) = &block.end {
                    for target in end.targets() {
                        here.extend(live.get(target.0).into_iter().flatten().copied());
                    }
                    here.extend(terminator_reads(end));
                }
                if let Some(Operand::Local(local)) = yielded.get(&at) {
                    here.insert(*local);
                }
                for inst in block.insts.iter().rev() {
                    if let Some(dest) = inst.kind.dest() {
                        here.remove(&dest);
                    }
                    here.extend(inst_reads(&inst.kind));
                }
                if live.get(at) != Some(&here)
                    && let Some(slot) = live.get_mut(at)
                {
                    *slot = here;
                    changed = true;
                }
            }
            if !changed {
                return live;
            }
        }
    }

    fn set_slot(&mut self, at: usize, value: Operand, span: Span) {
        let generator = Operand::Local(LocalId(0));
        self.emit(InstKind::SetSlot { generator, slot: at, value }, span);
    }

    /// Ends a block at a `yield`: keeps the item and what's needed later, and says there's one.
    fn stop_here(&mut self, stop: &Yield, pc: i64, saved: &[(LocalId, usize)], span: Span) {
        self.current = stop.block;
        if let Some(block) = self.blocks.get_mut(stop.block.0) {
            block.end = None;
        }
        self.set_slot(slot::ITEM, stop.value.clone(), span);
        for (local, at) in saved {
            self.set_slot(*at, Operand::Local(*local), span);
        }
        self.set_slot(slot::PC, Operand::Int(pc), span);
        self.finish(Terminator::Return(Some(Operand::Bool(true))));
    }

    /// Makes each way out of the body say there's nothing more.
    fn finish_returns(&mut self, span: Span) {
        for at in 0..self.blocks.len() {
            let block = crate::BlockId(at);
            let end = self.blocks.get(at).and_then(|open| open.end.clone());
            let Some(Terminator::Return(value)) = end else { continue };
            if value == Some(Operand::Bool(true)) {
                continue;
            }
            if let Some(open) = self.blocks.get_mut(at) {
                open.end = None;
            }
            self.current = block;
            if let Some(result) = value {
                self.finish_with_result(result, span);
            } else {
                self.set_slot(slot::PC, Operand::Int(FINISHED), span);
                self.finish(Terminator::Return(Some(Operand::Bool(false))));
            }
        }
    }

    /// Leaves a generator that can fail: a failure goes in its block for whatever asked.
    fn finish_with_result(&mut self, result: Operand, span: Span) {
        let failed = self.temporary(Type::Bool);
        self.emit(InstKind::IsErr { dest: failed, value: result.clone() }, span);
        let (then, otherwise) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(failed), then, otherwise });
        self.current = then;
        let error = match &self.returns {
            Type::Result(_, error) => (**error).clone(),
            _ => Type::Unit,
        };
        let held = self.temporary(error);
        self.emit(InstKind::GetErr { dest: held, value: result }, span);
        self.set_slot(slot::FAILURE, Operand::Local(held), span);
        self.set_slot(slot::PC, Operand::Int(FAILED), span);
        self.finish(Terminator::Return(Some(Operand::Bool(false))));
        self.current = otherwise;
        self.set_slot(slot::PC, Operand::Int(FINISHED), span);
        self.finish(Terminator::Return(Some(Operand::Bool(false))));
    }

    /// The first block: reads where to go on from, and goes there, with what it kept back.
    fn choose_where_to_go_on(&mut self, places: &[Place], abandoning: Option<LocalId>, span: Span) {
        let this = Operand::Local(LocalId(0));
        self.current = crate::BlockId(0);
        if let Some(block) = self.blocks.get_mut(0) {
            block.end = None;
        }
        let pc = self.temporary(Type::Int);
        self.emit(InstKind::GetSlot { dest: pc, generator: this.clone(), slot: slot::PC }, span);
        self.branch_if_pc(pc, RUNNING, span, |lowering| {
            lowering.finish(Terminator::Stop {
                message: "this generator is already running".to_owned(),
                span,
                through: Box::default(),
            });
        });
        for ended in [FINISHED, FAILED] {
            self.branch_if_pc(pc, ended, span, |lowering| {
                lowering.finish(Terminator::Return(Some(Operand::Bool(false))));
            });
        }
        // What says each cleanup's failure, as it was marked, to mark it again with.
        let said: HashMap<LocalId, Option<String>> = self
            .blocks
            .iter()
            .flat_map(|block| &block.insts)
            .filter_map(|inst| match &inst.kind {
                InstKind::CrashCleanup { cleanup: Operand::Local(local), said } => {
                    Some((*local, said.clone()))
                }
                _ => None,
            })
            .collect();
        for (place, next, saved, leaving, marks) in places {
            self.branch_if_pc(pc, *place, span, |lowering| {
                lowering.set_slot(slot::PC, Operand::Int(RUNNING), span);
                for (local, at) in saved {
                    let kind = InstKind::GetSlot { dest: *local, generator: this.clone(), slot: *at };
                    lowering.emit(kind, span);
                }
                for cleanup in marks {
                    let said = said.get(cleanup).cloned().flatten();
                    lowering.emit(InstKind::CrashCleanup { cleanup: Operand::Local(*cleanup), said }, span);
                }
                if let Some(flag) = abandoning {
                    lowering.emit(InstKind::Copy { dest: flag, value: Operand::Bool(*leaving) }, span);
                }
                lowering.finish(Terminator::Jump(*next));
            });
        }
        // Told to leave at a `yield` with no source's block open, it just finishes.
        self.set_slot(slot::PC, Operand::Int(FINISHED), span);
        self.finish(Terminator::Return(Some(Operand::Bool(false))));
    }

    /// When `pc` holds this, does `then`, which ends its block. Otherwise carries on.
    fn branch_if_pc(&mut self, pc: LocalId, value: i64, span: Span, then: impl FnOnce(&mut Self)) {
        let same = self.temporary(Type::Bool);
        let (lhs, rhs) = (Operand::Local(pc), Operand::Int(value));
        self.emit(InstKind::Binary { dest: same, op: BinOp::Eq, lhs, rhs }, span);
        let (here, rest) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(same), then: here, otherwise: rest });
        self.current = here;
        then(self);
        self.current = rest;
    }

    /// `(elem for names in iter if cond)` as a value: a function of its own, given what the
    /// first `in` gives now and what it mentions.
    pub(super) fn generator_expression(
        &mut self,
        expr: &Expr,
        (elem, cond): (&Expr, Option<&Expr>),
        (names, iter): (&[String], &Expr),
    ) -> Lowered<Operand> {
        const SOURCE: &str = "\0source";
        if let Some(streamed) = self.parallel_stream(expr, (elem, cond), (names, iter)) {
            return streamed;
        }
        let ty = self.ty(expr)?;
        let Type::Iterator(item, failure) = &ty else {
            return Err(format!("a generator expression is {ty}"));
        };
        // It fails as the checker says, as a generator function does: with what its `?`s and the
        // generators it loops over fail with, which pass up from it when it's asked for an item.
        let returns = failure
            .as_deref()
            .map_or(Type::Unit, |error| Type::Result(Box::new(Type::Unit), Box::new(error.clone())));
        let source_ty = self.ty(iter)?;
        let source_value = self.expr(iter)?;
        let mut mentioned = Vec::new();
        for written in std::iter::once(elem).chain(cond) {
            let mut written = written.clone();
            fennec_syntax::visit::in_expr(&mut written, &mut |seen| {
                if let ExprKind::Name(name) = &seen.kind {
                    mentioned.push(name.clone());
                }
            });
        }
        let own: Vec<&str> = names.iter().map(String::as_str).collect();
        let captures = self.captures(mentioned, &own);
        let key = self.lifted_name("generator");
        let instance =
            FunctionInstance { base: self.base.clone(), name: key.clone(), subst: self.subst.clone() };
        let mut lifted = self.lifting(&instance, returns);
        lifted.begin_generator((**item).clone());
        let mut params = Vec::new();
        for (name, local) in &captures {
            params.push(lifted.declare(name, self.local_type(*local)));
        }
        params.push(lifted.declare(SOURCE, source_ty));
        let span = expr.span;
        let yielded = Stmt { kind: StmtKind::Yield(elem.clone()), span };
        let body = match cond {
            Some(cond) => vec![Stmt {
                kind: StmtKind::If { branches: vec![(cond.clone(), vec![yielded])], otherwise: None },
                span,
            }],
            None => vec![yielded],
        };
        let source = Expr { kind: ExprKind::Name(SOURCE.to_owned()), span: iter.span };
        let looping = StmtKind::For { names: names.to_vec(), is_mut: false, iter: source, body };
        lifted.stmts(&[Stmt { kind: looping, span }], Tail::Drop)?;
        lifted.end_function(span)?;
        self.lifted.extend(lifted.finish_generator(&params, &ty, span)?);
        let mut args: Vec<Operand> = captures.iter().map(|(_, local)| Operand::Local(*local)).collect();
        args.push(source_value);
        let dest = self.temporary(ty);
        self.emit(InstKind::Call { dest: Some(dest), function: key, args }, span);
        Ok(Operand::Local(dest))
    }

    /// An iterator as one of other items: of wider ones where one of those goes, as an
    /// `Iterator[int]` where `Iterator[int?]` goes, or of narrower ones where the checker has
    /// shown that's what it gives, as a name declared `Iterator[int?]` and given an
    /// `Iterator[int]`. It's a generator going through the iterator as it's asked, giving each
    /// item made to fit or read as the narrower type. It fails with what the one it goes through
    /// fails with, as a generator expression does.
    pub(super) fn fitted_generator(
        &mut self,
        value: Operand,
        (from, to): (&Type, &Type),
        widened: bool,
        span: Span,
    ) -> Lowered<Operand> {
        const SOURCE: &str = "\0source";
        let (Type::Iterator(held, _), Type::Iterator(wanted, failure)) = (from, to) else {
            return Err(format!("it gives {from} where {to} goes"));
        };
        let returns = failure
            .as_deref()
            .map_or(Type::Unit, |error| Type::Result(Box::new(Type::Unit), Box::new(error.clone())));
        // Numbered among this function's, as its fitted closures are, so text added above it
        // renames nothing.
        let prefix = format!("{}.{}#", self.name, if widened { "widened" } else { "narrowed" });
        let number = self.lifted.iter().filter(|function| function.name.starts_with(&prefix)).count();
        let key = format!("{prefix}{number}");
        let instance =
            FunctionInstance { base: self.base.clone(), name: key.clone(), subst: self.subst.clone() };
        let mut lifted = self.lifting(&instance, returns);
        lifted.begin_generator((**wanted).clone());
        let source = lifted.declare(SOURCE, from.clone());
        let each = "\0each".to_owned();
        let names = [each.clone()];
        let (held, wanted) = ((**held).clone(), (**wanted).clone());
        let through = (Operand::Local(source), held.clone());
        lifted.through_generator(&names, through, (None, None), (span, span), |inner| {
            let item = Operand::Local(inner.lookup(&each).ok_or("a fitted iterator lost its item")?);
            let fitted = if held == wanted {
                item
            } else if widened {
                inner.coerce(item, &wanted, span)?
            } else {
                inner.narrowed_as(item, (&held, wanted), span)?
            };
            inner.yield_operand(fitted, span)?;
            Ok(())
        })?;
        lifted.end_function(span)?;
        self.lifted.extend(lifted.finish_generator(&[source], to, span)?);
        let dest = self.temporary(to.clone());
        self.emit(InstKind::Call { dest: Some(dest), function: key, args: vec![value] }, span);
        Ok(Operand::Local(dest))
    }

    /// `enumerate(items)` of a generator, as a generator.
    pub(super) fn enumerated_generator(&mut self, expr: &Expr, items: &Expr) -> Lowered<Operand> {
        const SOURCE: &str = "\0source";
        let ty = self.ty(expr)?;
        let Type::Iterator(pair, _) = &ty else { return Err(format!("`enumerate` gives {ty}")) };
        let Type::Tuple(parts) = &**pair else { return Err(format!("`enumerate` gives {ty}")) };
        let span = expr.span;
        let source_ty = self.ty(items)?;
        let source_value = self.expr(items)?;
        let key = self.lifted_name("enumerate");
        let instance =
            FunctionInstance { base: self.base.clone(), name: key.clone(), subst: self.subst.clone() };
        let mut lifted = self.lifting(&instance, Type::Unit);
        lifted.owner_passes_up = super::lists::owned_name(items);
        lifted.begin_generator((**pair).clone());
        let source = lifted.declare(SOURCE, source_ty);
        let count = lifted.temporary(Type::Int);
        lifted.emit(InstKind::Copy { dest: count, value: Operand::Int(0) }, span);
        let each = "\0each".to_owned();
        let names = [each.clone()];
        let read = Expr { kind: ExprKind::Name(SOURCE.to_owned()), span: items.span };
        let tuple_ty = Type::Tuple(parts.clone());
        lifted.looping(Over { names: &names, iter: &read, back: None }, span, |inner| {
            let item = inner.lookup(&each).ok_or("`enumerate` lost its item")?;
            let dest = inner.temporary(tuple_ty);
            let fields = vec![Operand::Local(count), Operand::Local(item)];
            inner.emit(InstKind::MakeTuple { dest, items: fields }, span);
            let lhs = Operand::Local(count);
            inner.emit(InstKind::Binary { dest: count, op: BinOp::Add, lhs, rhs: Operand::Int(1) }, span);
            inner.yield_operand(Operand::Local(dest), span)?;
            Ok(())
        })?;
        lifted.end_function(span)?;
        self.lifted.extend(lifted.finish_generator(&[source], &ty, span)?);
        let dest = self.temporary(ty);
        self.emit(InstKind::Call { dest: Some(dest), function: key, args: vec![source_value] }, span);
        Ok(Operand::Local(dest))
    }

    /// `zip(first, second)` with a generator on either side, as a generator. It stops when
    /// either runs out, asking `first` before `second`.
    pub(super) fn zipped_generator(&mut self, expr: &Expr, first: &Expr, second: &Expr) -> Lowered<Operand> {
        const FIRST: &str = "\0first";
        const SECOND: &str = "\0second";
        let ty = self.ty(expr)?;
        let Type::Iterator(pair, _) = &ty else { return Err(format!("`zip` gives {ty}")) };
        let Type::Tuple(parts) = &**pair else { return Err(format!("`zip` gives {ty}")) };
        let [gone_through, wanted] = parts.as_slice() else { return Err(format!("`zip` gives {ty}")) };
        let span = expr.span;
        let first_ty = self.ty(first)?;
        let first_value = self.expr(first)?;
        let (first_value, first_ty) = match first_ty {
            Type::Tuple(_) => self.as_list_of(first_value, gone_through, first.span)?,
            _ => (first_value, first_ty),
        };
        // What's asked for by position is a list: a generator is asked for its next.
        let (second_value, second_ty) = match self.ty(second)? {
            ty @ (Type::List(_) | Type::Iterator(..)) => (self.expr(second)?, ty),
            // A type's own `iter` is asked for its next too, as a loop over the type asks it.
            Type::Named(name) => match self.own_iter(&name) {
                Some((function, given @ Type::Iterator(..))) => {
                    let value = self.expr(second)?;
                    let made = self.temporary(given.clone());
                    self.emit(InstKind::Call { dest: Some(made), function, args: vec![value] }, second.span);
                    (Operand::Local(made), given)
                }
                _ => self.gone_through(second, wanted)?,
            },
            Type::Table(_) => self.gone_through(second, wanted)?,
            _ => {
                let value = self.expr(second)?;
                self.as_list_of(value, wanted, second.span)?
            }
        };
        let args = vec![first_value, second_value];
        let key = self.lifted_name("zip");
        let instance =
            FunctionInstance { base: self.base.clone(), name: key.clone(), subst: self.subst.clone() };
        let mut lifted = self.lifting(&instance, Type::Unit);
        lifted.owner_passes_up = super::lists::owned_name(first);
        lifted.begin_generator((**pair).clone());
        let params = vec![lifted.declare(FIRST, first_ty.clone()), lifted.declare(SECOND, second_ty.clone())];
        let other = params.get(1).copied().ok_or("`zip` lost an argument")?;
        let at = lifted.temporary(Type::Int);
        lifted.emit(InstKind::Copy { dest: at, value: Operand::Int(0) }, span);
        if matches!(second_ty, Type::Iterator(..)) {
            lifted.start_generator(&Operand::Local(other), span);
        }
        let each = "\0each".to_owned();
        let names = [each.clone()];
        // Read as the type it's held as here, a list where it was written as a tuple.
        lifted.retyped.push((first.span, first_ty.clone()));
        let read = Expr { kind: ExprKind::Name(FIRST.to_owned()), span: first.span };
        let tuple_ty = (**pair).clone();
        let wanted = wanted.clone();
        lifted.looping(Over { names: &names, iter: &read, back: None }, span, |inner| {
            let item = inner.lookup(&each).ok_or("`zip` lost its item")?;
            let taken = inner.next_of_second(other, at, &wanted, span)?;
            let dest = inner.temporary(tuple_ty);
            let fields = vec![Operand::Local(item), Operand::Local(taken)];
            inner.emit(InstKind::MakeTuple { dest, items: fields }, span);
            inner.yield_operand(Operand::Local(dest), span)?;
            Ok(())
        })?;
        lifted.end_function(span)?;
        self.lifted.extend(lifted.finish_generator(&params, &ty, span)?);
        let dest = self.temporary(ty);
        self.emit(InstKind::Call { dest: Some(dest), function: key, args }, span);
        Ok(Operand::Local(dest))
    }

    /// The items of something a loop goes through, in a list, with that list's type.
    fn gone_through(&mut self, items: &Expr, item: &Type) -> Lowered<(Operand, Type)> {
        let listed = self.expr(&super::consumers::collected(items))?;
        Ok((listed, Type::List(Box::new(item.clone()))))
    }

    /// The next item of `zip`'s second, leaving the loop when it has run out.
    fn next_of_second(&mut self, other: LocalId, at: LocalId, item: &Type, span: Span) -> Lowered<LocalId> {
        let exit = self.loops.last().ok_or("`zip` outside its loop")?.exit;
        let more = self.temporary(Type::Bool);
        let source = Operand::Local(other);
        if matches!(self.local_type(other), Type::Iterator(..)) {
            self.emit(InstKind::Resume { dest: more, generator: source.clone(), known: None }, span);
        } else {
            let length = self.temporary(Type::Int);
            let args = vec![source.clone()];
            let name = "list.len".to_owned();
            self.emit(InstKind::Builtin { dest: Some(length), name, args, changes: false }, span);
            let (lhs, rhs) = (Operand::Local(at), Operand::Local(length));
            self.emit(InstKind::Binary { dest: more, op: BinOp::Lt, lhs, rhs }, span);
        }
        let then = self.new_block();
        self.finish(Terminator::Branch { cond: Operand::Local(more), then, otherwise: exit });
        self.current = then;
        let taken = self.temporary(item.clone());
        if matches!(self.local_type(other), Type::Iterator(..)) {
            self.emit(InstKind::GetSlot { dest: taken, generator: source, slot: slot::ITEM }, span);
        } else {
            self.emit(InstKind::GetIndex { dest: taken, object: source, index: Operand::Local(at) }, span);
            let lhs = Operand::Local(at);
            self.emit(InstKind::Binary { dest: at, op: BinOp::Add, lhs, rhs: Operand::Int(1) }, span);
        }
        Ok(taken)
    }

    /// Runs `body` for each item a generator gives, failing if it's been used already. A failure
    /// of the generator's own that passes up from the loop is wrapped in `wrap`, the loop's
    /// `? from Wrap(...)`, as a call's is.
    pub(super) fn through_generator<F>(
        &mut self,
        names: &[String],
        (generator, item): (Operand, Type),
        (known, wrap): (Option<String>, Option<&Expr>),
        (span, used_at): (Span, Span),
        body: F,
    ) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        self.start_generator(&generator, used_at);
        // One made for this loop goes when the loop does. Left by `return` or a failure, it's
        // let go on the way out: what it holds closes then, and a cleanup's failure is the
        // loop's. `break` and the loop's end let it go below.
        let made_here = matches!(&generator, Operand::Local(local)
            if self.locals.get(local.0).is_some_and(|held| held.name.is_none()));
        let entered = self.leaving.len();
        if made_here {
            let wrap = wrap.map(|wrap| Box::new(wrap.clone()));
            self.leaving.push(Leaving::Generator {
                generator: generator.clone(),
                known: known.clone(),
                wrap,
            });
        }
        let (head, then, done, exit) =
            (self.new_block(), self.new_block(), self.new_block(), self.new_block());
        self.finish(Terminator::Jump(head));
        self.current = head;
        let more = self.temporary(Type::Bool);
        let generator_read = generator.clone();
        self.emit(InstKind::Resume { dest: more, generator: generator_read, known: known.clone() }, span);
        self.finish(Terminator::Branch { cond: Operand::Local(more), then, otherwise: done });
        self.current = then;
        self.scopes.push(HashMap::new());
        let given = self.temporary(item);
        self.emit(InstKind::GetSlot { dest: given, generator: generator.clone(), slot: slot::ITEM }, span);
        let bound = self.bind_generated(names, given, span);
        self.loops.push(Loop { next: head, exit, depth: self.leaving.len() });
        let lowered = bound.and_then(|()| body(self));
        self.loops.pop();
        self.scopes.pop();
        self.leaving.truncate(entered);
        lowered?;
        self.finish(Terminator::Jump(head));
        self.current = done;
        self.pass_up_failure(&generator, exit, span, wrap)?;
        self.current = exit;
        // One made for this loop goes when the loop does, closing what it's still holding, then
        // and not when the function ends.
        if made_here {
            self.let_go_now(&generator, (known, wrap), span)?;
        }
        if made_here {
            self.release_generator(&generator, span);
        }
        Ok(())
    }

    /// Gives up the hold on a generator made for a loop, as the loop ends, and on the result `?`
    /// took it out of, which holds it too until the function ends otherwise.
    pub(super) fn release_generator(&mut self, generator: &Operand, span: Span) {
        let Operand::Local(local) = generator else { return };
        let name = "generator.let_go".to_owned();
        self.emit(InstKind::Builtin { dest: None, name, args: vec![generator.clone()], changes: true }, span);
        if let Some(result) = self.taken_from(*local)
            && self.locals.get(result.0).is_some_and(|held| held.name.is_none())
        {
            let name = "value.let_go".to_owned();
            let args = vec![Operand::Local(result)];
            self.emit(InstKind::Builtin { dest: None, name, args, changes: true }, span);
        }
    }

    /// Lets go of a generator stopped at a `yield` now: it's told to leave and goes on once, so
    /// any source's block open there runs its cleanup, and a failure in that cleanup passes up
    /// from here, as one while it gives an item does.
    pub(super) fn let_go_now(
        &mut self,
        generator: &Operand,
        (known, wrap): (Option<String>, Option<&Expr>),
        span: Span,
    ) -> Lowered<()> {
        let pc = self.temporary(Type::Int);
        self.emit(InstKind::GetSlot { dest: pc, generator: generator.clone(), slot: slot::PC }, span);
        let stopped = self.temporary(Type::Bool);
        let (lhs, rhs) = (Operand::Local(pc), Operand::Int(0));
        self.emit(InstKind::Binary { dest: stopped, op: BinOp::Gt, lhs, rhs }, span);
        let (leave, after) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(stopped), then: leave, otherwise: after });
        self.current = leave;
        let leaving = self.temporary(Type::Int);
        let (lhs, rhs) = (Operand::Int(FAILED), Operand::Local(pc));
        self.emit(InstKind::Binary { dest: leaving, op: BinOp::Sub, lhs, rhs }, span);
        self.set_generator_slot(generator, slot::PC, Operand::Local(leaving), span);
        let more = self.temporary(Type::Bool);
        self.emit(InstKind::Resume { dest: more, generator: generator.clone(), known }, span);
        self.pass_up_failure(generator, after, span, wrap)?;
        self.current = after;
        Ok(())
    }

    /// Lets go of a generator stopped at a `yield` on the way out of a failure, `failure`: a
    /// failure of its source's cleanup goes on that as a note, and `failure` is still the one
    /// that leaves.
    pub(super) fn let_go_noting(
        &mut self,
        generator: &Operand,
        known: Option<String>,
        failure: LocalId,
        span: Span,
    ) {
        let pc = self.temporary(Type::Int);
        self.emit(InstKind::GetSlot { dest: pc, generator: generator.clone(), slot: slot::PC }, span);
        let stopped = self.temporary(Type::Bool);
        let (lhs, rhs) = (Operand::Local(pc), Operand::Int(0));
        self.emit(InstKind::Binary { dest: stopped, op: BinOp::Gt, lhs, rhs }, span);
        let (leave, noting, after) = (self.new_block(), self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(stopped), then: leave, otherwise: after });
        self.current = leave;
        let leaving = self.temporary(Type::Int);
        let (lhs, rhs) = (Operand::Int(FAILED), Operand::Local(pc));
        self.emit(InstKind::Binary { dest: leaving, op: BinOp::Sub, lhs, rhs }, span);
        self.set_generator_slot(generator, slot::PC, Operand::Local(leaving), span);
        let more = self.temporary(Type::Bool);
        self.emit(InstKind::Resume { dest: more, generator: generator.clone(), known }, span);
        let ended = self.temporary(Type::Int);
        self.emit(InstKind::GetSlot { dest: ended, generator: generator.clone(), slot: slot::PC }, span);
        let failed = self.temporary(Type::Bool);
        let (lhs, rhs) = (Operand::Local(ended), Operand::Int(FAILED));
        self.emit(InstKind::Binary { dest: failed, op: BinOp::Eq, lhs, rhs }, span);
        self.finish(Terminator::Branch { cond: Operand::Local(failed), then: noting, otherwise: after });
        self.current = noting;
        // One whose error isn't said can't fail: its call needed no `?`.
        let Some(own) = self.generator_error(generator) else {
            self.finish(Terminator::Jump(after));
            self.current = after;
            return;
        };
        let held = self.temporary(own);
        self.emit(InstKind::GetSlot { dest: held, generator: generator.clone(), slot: slot::FAILURE }, span);
        let text = self.temporary(Type::Str);
        let parts = vec![crate::FormatPart::Value { value: Operand::Local(held), spec: None }];
        self.emit(InstKind::Format { dest: text, parts }, span);
        let args = vec![Operand::Local(failure), Operand::Local(text)];
        self.emit(
            InstKind::Builtin { dest: None, name: "error.add_note".to_owned(), args, changes: true },
            span,
        );
        self.finish(Terminator::Jump(after));
        self.current = after;
    }

    /// A generator's own error, from the result `?` took it out of.
    /// What asking `generator` for an item fails with, from its type: the checker keeps a
    /// generator's failure with it, however it got here, as a name, a parameter or a call.
    fn generator_error(&self, generator: &Operand) -> Option<Type> {
        let Operand::Local(local) = generator else { return None };
        self.local_type(*local).generator_failure().cloned()
    }

    fn set_generator_slot(&mut self, generator: &Operand, at: usize, value: Operand, span: Span) {
        self.emit(InstKind::SetSlot { generator: generator.clone(), slot: at, value }, span);
    }

    /// The result a local was taken out of, as `?` takes a call's value out of what it gives.
    fn taken_from(&self, local: LocalId) -> Option<LocalId> {
        self.blocks.iter().flat_map(|block| &block.insts).find_map(|inst| match &inst.kind {
            InstKind::GetOk { dest, value: Operand::Local(result) } if *dest == local => Some(*result),
            _ => None,
        })
    }

    /// A generator can be used once, at `span`, which is what names it.
    fn start_generator(&mut self, generator: &Operand, span: Span) {
        let started = self.temporary(Type::Bool);
        self.emit(
            InstKind::GetSlot { dest: started, generator: generator.clone(), slot: slot::STARTED },
            span,
        );
        let (then, otherwise) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(started), then, otherwise });
        self.current = then;
        // What's after the marker is the help the runtime shows under the error.
        let message =
            format!("this generator has already been used{}{}", fennec_syntax::HELP_MARK, USED_ONCE);
        self.finish(Terminator::Stop { message, span, through: Box::default() });
        self.current = otherwise;
        let kind = InstKind::SetSlot {
            generator: generator.clone(),
            slot: slot::STARTED,
            value: Operand::Bool(true),
        };
        self.emit(kind, span);
    }

    fn bind_generated(&mut self, names: &[String], held: LocalId, span: Span) -> Lowered<()> {
        if let [name] = names {
            let ty = self.local_type(held);
            let dest = self.declare(name, ty);
            self.emit(InstKind::Copy { dest, value: Operand::Local(held) }, span);
            return Ok(());
        }
        let Type::Tuple(types) = self.local_type(held) else {
            return Err("it unpacks something other than a tuple".to_owned());
        };
        for (at, (name, ty)) in names.iter().zip(types).enumerate() {
            let dest = self.declare(name, ty);
            self.emit(InstKind::GetTupleItem { dest, value: Operand::Local(held), at }, span);
        }
        Ok(())
    }

    /// After a generator's last item: a failure passes up from here, as from any call, wrapped in
    /// `wrap` when the loop over it says `? from Wrap(...)`. A function that can't pass it up
    /// isn't lowered: the checker never lets one loop over a generator that can fail (#2149).
    pub(super) fn pass_up_failure(
        &mut self,
        generator: &Operand,
        exit: crate::BlockId,
        span: Span,
        wrap: Option<&Expr>,
    ) -> Lowered<()> {
        let pc = self.temporary(Type::Int);
        self.emit(InstKind::GetSlot { dest: pc, generator: generator.clone(), slot: slot::PC }, span);
        let failed = self.temporary(Type::Bool);
        let (lhs, rhs) = (Operand::Local(pc), Operand::Int(FAILED));
        self.emit(InstKind::Binary { dest: failed, op: BinOp::Eq, lhs, rhs }, span);
        let then = self.new_block();
        self.finish(Terminator::Branch { cond: Operand::Local(failed), then, otherwise: exit });
        self.current = then;
        // `enumerate`'s or `zip`'s generator over one its loop owns ends here, the failure left in
        // that one for the loop to pass up, from its own type, so nothing here reads it.
        if self.owner_passes_up && !matches!(self.returns, Type::Result(..)) {
            self.finish(Terminator::Jump(exit));
            return Ok(());
        }
        // The slot holds the generator's own error, which its type says. One whose type says it
        // can't fail never gets here, so its slot isn't read as anything.
        let Some(own) = self.generator_error(generator) else {
            let message = "a generator that can't fail failed, which is a bug in the compiler".to_owned();
            self.finish(Terminator::Stop { message, span, through: Box::default() });
            return Ok(());
        };
        // The checker refuses a generator that can fail looped over where its failure can't pass
        // up (#2149), so getting here is a bug in the compiler, refused as it's lowered rather
        // than left to stop the program when the generator fails.
        let Type::Result(_, error) = self.returns.clone() else {
            return Err("this function can't pass up a generator's failure, which is a bug in the compiler"
                .to_owned());
        };
        // This function's error may hold the generator's among others.
        let held = self.temporary(own);
        self.emit(InstKind::GetSlot { dest: held, generator: generator.clone(), slot: slot::FAILURE }, span);
        let mut passed = Operand::Local(held);
        if let Some(wrap) = wrap {
            let wrapper = self.expr(wrap)?;
            let ty = crate::type_in(&self.locals, &wrapper).ok_or("a value has no type")?;
            let dest = self.temporary(ty);
            let name = "error.with_cause".to_owned();
            self.emit(
                InstKind::Builtin { dest: Some(dest), name, args: vec![wrapper, passed], changes: false },
                span,
            );
            passed = Operand::Local(dest);
        }
        let widened = self.coerce(passed, &error, span)?;
        self.pass_up_error(widened, span)
    }
}

/// The function a call to a yield function runs: it makes the block with what the body needs
/// from its parameters, and gives it back.
fn make_block_function(
    name: &str,
    params: &[LocalId],
    slots: &HashMap<LocalId, usize>,
    (returns, _types): (&Type, &[Type]),
    functions: &[Function],
    span: Span,
) -> Function {
    let resume_locals = functions.first().map_or(&[][..], |resume| resume.locals.as_slice());
    let mut locals: Vec<Local> = params
        .iter()
        .filter_map(|param| resume_locals.get(param.0))
        .map(|local| Local { name: local.name.clone(), ty: local.ty.clone(), copied: local.copied })
        .collect();
    let args: Vec<(usize, Operand)> = params
        .iter()
        .enumerate()
        .filter_map(|(at, param)| slots.get(param).map(|slot| (*slot, Operand::Local(LocalId(at)))))
        .collect();
    let item = match returns {
        Type::Result(ok, _) => (**ok).clone(),
        other => other.clone(),
    };
    let made = LocalId(locals.len());
    locals.push(Local { name: None, ty: item, copied: false });
    let mut insts =
        vec![Inst::at(InstKind::MakeGenerator { dest: made, generator: name.to_owned(), args }, span)];
    let mut result = made;
    if matches!(returns, Type::Result(..)) {
        result = LocalId(locals.len());
        locals.push(Local { name: None, ty: returns.clone(), copied: false });
        insts.push(Inst::at(InstKind::MakeOk { dest: result, value: Some(Operand::Local(made)) }, span));
    }
    Function {
        name: name.to_owned(),
        params: params.len(),
        mut_params: Vec::new(),
        returns: returns.clone(),
        locals,
        blocks: vec![crate::Block { insts, end: Terminator::Return(Some(Operand::Local(result))) }],
        counts: Vec::new(),
        places: Vec::new(),
    }
}

/// Makes the abandon function's second block stop the task with the generator's failure, when
/// it ended failing: there's nothing to take the failure where its last owner let it go.
fn stop_on_failure(
    blocks: &mut Vec<crate::Block>,
    temporary: &mut impl FnMut(Type) -> LocalId,
    error: Type,
    span: Span,
) {
    let this = Operand::Local(LocalId(0));
    let inst = |kind: InstKind| Inst::at(kind, span);
    let (ended, failed, held, said) =
        (temporary(Type::Int), temporary(Type::Bool), temporary(error), temporary(Type::Str));
    let shown = "a generator's cleanup failed as it was let go by its last owner: ".to_owned();
    let advice = "loop over the call itself, as `for x in made()?:`, and its failure fails the loop";
    let (stopped, went_on) = (crate::BlockId(2), crate::BlockId(3));
    if let Some(block) = blocks.get_mut(1) {
        block.insts = vec![
            inst(InstKind::GetSlot { dest: ended, generator: this.clone(), slot: slot::PC }),
            inst(InstKind::Binary {
                dest: failed,
                op: BinOp::Eq,
                lhs: Operand::Local(ended),
                rhs: Operand::Int(FAILED),
            }),
        ];
        block.end = Terminator::Branch { cond: Operand::Local(failed), then: stopped, otherwise: went_on };
    }
    let parts = vec![
        crate::FormatPart::Text(shown),
        crate::FormatPart::Value { value: Operand::Local(held), spec: None },
        crate::FormatPart::Text(format!("{}{advice}", fennec_syntax::HELP_MARK)),
    ];
    let name = "intrinsics.stop".to_owned();
    blocks.push(crate::Block {
        insts: vec![
            inst(InstKind::GetSlot { dest: held, generator: this, slot: slot::FAILURE }),
            inst(InstKind::Format { dest: said, parts }),
            inst(InstKind::Builtin { dest: None, name, args: vec![Operand::Local(said)], changes: false }),
        ],
        end: Terminator::Return(None),
    });
    blocks.push(crate::Block { insts: Vec::new(), end: Terminator::Return(None) });
}

/// The function the runtime calls for a generator let go partway, if it can be let go inside a
/// `with` source's block: stopped at such a `yield`, it goes on once more, told to leave, and the
/// way out runs the source's cleanup, innermost first. The runtime then marks it finished. Let go
/// by its last owner, nothing's there to take a failure of that cleanup, so the task stops with it,
/// as for a crash. A generator made for a loop is let go by the loop instead, which fails with it.
fn abandon_function(
    name: &str,
    generating: &Generating,
    failure: Option<Type>,
    span: Span,
) -> Option<Function> {
    if !generating.yields.iter().any(|stop| stop.abandonable) {
        return None;
    }
    let this = Operand::Local(LocalId(0));
    let mut locals = vec![Local { copied: false, name: None, ty: Type::iterator(generating.item.clone()) }];
    let mut temporary = |ty: Type| {
        locals.push(Local { name: None, ty, copied: false });
        LocalId(locals.len() - 1)
    };
    let pc = temporary(Type::Int);
    let inst = |kind: InstKind| Inst::at(kind, span);
    let mut blocks = vec![crate::Block {
        insts: vec![inst(InstKind::GetSlot { dest: pc, generator: this.clone(), slot: slot::PC })],
        end: Terminator::Unreachable,
    }];
    // Each way it goes on meets here, where a failure is looked for.
    let checked = crate::BlockId(1);
    blocks.push(crate::Block { insts: Vec::new(), end: Terminator::Return(None) });
    if let Some(error) = failure {
        stop_on_failure(&mut blocks, &mut temporary, error, span);
    }
    let mut current = 0;
    for (at, _) in generating.yields.iter().enumerate().filter(|(_, stop)| stop.abandonable) {
        let same = temporary(Type::Bool);
        let more = temporary(Type::Bool);
        let stopped = i64::try_from(at).ok()? + 1;
        let compare = InstKind::Binary {
            dest: same,
            op: BinOp::Eq,
            lhs: Operand::Local(pc),
            rhs: Operand::Int(stopped),
        };
        let leave = Operand::Int(leaving_from(stopped));
        let insts = vec![
            inst(InstKind::SetSlot { generator: this.clone(), slot: slot::PC, value: leave }),
            inst(InstKind::Resume { dest: more, generator: this.clone(), known: Some(resume_name(name)) }),
        ];
        let (then, next) = (crate::BlockId(blocks.len()), crate::BlockId(blocks.len() + 1));
        let block = blocks.get_mut(current)?;
        block.insts.push(inst(compare));
        block.end = Terminator::Branch { cond: Operand::Local(same), then, otherwise: next };
        blocks.push(crate::Block { insts, end: Terminator::Jump(checked) });
        blocks.push(crate::Block { insts: Vec::new(), end: Terminator::Return(None) });
        current = next.0;
    }
    Some(Function {
        name: format!("{name}.abandon"),
        params: 1,
        mut_params: Vec::new(),
        returns: Type::Unit,
        locals,
        blocks,
        counts: Vec::new(),
        places: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use crate::lower::tests::CANT_FAIL;

    /// A generator that can fail looped over in a function that can't pass its failure up is
    /// refused as it's lowered, as a bug in the compiler, rather than lowered to stop the program
    /// when the generator fails: the checker refuses every such program (#2149), so only a bug in
    /// it could hand lowering one. Here the checker's signature for `f` is taken as if it said `f`
    /// can't fail.
    #[test]
    fn a_generator_s_failure_with_nowhere_to_go_is_a_bug_in_the_compiler() {
        let source = "error Shut:\n    name: str\n\ndef first(name: str) -> Iterator[int] fails Shut:\n    yield 1\n    fail Shut(name=name)\n\ndef f(stdout: Stdout) fails Shut:\n    kept = first(\"a\")?\n    for each in kept:\n        stdout.print(each)\n";
        let mut module = fennec_syntax::parse(source).unwrap();
        let checked = fennec_check::check_and_resolve(&mut module).unwrap();
        let as_checked = crate::lower(&module, &checked);
        assert!(
            as_checked.not_lowered.iter().all(|skipped| skipped.function != "f"),
            "{:?}",
            as_checked.not_lowered
        );
        CANT_FAIL.with(|named| *named.borrow_mut() = Some("f".to_owned()));
        let program = crate::lower(&module, &checked);
        CANT_FAIL.with(|named| *named.borrow_mut() = None);
        let why: Vec<String> = program
            .not_lowered
            .iter()
            .map(|skipped| format!("{}: {}", skipped.function, skipped.why))
            .collect();
        assert_eq!(
            why,
            ["f: this function can't pass up a generator's failure, which is a bug in the compiler"]
        );
    }
}
