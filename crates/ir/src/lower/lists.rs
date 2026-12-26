//! Lists and strs: writing lists out, reading and changing items, `in`, f-strings, and `for`
//! loops, which count in a local of their own.

use std::collections::HashMap;

use fennec_check::Type;
use fennec_syntax::{BinOp, CompKind, Expr, ExprKind, FStrPart, Span, Stmt, StmtKind, UnaryOp};

use super::calls::owner_name;
use super::generics::FunctionInstance;
use super::places::{Leaving, Place};
use super::{Loop, Lowered, Lowering, Tail};
use crate::{BlockId, FormatPart, InstKind, LocalId, Operand, Terminator};

/// What a `for` loop counts through. Its names hold the count, or the item at the count,
/// unpacked when there are several.
pub(super) struct Counting<'a> {
    pub(super) names: &'a [String],
    pub(super) first: Operand,
    pub(super) limit: Operand,
    pub(super) down: bool,
    pub(super) items: Option<(LocalId, Type)>,
    /// Where each item goes back to, for a `for mut` loop.
    pub(super) back: Option<Back>,
}

/// Where a `for mut` loop's items go back to.
pub(super) struct Back {
    place: Place,
    /// It goes through `Table` items by their `Id`s, not by position.
    by_id: bool,
    /// The place is a local holding a list made its place's own, whose items go straight back in.
    its_own: bool,
}

impl Back {
    /// Items that go straight back into a list made its place's own (see `where_it_is`).
    pub(super) fn into_its_own(list: LocalId) -> Back {
        Back { place: Place::new(list, Vec::new()), by_id: false, its_own: true }
    }
}

/// A `Table` a loop goes through by its slots: read once, or from its place each time it's asked.
/// A `for ref` loop's place is found before the loop, so its indexes aren't worked out again.
struct Walk<'a> {
    iter: &'a Expr,
    once: Option<Operand>,
    place: Option<&'a Place>,
    span: Span,
}

impl Walk<'_> {
    /// Asks the `Table` something of itself, or of the slot `count` is at, into `dest`.
    fn ask(
        &self,
        lowering: &mut Lowering<'_>,
        dest: LocalId,
        name: &str,
        count: Option<LocalId>,
    ) -> Lowered<()> {
        let table = match (&self.once, self.place) {
            (Some(value), _) => value.clone(),
            (None, Some(place)) => lowering.read_steps(place.local, &place.steps, self.span)?,
            (None, None) => lowering.expr(self.iter)?,
        };
        let mut args = vec![table];
        args.extend(count.map(Operand::Local));
        let kind = InstKind::Builtin { dest: Some(dest), name: name.to_owned(), args, changes: false };
        lowering.emit(kind, self.span);
        Ok(())
    }
}

/// What a loop goes through.
pub(super) struct Over<'a> {
    pub(super) names: &'a [String],
    pub(super) iter: &'a Expr,
    pub(super) back: Option<Back>,
}

/// The builtins that go through what they're given and take only a list, though the checker lets
/// them go through a set, a dict or a string: those are given to them as a new list of the set's
/// items, the dict's keys or the string's characters, where they aren't gone through in place
/// (`folded_in_place`).
const WALKED_AS_LISTS: &[&str] =
    &["max", "min", "sum", "any", "all", "reversed", "zip", "enumerate", "sorted", "set", "parallel"];

