//! Sets, dicts and tuples written out, unpacking, slices, and comprehensions, which are loops
//! that fill a collection.

use std::collections::HashMap;

use fennec_check::Type;
use fennec_syntax::read::same_place;
use fennec_syntax::{CompKind, Expr, ExprKind, Span, Stmt, StmtKind, UnaryOp, fuse};

use super::lists::Over;
use super::order::Reads;
use super::{Lowered, Lowering, Tail};
use crate::{InstKind, LocalId, Operand, Terminator};

/// The expressions of a comprehension.
#[derive(Clone, Copy)]
pub(super) struct Parts<'a> {
    pub(super) elem: &'a Expr,
    pub(super) value: Option<&'a Expr>,
    pub(super) cond: Option<&'a Expr>,
}

/// Where a comprehension over a stage fills its collection, in the statements it fuses into.
const FILL: &str = "\0fill";

fn name_expr(name: &str, span: Span) -> Expr {
    Expr { kind: ExprKind::Name(name.to_owned()), span }
}

/// Whether this is where a fused comprehension fills its collection.
pub(super) fn is_fill_marker(value: &Expr) -> bool {
    matches!(&value.kind, ExprKind::Name(name) if name == FILL)
}

/// What fills a comprehension's collection, when the statements around it are copies.
pub(super) struct Fill {
    dest: LocalId,
    kind: CompKind,
    pub(super) elem: Expr,
    pub(super) value: Option<Expr>,
}

/// The most code one loop is fused into, as `fuse` counts it, with the loops inside it. Each copy
/// has a loop's body once for each `yield`, so loops over loops over yield functions would double
/// what's built each time, for ever: the ones past this stay generators.
const MOST_FUSED: usize = 4000;