impl Lowering<'_> {
    /// `sum`, `any`, `all`, `max` or `min` of a set, a dict or a string, gone through where it is
    /// with no list made of it: a set or a dict by its keys, whose walk reads its slots in place,
    /// and a string by its characters, as a `for` loop over each goes. What it gives, or `None`
    /// for anything else, which `walked_as_lists` gives a list. `max` and `min` here take ints and
    /// strings, and `sum` ints and floats, added in order as the list's `sum` adds them: floats
    /// order with NaN apart in `max`, so they're given a list.
    pub(super) fn folded_in_place(
        &mut self,
        name: &str,
        values: &[Operand],
        keep: Option<&Type>,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        let [walked, rest @ ..] = values else { return Ok(None) };
        let item = match crate::type_in(&self.locals, walked) {
            Some(Type::Set(item) | Type::Dict(item, _)) => *item,
            Some(Type::Str) => Type::Str,
            _ => return Ok(None),
        };
        let Some(gives) = keep.cloned().or_else(|| self.type_at(span)) else { return Ok(None) };
        let walked = walked.clone();
        let folded = match (name, rest, &item) {
            ("sum" | "sum.start", [] | [_], Type::Int | Type::Float) => {
                self.summed_in_place(walked, rest.first().cloned(), &gives, span)?
            }
            ("any" | "all", [], Type::Bool) => self.tested_in_place(walked, name == "any", span)?,
            ("max" | "min", [], Type::Int | Type::Str) => self.best_in_place(walked, (name, &item), span)?,
            _ => return Ok(None),
        };
        let dest = self.temporary(gives);
        self.emit(InstKind::Copy { dest, value: folded }, span);
        Ok(Some(dest))
    }

    /// Runs `body` for each of a set's items, a dict's keys or a string's characters, in order,
    /// given each: a set or a dict through its keys, which a loop that only reads them never
    /// makes, and a string as a `for` loop goes through one.
    fn walk_in_place<F>(&mut self, walked: Operand, span: Span, body: F) -> Lowered<()>
    where
        F: FnOnce(&mut Self, Operand) -> Lowered<()>,
    {
        let names = ["\0walked".to_owned()];
        let each = |lowering: &mut Self| {
            lowering
                .lookup("\0walked")
                .map(Operand::Local)
                .ok_or_else(|| "a walked item has no name".to_owned())
        };
        match crate::type_in(&self.locals, &walked) {
            Some(Type::Set(item) | Type::Dict(item, _)) => {
                let keys = self.temporary(Type::List(item.clone()));
                let (name, args) = ("dict.keys".to_owned(), vec![walked]);
                self.emit(InstKind::Builtin { dest: Some(keys), name, args, changes: false }, span);
                self.count_through(&names, (keys, *item), None, span, |lowering| {
                    let item = each(lowering)?;
                    body(lowering, item)
                })
            }
            Some(Type::Str) => self.through_text(&names, walked, span, |lowering| {
                let item = each(lowering)?;
                body(lowering, item)
            }),
            _ => Err("it goes through something other than a set, a dict or a string".to_owned()),
        }
    }

    /// `sum` of what's walked, from `start` or zero, each added in order.
    fn summed_in_place(
        &mut self,
        walked: Operand,
        start: Option<Operand>,
        gives: &Type,
        span: Span,
    ) -> Lowered<Operand> {
        let total = self.temporary(gives.clone());
        let start = match start {
            Some(start) => self.coerce(start, gives, span)?,
            None if *gives == Type::Float => Operand::Float(0.0),
            None => Operand::Int(0),
        };
        self.emit(InstKind::Copy { dest: total, value: start }, span);
        self.walk_in_place(walked, span, |lowering, each| {
            let each = lowering.coerce(each, gives, span)?;
            let added = lowering.operate(BinOp::Add, (Operand::Local(total), each), gives, span)?;
            lowering.emit(InstKind::Copy { dest: total, value: added }, span);
            Ok(())
        })?;
        Ok(Operand::Local(total))
    }

    /// `any` or `all` of the bools walked: whether one is true, or none is false.
    fn tested_in_place(&mut self, walked: Operand, any: bool, span: Span) -> Lowered<Operand> {
        let found = self.temporary(Type::Bool);
        self.emit(InstKind::Copy { dest: found, value: Operand::Bool(!any) }, span);
        self.walk_in_place(walked, span, |lowering, each| {
            let (settles, next) = (lowering.new_block(), lowering.new_block());
            let (then, otherwise) = if any { (settles, next) } else { (next, settles) };
            lowering.finish(Terminator::Branch { cond: each, then, otherwise });
            lowering.current = settles;
            lowering.emit(InstKind::Copy { dest: found, value: Operand::Bool(any) }, span);
            lowering.finish(Terminator::Jump(next));
            lowering.current = next;
            Ok(())
        })?;
        Ok(Operand::Local(found))
    }

    /// `max` or `min` of the ints or strings walked: the first that beats every one before it,
    /// and a stop, as for an empty list, when there are none.
    fn best_in_place(
        &mut self,
        walked: Operand,
        (name, item): (&str, &Type),
        span: Span,
    ) -> Lowered<Operand> {
        let best = self.temporary(item.clone());
        let zero = if *item == Type::Str { Operand::Str(String::new()) } else { Operand::Int(0) };
        self.emit(InstKind::Copy { dest: best, value: zero }, span);
        let first = self.temporary(Type::Bool);
        self.emit(InstKind::Copy { dest: first, value: Operand::Bool(true) }, span);
        let beats = if name == "max" { BinOp::Gt } else { BinOp::Lt };
        self.walk_in_place(walked, span, |lowering, each| {
            let (take, weigh, next) = (lowering.new_block(), lowering.new_block(), lowering.new_block());
            lowering.finish(Terminator::Branch { cond: Operand::Local(first), then: take, otherwise: weigh });
            lowering.current = weigh;
            let better = lowering.operate(beats, (each.clone(), Operand::Local(best)), &Type::Bool, span)?;
            lowering.finish(Terminator::Branch { cond: better, then: take, otherwise: next });
            lowering.current = take;
            lowering.emit(InstKind::Copy { dest: best, value: each }, span);
            lowering.emit(InstKind::Copy { dest: first, value: Operand::Bool(false) }, span);
            lowering.finish(Terminator::Jump(next));
            lowering.current = next;
            Ok(())
        })?;
        let (empty, found) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(first), then: empty, otherwise: found });
        self.current = empty;
        self.finish(Terminator::Stop {
            message: format!("`{name}` of an empty list"),
            span,
            through: Box::default(),
        });
        self.current = found;
        Ok(Operand::Local(best))
    }

    /// Gives a builtin that goes through what it's given, and takes only a list, a set's items, a
    /// dict's keys or a string's characters as a new list of them, in the order a `for` loop goes
    /// through them. `max` and `min` go through what they're given only when it's one value, with
    /// a `key=` or not: given several they compare them, so two strings stay strings. `sum` goes
    /// through its first. A string's characters go only to `max`, `min`, `zip`, `parallel` and `sorted` with a
    /// `key=`: `enumerate` goes through a string as it is already, and `reversed` of one gives a
    /// string. `sorted` without a `key=` takes each as it is, and `set` all but a dict, whose
    /// values it leaves behind.
    pub(super) fn walked_as_lists(&mut self, name: &str, values: &mut [Operand], span: Span) {
        let called = name.split('.').next().unwrap_or(name);
        if !WALKED_AS_LISTS.contains(&called) {
            return;
        }
        let keyed = matches!(name, "max.key" | "min.key" | "sorted.key" | "sorted.key.reverse");
        let walked = match called {
            "max" | "min" => usize::from(values.len() == if keyed { 2 } else { 1 }),
            "sum" | "set" => values.len().min(1),
            "sorted" => usize::from(keyed),
            _ => values.len(),
        };
        for value in values.iter_mut().take(walked) {
            let item = match crate::type_in(&self.locals, value) {
                Some(Type::Set(_)) if called == "set" => continue,
                Some(Type::Set(item) | Type::Dict(item, _)) => *item,
                Some(Type::Str) if matches!(called, "max" | "min" | "zip" | "sorted" | "parallel") => {
                    Type::Str
                }
                _ => continue,
            };
            let list = self.temporary(Type::List(Box::new(item)));
            let (name, args) = ("list".to_owned(), vec![value.clone()]);
            self.emit(InstKind::Builtin { dest: Some(list), name, args, changes: false }, span);
            *value = Operand::Local(list);
        }
    }

    /// `list.pop()` on a place that can be read twice, like `self.items`: the last item, or
    /// `None` when it's empty. The length is tested first, and only then is the list taken
    /// out, popped and put back, with nothing between, so it has one owner while it changes and
    /// isn't copied.
    pub(super) fn pop_or_none(
        &mut self,
        callee: &Expr,
        object: &Expr,
        keep: Option<&Type>,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        let list = self.expr(object)?;
        let listed = crate::type_in(&self.locals, &list);
        let dest = keep.map(|ty| self.temporary(ty.clone()));
        let some = self.when_not_empty(list, dest, span);
        self.popping = true;
        // What's popped is the list's item as it is. An item that's an optional itself, as a
        // `list[str?]`'s is, makes the pop's own optional (which flattens into it). Taking the
        // item for what's inside that optional popped a `str?` as a `str` (#2282).
        let item = match listed {
            Some(Type::List(item)) => keep.map(|_| *item),
            _ => match keep {
                Some(Type::Optional(item)) => Some((**item).clone()),
                other => other.cloned(),
            },
        };
        let popped = self.call(callee, &[], item, span);
        self.popping = false;
        self.popped_into(dest, popped?, keep, some, span)
    }

    /// The same for a place that can't be read twice, tested and popped where it is. A list in
    /// a field may be copied here, since the test comes between taking it out and putting it back.
    pub(super) fn pop_in_block(
        &mut self,
        values: Vec<Operand>,
        keep: Option<&Type>,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        let list = values.first().cloned().ok_or("`pop` with nothing to pop")?;
        let Some(Type::List(item)) = crate::type_in(&self.locals, &list) else {
            return Err("`pop` on something that isn't a list".to_owned());
        };
        let dest = keep.map(|ty| self.temporary(ty.clone()));
        let some = self.when_not_empty(list, dest, span);
        let popped = dest.map(|_| self.temporary(*item));
        let name = "list.pop".to_owned();
        self.emit(InstKind::Builtin { dest: popped, name, args: values, changes: true }, span);
        self.popped_into(dest, popped, keep, some, span)
    }

    /// `pop(at)` or `pop(key)` on a place that can be read twice: its argument worked out once,
    /// then the test on what the place holds, then, where it found something, the pop itself,
    /// which takes the place out, pops and puts it back with nothing between, so it isn't copied.
    pub(super) fn pop_at_or_none(
        &mut self,
        callee: &Expr,
        (object, at): (&Expr, &Expr),
        keep: Option<&Type>,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        let from = (self.current, self.next_inst(), self.changed.len());
        let held = self.expr(object)?;
        let (item, at) = match crate::type_in(&self.locals, &held) {
            Some(Type::List(item)) => (*item, self.expr(at)?),
            Some(Type::Dict(key, value)) => {
                let given = self.expr(at)?;
                (*value, self.coerce(given, &key, at.span)?)
            }
            _ => return Err("`pop` on something else".to_owned()),
        };
        // An index the argument changed, as in `rows[at].pop(next(ref at))`, names the same row the
        // second time.
        let mut as_read = HashMap::new();
        for name in super::places::index_names(object) {
            let Some(local) = self.lookup(name) else { continue };
            if let Operand::Local(kept) = self.kept_as_read(&Operand::Local(local), from, span) {
                as_read.insert(name.to_owned(), kept);
            }
        }
        let dest = keep.map(|ty| self.temporary(ty.clone()));
        let (none, some, join) = (self.new_block(), self.new_block(), self.new_block());
        self.test_there(held, at.clone(), (some, none), span);
        self.current = none;
        if let Some(dest) = dest {
            self.emit(InstKind::Copy { dest, value: Operand::None }, span);
        }
        self.finish(Terminator::Jump(join));
        self.current = some;
        self.popping = true;
        self.given_args = Some(vec![at]);
        self.scopes.push(as_read);
        let popped = self.call(callee, &[], keep.map(|_| item), span);
        self.scopes.pop();
        self.popping = false;
        self.given_args = None;
        self.popped_into(dest, popped?, keep, join, span)
    }

    /// Branches to `then` when `held`, a list or a dict, holds what `at` asks for, and to
    /// `otherwise` when it doesn't: a position with `-len <= at < len`, as `items[at]` counts, or
    /// a key.
    fn test_there(&mut self, held: Operand, at: Operand, (then, otherwise): (BlockId, BlockId), span: Span) {
        if matches!(crate::type_in(&self.locals, &held), Some(Type::List(_))) {
            let length = self.temporary(Type::Int);
            let args = vec![held];
            self.emit(
                InstKind::Builtin { dest: Some(length), name: "list.len".to_owned(), args, changes: false },
                span,
            );
            let least = self.temporary(Type::Int);
            let (lhs, rhs) = (Operand::Int(0), Operand::Local(length));
            self.emit(InstKind::Binary { dest: least, op: BinOp::Sub, lhs, rhs }, span);
            let (from_front, checked) = (self.temporary(Type::Bool), self.new_block());
            let (lhs, rhs) = (at.clone(), Operand::Local(least));
            self.emit(InstKind::Binary { dest: from_front, op: BinOp::GtEq, lhs, rhs }, span);
            self.finish(Terminator::Branch { cond: Operand::Local(from_front), then: checked, otherwise });
            self.current = checked;
            let before_end = self.temporary(Type::Bool);
            let (lhs, rhs) = (at, Operand::Local(length));
            self.emit(InstKind::Binary { dest: before_end, op: BinOp::Lt, lhs, rhs }, span);
            self.finish(Terminator::Branch { cond: Operand::Local(before_end), then, otherwise });
        } else {
            let found = self.temporary(Type::Bool);
            let args = vec![held, at];
            self.emit(
                InstKind::Builtin {
                    dest: Some(found),
                    name: "dict.contains".to_owned(),
                    args,
                    changes: false,
                },
                span,
            );
            self.finish(Terminator::Branch { cond: Operand::Local(found), then, otherwise });
        }
    }

    /// `pop()`, `pop(at)` or `pop(key)`, given what it's called on and with, each giving `None` for
    /// what isn't there.
    pub(super) fn popped_or_none(
        &mut self,
        name: &str,
        values: Vec<Operand>,
        keep: Option<&Type>,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        if values.len() == 1 {
            return self.pop_in_block(values, keep, span);
        }
        self.pop_if_there(name, values, keep, span)
    }

    /// `pop(at)` on a list and `pop(key)` on a dict, which give `None` for a position or a key that
    /// isn't there: the test comes first, and the pop runs only where it found something, so the
    /// builtin it runs never misses.
    pub(super) fn pop_if_there(
        &mut self,
        name: &str,
        values: Vec<Operand>,
        keep: Option<&Type>,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        let [held, at] = values.as_slice() else { return Err(format!("`{name}` given other than one")) };
        let (held, at) = (held.clone(), at.clone());
        let item = match crate::type_in(&self.locals, &held) {
            Some(Type::List(item)) => *item,
            Some(Type::Dict(_, value)) => *value,
            _ => return Err(format!("`{name}` on something else")),
        };
        let dest = keep.map(|ty| self.temporary(ty.clone()));
        let (none, some, join) = (self.new_block(), self.new_block(), self.new_block());
        self.test_there(held, at, (some, none), span);
        self.current = none;
        if let Some(dest) = dest {
            self.emit(InstKind::Copy { dest, value: Operand::None }, span);
        }
        self.finish(Terminator::Jump(join));
        self.current = some;
        let popped = dest.map(|_| self.temporary(item));
        self.emit(
            InstKind::Builtin { dest: popped, name: name.to_owned(), args: values, changes: true },
            span,
        );
        self.popped_into(dest, popped, keep, join, span)
    }

    /// Tests whether `list` is empty, giving `dest` `None` if it is, and carries on in the block
    /// where it isn't. It gives back the block that the two meet in.
    fn when_not_empty(&mut self, list: Operand, dest: Option<LocalId>, span: Span) -> BlockId {
        let length = self.temporary(Type::Int);
        let name = "list.len".to_owned();
        self.emit(InstKind::Builtin { dest: Some(length), name, args: vec![list], changes: false }, span);
        let empty = self.temporary(Type::Bool);
        let (lhs, rhs) = (Operand::Local(length), Operand::Int(0));
        self.emit(InstKind::Binary { dest: empty, op: BinOp::Eq, lhs, rhs }, span);
        let (none, some, join) = (self.new_block(), self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(empty), then: none, otherwise: some });
        self.current = none;
        if let Some(dest) = dest {
            self.emit(InstKind::Copy { dest, value: Operand::None }, span);
        }
        self.finish(Terminator::Jump(join));
        self.current = some;
        join
    }

    /// Puts what was popped in `dest` as an optional, and goes on where the empty case meets it.
    fn popped_into(
        &mut self,
        dest: Option<LocalId>,
        popped: Option<LocalId>,
        keep: Option<&Type>,
        join: BlockId,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        if let (Some(dest), Some(popped), Some(ty)) = (dest, popped, keep) {
            let value = self.coerce(Operand::Local(popped), ty, span)?;
            self.emit(InstKind::Copy { dest, value }, span);
        }
        self.finish(Terminator::Jump(join));
        self.current = join;
        Ok(dest)
    }

    pub(super) fn list(&mut self, expr: &Expr, items: &[Expr]) -> Lowered<Operand> {
        let ty = self.ty(expr)?;
        let (Type::List(item) | Type::Array(item, _)) = &ty else {
            return Err("a list has another type".to_owned());
        };
        let values = self.items_as(items, item, expr.span)?;
        let dest = self.temporary(ty);
        self.emit(InstKind::MakeList { dest, items: values }, expr.span);
        Ok(Operand::Local(dest))
    }

    /// What `embed_folder` gave: its paths and its files, each a list of constants, in an
    /// `EmbeddedFolder`.
    pub(super) fn folder(&mut self, files: &[(String, fennec_syntax::Blob)], span: Span) -> Operand {
        let paths = self.temporary(Type::List(Box::new(Type::Str)));
        let items = files.iter().map(|(path, _)| Operand::Str(path.clone())).collect();
        self.emit(InstKind::ConstantList { dest: paths, items }, span);
        let data = self.temporary(Type::List(Box::new(Type::Bytes)));
        let items = files.iter().map(|(_, data)| Operand::Bytes(data.clone())).collect();
        self.emit(InstKind::ConstantList { dest: data, items }, span);
        let dest = self.temporary(Type::Named("EmbeddedFolder".to_owned()));
        let fields = vec![Operand::Local(paths), Operand::Local(data)];
        self.emit(InstKind::Make { dest, type_name: "EmbeddedFolder".to_owned(), fields }, span);
        Operand::Local(dest)
    }

    /// `object[index]`. A tuple's item at a position written as a number is known here, and a
    /// part of a split text is found where it is, with no list made.
    pub(super) fn get_index(&mut self, expr: &Expr, object: &Expr, index: &Expr) -> Lowered<Operand> {
        if let Some(split) = self.split_of(object) {
            return self.split_part(split, index, (expr.span, object.span));
        }
        let read = self.ty(expr)?;
        let held = self.type_at(object.span);
        // An item a `ref` name stands for, which a check has shown holds a value or one member of
        // its union, or which was given a tuple of narrower items than its own, is read as it's
        // held, then as what it's known to be.
        let known = self.item_held(held.as_ref(), index).filter(|item| *item != read);
        let ty = known.clone().unwrap_or_else(|| read.clone());
        let item = self.get_item(expr, (object, index), held.as_ref(), &ty)?;
        match known {
            Some(from) => self.narrowed_as(item, (&from, read), expr.span),
            None => Ok(item),
        }
    }

    /// The type an item is held as, where a check can show it holds something narrower.
    fn item_held(&self, held: Option<&Type>, index: &Expr) -> Option<Type> {
        let item = match (held?, &index.kind) {
            (Type::List(item) | Type::Array(item, _) | Type::Dict(_, item) | Type::Table(item), _) => {
                item.as_ref().clone()
            }
            (Type::Tuple(items), ExprKind::Int(at)) => items.get(usize::try_from(*at).ok()?)?.clone(),
            (Type::Named(owner), _) => {
                let (_, found) = self.resolve(&format!("{owner}.[]"), &[held.cloned()], None)?;
                found.returns
            }
            _ => return None,
        };
        let item = self.held(&item)?;
        let narrows = matches!(item, Type::Optional(_) | Type::Union(_) | Type::Errors(_) | Type::Tuple(_));
        narrows.then_some(item)
    }

    /// `object[index]`, an item held as `ty` by an object of type `held`.
    fn get_item(
        &mut self,
        expr: &Expr,
        (object, index): (&Expr, &Expr),
        held: Option<&Type>,
        ty: &Type,
    ) -> Lowered<Operand> {
        let ty = ty.clone();
        if let (Some(Type::Tuple(items)), ExprKind::Int(at)) = (held, &index.kind)
            && let Some(at) = usize::try_from(*at).ok().filter(|at| items.get(*at) == Some(&ty))
        {
            let value = self.expr(object)?;
            let dest = self.temporary(ty);
            self.emit(InstKind::GetTupleItem { dest, value, at }, expr.span);
            return Ok(Operand::Local(dest));
        }
        if let Some(Type::Tuple(items)) = held {
            return self.tuple_item_at(items, (object, index), &ty, expr.span);
        }
        let key = match held {
            Some(Type::List(_) | Type::Array(..) | Type::Str | Type::Bytes | Type::Tuple(_)) => Type::Int,
            Some(Type::Dict(key, _)) => {
                self.own_texts_within(key, &mut Vec::new(), index.span)?;
                *key.clone()
            }
            Some(Type::Table(item)) => Type::Id(item.clone()),
            Some(Type::Named(name)) if name == "Args" => {
                let object = self.expr(object)?;
                let index = self.expr(index)?;
                let dest = self.temporary(ty);
                self.emit(InstKind::GetIndex { dest, object, index }, expr.span);
                return Ok(Operand::Local(dest));
            }
            Some(Type::Named(owner)) => {
                let found = self.resolve(&format!("{owner}.[]"), &[held.cloned()], Some(&ty));
                if found.is_none() && self.has_mut_form(owner) {
                    let place = self.place_of(expr)?;
                    return self.read_steps(place.local, &place.steps, expr.span);
                }
                let param = found.as_ref().and_then(|(_, found)| found.params.get(1));
                param.ok_or_else(|| format!("it indexes `{owner}`, which has no `[]`"))?.ty.clone()
            }
            _ => return Err("it uses indexing on something the IR doesn't index".to_owned()),
        };
        let object = self.expr(object)?;
        let (object, index) = self.both(
            object,
            |lowering| {
                let lowered = lowering.expr(index)?;
                lowering.coerce(lowered, &key, index.span)
            },
            expr.span,
        )?;
        Ok(Operand::Local(self.read_item(held.unwrap_or(&ty), object, index, &ty, expr.span)))
    }

    /// A tuple's item at a position worked out as the program runs, as `pair[at]`, where its items
    /// join to `ty`: its items, each as `ty`, in a list indexed as any list is, so a negative
    /// index counts back from the end and one past either end crashes as a list's does (#2988).
    fn tuple_item_at(
        &mut self,
        items: &[Type],
        (object, index): (&Expr, &Expr),
        ty: &Type,
        span: Span,
    ) -> Lowered<Operand> {
        let tuple = self.expr(object)?;
        let (tuple, index) = self.both(
            tuple,
            |lowering| {
                let lowered = lowering.expr(index)?;
                lowering.coerce(lowered, &Type::Int, index.span)
            },
            span,
        )?;
        let mut listed = Vec::with_capacity(items.len());
        for (at, item) in items.iter().enumerate() {
            let part = self.temporary(item.clone());
            self.emit(InstKind::GetTupleItem { dest: part, value: tuple.clone(), at }, span);
            listed.push(self.coerce(Operand::Local(part), ty, span)?);
        }
        let list_type = Type::List(Box::new(ty.clone()));
        let list = self.temporary(list_type.clone());
        self.emit(InstKind::MakeList { dest: list, items: listed }, span);
        Ok(Operand::Local(self.read_item(&list_type, Operand::Local(list), index, ty, span)))
    }

    /// `item in value` when `value`'s type has its own `def in`: a call to it, with the value
    /// first, and `not in` its opposite. The item is worked out first, as it's written first.
    fn own_in(
        &mut self,
        op: BinOp,
        item: &Expr,
        items: &Expr,
        span: Span,
    ) -> Lowered<Option<(Operand, Operand, Operand)>> {
        let Some(held) = self.type_at(items.span) else { return Ok(None) };
        let Some(key) = owner_name(&held).map(|owner| format!("{owner}.in")) else { return Ok(None) };
        let given = [Some(held.clone()), self.type_at(item.span)];
        let Some((function, signature)) = self.resolve(&key, &given, None) else { return Ok(None) };
        let item = self.expr(item)?;
        let (item, items) = self.both(item, |lowering| lowering.expr(items), span)?;
        let own = self.context.functions.contains(self.context.base_key(&key).as_str());
        let item = match signature.params.get(1) {
            Some(param) if own => self.coerce(item, &param.ty, span)?,
            _ => item,
        };
        let dest = self.temporary(Type::Bool);
        let args = vec![items.clone(), item.clone()];
        self.emit(InstKind::Call { dest: Some(dest), function, args }, span);
        if op == BinOp::In {
            return Ok(Some((Operand::Local(dest), item, items)));
        }
        let flipped = self.temporary(Type::Bool);
        self.emit(InstKind::Unary { dest: flipped, op: UnaryOp::Not, value: Operand::Local(dest) }, span);
        Ok(Some((Operand::Local(flipped), item, items)))
    }

    /// `item in items`, and `not in`, on a collection.
    pub(super) fn contains(&mut self, op: BinOp, item: &Expr, items: &Expr, span: Span) -> Lowered<Operand> {
        self.contains_of(op, item, items, span).map(|(test, _, _)| test)
    }

    /// The same, with both sides.
    pub(super) fn contains_of(
        &mut self,
        op: BinOp,
        item: &Expr,
        items: &Expr,
        span: Span,
    ) -> Lowered<(Operand, Operand, Operand)> {
        if let Some(found) = self.own_in(op, item, items, span)? {
            return Ok(found);
        }
        if let Some(Type::Array(..)) = self.type_at(items.span) {
            return self.array_contains(op, item, items, span);
        }
        let owner = match self.type_at(items.span) {
            Some(
                ref ty @ (Type::List(_)
                | Type::Set(_)
                | Type::Dict(..)
                | Type::Table(_)
                | Type::Str
                | Type::Bytes),
            ) => owner_name(ty).unwrap_or_default().to_owned(),
            _ => return Err(format!("it uses `{}` on a type of its own", op.symbol())),
        };
        // A list of a type with its own `==` is asked item by item, each compared as `==` compares
        // it.
        if let Some(Type::List(held)) = self.type_at(items.span).and_then(|ty| self.held(&ty))
            && self.own_equality(&held)
        {
            let sought = self.expr(item)?;
            let sought = self.coerce(sought, &held, item.span)?;
            let (sought, list) = self.both(sought, |lowering| lowering.expr(items), span)?;
            let found = self.list_holds(list.clone(), sought.clone(), &held, span)?;
            if op == BinOp::In {
                return Ok((Operand::Local(found), sought, list));
            }
            let flipped = self.temporary(Type::Bool);
            let value = Operand::Local(found);
            self.emit(InstKind::Unary { dest: flipped, op: UnaryOp::Not, value }, span);
            return Ok((Operand::Local(flipped), sought, list));
        }
        let mut item_at = self.expr(item)?;
        // What's sought is made one of what's held, as a member among a union's values or an `int`
        // among a list of `int?`.
        if let Some(Type::List(held) | Type::Set(held) | Type::Dict(held, _)) = self.type_at(items.span) {
            item_at = self.coerce(item_at, &held, item.span)?;
        }
        let (item, items) = self.both(item_at, |lowering| lowering.expr(items), span)?;
        let dest = self.temporary(Type::Bool);
        let name = format!("{owner}.contains");
        let args = vec![items.clone(), item.clone()];
        self.emit(InstKind::Builtin { dest: Some(dest), name, args, changes: false }, span);
        if op == BinOp::In {
            return Ok((Operand::Local(dest), item, items));
        }
        let flipped = self.temporary(Type::Bool);
        let value = Operand::Local(dest);
        self.emit(InstKind::Unary { dest: flipped, op: UnaryOp::Not, value }, span);
        Ok((Operand::Local(flipped), item, items))
    }

    /// A value as printing shows it: when its type writes its own text with `def str`, that
    /// text, from a `StrWriter` the method fills. Any other value as it is, for printing to
    /// show as it always has.
    pub(super) fn shown(&mut self, expr: &Expr) -> Lowered<Operand> {
        let Some(held) = self.type_at(expr.span) else { return self.expr(expr) };
        // A failure shows its words. Inside another value it shows as it is.
        if self.is_failure(&held) {
            let error = self.expr(expr)?;
            return self.words_of(error, expr.span);
        }
        let writer = Type::Named("StrWriter".to_owned());
        if self.may_be_shared(&held) {
            let value = self.expr(expr)?;
            return self.shared_shown(value, &held, false, expr.span);
        }
        let Some(function) = self.own_str(&held) else {
            self.own_texts_within(&held, &mut Vec::new(), expr.span)?;
            return self.expr(expr);
        };
        let value = self.expr(expr)?;
        self.own_text_of(value, function, (writer, expr.span))
    }

    /// The text a value's own `def str` writes.
    pub(super) fn own_text_of(
        &mut self,
        value: Operand,
        function: String,
        (writer, span): (Type, Span),
    ) -> Lowered<Operand> {
        let out = self.make("StrWriter", &[], span)?;
        self.emit(InstKind::Call { dest: None, function, args: vec![value, out.clone()] }, span);
        let (text, _) = self
            .resolve("StrWriter.text", &[Some(writer)], None)
            .ok_or("it prints a value with its own `def str`, but `StrWriter.text` isn't there")?;
        let dest = self.temporary(Type::Str);
        self.emit(InstKind::Call { dest: Some(dest), function: text, args: vec![out] }, span);
        Ok(Operand::Local(dest))
    }

    /// Whether a value of this type is a `Secret` or has one in it. `seen` are the types looked at.
    pub(super) fn holds_secret(&self, held: &Type, seen: &mut Vec<Type>) -> bool {
        self.holds(held, seen, &|_, ty| ty.to_string().starts_with("Secret["))
    }

    /// Whether a value of this type is a generator or has one in it.
    pub(super) fn holds_generator(&self, held: &Type) -> bool {
        self.holds(held, &mut Vec::new(), &|_, ty| matches!(ty, Type::Iterator(..)))
    }

    /// Whether a value of this type is one `wanted` picks, or has one in it, however deep. `seen`
    /// are the types looked at.
    fn holds(&self, held: &Type, seen: &mut Vec<Type>, wanted: &dyn Fn(&Self, &Type) -> bool) -> bool {
        match held {
            Type::List(item)
            | Type::Array(item, _)
            | Type::Set(item)
            | Type::Optional(item)
            | Type::Table(item) => {
                return self.holds(item, seen, wanted);
            }
            Type::Dict(first, second) | Type::Result(first, second) => {
                return self.holds(first, seen, wanted) || self.holds(second, seen, wanted);
            }
            Type::Tuple(items) | Type::Union(items) => {
                return items.iter().any(|item| self.holds(item, seen, wanted));
            }
            Type::Iterator(..) => return wanted(self, held),
            Type::Named(_) | Type::Generic(..) => {}
            _ => return false,
        }
        let held = self.concrete(held);
        if seen.contains(&held) {
            return false;
        }
        seen.push(held.clone());
        let name = held.to_string();
        if wanted(self, &held) {
            return true;
        }
        self.types_within(&name).iter().any(|ty| self.holds(ty, seen, wanted))
    }

    /// The types of the fields of a struct or an error, or of an enum's cases, a copy of a generic
    /// one's as they are for that copy.
    fn types_within(&self, name: &str) -> Vec<Type> {
        let fields = self.struct_fields(name).unwrap_or_default();
        let cases = self.case_names(name).unwrap_or_default();
        let in_cases = cases.iter().filter_map(|case| self.case_fields(name, case)).flatten();
        fields.into_iter().chain(in_cases).map(|(_, ty)| ty).collect()
    }

    /// Has a function made for each type that writes its own text within a value of type `held`,
    /// for the runtime to call as it writes the value. `seen` are the types looked at already.
    pub(super) fn own_texts_within(&mut self, held: &Type, seen: &mut Vec<Type>, span: Span) -> Lowered<()> {
        match held {
            Type::List(item)
            | Type::Array(item, _)
            | Type::Set(item)
            | Type::Optional(item)
            | Type::Table(item) => {
                return self.own_texts_within(item, seen, span);
            }
            Type::Dict(first, second) | Type::Result(first, second) => {
                self.own_texts_within(first, seen, span)?;
                return self.own_texts_within(second, seen, span);
            }
            Type::Tuple(items) | Type::Union(items) => {
                return items.iter().try_for_each(|item| self.own_texts_within(item, seen, span));
            }
            Type::Named(_) | Type::Generic(..) => {}
            _ => return Ok(()),
        }
        // An enum's field as it's declared is `Secret[str]`, not yet the copy the program uses.
        let held = &self.concrete(held);
        if seen.contains(held) {
            return Ok(());
        }
        seen.push(held.clone());
        if let Some(function) = self.own_str_within(held) {
            return self.own_text_function(held, function, span);
        }
        let name = held.to_string();
        self.types_within(&name).iter().try_for_each(|ty| self.own_texts_within(ty, seen, span))
    }

    /// Makes the function giving the text a value of type `held` writes, if it isn't made yet.
    fn own_text_function(&mut self, held: &Type, function: String, span: Span) -> Lowered<()> {
        let key = format!("{held}.own_text");
        if self.context.own_texts.borrow().iter().any(|made| made.function == key) {
            return Ok(());
        }
        let instance =
            FunctionInstance { base: self.base.clone(), name: key.clone(), subst: self.subst.clone() };
        let mut made = self.lifting(&instance, Type::Str);
        let value = made.declare("value", held.clone());
        made.scopes.push(HashMap::new());
        let writer = Type::Named("StrWriter".to_owned());
        let text = made.own_text_of(Operand::Local(value), function, (writer, span))?;
        made.finish(Terminator::Return(Some(text)));
        self.lifted.extend(made.finished(1, Vec::new()));
        self.context.own_texts.borrow_mut().push(crate::OwnText { ty: held.clone(), function: key });
        Ok(())
    }

    /// The `def str` a type writes its own text with, if it has one.
    pub(super) fn own_str(&self, held: &Type) -> Option<String> {
        self.writes_text(held, "str")
    }

    /// What writes the text of a value of a type that writes its own inside another value: its
    /// `def str`, but for a `shared` value, which shows there as what it holds does.
    pub(super) fn own_str_within(&self, held: &Type) -> Option<String> {
        let shared = self.context.is_shared_value(held);
        self.writes_text(held, if shared { fennec_syntax::SHARED_WITHIN } else { "str" })
    }

    fn writes_text(&self, held: &Type, method: &str) -> Option<String> {
        let key = format!("{}.{method}", owner_name(held)?);
        let writer = Type::Named("StrWriter".to_owned());
        self.resolve(&key, &[Some(held.clone()), Some(writer)], None).map(|(function, _)| function)
    }

    pub(super) fn format(&mut self, parts: &[FStrPart], span: Span) -> Lowered<Operand> {
        let mut reads = super::order::Reads::default();
        for part in parts {
            if let FStrPart::Expr { expr, .. } = part {
                let value = self.shown(expr)?;
                reads.add(self, value);
            }
        }
        let mut values = reads.finish(self, span).into_iter();
        let mut lowered = Vec::with_capacity(parts.len());
        for part in parts {
            lowered.push(match part {
                FStrPart::Text(text) => FormatPart::Text(text.clone()),
                FStrPart::Expr { spec, .. } => {
                    let value = values.next().ok_or("a part of a string went missing")?;
                    FormatPart::Value { value, spec: spec.clone() }
                }
            });
        }
        let dest = self.temporary(Type::Str);
        self.emit(InstKind::Format { dest, parts: lowered }, span);
        Ok(Operand::Local(dest))
    }

    /// A `for` loop.
    pub(super) fn for_stmt(
        &mut self,
        (names, is_mut): (&[String], bool),
        iter: &Expr,
        body: &[Stmt],
        span: Span,
    ) -> Lowered<()> {
        if is_mut && let ([at, item], Some(call)) = (names, super::parallel::numbered_rounds(iter)) {
            return self.numbered_in_order((at, item), call, body, span);
        }
        // A `for mut` over `parallel(xs)` changes the items of `xs` where they are, and running
        // its iterations in order is a correct way to run it. So is going through a server's
        // connections in order, when they aren't each given a task.
        let in_order =
            |items: &Expr| is_mut || self.type_at(items.span) == Some(Type::Named("Server".to_owned()));
        let iter = match super::parallel::parallel_items(iter) {
            Some(items) if in_order(items) => items,
            _ => iter,
        };
        if !is_mut && let Some(expansion) = self.expanded(names, iter, body) {
            return self.fused(names, expansion);
        }
        if let (true, [name], Some(Type::Named(owner))) = (is_mut, names, self.type_at(iter.span))
            && self.has_mut_form(&owner)
        {
            return self.through_positions(name, (iter, &owner), body, span);
        }
        // Only the items of a list or `Table` are written back, and only one name holds them.
        let by_id = matches!(self.type_at(iter.span), Some(Type::Table(_)));
        let changes_items = is_mut
            && names.len() == 1
            && (by_id || matches!(self.type_at(iter.span), Some(Type::List(_) | Type::Array(..))));
        let place = if changes_items { Some(self.looped_place(iter, span)?) } else { None };
        if let Some(place) = &place
            && self.looped_where_it_is(names, (iter, place), body, span)?
        {
            return Ok(());
        }
        let back = place.map(|place| Back { place, by_id, its_own: false });
        let over = Over { names, iter, back };
        self.looping(over, span, |lowering| {
            let depth = lowering.leaving.len();
            let lowered = lowering.stmts(body, Tail::Drop).and_then(|()| lowering.undo_since(depth, span));
            lowering.leaving.truncate(depth);
            lowered
        })
    }

    /// `for at, mut item in enumerate(parallel(items))` whose rounds run in order: a count, up by one
    /// as each starts, and a `for mut` over `parallel(items)`, which is `call`.
    fn numbered_in_order(
        &mut self,
        (at, item): (&str, &String),
        call: &Expr,
        body: &[Stmt],
        span: Span,
    ) -> Lowered<()> {
        const COUNT: &str = "\0parallel.count";
        let name = |name: &str| Expr { kind: ExprKind::Name(name.to_owned()), span };
        let given = |target: &str, op: Option<BinOp>, value: Expr| {
            let kind = StmtKind::Assign { target: name(target), op, value, declare_mut: false, ty: None };
            Stmt { kind, span }
        };
        let one = Expr { kind: ExprKind::Int(1), span };
        let mut counted = vec![given(COUNT, Some(BinOp::Add), one), given(at, None, name(COUNT))];
        counted.extend(body.iter().cloned());
        self.scopes.push(HashMap::new());
        let dest = self.declare(COUNT, Type::Int);
        self.emit(InstKind::Copy { dest, value: Operand::Int(-1) }, span);
        let lowered = self.for_stmt((std::slice::from_ref(item), true), call, &counted, span);
        self.scopes.pop();
        lowered
    }

    /// `xs = [f(x) for x in xs]`, as `for mut x in xs: x = f(x)`: each item is replaced where it
    /// is, so no second list is made unless something else holds this one. The same for a field,
    /// `self.xs = [f(x) for x in self.xs]`. Nothing can see the difference if what's worked out
    /// doesn't read the list, can't leave part of the way along, and no `where` rule looks at
    /// the list before it's finished. A list in a `shared` value is the same: its lock is held, so
    /// anything reaching the cell another way ends the program.
    pub(super) fn replaces_its_source(&mut self, target: &Expr, value: &Expr, span: Span) -> Lowered<bool> {
        let ExprKind::Comprehension { kind: CompKind::List, elem, value: None, names, iter, cond: None } =
            &value.kind
        else {
            return Ok(false);
        };
        let Some((root, path)) = field_path_of(target) else { return Ok(false) };
        let [item] = names.as_slice() else { return Ok(false) };
        let Some(Type::List(held)) = self.type_at(iter.span) else { return Ok(false) };
        if field_path_of(iter).as_ref() != Some(&(root, path.clone()))
            || item == root
            || self.type_at(value.span) != Some(Type::List(held.clone()))
            || !reads_apart(elem, root, path.first().copied())
            || self.rules_along(root, &path)
        {
            return Ok(false);
        }
        let place = self.held_place(iter, span)?;
        if self.steps_type(&place)? != Type::List(held.clone()) {
            return Ok(false);
        }
        let back = Some(Back { place, by_id: false, its_own: false });
        let over = Over { names, iter, back };
        self.looping(over, span, |lowering| {
            let made = lowering.expr(elem)?;
            let made = lowering.coerce(made, &held, span)?;
            let dest = lowering.lookup(item).ok_or("a loop's item has no name")?;
            if made != Operand::Local(dest) {
                lowering.emit(InstKind::Copy { dest, value: made }, span);
            }
            Ok(())
        })?;
        Ok(true)
    }

    /// Whether a `where` rule looks at anything along these fields from a name.
    fn rules_along(&self, root: &str, path: &[&str]) -> bool {
        let Some(local) = self.lookup(root) else { return true };
        let mut ty = self.local_type(local);
        for field in path {
            let Type::Named(owner) = &ty else { return true };
            let copy = self.context.type_instance(owner);
            let base = copy.as_ref().map_or(owner.as_str(), |copy| copy.base.as_str());
            if self.context.rules.contains_key(base) {
                return true;
            }
            let Ok(fields) = self.struct_fields(owner) else { return true };
            let Some((_, next)) = fields.iter().find(|(name, _)| name == field) else { return true };
            ty = next.clone();
        }
        false
    }

    /// Runs `body` for each item of what `iter` gives. A `range` going one step at a time is
    /// counted, and anything else but a list is gone through as a list of its items.
    pub(super) fn looping<F>(&mut self, over: Over<'_>, span: Span, body: F) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        let Over { names, iter, back } = over;
        if self.is_range(iter)
            && let Some((args, down)) = range_args(iter)
        {
            let (first, limit) = match args.as_slice() {
                [limit] => (Operand::Int(0), self.expr(limit)?),
                [first, limit] => (self.expr(first)?, self.expr(limit)?),
                _ => return Err("it calls `range` with a named argument".to_owned()),
            };
            return self.counting(
                Counting { names, first, limit, down, items: None, back: None },
                span,
                body,
            );
        }
        if let Some(walk) = self.walk_of(iter).filter(|_| back.is_none()) {
            return self.walking(names, walk, span, body);
        }
        if let Some((made, owned)) = self.made_inside(iter)? {
            return self.owning(&owned, Over { names, iter: &made, back }, span, body);
        }
        let ty = self.type_at(iter.span).ok_or("what it loops over has no type")?;
        if let Type::Table(item) = &ty {
            return self.through_slots(names, (iter, (**item).clone()), back.as_ref(), span, body);
        }
        // The place its items go back to is found already, so it's read from there: working `iter` out
        // would find `rows[next()]` again.
        let value = match &back {
            Some(Back { place, .. }) => self.read_steps(place.local, &place.steps, span)?,
            None => self.expr(iter)?,
        };
        if let Type::Iterator(item, _) = &ty {
            let known = known_generator(iter, &|key| self.context.names_a_generator(key));
            // `for x in made()? from Wrap(...)`: what the generator fails with is wrapped too.
            let wrap = match &iter.kind {
                ExprKind::Try { context, .. } => context.as_deref(),
                _ => None,
            };
            let item = (**item).clone();
            return self.through_generator(names, (value, item), (known, wrap), (span, iter.span), body);
        }
        if ty == Type::Str && back.is_none() {
            return self.through_text(names, value, span, body);
        }
        if let Type::Tuple(items) = &ty {
            let (list, item) = self.tuple_as_list(names, (value, items), span)?;
            return self.count_through(names, (list, item), back, span, body);
        }
        let (held, item, conversion) = match &ty {
            // A loop goes through the list as it was, whatever the body does to the name.
            Type::List(item) | Type::Array(item, _) => (ty.clone(), *item.clone(), None),
            Type::Str => (Type::List(Box::new(Type::Str)), Type::Str, Some("str.chars")),
            Type::Set(item) | Type::Dict(item, _) => {
                (Type::List(item.clone()), *item.clone(), Some("dict.keys"))
            }
            Type::Bytes => (Type::List(Box::new(Type::Int)), Type::Int, Some("list")),
            Type::Named(name) if name == "Args" => (Type::List(Box::new(Type::Str)), Type::Str, Some("list")),
            Type::Named(name) => {
                return self.through_own_iter(names, (value, name), back, (span, iter.span), body);
            }
            other => return Err(format!("it has a `for` loop over {other}")),
        };
        let items = self.temporary(held);
        self.emit(
            match conversion {
                None => InstKind::Copy { dest: items, value },
                Some(name) => InstKind::Builtin {
                    dest: Some(items),
                    name: name.to_owned(),
                    args: vec![value],
                    changes: false,
                },
            },
            span,
        );
        self.count_through(names, (items, item), back, span, body)
    }

    /// `for x in xs[a:b]`: the list's own items from where the slice starts to where it ends,
    /// with no list made of them. The bounds are the slice's, as [`Self::slice_bound`] places
    /// them, and the loop goes while its count is short of the end, so an end before the start
    /// makes no turns, as that slice is empty. What the slice is of and its bounds are worked out
    /// first, in order, as the slice works them out. The list goes into the loop as any list a
    /// loop goes through does, so the body changing `xs` changes nothing here.
    fn through_part_of<F>(
        &mut self,
        names: &[String],
        (object, (start, end), item): (&Expr, (Option<&Expr>, Option<&Expr>), Type),
        span: Span,
        body: F,
    ) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        let list = Type::List(Box::new(item.clone()));
        let mut reads = super::order::Reads::default();
        let value = self.expr(object)?;
        reads.add(self, value);
        for bound in [start, end].into_iter().flatten() {
            let bound = self.expr(bound)?;
            reads.add(self, bound);
        }
        let mut values = reads.finish(self, span).into_iter();
        let value = values.next().ok_or("a slice lost what it's of")?;
        let start = if start.is_some() { values.next() } else { None };
        let end = if end.is_some() { values.next() } else { None };
        let items = self.temporary(list);
        self.emit(InstKind::Copy { dest: items, value }, span);
        let length = self.temporary(Type::Int);
        let args = vec![Operand::Local(items)];
        self.emit(
            InstKind::Builtin { dest: Some(length), name: "list.len".to_owned(), args, changes: false },
            span,
        );
        let first = match start {
            Some(at) => self.slice_bound(at, (length, false), span),
            None => Operand::Int(0),
        };
        let limit = match end {
            Some(at) => self.slice_bound(at, (length, true), span),
            None => Operand::Local(length),
        };
        let counting = Counting { names, first, limit, down: false, items: Some((items, item)), back: None };
        self.counting(counting, span, body)
    }

    /// Where a slice's bound puts a loop's count in a list `length` long: one below 0 counts from
    /// the end. Only what the loop's test, its count short of the end, leaves open is held: a
    /// start at 0 or past it, so no item before the list's first is read, and an end at the
    /// length or before it, so none past its last is. A start past the end makes no turns, as
    /// that slice is empty, and a start written as a number that isn't negative is taken as it
    /// is.
    fn slice_bound(&mut self, at: Operand, (length, end): (LocalId, bool), span: Span) -> Operand {
        let written = matches!(at, Operand::Int(written) if written >= 0);
        if written && !end {
            return at;
        }
        let bound = self.temporary(Type::Int);
        self.emit(InstKind::Copy { dest: bound, value: at.clone() }, span);
        if !written {
            let negative = self.temporary(Type::Bool);
            let (lhs, rhs) = (at.clone(), Operand::Int(0));
            self.emit(InstKind::Binary { dest: negative, op: BinOp::Lt, lhs, rhs }, span);
            let (from_end, held) = (self.new_block(), self.new_block());
            self.finish(Terminator::Branch {
                cond: Operand::Local(negative),
                then: from_end,
                otherwise: held,
            });
            self.current = from_end;
            // It's below 0 and the length isn't, so this can't overflow.
            let (lhs, rhs) = (at, Operand::Local(length));
            self.emit(InstKind::Binary { dest: bound, op: BinOp::Add, lhs, rhs }, span);
            if !end {
                let lowest = self.extreme("max", (Operand::Local(bound), Operand::Int(0)), span);
                self.emit(InstKind::Copy { dest: bound, value: lowest }, span);
            }
            self.finish(Terminator::Jump(held));
            self.current = held;
        }
        if end {
            self.extreme("min", (Operand::Local(bound), Operand::Local(length)), span)
        } else {
            Operand::Local(bound)
        }
    }

    /// The larger or smaller of two ints, as `max` and `min` give it.
    fn extreme(&mut self, name: &str, (a, b): (Operand, Operand), span: Span) -> Operand {
        let dest = self.temporary(Type::Int);
        let kind =
            InstKind::Builtin { dest: Some(dest), name: name.to_owned(), args: vec![a, b], changes: false };
        self.emit(kind, span);
        Operand::Local(dest)
    }

    /// Goes through a `Table`'s slots in place, with nothing made for it: each slot in use, in
    /// order, read where it is. For `for ref`, the item goes back by its `Id` however the body
    /// leaves, and the `Table` is read from its place each time, so it's never held twice while
    /// it changes. Nothing else changes it in its loop, as the checker sees to, so its number of
    /// slots is read once.
    fn through_slots<F>(
        &mut self,
        names: &[String],
        (iter, item): (&Expr, Type),
        back: Option<&Back>,
        span: Span,
        body: F,
    ) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        // A name or a field of one is read where it is each time, so the loop holds no owner of
        // its own that would outlast it; anything else is worked out once.
        let once = if back.is_some() || names_a_field(iter) { None } else { Some(self.expr(iter)?) };
        let walk = Walk { iter, once, place: back.map(|back| &back.place), span };
        let stop = self.temporary(Type::Int);
        walk.ask(self, stop, "Table.slots", None)?;
        let count = self.temporary(Type::Int);
        self.emit(InstKind::Copy { dest: count, value: Operand::Int(0) }, span);
        self.counts.push(crate::Count { count, stop, down: false });
        let (head, then, live, exit) =
            (self.new_block(), self.new_block(), self.new_block(), self.new_block());
        self.finish(Terminator::Jump(head));
        self.current = head;
        let going = self.temporary(Type::Bool);
        let (lhs, rhs) = (Operand::Local(count), Operand::Local(stop));
        self.emit(InstKind::Binary { dest: going, op: BinOp::Lt, lhs, rhs }, span);
        self.finish(Terminator::Branch { cond: Operand::Local(going), then, otherwise: exit });
        // A slot whose item has been taken out is stepped over.
        self.current = then;
        let in_use = self.temporary(Type::Bool);
        walk.ask(self, in_use, "Table.slot_live", Some(count))?;
        let skip = self.new_block();
        self.finish(Terminator::Branch { cond: Operand::Local(in_use), then: live, otherwise: skip });
        self.current = skip;
        self.step(count, span);
        self.finish(Terminator::Jump(head));
        self.current = live;
        self.slot_body(names, (&walk, item, count), back, (head, exit), body)?;
        self.current = exit;
        Ok(())
    }

    /// One slot in use: its item under the loop's name, the body, and for `for ref` the item put
    /// back by its `Id`, then on to the next slot.
    fn slot_body<F>(
        &mut self,
        names: &[String],
        (walk, item, count): (&Walk<'_>, Type, LocalId),
        back: Option<&Back>,
        (head, exit): (BlockId, BlockId),
        body: F,
    ) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        let span = walk.span;
        self.scopes.push(HashMap::new());
        // For `for ref`, the slot's `Id` is asked first and the item read straight into the
        // loop's name, so nothing reads the `Table` between taking the item and putting it back,
        // and the item can be taken out to change in place, as a list's is.
        let id = match (back, names) {
            (Some(_), [_]) => {
                let id = self.temporary(Type::Id(Box::new(item.clone())));
                walk.ask(self, id, "Table.slot_id", Some(count))?;
                Some(id)
            }
            _ => None,
        };
        let bound = if let [name] = names {
            let dest = self.declare(name, item.clone());
            match (&back, id) {
                // A generator's reads it again by its `Id` after each `yield`, and so from the start.
                (Some(back), Some(id)) if self.generating.is_some() => {
                    let object = self.read_steps(back.place.local, &back.place.steps, span)?;
                    let index = Operand::Local(id);
                    self.emit(InstKind::GetIndex { dest, object, index }, span);
                    Ok(())
                }
                _ => walk.ask(self, dest, "Table.at_slot", Some(count)),
            }
        } else {
            let read = self.temporary(item.clone());
            walk.ask(self, read, "Table.at_slot", Some(count))?;
            self.unpack(names, &Operand::Local(read), span)
        };
        let leaving = match (back, names.first().and_then(|name| self.lookup(name)), id) {
            (Some(back), Some(local), Some(id)) => {
                Some(Leaving::Item { place: back.place.clone(), item: local, index: Operand::Local(id) })
            }
            _ => None,
        };
        let next = self.new_block();
        let broke = if leaving.is_some() { self.new_block() } else { exit };
        self.leaving.extend(leaving.clone());
        self.loops.push(Loop { next, exit: broke, depth: self.leaving.len() });
        let lowered = bound.and_then(|()| body(self));
        self.loops.pop();
        if leaving.is_some() {
            self.leaving.pop();
        }
        self.scopes.pop();
        lowered?;
        self.finish(Terminator::Jump(next));
        self.current = next;
        if let Some(leaving) = &leaving {
            self.undo(leaving, span)?;
        }
        self.step(count, span);
        self.finish(Terminator::Jump(head));
        if let Some(leaving) = &leaving {
            self.current = broke;
            self.undo(leaving, span)?;
            self.finish(Terminator::Jump(exit));
        }
        Ok(())
    }

    /// Counts one more.
    fn step(&mut self, count: LocalId, span: Span) {
        let lhs = Operand::Local(count);
        self.emit(InstKind::Binary { dest: count, op: BinOp::Add, lhs, rhs: Operand::Int(1) }, span);
    }

    /// A loop over a type with an `iter` of its own: through the generator it gives, or the list.
    fn through_own_iter<F>(
        &mut self,
        names: &[String],
        (value, name): (Operand, &str),
        back: Option<Back>,
        (span, at): (Span, Span),
        body: F,
    ) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        let Some((function, returns)) = self.own_iter(name) else {
            return Err(format!("it has a `for` loop over {name}"));
        };
        if let Type::Iterator(item, _) = &returns {
            let generated = self.temporary(returns.clone());
            let kind = InstKind::Call { dest: Some(generated), function, args: vec![value] };
            self.emit(kind, span);
            let source = (Operand::Local(generated), (**item).clone());
            return self.through_generator(names, source, (None, None), (span, at), body);
        }
        let Type::List(item) = returns else {
            return Err(format!("it has a `for` loop over {name}"));
        };
        let items = self.temporary(Type::List(item.clone()));
        self.emit(InstKind::Call { dest: Some(items), function, args: vec![value] }, span);
        self.count_through(names, (items, *item), back, span, body)
    }

    /// A tuple whose items join, as `(1, 2, 3)` or `(1, None)`, as a list of its items for a loop
    /// to go through, each as the type the loop's names are declared with, and that type.
    fn tuple_as_list(
        &mut self,
        names: &[String],
        (value, items): (Operand, &[Type]),
        span: Span,
    ) -> Lowered<(LocalId, Type)> {
        let item = self.tuple_loop_item(names, items, span)?;
        Ok((self.tuple_as_list_of(&value, items, &item, span)?, item))
    }

    /// A tuple's items, each as `item`, in a new list.
    pub(super) fn tuple_as_list_of(
        &mut self,
        value: &Operand,
        items: &[Type],
        item: &Type,
        span: Span,
    ) -> Lowered<LocalId> {
        let mut held = Vec::with_capacity(items.len());
        for (at, item_ty) in items.iter().enumerate() {
            let dest = self.temporary(item_ty.clone());
            self.emit(InstKind::GetTupleItem { dest, value: value.clone(), at }, span);
            held.push(self.coerce(Operand::Local(dest), item, span)?);
        }
        let list = self.temporary(Type::List(Box::new(item.clone())));
        self.emit(InstKind::MakeList { dest: list, items: held }, span);
        Ok(list)
    }

    /// The type a loop over a tuple gives each item: the one its names are declared with at the
    /// loop, which the checker joined from the tuple's items, as `int?` for `(1, None)`, or a
    /// tuple of theirs when it unpacks each. Items all of one type are that type.
    fn tuple_loop_item(&self, names: &[String], items: &[Type], span: Span) -> Lowered<Type> {
        let declared: Option<Vec<Type>> =
            names.iter().map(|name| self.body.name(span, name).map(|ty| self.concrete(ty))).collect();
        match declared {
            Some(mut one) if one.len() == 1 => Ok(one.remove(0)),
            Some(several) if several.len() > 1 => Ok(Type::Tuple(several)),
            _ => match items {
                [first, rest @ ..] if rest.iter().all(|item| item == first) => Ok(first.clone()),
                _ => Err(format!("it has a `for` loop over {}", Type::Tuple(items.to_vec()))),
            },
        }
    }

    /// Goes through a list held in a local of its own.
    pub(super) fn count_through<F>(
        &mut self,
        names: &[String],
        (items, item): (LocalId, Type),
        back: Option<Back>,
        span: Span,
        body: F,
    ) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        // An array's length is known here.
        let limit = if let Type::Array(_, size) = self.local_type(items) {
            Operand::Int(i64::try_from(size).map_err(|_| "an array too long to count")?)
        } else {
            let limit = self.temporary(Type::Int);
            let args = vec![Operand::Local(items)];
            let kind =
                InstKind::Builtin { dest: Some(limit), name: "list.len".to_owned(), args, changes: false };
            self.emit(kind, span);
            Operand::Local(limit)
        };
        let counting =
            Counting { names, first: Operand::Int(0), limit, down: false, items: Some((items, item)), back };
        self.counting(counting, span, body)
    }

    /// Counts in a local of its own, so the loop's name is a fresh value each time around.
    /// The limit is read once. Going one step at a time, the count can't overflow, since
    /// it's short of the limit before each step.
    pub(super) fn counting<F>(&mut self, loop_of: Counting<'_>, span: Span, body: F) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        let Counting { names, first, limit, down, items, back } = loop_of;
        let count = self.temporary(Type::Int);
        self.emit(InstKind::Copy { dest: count, value: first }, span);
        let stop = self.temporary(Type::Int);
        self.emit(InstKind::Copy { dest: stop, value: limit }, span);
        self.counts.push(crate::Count { count, stop, down });
        let (head, then, next, exit) =
            (self.new_block(), self.new_block(), self.new_block(), self.new_block());
        self.finish(Terminator::Jump(head));
        self.current = head;
        let going = self.temporary(Type::Bool);
        let (lhs, rhs) = (Operand::Local(count), Operand::Local(stop));
        let op = if down { BinOp::Gt } else { BinOp::Lt };
        self.emit(InstKind::Binary { dest: going, op, lhs, rhs }, span);
        self.finish(Terminator::Branch { cond: Operand::Local(going), then, otherwise: exit });
        self.current = then;
        self.scopes.push(HashMap::new());
        let by_id = back.as_ref().is_some_and(|back| back.by_id);
        // A generator's loop reads each item from its place: what it goes through, kept beside the
        // place while it waits at a `yield`, would be the list's second owner.
        let items = match (items, &back) {
            (Some((_, item)), Some(back))
                if self.generating.is_some()
                    && !back.by_id
                    && matches!(self.steps_type(&back.place)?, Type::List(held) | Type::Array(held, _) if *held == item) =>
            {
                let place = &back.place;
                match self.read_steps(place.local, &place.steps, span)? {
                    Operand::Local(list) => Some((list, item)),
                    _ => return Err("a list held in no local".to_owned()),
                }
            }
            (items, _) => items,
        };
        let bound = self.bind_item(names, items, count, by_id, span);
        let item = names.first().and_then(|name| self.lookup(name));
        let leaving = match (back, item, &bound) {
            (Some(back), Some(item), Ok(_)) if back.its_own => {
                Some(Leaving::OwnItem { list: back.place.local, item, at: count })
            }
            (Some(back), Some(item), Ok(index)) => {
                Some(Leaving::Item { place: back.place, item, index: index.clone() })
            }
            _ => None,
        };
        let broke = if leaving.is_some() { self.new_block() } else { exit };
        self.leaving.extend(leaving.clone());
        self.loops.push(Loop { next, exit: broke, depth: self.leaving.len() });
        let lowered = bound.and_then(|_| body(self));
        self.loops.pop();
        if leaving.is_some() {
            self.leaving.pop();
        }
        self.scopes.pop();
        lowered?;
        self.finish(Terminator::Jump(next));
        self.current = next;
        if let Some(leaving) = &leaving {
            self.undo(leaving, span)?;
        }
        let op = if down { BinOp::Sub } else { BinOp::Add };
        let lhs = Operand::Local(count);
        self.emit(InstKind::Binary { dest: count, op, lhs, rhs: Operand::Int(1) }, span);
        self.finish(Terminator::Jump(head));
        if let Some(leaving) = &leaving {
            self.current = broke;
            self.undo(leaving, span)?;
            self.finish(Terminator::Jump(exit));
        }
        self.current = exit;
        Ok(())
    }

    /// Gives a loop's names their values for this time around. Gives back what its item
    /// is indexed by.
    fn bind_item(
        &mut self,
        names: &[String],
        items: Option<(LocalId, Type)>,
        count: LocalId,
        by_id: bool,
        span: Span,
    ) -> Lowered<Operand> {
        let at = Operand::Local(count);
        let Some((items, ty)) = items else {
            let [name] = names else { return Err("it unpacks a number".to_owned()) };
            let dest = self.declare(name, Type::Int);
            self.emit(InstKind::Copy { dest, value: at.clone() }, span);
            return Ok(at);
        };
        let (object, index) = (Operand::Local(items), at.clone());
        if let ([name], false) = (names, by_id) {
            let dest = self.declare(name, ty);
            self.emit(InstKind::GetIndex { dest, object, index }, span);
            return Ok(at);
        }
        let item = self.temporary(ty.clone());
        self.emit(InstKind::GetIndex { dest: item, object, index }, span);
        let value = Operand::Local(item);
        if let (true, [name], Type::Tuple(parts)) = (by_id, names, &ty) {
            let [id, held] = parts.as_slice() else { return Err("an item has no id".to_owned()) };
            let id_local = self.temporary(id.clone());
            self.emit(InstKind::GetTupleItem { dest: id_local, value: value.clone(), at: 0 }, span);
            let dest = self.declare(name, held.clone());
            self.emit(InstKind::GetTupleItem { dest, value, at: 1 }, span);
            return Ok(Operand::Local(id_local));
        }
        self.unpack(names, &value, span)?;
        Ok(at)
    }

    /// Whether an expression is a call to the built-in `range`.
    pub(super) fn is_range(&self, iter: &Expr) -> bool {
        let ExprKind::Call { callee, .. } = &iter.kind else { return false };
        matches!(&callee.kind, ExprKind::Name(name) if name == "range" && self.lookup(name).is_none())
            && !self.own_function("range")
    }
}

/// The first and limit arguments of a call to `range` with a step of 1 or -1, and
/// whether it counts down.
pub(super) fn range_args(iter: &Expr) -> Option<(Vec<&Expr>, bool)> {
    let ExprKind::Call { args, .. } = &iter.kind else { return None };
    if args.iter().any(|arg| arg.name.is_some() || arg.is_mut) {
        return None;
    }
    let values: Vec<&Expr> = args.iter().map(|arg| &arg.value).collect();
    match values.as_slice() {
        [first, limit, step] => {
            let down = match &step.kind {
                ExprKind::Int(1) => false,
                ExprKind::Int(-1) => true,
                ExprKind::Unary { op: UnaryOp::Neg, expr } if matches!(expr.kind, ExprKind::Int(1)) => true,
                _ => return None,
            };
            Some((vec![first, limit], down))
        }
        _ => Some((values, false)),
    }
}

/// The function that resumes what a loop goes over, when it can be seen from here.
fn known_generator(iter: &Expr, is_generator: &dyn Fn(&str) -> bool) -> Option<String> {
    let ExprKind::Call { callee, .. } = &iter.kind else { return None };
    let ExprKind::Name(key) = &callee.kind else { return None };
    is_generator(key).then(|| super::generators::resume_name(key))
}

impl Lowering<'_> {
    /// `for c in text`, a character at a time from where the last one ended, so nothing is
    /// made but each character. `str.char_at_byte(text, at)` gives the character starting at
    /// byte `at`, and `str.byte_len(c)` how many bytes it takes.
    fn through_text<F>(&mut self, names: &[String], text: Operand, span: Span, body: F) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        let [name] = names else { return Err("it unpacks a string's characters".to_owned()) };
        let builtin = |name: &str, dest, args| InstKind::Builtin {
            dest: Some(dest),
            name: name.to_owned(),
            args,
            changes: false,
        };
        let whole = self.temporary(Type::Str);
        self.emit(InstKind::Copy { dest: whole, value: text }, span);
        let length = self.temporary(Type::Int);
        self.emit(builtin("str.byte_len", length, vec![Operand::Local(whole)]), span);
        // Whether it's all ASCII, worked out once: each character is then its byte, and the loop
        // can be split in two, the ASCII one with nothing to test for each.
        let ascii = self.temporary(Type::Bool);
        self.emit(builtin("str.is_ascii", ascii, vec![Operand::Local(whole)]), span);
        let at = self.temporary(Type::Int);
        self.emit(InstKind::Copy { dest: at, value: Operand::Int(0) }, span);
        let step = self.temporary(Type::Int);
        self.emit(InstKind::Copy { dest: step, value: Operand::Int(0) }, span);
        let (head, then, next, exit) =
            (self.new_block(), self.new_block(), self.new_block(), self.new_block());
        self.finish(Terminator::Jump(head));
        self.current = head;
        let going = self.temporary(Type::Bool);
        let (lhs, rhs) = (Operand::Local(at), Operand::Local(length));
        self.emit(InstKind::Binary { dest: going, op: BinOp::Lt, lhs, rhs }, span);
        self.finish(Terminator::Branch { cond: Operand::Local(going), then, otherwise: exit });
        self.current = then;
        self.scopes.push(HashMap::new());
        let character = self.declare(name, Type::Str);
        let args = vec![Operand::Local(whole), Operand::Local(at), Operand::Local(ascii)];
        self.emit(builtin("str.char_at_byte", character, args), span);
        self.emit(builtin("str.byte_len", step, vec![Operand::Local(character)]), span);
        self.loops.push(Loop { next, exit, depth: self.leaving.len() });
        let lowered = body(self);
        self.loops.pop();
        self.scopes.pop();
        lowered?;
        self.finish(Terminator::Jump(next));
        self.current = next;
        // Where the next character starts: never past the text's end, so it can't overflow.
        let args = vec![Operand::Local(at), Operand::Local(step)];
        self.emit(builtin("str.next_place", at, args), span);
        self.finish(Terminator::Jump(head));
        self.current = exit;
        Ok(())
    }
}