impl Lowering<'_> {
    /// Values for what's written out, each made to fit where it goes.
    pub(super) fn items_as(&mut self, items: &[Expr], ty: &Type, span: Span) -> Lowered<Vec<Operand>> {
        let mut reads = Reads::default();
        for written in items {
            let value = self.expr(written)?;
            let value = self.coerce(value, ty, written.span)?;
            reads.add(self, value);
        }
        Ok(reads.finish(self, span))
    }

    pub(super) fn set(&mut self, expr: &Expr, items: &[Expr]) -> Lowered<Operand> {
        let ty = self.ty(expr)?;
        let Type::Set(item) = &ty else { return Err("a set has another type".to_owned()) };
        let items = self.items_as(items, item, expr.span)?;
        let dest = self.temporary(ty);
        self.emit(InstKind::MakeSet { dest, items }, expr.span);
        Ok(Operand::Local(dest))
    }

    pub(super) fn dict(&mut self, expr: &Expr, written: &[(Expr, Expr)]) -> Lowered<Operand> {
        let ty = self.ty(expr)?;
        let Type::Dict(key, value) = &ty else { return Err("a dict has another type".to_owned()) };
        let mut reads = Reads::default();
        for (at, item) in written {
            let lowered = self.expr(at)?;
            let at_key = self.coerce(lowered, key, at.span)?;
            reads.add(self, at_key);
            let lowered = self.expr(item)?;
            let item = self.coerce(lowered, value, item.span)?;
            reads.add(self, item);
        }
        let mut values = reads.finish(self, expr.span).into_iter();
        let mut pairs = Vec::with_capacity(written.len());
        while let (Some(at_key), Some(item)) = (values.next(), values.next()) {
            pairs.push((at_key, item));
        }
        let dest = self.temporary(ty);
        self.emit(InstKind::MakeDict { dest, pairs }, expr.span);
        Ok(Operand::Local(dest))
    }

    pub(super) fn tuple(&mut self, expr: &Expr, written: &[Expr]) -> Lowered<Operand> {
        let ty = self.ty(expr)?;
        let Type::Tuple(types) = &ty else { return Err("a tuple has another type".to_owned()) };
        let mut reads = Reads::default();
        for (item, wanted) in written.iter().zip(types) {
            let value = self.expr(item)?;
            let value = self.coerce(value, wanted, item.span)?;
            reads.add(self, value);
        }
        let items = reads.finish(self, expr.span);
        let dest = self.temporary(ty);
        self.emit(InstKind::MakeTuple { dest, items }, expr.span);
        Ok(Operand::Local(dest))
    }

    /// Declares each name with its part of a tuple.
    pub(super) fn unpack(&mut self, names: &[String], value: &Operand, span: Span) -> Lowered<()> {
        let Some(Type::Tuple(types)) = crate::type_in(&self.locals, value) else {
            return Err("it unpacks something other than a tuple".to_owned());
        };
        for (at, (name, ty)) in names.iter().zip(types).enumerate() {
            let dest = self.declare(name, ty);
            self.emit(InstKind::GetTupleItem { dest, value: value.clone(), at }, span);
        }
        Ok(())
    }

    /// `first, second = pair`. The whole value is worked out before any name or place changes.
    pub(super) fn assign_unpacking(&mut self, targets: &[Expr], value: &Expr, span: Span) -> Lowered<()> {
        let parts = match &value.kind {
            ExprKind::Tuple(items) if items.len() == targets.len() => self.parts_apart(value, items)?,
            _ => {
                let value = self.expr(value)?;
                let Some(Type::Tuple(types)) = crate::type_in(&self.locals, &value) else {
                    return Err("it unpacks something other than a tuple".to_owned());
                };
                let mut parts = Vec::with_capacity(types.len());
                for (at, ty) in types.into_iter().enumerate() {
                    let part = self.temporary(ty.clone());
                    self.emit(InstKind::GetTupleItem { dest: part, value: value.clone(), at }, span);
                    parts.push((Operand::Local(part), ty));
                }
                parts
            }
        };
        if self.swaps_items(targets, value, span)? {
            return Ok(());
        }
        for (target, (part, ty)) in targets.iter().zip(parts) {
            let ExprKind::Name(name) = &target.kind else {
                let place = self.place_of(target)?;
                let wanted = self.written_type(&place)?;
                let part = self.coerce(part, &wanted, span)?;
                self.store(place.local, &place.steps, part, target.span)?;
                continue;
            };
            // A name made while fusing a stage is new, and holds the item it's given.
            let dest = if name.starts_with('\0') && self.lookup(name).is_none() {
                let declared = self.copied_name_at(target.span);
                self.declare(name, declared.unwrap_or(ty))
            } else {
                self.named_target(target, name)?
            };
            let wanted = self.local_type(dest);
            let part = self.coerce(part, &wanted, span)?;
            self.emit(InstKind::Copy { dest, value: part }, span);
        }
        Ok(())
    }

    /// `items[a], items[b] = items[b], items[a]`, once both are read, which checks each index where
    /// it's written: the two change places where they lie, so an item that holds a block, as text
    /// does, keeps its owner and nothing's counted. Numbers have nothing to count, and a list only
    /// stored into keeps its length known, so those are stored as any two items are.
    fn swaps_items(&mut self, targets: &[Expr], value: &Expr, span: Span) -> Lowered<bool> {
        let ExprKind::Tuple(given) = &value.kind else { return Ok(false) };
        let ([one, other], [first, second]) = (targets, given.as_slice()) else { return Ok(false) };
        let (ExprKind::Index { object, index: at }, ExprKind::Index { object: again, index: and }) =
            (&one.kind, &other.kind)
        else {
            return Ok(false);
        };
        if !(same_place(object, again) && same_place(one, second) && same_place(other, first)) {
            return Ok(false);
        }
        let place = self.place_of(object)?;
        let Type::List(item) = self.steps_type(&place)? else { return Ok(false) };
        if matches!(*item, Type::Int | Type::Float | Type::Bool | Type::Sized(_)) {
            return Ok(false);
        }
        let (at, and) = (self.expr(at)?, self.expr(and)?);
        let mut write_backs = Vec::new();
        let list = self.changeable(place, &mut write_backs, span)?;
        let (name, args) = ("list.swap".to_owned(), vec![list, at, and]);
        self.emit(InstKind::Builtin { dest: None, name, args, changes: true }, span);
        self.write_back(write_backs, span)?;
        Ok(true)
    }

    /// The values of `a, b = b, a`, each held apart from what it was read from, since that may be
    /// changed before it's given: what a tuple of them would hold, with no tuple made.
    fn parts_apart(&mut self, value: &Expr, items: &[Expr]) -> Lowered<Vec<(Operand, Type)>> {
        let ty = self.ty(value)?;
        let Type::Tuple(types) = ty else { return Err("a tuple has another type".to_owned()) };
        let mut reads = Reads::default();
        for (item, wanted) in items.iter().zip(&types) {
            let part = self.expr(item)?;
            let part = self.coerce(part, wanted, item.span)?;
            reads.add(self, part);
        }
        let mut parts = Vec::with_capacity(types.len());
        for (part, ty) in reads.finish(self, value.span).into_iter().zip(types) {
            let named = matches!(&part, Operand::Local(held)
                if self.locals.get(held.0).is_some_and(|local| local.name.is_some()));
            if !named {
                parts.push((part, ty));
                continue;
            }
            let apart = self.temporary(ty.clone());
            self.emit(InstKind::Copy { dest: apart, value: part }, value.span);
            parts.push((Operand::Local(apart), ty));
        }
        Ok(parts)
    }

    /// `for name, count in pairs()` with the `yield` of `pairs` copied in: each name is new, and
    /// holds its item of the tuple as the type the function yields it as.
    pub(super) fn bind_yielded(&mut self, names: &[Expr], value: &Expr, span: Span) -> Lowered<()> {
        let value = self.expr(value)?;
        let Some(Type::Tuple(given)) = crate::type_in(&self.locals, &value) else {
            return Err("it unpacks something other than a tuple".to_owned());
        };
        let first = names.first().map(|name| &name.kind);
        let yields = if let Some(ExprKind::Name(first)) = first { self.yields_in(first) } else { None };
        let wanted = match yields {
            Some(Type::Tuple(items)) if items.len() == given.len() => items.clone(),
            _ => given.clone(),
        };
        for (at, ((name, given), wanted)) in names.iter().zip(given).zip(wanted).enumerate() {
            let ExprKind::Name(name) = &name.kind else {
                return Err("it unpacks into something other than names".to_owned());
            };
            let part = self.temporary(given);
            self.emit(InstKind::GetTupleItem { dest: part, value: value.clone(), at }, span);
            let part = self.coerce(Operand::Local(part), &wanted, span)?;
            let dest = self.declare(name, wanted);
            self.emit(InstKind::Copy { dest, value: part }, span);
        }
        Ok(())
    }

    /// `object[start:end]`.
    pub(super) fn slice(
        &mut self,
        expr: &Expr,
        object: &Expr,
        (start, end): (Option<&Expr>, Option<&Expr>),
    ) -> Lowered<Operand> {
        let ty = self.ty(expr)?;
        let mut reads = Reads::default();
        let object = self.expr(object)?;
        reads.add(self, object);
        let (has_start, has_end) = (start.is_some(), end.is_some());
        for bound in [start, end].into_iter().flatten() {
            // A bound counting from the back stays a number, as a tuple's has to be known.
            let bound = match &bound.kind {
                ExprKind::Unary { op: UnaryOp::Neg, expr } => match expr.kind {
                    ExprKind::Int(at) => Operand::Int(-at),
                    _ => self.expr(bound)?,
                },
                _ => self.expr(bound)?,
            };
            reads.add(self, bound);
        }
        let mut values = reads.finish(self, expr.span).into_iter();
        let object = values.next().ok_or("a slice lost what it's of")?;
        let start = if has_start { values.next() } else { None };
        let end = if has_end { values.next() } else { None };
        let dest = self.temporary(ty);
        self.emit(InstKind::Slice { dest, object, start, end }, expr.span);
        Ok(Operand::Local(dest))
    }

    /// A comprehension: a new collection, filled by a loop. `cond` going false moves on to
    /// the next item.
    pub(super) fn comprehension(
        &mut self,
        expr: &Expr,
        kind: CompKind,
        parts: &Parts<'_>,
        (names, iter): (&[String], &Expr),
    ) -> Lowered<Operand> {
        let span = expr.span;
        // Unlifted, going through a server's connections in order is a correct way to run one
        // over `parallel(server)`, as a loop does.
        let iter = match super::parallel::parallel_items(iter) {
            Some(items) if self.type_at(items.span) == Some(Type::Named("Server".to_owned())) => items,
            _ => iter,
        };
        if kind == CompKind::Generator {
            return self.generator_expression(expr, (parts.elem, parts.cond), (names, iter));
        }
        // What collects a generator written in place has the generator's span, and what collects
        // a `Table` or a type with an `iter` of its own has the span of that value.
        let ty = match self.ty(expr)? {
            Type::Iterator(item, _) | Type::Table(item) => Type::List(item),
            ty => self.own_iter_items(&ty).map_or(ty, |item| Type::List(Box::new(item))),
        };
        let dest = self.temporary(ty);
        self.emit(
            match kind {
                CompKind::List | CompKind::Generator => InstKind::MakeList { dest, items: Vec::new() },
                CompKind::Set => InstKind::MakeSet { dest, items: Vec::new() },
                CompKind::Dict => InstKind::MakeDict { dest, pairs: Vec::new() },
            },
            span,
        );
        if self.fused_comprehension((dest, kind), parts, (names, iter), span)? {
            return Ok(Operand::Local(dest));
        }
        let over = Over { names, iter, back: None };
        self.looping(over, span, |lowering| lowering.fill(dest, kind, parts, span))?;
        Ok(Operand::Local(dest))
    }

    /// A comprehension over a stage, as the plain loops it fuses into, whose innermost part
    /// fills the collection.
    fn fused_comprehension(
        &mut self,
        (dest, kind): (LocalId, CompKind),
        parts: &Parts<'_>,
        (names, iter): (&[String], &Expr),
        span: Span,
    ) -> Lowered<bool> {
        let marker = Stmt { kind: StmtKind::Expr(name_expr(FILL, span)), span };
        let body = match parts.cond {
            Some(cond) => {
                let kind = StmtKind::If { branches: vec![(cond.clone(), vec![marker])], otherwise: None };
                vec![Stmt { kind, span }]
            }
            None => vec![marker],
        };
        // Pushed first, as what fills the collection is part of what the loop runs.
        self.fills.push(Fill { dest, kind, elem: parts.elem.clone(), value: parts.value.cloned() });
        let expansion = self.expanded(names, iter, &body);
        let fused = expansion.is_some();
        let lowered = expansion.map_or(Ok(()), |expansion| self.fused(names, expansion));
        self.fills.pop();
        lowered?;
        Ok(fused)
    }

    /// The type of a value a stage's copy binds. What fusing wrote itself has no type of its
    /// own at its span.
    pub(super) fn fused_type(&self, value: &Expr) -> Lowered<Type> {
        match &value.kind {
            ExprKind::Bool(_) => Ok(Type::Bool),
            ExprKind::Int(_) => Ok(Type::Int),
            ExprKind::Float(_) => Ok(Type::Float),
            ExprKind::Name(name) if name.starts_with('\0') => self
                .lookup(name)
                .map(|local| self.local_type(local))
                .ok_or_else(|| format!("`{name}` has no type")),
            _ => self.ty(value),
        }
    }

    /// Fills the collection of the fused comprehension being lowered.
    pub(super) fn fill_marker(&mut self, span: Span) -> Lowered<()> {
        let Fill { dest, kind, elem, value } = self.fills.pop().ok_or("a fill outside a comprehension")?;
        let parts = Parts { elem: &elem, value: value.as_ref(), cond: None };
        let filled = self.fill(dest, kind, &parts, span);
        self.fills.push(Fill { dest, kind, elem, value });
        filled
    }

    /// `for names in iter: body` with no generator, if `iter` is a stage that fuses.
    pub(super) fn expanded(&self, names: &[String], iter: &Expr, body: &[Stmt]) -> Option<fuse::Expansion> {
        // A stage over `parallel(xs)` is read as a stream, made in parallel, not fused in order.
        let mut stage = iter;
        while let ExprKind::Comprehension { kind: CompKind::Generator, iter: inner, .. } = &stage.kind {
            if self.streams(stage) {
                return None;
            }
            stage = inner;
        }
        if !self.reads_the_same(names, iter, body) {
            return None;
        }
        let generator = |key: &str| {
            let copying = self.copied.iter().any(|(copied, ..)| copied == key);
            let base = self.context.base_key(key);
            if copying { None } else { self.context.generators.get(base.as_str()).map(|def| (*def).clone()) }
        };
        let is_local = |name: &str| self.lookup(name).is_some();
        // A method's key names the copy of its type the object is, like `Deque[int].pop`.
        let method = |object: &Expr, name: &str| {
            let ty = self.type_at(object.span)?;
            Some(format!("{}.{name}", super::calls::owner_name(&ty)?))
        };
        let steady = |name: &str| !self.turn_changes(body, &[name]) && !self.value_changes(iter, &[name]);
        let around = fuse::Surroundings {
            generator: &generator,
            is_local: &is_local,
            method: &method,
            steady: &steady,
        };
        let expansion = fuse::expand(names, iter, body, &around)?;
        let within = self.yielded.is_empty() || self.fused_size + expansion.size() < MOST_FUSED;
        within.then_some(expansion)
    }

    /// Lowers the statements a stage fused into, giving its items in `names`, with the types of a
    /// yield function copied.
    pub(super) fn fused(&mut self, names: &[String], expansion: fuse::Expansion) -> Lowered<()> {
        if self.yielded.is_empty() {
            self.fused_size = 0;
        }
        self.fused_size += expansion.size();
        let copied = expansion.copied.and_then(|key| {
            let body = self.context.signatures.types().body(&self.context.base_key(&key))?;
            // A method of a generic type's copy reads its types with that copy's.
            let subst = key
                .rsplit_once('.')
                .and_then(|(owner, _)| self.context.type_instance(owner))
                .map(|instance| instance.subst);
            Some((key, body, subst))
        });
        let mut yields = None;
        if let Some((key, _, subst)) = &copied
            && let Some(raw) = self.context.signatures.get(&self.context.base_key(key))
        {
            let signature = match subst {
                Some(subst) => self.context.instantiate(raw, subst),
                None => self.context.instantiate(raw, &self.subst),
            };
            // One that can fail gives a result holding its iterator.
            let given = match &signature.returns {
                Type::Result(given, _) => given,
                given => given,
            };
            if let Type::Iterator(item, _) = given {
                yields = Some(item.as_ref().clone());
            }
            for (fresh, param) in &expansion.params {
                if let Some(found) = signature.params.iter().find(|each| each.name == *param) {
                    self.bound.insert(fresh.clone(), found.ty.clone());
                }
            }
        }
        let copying = copied.is_some();
        self.copied.extend(copied);
        self.yielded.push((names.to_vec(), yields));
        self.scopes.push(HashMap::new());
        let lowered = self.stmts(&expansion.stmts, Tail::Drop);
        self.scopes.pop();
        self.yielded.pop();
        if copying {
            self.copied.pop();
        }
        lowered
    }

    /// The type a loop's name holds an item of the yield function copied in, `given` the type of
    /// the value yielded: what the function says it yields, which can be wider, as `(int, int?)`
    /// where it yields `(1, None)`, so the name reads as the checker has it.
    pub(super) fn yielded_as(&self, name: &str, given: Type) -> Type {
        self.yields_in(name).and_then(|yields| self.held(yields)).unwrap_or(given)
    }

    /// What the yield function copied in for the loop with this name in it yields. It isn't always
    /// the innermost one: its `yield` can be in a loop over another, copied into it.
    fn yields_in(&self, name: &str) -> Option<&Type> {
        self.yielded.iter().rev().find(|(names, _)| names.iter().any(|each| each == name))?.1.as_ref()
    }

    /// Goes on to the next time around a comprehension's loop unless its `if` holds.
    pub(super) fn only_if(&mut self, cond: Option<&Expr>) -> Lowered<()> {
        let Some(cond) = cond else { return Ok(()) };
        let cond = self.expr(cond)?;
        let next = self.loops.last().ok_or("a comprehension outside its loop")?.next;
        let then = self.new_block();
        self.finish(Terminator::Branch { cond, then, otherwise: next });
        self.current = then;
        Ok(())
    }

    /// One time around a comprehension's loop.
    fn fill(&mut self, dest: LocalId, kind: CompKind, parts: &Parts<'_>, span: Span) -> Lowered<()> {
        self.only_if(parts.cond)?;
        let elem = self.expr(parts.elem)?;
        // Held as the collection's items are: what a check left of a union is tagged as the whole.
        let (item, held) = match self.local_type(dest) {
            Type::Dict(key, value) => (*key, Some(*value)),
            Type::List(item) | Type::Set(item) => (*item, None),
            other => return Err(format!("a comprehension makes {other}")),
        };
        let elem = self.coerce(elem, &item, parts.elem.span)?;
        if let (CompKind::Dict, Some(value), Some(held)) = (kind, parts.value, held) {
            let at = value.span;
            let value = self.expr(value)?;
            let value = self.coerce(value, &held, at)?;
            self.emit(InstKind::SetIndex { object: dest, path: Vec::new(), index: elem, value }, span);
            return Ok(());
        }
        let name = if matches!(kind, CompKind::Set) { "set.add" } else { "list.append" };
        let args = vec![Operand::Local(dest), elem];
        self.emit(InstKind::Builtin { dest: None, name: name.to_owned(), args, changes: true }, span);
        Ok(())
    }
}