/// The two lists of a `zip`, each held under a name, as the shorter one's length is.
pub(super) struct HeldZip {
    pub(super) lists: [Expr; 2],
    pub(super) end: String,
    pub(super) items: (Type, Type),
}

/// A loop that goes through what it's over with no list made for it.
enum Unlisted<'e> {
    /// `for x in items[start:end]`, a slice of a list, either bound left out or not.
    Part { items: &'e Expr, bounds: (Option<&'e Expr>, Option<&'e Expr>), item: Type },
    /// `for part in text.split(separator)`, the call written at `call`.
    Split { text: &'e Expr, separator: &'e Expr, call: Span },
    /// `for x, y in zip(xs, ys)`, two lists, with the type of each one's items.
    Zip { lists: (&'e Expr, &'e Expr), items: (Type, Type), call: Span },
}

impl Lowering<'_> {
    /// How a `for` over `iter` can go through it with no list made, if it can.
    fn walk_of<'e>(&self, iter: &'e Expr) -> Option<Unlisted<'e>> {
        match &iter.kind {
            // A slice of a list: the list's own items between its bounds, with no list copied
            // for the slice.
            ExprKind::Slice { object, start, end } => {
                let Some(Type::List(item)) = self.type_at(object.span).and_then(|ty| self.held(&ty)) else {
                    return None;
                };
                let bounds = (start.as_deref(), end.as_deref());
                Some(Unlisted::Part { items: object, bounds, item: *item })
            }
            // Two lists side by side, or a text split by a separator given, a part at a time.
            ExprKind::Call { .. } => self.zip_of(iter).or_else(|| {
                let (text, separator) = self.split_of(iter)?;
                Some(Unlisted::Split { text, separator, call: iter.span })
            }),
            _ => None,
        }
    }

    /// `zip` of two lists, if that's what `expr` is. One given anything else goes through the
    /// generator or the list it makes.
    fn zip_of<'e>(&self, expr: &'e Expr) -> Option<Unlisted<'e>> {
        let ExprKind::Call { callee, args } = &expr.kind else { return None };
        let [first, second] = args.as_slice() else { return None };
        let called = matches!(&callee.kind, ExprKind::Name(name) if name == "zip")
            && self.lookup("zip").is_none()
            && !self.own_function("zip");
        if !called || [first, second].iter().any(|arg| arg.name.is_some() || arg.is_mut) {
            return None;
        }
        let item_of = |arg: &fennec_syntax::Arg| match self.type_at(arg.value.span) {
            Some(Type::List(item)) => Some(*item),
            _ => None,
        };
        let items = (item_of(first)?, item_of(second)?);
        // What the pairs were checked to hold, which the loop's names are declared as.
        let pair = Type::Tuple(vec![items.0.clone(), items.1.clone()]);
        let gives = self.type_at(expr.span) == Some(Type::List(Box::new(pair)));
        gives.then_some(Unlisted::Zip { lists: (&first.value, &second.value), items, call: expr.span })
    }

    /// The text and the separator of `text.split(separator)`, a str's own `split` given one, if
    /// that's what `expr` is.
    pub(super) fn split_of<'e>(&self, expr: &'e Expr) -> Option<(&'e Expr, &'e Expr)> {
        let ExprKind::Call { callee, args } = &expr.kind else { return None };
        let ExprKind::Attr { object, name, optional: false } = &callee.kind else { return None };
        let [fennec_syntax::Arg { name: None, is_mut: false, value: separator }] = args.as_slice() else {
            return None;
        };
        let texts =
            self.type_at(object.span) == Some(Type::Str) && self.type_at(separator.span) == Some(Type::Str);
        (name == "split" && texts).then_some((object, separator))
    }

    /// A loop through what [`Self::walk_of`] found, with no list made for it.
    fn walking<F>(&mut self, names: &[String], walk: Unlisted<'_>, span: Span, body: F) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        match walk {
            Unlisted::Part { items, bounds, item } => {
                self.through_part_of(names, (items, bounds, item), span, body)
            }
            // The text as it was read, even if working out the separator changes its name, as
            // `split`'s own arguments are read.
            Unlisted::Split { text, separator, call } => {
                let text = self.expr(text)?;
                let read = self.both(text, |lowering| lowering.expr(separator), call)?;
                self.through_split(names, read, (span, call), body)
            }
            Unlisted::Zip { lists: (first, second), items, call } => {
                let first = self.expr(first)?;
                let lists = self.both(first, |lowering| lowering.expr(second), call)?;
                self.through_both(names, lists, items, span, body)
            }
        }
    }

    /// Two lists, each held in a local of its own as they are now, and the shorter one's length.
    fn side_by_side(
        &mut self,
        lists: (Operand, Operand),
        items: &(Type, Type),
        span: Span,
    ) -> ([LocalId; 2], Operand) {
        let mut held = |value: Operand, item: &Type| {
            let list = self.temporary(Type::List(Box::new(item.clone())));
            self.emit(InstKind::Copy { dest: list, value }, span);
            let length = self.temporary(Type::Int);
            let args = vec![Operand::Local(list)];
            let name = "list.len".to_owned();
            self.emit(InstKind::Builtin { dest: Some(length), name, args, changes: false }, span);
            (list, Operand::Local(length))
        };
        let (first, first_length) = held(lists.0, &items.0);
        let (second, second_length) = held(lists.1, &items.1);
        ([first, second], self.extreme("min", (first_length, second_length), span))
    }

    /// The two lists of a `zip`, if that's what `iter` is, each held under a name of its own that
    /// starts with `hidden`, with the shorter one's length, and the type of each one's items.
    pub(super) fn zip_held(&mut self, iter: &Expr, hidden: &str) -> Lowered<Option<HeldZip>> {
        let Some(Unlisted::Zip { lists: (first, second), items, call }) = self.zip_of(iter) else {
            return Ok(None);
        };
        let value = self.expr(first)?;
        let values = self.both(value, |lowering| lowering.expr(second), call)?;
        let (held, end) = self.side_by_side(values, &items, call);
        let Operand::Local(end) = end else { return Err("a `zip` of no known length".to_owned()) };
        let mut named = |part: &str, local: LocalId| {
            let name = format!("{hidden}\0{part}");
            if let Some(scope) = self.scopes.last_mut() {
                scope.insert(name.clone(), local);
            }
            name
        };
        let [one, other] = held;
        let lists = [(named("first", one), first.span), (named("second", other), second.span)]
            .map(|(name, span)| Expr { kind: ExprKind::Name(name), span });
        Ok(Some(HeldZip { lists, end: named("shorter", end), items }))
    }

    /// `for x, y in zip(xs, ys)`: both lists by place, for as many turns as the shorter has items,
    /// with no pairs made. Each list goes into the loop as any list a loop goes through does, so
    /// the body changing `xs` changes nothing here. A single name holds the pair.
    fn through_both<F>(
        &mut self,
        names: &[String],
        lists: (Operand, Operand),
        items: (Type, Type),
        span: Span,
        body: F,
    ) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        let ([first, second], limit) = self.side_by_side(lists, &items, span);
        let counted = [String::from("\0zip.at")];
        let counting =
            Counting { names: &counted, first: Operand::Int(0), limit, down: false, items: None, back: None };
        self.counting(counting, span, |lowering| {
            let [at] = &counted;
            let index = Operand::Local(lowering.lookup(at).ok_or("a loop's count has no name")?);
            let both = [(Operand::Local(first), items.0), (Operand::Local(second), items.1)];
            if let [name] = names {
                let mut pair = Vec::with_capacity(both.len());
                let types = both.iter().map(|(_, item)| item.clone()).collect();
                for (object, item) in both {
                    let dest = lowering.temporary(item);
                    lowering.emit(InstKind::GetIndex { dest, object, index: index.clone() }, span);
                    pair.push(Operand::Local(dest));
                }
                let dest = lowering.declare(name, Type::Tuple(types));
                lowering.emit(InstKind::MakeTuple { dest, items: pair }, span);
            } else {
                for (name, (object, item)) in names.iter().zip(both) {
                    let dest = lowering.declare(name, item);
                    lowering.emit(InstKind::GetIndex { dest, object, index: index.clone() }, span);
                }
            }
            body(lowering)
        })
    }
}

impl Lowering<'_> {
    /// A separator as it was read, whatever its name comes to hold: one written as text is itself,
    /// which says what to look for.
    fn separator_held(&mut self, separator: Operand, span: Span) -> Operand {
        if matches!(separator, Operand::Str(_)) {
            return separator;
        }
        let held = self.temporary(Type::Str);
        self.emit(InstKind::Copy { dest: held, value: separator }, span);
        Operand::Local(held)
    }

    /// `for part in text.split(separator)`, a part at a time from where the last separator
    /// ended, so nothing is made but each part, and no list of them all, as `split` would make.
    /// `str.split_at(text, separator, at)` gives the byte where the next separator starts from
    /// byte `at`, or the text's length when there's none left, and `intrinsics.text_part` the
    /// part up to it. The last part runs to the text's end, so there's always one more part than
    /// separators, as `split` gives. An empty separator fails as `split` does, by `split` itself.
    fn through_split<F>(
        &mut self,
        names: &[String],
        (text, separator): (Operand, Operand),
        (span, call): (Span, Span),
        body: F,
    ) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        let [name] = names else { return Err("it unpacks a split's parts".to_owned()) };
        let builtin = |name: &str, dest, args| InstKind::Builtin {
            dest: Some(dest),
            name: name.to_owned(),
            args,
            changes: false,
        };
        let whole = self.temporary(Type::Str);
        self.emit(InstKind::Copy { dest: whole, value: text }, span);
        let separator_given = separator.clone();
        let between = self.separator_held(separator, span);
        let length = self.temporary(Type::Int);
        self.emit(builtin("intrinsics.text_size", length, vec![Operand::Local(whole)]), span);
        let step = self.temporary(Type::Int);
        self.emit(builtin("intrinsics.text_size", step, vec![between.clone()]), span);
        let (start, head, then, next, exit) =
            (self.new_block(), self.new_block(), self.new_block(), self.new_block(), self.new_block());
        // An empty separator: `split` fails for it, and so does this, saying so where the call is.
        // One written as text that isn't empty can't be, so it's not looked at.
        if matches!(&separator_given, Operand::Str(written) if !written.is_empty()) {
            self.finish(Terminator::Jump(start));
        } else {
            let refused = self.new_block();
            let empty = self.temporary(Type::Bool);
            let (lhs, rhs) = (Operand::Local(step), Operand::Int(0));
            self.emit(InstKind::Binary { dest: empty, op: BinOp::Eq, lhs, rhs }, span);
            self.finish(Terminator::Branch { cond: Operand::Local(empty), then: refused, otherwise: start });
            self.current = refused;
            let parts = self.temporary(Type::List(Box::new(Type::Str)));
            let args = vec![Operand::Local(whole), between.clone()];
            self.emit(builtin("str.split", parts, args), call);
            self.finish(Terminator::Jump(exit));
        }
        self.current = start;
        let at = self.temporary(Type::Int);
        self.emit(InstKind::Copy { dest: at, value: Operand::Int(0) }, span);
        // Whether the part just taken ran to the text's end, so it was the last.
        let last = self.temporary(Type::Bool);
        self.emit(InstKind::Copy { dest: last, value: Operand::Bool(false) }, span);
        self.finish(Terminator::Jump(head));
        self.current = head;
        self.finish(Terminator::Branch { cond: Operand::Local(last), then: exit, otherwise: then });
        self.current = then;
        let end = self.temporary(Type::Int);
        let args = vec![Operand::Local(whole), between.clone(), Operand::Local(at)];
        self.emit(builtin("str.split_at", end, args), span);
        let (lhs, rhs) = (Operand::Local(end), Operand::Local(length));
        self.emit(InstKind::Binary { dest: last, op: BinOp::Eq, lhs, rhs }, span);
        self.scopes.push(HashMap::new());
        // `for _ in` only counts the parts.
        if name != "_" {
            let part = self.declare(name, Type::Str);
            let args = vec![Operand::Local(whole), Operand::Local(at), Operand::Local(end)];
            self.emit(builtin("intrinsics.text_part", part, args), span);
        }
        self.loops.push(Loop { next, exit, depth: self.leaving.len() });
        let lowered = body(self);
        self.loops.pop();
        self.scopes.pop();
        lowered?;
        self.finish(Terminator::Jump(next));
        self.current = next;
        // Past the separator: never past the text's end, since it was found inside it.
        let args = vec![Operand::Local(end), Operand::Local(step)];
        self.emit(builtin("str.next_place", at, args), span);
        self.finish(Terminator::Jump(head));
        self.current = exit;
        Ok(())
    }

    /// `text.split(separator)[place]`, the part at `place` found where it is in the text, so
    /// nothing is made but that part, and no list of them all, as `split` would make. An empty
    /// separator fails as `split` does, by `split` itself, before the place is worked out, as
    /// `split` runs before it.
    pub(super) fn split_part(
        &mut self,
        (text, separator): (&Expr, &Expr),
        index: &Expr,
        (span, call): (Span, Span),
    ) -> Lowered<Operand> {
        // The text and the separator as they were read, even if working out the place changes
        // their names, as `split`'s own arguments are.
        let mut reads = super::order::Reads::default();
        let text = self.expr(text)?;
        reads.add(self, text.clone());
        let separator = self.expr(separator)?;
        reads.add(self, separator.clone());
        let step = self.temporary(Type::Int);
        let size = vec![separator.clone()];
        self.emit(
            InstKind::Builtin {
                dest: Some(step),
                name: "intrinsics.text_size".to_owned(),
                args: size,
                changes: false,
            },
            span,
        );
        // One written as text that isn't empty can't be, so it's not looked at.
        if !matches!(&separator, Operand::Str(written) if !written.is_empty()) {
            let (refused, given) = (self.new_block(), self.new_block());
            let empty = self.temporary(Type::Bool);
            let (lhs, rhs) = (Operand::Local(step), Operand::Int(0));
            self.emit(InstKind::Binary { dest: empty, op: BinOp::Eq, lhs, rhs }, span);
            self.finish(Terminator::Branch { cond: Operand::Local(empty), then: refused, otherwise: given });
            self.current = refused;
            let parts = self.temporary(Type::List(Box::new(Type::Str)));
            let args = vec![text, separator];
            self.emit(
                InstKind::Builtin { dest: Some(parts), name: "str.split".to_owned(), args, changes: false },
                call,
            );
            self.finish(Terminator::Jump(given));
            self.current = given;
        }
        let place = self.expr(index)?;
        let place = self.coerce(place, &Type::Int, index.span)?;
        reads.add(self, place);
        let [text, separator, place] = <[Operand; 3]>::try_from(reads.finish(self, span))
            .map_err(|_| "an operand went missing".to_owned())?;
        Ok(self.part_at((text, separator, step), place, (span, call)))
    }

    /// The part of `text` split by `separator` at `place`. The parts before it are passed over
    /// as a loop over the split goes through them: `str.split_at` finds where each ends, and
    /// `str.next_place` steps past its separator, `step` bytes. A place that's negative, or past
    /// the last part, is read from `split`'s list as before, so it counts from the end, or stops
    /// the program, as `items[place]` does.
    fn part_at(
        &mut self,
        (text, separator, step): (Operand, Operand, LocalId),
        place: Operand,
        (span, call): (Span, Span),
    ) -> Operand {
        let builtin = |name: &str, dest, args| InstKind::Builtin {
            dest: Some(dest),
            name: name.to_owned(),
            args,
            changes: false,
        };
        let whole = self.temporary(Type::Str);
        self.emit(InstKind::Copy { dest: whole, value: text }, span);
        let between = self.separator_held(separator, span);
        let part = self.temporary(Type::Str);
        let (listed, join) = (self.new_block(), self.new_block());
        // A place written as a number below zero counts from the end, so the list is made for it.
        if matches!(place, Operand::Int(written) if written < 0) {
            self.finish(Terminator::Jump(listed));
        } else {
            let length = self.temporary(Type::Int);
            self.emit(builtin("intrinsics.text_size", length, vec![Operand::Local(whole)]), span);
            let at = self.temporary(Type::Int);
            self.emit(InstKind::Copy { dest: at, value: Operand::Int(0) }, span);
            // How many parts are still to be passed over.
            let left = self.temporary(Type::Int);
            self.emit(InstKind::Copy { dest: left, value: place.clone() }, span);
            let (head, over, on, found) =
                (self.new_block(), self.new_block(), self.new_block(), self.new_block());
            if let Operand::Int(_) = place {
                self.finish(Terminator::Jump(head));
            } else {
                let negative = self.temporary(Type::Bool);
                let (lhs, rhs) = (place.clone(), Operand::Int(0));
                self.emit(InstKind::Binary { dest: negative, op: BinOp::Lt, lhs, rhs }, span);
                self.finish(Terminator::Branch {
                    cond: Operand::Local(negative),
                    then: listed,
                    otherwise: head,
                });
            }
            self.current = head;
            let reached = self.temporary(Type::Bool);
            let (lhs, rhs) = (Operand::Local(left), Operand::Int(0));
            self.emit(InstKind::Binary { dest: reached, op: BinOp::Eq, lhs, rhs }, span);
            self.finish(Terminator::Branch { cond: Operand::Local(reached), then: found, otherwise: over });
            // The part `at` starts is passed over. When it runs to the text's end, it's the last,
            // and there's no part at the place.
            self.current = over;
            let end = self.temporary(Type::Int);
            let args = vec![Operand::Local(whole), between.clone(), Operand::Local(at)];
            self.emit(builtin("str.split_at", end, args), span);
            let last = self.temporary(Type::Bool);
            let (lhs, rhs) = (Operand::Local(end), Operand::Local(length));
            self.emit(InstKind::Binary { dest: last, op: BinOp::Eq, lhs, rhs }, span);
            self.finish(Terminator::Branch { cond: Operand::Local(last), then: listed, otherwise: on });
            // Past the separator: never past the text's end, since it was found inside it.
            self.current = on;
            self.emit(builtin("str.next_place", at, vec![Operand::Local(end), Operand::Local(step)]), span);
            let (lhs, rhs) = (Operand::Local(left), Operand::Int(1));
            self.emit(InstKind::Binary { dest: left, op: BinOp::Sub, lhs, rhs }, span);
            self.finish(Terminator::Jump(head));
            self.current = found;
            let args = vec![Operand::Local(whole), between.clone(), Operand::Local(at)];
            self.emit(builtin("str.split_at", end, args), span);
            let args = vec![Operand::Local(whole), Operand::Local(at), Operand::Local(end)];
            self.emit(builtin("intrinsics.text_part", part, args), span);
            self.finish(Terminator::Jump(join));
        }
        self.current = listed;
        let parts = self.temporary(Type::List(Box::new(Type::Str)));
        let args = vec![Operand::Local(whole), between.clone()];
        self.emit(builtin("str.split", parts, args), call);
        let list = Type::List(Box::new(Type::Str));
        let item = self.read_item(&list, Operand::Local(parts), place, &Type::Str, span);
        self.emit(InstKind::Copy { dest: part, value: Operand::Local(item) }, span);
        self.finish(Terminator::Jump(join));
        self.current = join;
        Operand::Local(part)
    }
}

/// The name an expression starts from and the fields it goes through, if that's all it is.
pub(super) fn field_path_of(expr: &Expr) -> Option<(&str, Vec<&str>)> {
    match &expr.kind {
        ExprKind::Name(name) => Some((name, Vec::new())),
        ExprKind::Attr { object, name, optional: false } => {
            let (root, mut path) = field_path_of(object)?;
            path.push(name);
            Some((root, path))
        }
        _ => None,
    }
}

/// Whether what's worked out for an item stays away from the list it's replacing: it doesn't read
/// the name the list is reached from, except for other fields of it, or call a method of it, and
/// it can't leave part of the way along.
fn reads_apart(elem: &Expr, root: &str, first_field: Option<&str>) -> bool {
    let (mut named, mut other_fields, mut apart) = (0_u32, 0_u32, true);
    fennec_syntax::visit::in_expr(&mut elem.clone(), &mut |seen| match &seen.kind {
        ExprKind::Name(name) if name == root => named += 1,
        ExprKind::Attr { object, name, .. }
            if matches!(&object.kind, ExprKind::Name(held) if held == root)
                && Some(name.as_str()) != first_field =>
        {
            other_fields += 1;
        }
        ExprKind::Call { callee, .. }
            if matches!(&callee.kind, ExprKind::Attr { object, .. }
                if matches!(&object.kind, ExprKind::Name(held) if held == root)) =>
        {
            apart = false;
        }
        ExprKind::Try { .. } => apart = false,
        _ => {}
    });
    apart && named == other_fields && (first_field.is_some() || named == 0)
}

/// Whether an expression is a name, or a field of one, which reading again only reads.
fn names_a_field(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Name(_) => true,
        ExprKind::Attr { object, optional: false, .. } => names_a_field(object),
        _ => false,
    }
}

/// A generator a loop reads besides the one it goes over: one `enumerate` or `zip` reads. One made
/// right there is the loop's, let go as the loop is, as `for x in made()?:` lets go of its own; a
/// named one that can fail is its name's, and the loop only passes up its failure.
pub(super) struct Owned {
    generator: Operand,
    known: Option<String>,
    wrap: Option<Expr>,
    owns: bool,
}

impl Lowering<'_> {
    /// `enumerate(made()?)` or `zip(made()?, ...)`, each generator made right there in it lowered
    /// first and named apart, as what the loop goes over then, with the generators it owns. Each
    /// argument before the last owned one is lowered first too, in order, so they run as written.
    /// Nothing for anything else, a program's own `enumerate` or `zip` among it.
    fn made_inside(&mut self, iter: &Expr) -> Lowered<Option<(Expr, Vec<Owned>)>> {
        let ExprKind::Call { callee, args } = &iter.kind else { return Ok(None) };
        let ExprKind::Name(called) = &callee.kind else { return Ok(None) };
        if !matches!(called.as_str(), "enumerate" | "zip")
            || self.lookup(called).is_some()
            || self.own_function(called)
        {
            return Ok(None);
        }
        let owned_at: Vec<usize> =
            args.iter().enumerate().filter(|(_, arg)| self.made_here(arg)).map(|(at, _)| at).collect();
        let named_at: Vec<usize> =
            args.iter().enumerate().filter(|(_, arg)| self.named_failing(arg)).map(|(at, _)| at).collect();
        let Some(last) = owned_at.iter().chain(&named_at).copied().max() else { return Ok(None) };
        let mut made = iter.clone();
        let ExprKind::Call { args, .. } = &mut made.kind else { return Ok(None) };
        let mut owned = Vec::new();
        for (at, arg) in args.iter_mut().enumerate().take(last + 1) {
            let wrap = match &arg.value.kind {
                ExprKind::Try { context, .. } if owned_at.contains(&at) => context.as_deref().cloned(),
                _ => None,
            };
            let named = named_at.contains(&at);
            let known = owned_at.contains(&at).then(|| {
                let call = match &arg.value.kind {
                    ExprKind::Try { value, .. } => value.as_ref(),
                    _ => &arg.value,
                };
                known_generator(call, &|key| self.context.names_a_generator(key))
            });
            let value = self.expr(&arg.value)?;
            let held = match value {
                Operand::Local(held) => held,
                other => {
                    let ty = self.type_at(arg.value.span).ok_or("an argument has no type")?;
                    let held = self.temporary(ty);
                    self.emit(InstKind::Copy { dest: held, value: other }, arg.value.span);
                    held
                }
            };
            // Named so nothing a program writes names it, and read through that name where it was:
            // an owned generator's name says so, for `enumerate`'s or `zip`'s generator over it.
            let mark = if known.is_some() || named { OWNED } else { "\0arg" };
            let name = format!("{mark}{}", arg.value.span.start);
            if let Some(scope) = self.scopes.last_mut() {
                scope.insert(name.clone(), held);
            }
            arg.value = Expr { kind: ExprKind::Name(name), span: arg.value.span };
            if let Some(known) = known {
                owned.push(Owned { generator: Operand::Local(held), known, wrap, owns: true });
            } else if named {
                owned.push(Owned { generator: Operand::Local(held), known: None, wrap: None, owns: false });
            }
        }
        Ok(Some((made, owned)))
    }

    /// Whether an argument to `enumerate` or `zip` is a generator that can fail, got with `?` in
    /// this function and held in a name, or in something a name holds, as `readers[0]`. The loop
    /// passes up its failure.
    fn named_failing(&self, arg: &fennec_syntax::Arg) -> bool {
        // One this has named apart already is the loop's to read, as `made_inside` left it.
        arg.name.is_none()
            && !matches!(&arg.value.kind, ExprKind::Name(name) if name.starts_with('\0'))
            && !self.made_here(arg)
            && self.type_at(arg.value.span).is_some_and(|ty| ty.generator_failure().is_some())
    }

    /// Whether an argument to `enumerate` or `zip` is a generator made right there: a call giving
    /// one, a `?` taken out of one, or an `if`, an `else` or a `match` that picks one, which has no
    /// name to be let go of by either.
    fn made_here(&self, arg: &fennec_syntax::Arg) -> bool {
        let made = match &arg.value.kind {
            ExprKind::Try { value, .. } => value.as_ref(),
            _ => &arg.value,
        };
        let picked = matches!(
            made.kind,
            ExprKind::Call { .. } | ExprKind::Cond { .. } | ExprKind::Else { .. } | ExprKind::Match { .. }
        );
        arg.name.is_none() && picked && matches!(self.type_at(arg.value.span), Some(Type::Iterator(..)))
    }

    /// Runs a loop over what `over` says, owning `owned` too. Each it owns is let go as the loop is
    /// left: by a failure or `return` with what's left then, and otherwise once the loop's done, the
    /// last first, a failure of any passing up first. Each is left on what's to be left until it's
    /// let go, so a failure letting one go lets go of those before it. A named one stays its name's.
    fn owning<F>(&mut self, owned: &[Owned], over: Over<'_>, span: Span, body: F) -> Lowered<()>
    where
        F: FnOnce(&mut Self) -> Lowered<()>,
    {
        let entered = self.leaving.len();
        let owns: Vec<&Owned> = owned.iter().filter(|each| each.owns).collect();
        for each in &owns {
            let wrap = each.wrap.clone().map(Box::new);
            self.leaving.push(Leaving::Generator {
                generator: each.generator.clone(),
                known: each.known.clone(),
                wrap,
            });
        }
        let ran = self.looping(over, span, body);
        if ran.is_err() || !self.is_open() {
            self.leaving.truncate(entered);
            return ran;
        }
        // One that failed partway through, which ends the loop, passes its failure up first, with
        // every one still to be let go, so a failure of another's cleanup is noted on it.
        for each in owned {
            let after = self.new_block();
            self.pass_up_failure(&each.generator, after, span, each.wrap.as_ref())?;
            self.current = after;
        }
        for (at, each) in owns.iter().enumerate().rev() {
            self.leaving.truncate(entered + at);
            self.let_go_now(&each.generator, (each.known.clone(), each.wrap.as_ref()), span)?;
            self.release_generator(&each.generator, span);
        }
        self.leaving.truncate(entered);
        Ok(())
    }
}

/// Whether what `enumerate` or `zip` reads is a generator the loop it's made for owns, which
/// `made_inside` names apart.
pub(super) fn owned_name(read: &Expr) -> bool {
    matches!(&read.kind, ExprKind::Name(name) if name.starts_with(OWNED))
}

/// What starts the name `made_inside` gives a generator the loop owns.
const OWNED: &str = "\0owned";
