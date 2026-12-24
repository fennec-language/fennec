//! Operators: the built-in ones, and a type's own, which are calls to its methods.

use fennec_check::{Signature, Type};
use fennec_syntax::{BinOp, Span, UnaryOp};

use super::calls::owner_name;
use super::generics::FunctionInstance;
use super::{Lowered, Lowering};
use crate::validate::{fits, plainly_ordered};
use crate::{BlockId, InstKind, LocalId, Operand, Terminator, type_in};

/// Why comparing values that hold a type with its own `def ==` isn't lowered yet.
pub(super) const OWN_EQUALITY: &str = "it compares values holding a type with its own `==`";

impl Lowering<'_> {
    /// `lhs op rhs`, giving a value of type `ty`.
    pub(super) fn operate(
        &mut self,
        op: BinOp,
        (lhs, rhs): (Operand, Operand),
        ty: &Type,
        span: Span,
    ) -> Lowered<Operand> {
        if let Some(value) = self.own_operator(op, (&lhs, &rhs), ty, span)? {
            return Ok(value);
        }
        let left = type_in(&self.locals, &lhs);
        // Tuples and lists holding a type with its own `<` are ordered item by item through it.
        if let (
            BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq,
            Some(held @ (Type::Tuple(_) | Type::List(_))),
        ) = (op, &left)
            && !plainly_ordered(held)
        {
            return self.ordered(op, (lhs, rhs), held, span);
        }
        // A type with its own `==` is compared by that: so is anything holding one, part by part.
        // A `shared` value is never compared: the checker refuses it.
        if matches!(op, BinOp::Eq | BinOp::NotEq)
            && let Some(left) = left.filter(|left| self.own_equality(left))
        {
            // Both sides as one type first, as a value beside an optional of it is an optional.
            let (lhs, rhs) = self.one_type(lhs, rhs, span)?;
            let both = type_in(&self.locals, &lhs).unwrap_or(left);
            return self.parts_equal(op, (lhs, rhs), &both, span);
        }
        let (lhs, rhs) =
            if matches!(op, BinOp::Eq | BinOp::NotEq) || op == BinOp::Add && matches!(ty, Type::List(_)) {
                // Lists too, as `sizes + [None]` with the `[None]` in a name of its own.
                self.one_type(lhs, rhs, span)?
            } else {
                (lhs, rhs)
            };
        if let (Some(Type::None), Some(Type::None)) =
            (type_in(&self.locals, &lhs), type_in(&self.locals, &rhs))
        {
            return Ok(Operand::Bool(op == BinOp::Eq));
        }
        self.check_operands(op, &lhs, &rhs)?;
        let dest = self.temporary(ty.clone());
        self.emit(InstKind::Binary { dest, op, lhs, rhs }, span);
        Ok(Operand::Local(dest))
    }

    /// Whether `==` on values of this type calls a type's own `def ==`. A copy of a generic type is
    /// asked about as it's written, `Box[Name]`, since the signatures don't know the copy's name.
    pub(super) fn own_equality(&self, ty: &Type) -> bool {
        self.context.signatures.own_equality(&self.context.as_written(ty))
    }

    /// `==` or `!=` on values holding a type with its own `def ==`, compared part by part: a struct
    /// by its fields, a list or an array by its items, an enum by its case and that case's fields, a union
    /// by its member and that member's value, an optional and a tuple by what's in
    /// them, a dict by its values, a `Table` by its slots and its items. Each part is compared with [`Self::operate`], so a type's own `==`
    /// is called where it has one. A set holding one isn't lowered yet.
    fn parts_equal(
        &mut self,
        op: BinOp,
        (lhs, rhs): (Operand, Operand),
        ty: &Type,
        span: Span,
    ) -> Lowered<Operand> {
        let (first, second) = (self.in_local(lhs, ty, span), self.in_local(rhs, ty, span));
        let same = match ty {
            // A struct or an enum through a function of its own, since a type can hold itself, as
            // a tree holds trees: written out where it's compared, that would never end.
            Type::Named(_) => {
                let function = self.equal_function(ty, span)?;
                let same = self.temporary(Type::Bool);
                let args = vec![Operand::Local(first), Operand::Local(second)];
                self.emit(InstKind::Call { dest: Some(same), function, args }, span);
                same
            }
            Type::List(item) => {
                let lengths = (self.length(first, span), self.length(second, span));
                let same = self.temporary(Type::Bool);
                let (lhs, rhs) = (Operand::Local(lengths.0), Operand::Local(lengths.1));
                self.emit(InstKind::Binary { dest: same, op: BinOp::Eq, lhs, rhs }, span);
                self.items_equal(same, (first, second), (item, Operand::Local(lengths.0)), span)?
            }
            Type::Array(item, size) => {
                let same = self.temporary(Type::Bool);
                self.emit(InstKind::Copy { dest: same, value: Operand::Bool(true) }, span);
                let size = Operand::Int(i64::try_from(*size).map_err(|_| OWN_EQUALITY)?);
                self.items_equal(same, (first, second), (item, size), span)?
            }
            Type::Optional(inner) => self.optionals_equal((first, second), inner, span)?,
            Type::Tuple(items) => self.tuples_equal((first, second), items, span)?,
            Type::Dict(key, value) => self.dicts_equal((first, second), (key, value), span)?,
            Type::Table(item) => self.tables_equal((first, second), item, span)?,
            Type::Union(members) => self.unions_equal((first, second), members, span)?,
            _ => return Err(OWN_EQUALITY.to_owned()),
        };
        if op == BinOp::Eq {
            return Ok(Operand::Local(same));
        }
        let flipped = self.temporary(Type::Bool);
        self.emit(InstKind::Unary { dest: flipped, op: UnaryOp::Not, value: Operand::Local(same) }, span);
        Ok(Operand::Local(flipped))
    }

    /// The function that compares two values of a struct or an enum part by part, made the first
    /// time one is compared. It's named before its body is lowered, so a type that holds itself
    /// calls it from inside it.
    fn equal_function(&mut self, ty: &Type, span: Span) -> Lowered<String> {
        let Type::Named(owner) = ty else { return Err(OWN_EQUALITY.to_owned()) };
        let key = format!("{ty}.equal");
        let before = self.context.equals.borrow().clone();
        if !self.context.equals.borrow_mut().insert(key.clone()) {
            return Ok(key);
        }
        let instance =
            FunctionInstance { base: self.base.clone(), name: key.clone(), subst: self.subst.clone() };
        let mut made = self.lifting(&instance, Type::Bool);
        // No names a program can write.
        let pair = (made.declare("\0first", ty.clone()), made.declare("\0second", ty.clone()));
        made.scopes.push(std::collections::HashMap::new());
        let same = match made.case_names(owner) {
            Some(cases) => made.cases_equal(pair, owner, &cases, span),
            None => made.fields_equal(pair, owner, span),
        };
        let same = match same {
            Ok(same) => same,
            Err(why) => {
                // Not made after all, nor any it asked for on the way: nothing else is told they are.
                *self.context.equals.borrow_mut() = before;
                return Err(why);
            }
        };
        made.finish(Terminator::Return(Some(Operand::Local(same))));
        self.lifted.extend(made.finished(2, Vec::new()));
        Ok(key)
    }

    /// A value in a local of its own, for reading parts of.
    pub(super) fn in_local(&mut self, value: Operand, ty: &Type, span: Span) -> LocalId {
        match value {
            Operand::Local(local) => local,
            other => {
                let local = self.temporary(ty.clone());
                self.emit(InstKind::Copy { dest: local, value: other }, span);
                local
            }
        }
    }

    /// Sets `same` to false and goes to `out` unless `pair`'s two values are equal: the first
    /// parts that differ settle it, and no part after them is compared.
    fn and_equal(
        &mut self,
        same: LocalId,
        pair: (Operand, Operand),
        out: BlockId,
        span: Span,
    ) -> Lowered<()> {
        let equal = self.operate(BinOp::Eq, pair, &Type::Bool, span)?;
        let (next, differ) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: equal, then: next, otherwise: differ });
        self.current = differ;
        self.emit(InstKind::Copy { dest: same, value: Operand::Bool(false) }, span);
        self.finish(Terminator::Jump(out));
        self.current = next;
        Ok(())
    }

    /// Two structs: each field compared in turn, up to the first that differs.
    fn fields_equal(
        &mut self,
        (first, second): (LocalId, LocalId),
        owner: &str,
        span: Span,
    ) -> Lowered<LocalId> {
        let fields = self.struct_fields(owner)?;
        let same = self.temporary(Type::Bool);
        self.emit(InstKind::Copy { dest: same, value: Operand::Bool(true) }, span);
        let done = self.new_block();
        for (field, held) in fields {
            let (mine, theirs) = (self.temporary(held.clone()), self.temporary(held));
            let object = Operand::Local(first);
            self.emit(InstKind::GetField { dest: mine, object, field: field.clone() }, span);
            self.emit(InstKind::GetField { dest: theirs, object: Operand::Local(second), field }, span);
            self.and_equal(same, (Operand::Local(mine), Operand::Local(theirs)), done, span)?;
        }
        self.finish(Terminator::Jump(done));
        self.current = done;
        Ok(same)
    }

    /// Two values of an enum: the same case, and each of that case's fields equal, up to the first
    /// that differs.
    fn cases_equal(
        &mut self,
        (first, second): (LocalId, LocalId),
        owner: &str,
        cases: &[String],
        span: Span,
    ) -> Lowered<LocalId> {
        let same = self.temporary(Type::Bool);
        self.emit(InstKind::Copy { dest: same, value: Operand::Bool(false) }, span);
        let done = self.new_block();
        for case in cases {
            let fields = self.case_fields(owner, case).ok_or(OWN_EQUALITY)?;
            let is_case = |lowering: &mut Self, value: LocalId| {
                let dest = lowering.temporary(Type::Bool);
                lowering
                    .emit(InstKind::IsCase { dest, value: Operand::Local(value), case: case.clone() }, span);
                Operand::Local(dest)
            };
            let mine = is_case(self, first);
            let (this, next) = (self.new_block(), self.new_block());
            self.finish(Terminator::Branch { cond: mine, then: this, otherwise: next });
            self.current = this;
            // The other in another case: they differ, and nothing more is read.
            let theirs = is_case(self, second);
            let both = self.new_block();
            self.finish(Terminator::Branch { cond: theirs, then: both, otherwise: done });
            self.current = both;
            self.emit(InstKind::Copy { dest: same, value: Operand::Bool(true) }, span);
            for (field, held) in fields {
                let (held_mine, held_theirs) = (self.temporary(held.clone()), self.temporary(held));
                let read = |value: LocalId, dest: LocalId| InstKind::GetCaseField {
                    dest,
                    value: Operand::Local(value),
                    case: case.clone(),
                    field: field.clone(),
                };
                self.emit(read(first, held_mine), span);
                self.emit(read(second, held_theirs), span);
                self.and_equal(same, (Operand::Local(held_mine), Operand::Local(held_theirs)), done, span)?;
            }
            self.finish(Terminator::Jump(done));
            self.current = next;
        }
        self.finish(Terminator::Jump(done));
        self.current = done;
        Ok(same)
    }

    /// Two values of a union: the same member, and what each holds of it equal.
    fn unions_equal(
        &mut self,
        (first, second): (LocalId, LocalId),
        members: &[Type],
        span: Span,
    ) -> Lowered<LocalId> {
        let same = self.temporary(Type::Bool);
        self.emit(InstKind::Copy { dest: same, value: Operand::Bool(false) }, span);
        let done = self.new_block();
        for (member, ty) in members.iter().enumerate() {
            let is_member = |lowering: &mut Self, value: LocalId| {
                let dest = lowering.temporary(Type::Bool);
                lowering.emit(InstKind::IsMember { dest, value: Operand::Local(value), member }, span);
                Operand::Local(dest)
            };
            let mine = is_member(self, first);
            let (this, next) = (self.new_block(), self.new_block());
            self.finish(Terminator::Branch { cond: mine, then: this, otherwise: next });
            self.current = this;
            // The other holding another member: they differ, and nothing more is read.
            let theirs = is_member(self, second);
            let both = self.new_block();
            self.finish(Terminator::Branch { cond: theirs, then: both, otherwise: done });
            self.current = both;
            self.emit(InstKind::Copy { dest: same, value: Operand::Bool(true) }, span);
            let (held_mine, held_theirs) = (self.temporary(ty.clone()), self.temporary(ty.clone()));
            for (value, dest) in [(first, held_mine), (second, held_theirs)] {
                self.emit(InstKind::GetMember { dest, value: Operand::Local(value), member }, span);
            }
            self.and_equal(same, (Operand::Local(held_mine), Operand::Local(held_theirs)), done, span)?;
            self.finish(Terminator::Jump(done));
            self.current = next;
        }
        self.finish(Terminator::Jump(done));
        self.current = done;
        Ok(same)
    }

    /// Whether a list holds an item equal to `sought`, compared part by part: for a list of a
    /// type with its own `==`, which `in` asks about. The first item
    /// that's equal ends the search.
    pub(super) fn list_holds(
        &mut self,
        list: Operand,
        sought: Operand,
        held: &Type,
        span: Span,
    ) -> Lowered<LocalId> {
        let list_type = Type::List(Box::new(held.clone()));
        let (list, sought) = (self.in_local(list, &list_type, span), self.in_local(sought, held, span));
        let length = self.temporary(Type::Int);
        let (name, args) = ("list.len".to_owned(), vec![Operand::Local(list)]);
        self.emit(InstKind::Builtin { dest: Some(length), name, args, changes: false }, span);
        let found = self.temporary(Type::Bool);
        self.emit(InstKind::Copy { dest: found, value: Operand::Bool(false) }, span);
        // No name a program can write.
        let names = ["\0sought".to_owned()];
        let counting = super::lists::Counting {
            names: &names,
            first: Operand::Int(0),
            limit: Operand::Local(length),
            down: false,
            items: None,
            back: None,
        };
        self.counting(counting, span, |lowering| {
            let at = lowering.lookup("\0sought").ok_or("a place in a list has no name")?;
            let each = lowering.temporary(held.clone());
            lowering.emit(
                InstKind::GetIndex { dest: each, object: Operand::Local(list), index: Operand::Local(at) },
                span,
            );
            let pair = (Operand::Local(each), Operand::Local(sought));
            let equal = lowering.operate(BinOp::Eq, pair, &Type::Bool, span)?;
            let out = lowering.loops.last().map(|within| within.exit).ok_or("a loop went missing")?;
            let (yes, next) = (lowering.new_block(), lowering.new_block());
            lowering.finish(Terminator::Branch { cond: equal, then: yes, otherwise: next });
            lowering.current = yes;
            lowering.emit(InstKind::Copy { dest: found, value: Operand::Bool(true) }, span);
            lowering.finish(Terminator::Jump(out));
            lowering.current = next;
            Ok(())
        })?;
        Ok(found)
    }

    /// A list's length, in a local of its own.
    fn length(&mut self, list: LocalId, span: Span) -> LocalId {
        let dest = self.temporary(Type::Int);
        let (name, args) = ("list.len".to_owned(), vec![Operand::Local(list)]);
        self.emit(InstKind::Builtin { dest: Some(dest), name, args, changes: false }, span);
        dest
    }

    /// Two lists or two arrays, each of `count` items when `same` holds that they're as long as each
    /// other: whether each item is equal to the one at its place, in `same`, up to the first that isn't.
    fn items_equal(
        &mut self,
        same: LocalId,
        (first, second): (LocalId, LocalId),
        (item, count): (&Type, Operand),
        span: Span,
    ) -> Lowered<LocalId> {
        // Items are read only from lists of one length.
        let (items, done) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(same), then: items, otherwise: done });
        self.current = items;
        // No name a program can write.
        let names = ["\0compared".to_owned()];
        let counting = super::lists::Counting {
            names: &names,
            first: Operand::Int(0),
            limit: count,
            down: false,
            items: None,
            back: None,
        };
        self.counting(counting, span, |lowering| {
            let at = lowering.lookup("\0compared").ok_or("a place in a list has no name")?;
            let (mine, theirs) = (lowering.temporary(item.clone()), lowering.temporary(item.clone()));
            let index = Operand::Local(at);
            lowering.emit(
                InstKind::GetIndex { dest: mine, object: Operand::Local(first), index: index.clone() },
                span,
            );
            lowering.emit(InstKind::GetIndex { dest: theirs, object: Operand::Local(second), index }, span);
            // The first items that differ end the loop.
            let out = lowering.loops.last().map(|within| within.exit).ok_or("a loop went missing")?;
            lowering.and_equal(same, (Operand::Local(mine), Operand::Local(theirs)), out, span)
        })?;
        self.finish(Terminator::Jump(done));
        self.current = done;
        Ok(same)
    }

    /// Two optionals: both missing, or both there and what they hold equal.
    fn optionals_equal(
        &mut self,
        (first, second): (LocalId, LocalId),
        inner: &Type,
        span: Span,
    ) -> Lowered<LocalId> {
        let missing = |lowering: &mut Self, value: LocalId| {
            let dest = lowering.temporary(Type::Bool);
            lowering.emit(InstKind::IsNone { dest, value: Operand::Local(value) }, span);
            dest
        };
        let (mine, theirs) = (missing(self, first), missing(self, second));
        let same = self.temporary(Type::Bool);
        let either = (Operand::Local(mine), Operand::Local(theirs));
        self.emit(InstKind::Binary { dest: same, op: BinOp::Eq, lhs: either.0, rhs: either.1 }, span);
        // Both there: one missing with the other there has already said no, and both missing yes.
        let (there, one_there, done) = (self.new_block(), self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(mine), then: done, otherwise: one_there });
        self.current = one_there;
        self.finish(Terminator::Branch { cond: Operand::Local(theirs), then: done, otherwise: there });
        self.current = there;
        let (held, other) = (self.temporary(inner.clone()), self.temporary(inner.clone()));
        self.emit(InstKind::GetSome { dest: held, value: Operand::Local(first) }, span);
        self.emit(InstKind::GetSome { dest: other, value: Operand::Local(second) }, span);
        self.and_equal(same, (Operand::Local(held), Operand::Local(other)), done, span)?;
        self.finish(Terminator::Jump(done));
        self.current = done;
        Ok(same)
    }

    /// Two tuples: each item compared in turn, up to the first that differs.
    fn tuples_equal(
        &mut self,
        (first, second): (LocalId, LocalId),
        items: &[Type],
        span: Span,
    ) -> Lowered<LocalId> {
        let same = self.temporary(Type::Bool);
        self.emit(InstKind::Copy { dest: same, value: Operand::Bool(true) }, span);
        let done = self.new_block();
        for (at, item) in items.iter().enumerate() {
            let (mine, theirs) = (self.temporary(item.clone()), self.temporary(item.clone()));
            self.emit(InstKind::GetTupleItem { dest: mine, value: Operand::Local(first), at }, span);
            self.emit(InstKind::GetTupleItem { dest: theirs, value: Operand::Local(second), at }, span);
            self.and_equal(same, (Operand::Local(mine), Operand::Local(theirs)), done, span)?;
        }
        self.finish(Terminator::Jump(done));
        self.current = done;
        Ok(same)
    }

    /// `<`, `>`, `<=` or `>=` on two tuples or two lists, some item of which has no built-in
    /// order, as a struct with its own `<`. Each is `<` with its sides swapped or its answer
    /// turned over, as a type's own `>`, `<=` and `>=` are: `a > b` is `b < a`, and `a <= b` is
    /// `not b < a`.
    fn ordered(
        &mut self,
        op: BinOp,
        (lhs, rhs): (Operand, Operand),
        ty: &Type,
        span: Span,
    ) -> Lowered<Operand> {
        let (first, second) = (self.in_local(lhs, ty, span), self.in_local(rhs, ty, span));
        let (swap, flip) = match op {
            BinOp::Gt => (true, false),
            BinOp::LtEq => (true, true),
            BinOp::GtEq => (false, true),
            _ => (false, false),
        };
        let pair = if swap { (second, first) } else { (first, second) };
        let less = match ty {
            Type::Tuple(items) => self.tuple_less(pair, items, span)?,
            Type::List(item) => self.list_less(pair, item, span)?,
            _ => return Err(format!("it uses `{}` in a way that isn't lowered yet", op.symbol())),
        };
        if !flip {
            return Ok(Operand::Local(less));
        }
        let flipped = self.temporary(Type::Bool);
        self.emit(InstKind::Unary { dest: flipped, op: UnaryOp::Not, value: Operand::Local(less) }, span);
        Ok(Operand::Local(flipped))
    }

    /// Whether the first tuple comes before the second: the first item where one is less than
    /// the other settles it, through each item's `<`, and tuples with no such item are in order.
    fn tuple_less(
        &mut self,
        (first, second): (LocalId, LocalId),
        items: &[Type],
        span: Span,
    ) -> Lowered<LocalId> {
        let less = self.temporary(Type::Bool);
        let done = self.new_block();
        for (at, item) in items.iter().enumerate() {
            let (mine, theirs) = (self.temporary(item.clone()), self.temporary(item.clone()));
            self.emit(InstKind::GetTupleItem { dest: mine, value: Operand::Local(first), at }, span);
            self.emit(InstKind::GetTupleItem { dest: theirs, value: Operand::Local(second), at }, span);
            let (mine, theirs) = (Operand::Local(mine), Operand::Local(theirs));
            for (pair, answer) in [((mine.clone(), theirs.clone()), true), ((theirs, mine), false)] {
                let settled = self.operate(BinOp::Lt, pair, &Type::Bool, span)?;
                let (settles, next) = (self.new_block(), self.new_block());
                self.finish(Terminator::Branch { cond: settled, then: settles, otherwise: next });
                self.current = settles;
                self.emit(InstKind::Copy { dest: less, value: Operand::Bool(answer) }, span);
                self.finish(Terminator::Jump(done));
                self.current = next;
            }
        }
        self.emit(InstKind::Copy { dest: less, value: Operand::Bool(false) }, span);
        self.finish(Terminator::Jump(done));
        self.current = done;
        Ok(less)
    }

    /// Whether the first list comes before the second: the first place where one's item is less
    /// than the other's settles it, through the items' `<`, and if neither list has such a place
    /// before one runs out, the shorter comes first.
    fn list_less(
        &mut self,
        (first, second): (LocalId, LocalId),
        item: &Type,
        span: Span,
    ) -> Lowered<LocalId> {
        let (mine, theirs) = (self.list_length(first, span), self.list_length(second, span));
        // Unless an item settles it, the shorter comes first, and the items are read up to its end.
        let less = self.temporary(Type::Bool);
        let lengths = (Operand::Local(mine), Operand::Local(theirs));
        self.emit(InstKind::Binary { dest: less, op: BinOp::Lt, lhs: lengths.0, rhs: lengths.1 }, span);
        let shorter = self.temporary(Type::Int);
        self.emit(InstKind::Copy { dest: shorter, value: Operand::Local(theirs) }, span);
        let (mine_shorter, counted) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch {
            cond: Operand::Local(less),
            then: mine_shorter,
            otherwise: counted,
        });
        self.current = mine_shorter;
        self.emit(InstKind::Copy { dest: shorter, value: Operand::Local(mine) }, span);
        self.finish(Terminator::Jump(counted));
        self.current = counted;
        // No name a program can write.
        let names = ["\0ordered".to_owned()];
        let counting = super::lists::Counting {
            names: &names,
            first: Operand::Int(0),
            limit: Operand::Local(shorter),
            down: false,
            items: None,
            back: None,
        };
        self.counting(counting, span, |lowering| {
            let at = lowering.lookup("\0ordered").ok_or("a place in a list has no name")?;
            let (mine, theirs) = (lowering.temporary(item.clone()), lowering.temporary(item.clone()));
            let index = Operand::Local(at);
            lowering.emit(
                InstKind::GetIndex { dest: mine, object: Operand::Local(first), index: index.clone() },
                span,
            );
            lowering.emit(InstKind::GetIndex { dest: theirs, object: Operand::Local(second), index }, span);
            // The first items where one is less than the other end the loop.
            let out = lowering.loops.last().map(|within| within.exit).ok_or("a loop went missing")?;
            let (mine, theirs) = (Operand::Local(mine), Operand::Local(theirs));
            for (pair, answer) in [((mine.clone(), theirs.clone()), true), ((theirs, mine), false)] {
                let settled = lowering.operate(BinOp::Lt, pair, &Type::Bool, span)?;
                let (settles, next) = (lowering.new_block(), lowering.new_block());
                lowering.finish(Terminator::Branch { cond: settled, then: settles, otherwise: next });
                lowering.current = settles;
                lowering.emit(InstKind::Copy { dest: less, value: Operand::Bool(answer) }, span);
                lowering.finish(Terminator::Jump(out));
                lowering.current = next;
            }
            Ok(())
        })?;
        Ok(less)
    }

    /// How many items a list holds, in a temporary.
    fn list_length(&mut self, list: LocalId, span: Span) -> LocalId {
        let dest = self.temporary(Type::Int);
        let (name, args) = ("list.len".to_owned(), vec![Operand::Local(list)]);
        self.emit(InstKind::Builtin { dest: Some(dest), name, args, changes: false }, span);
        dest
    }

    /// Two dicts: as long as each other, and each key of the first in the second with a value
    /// equal to its own, up to the first that isn't. Their keys are compared as the dict finds
    /// them, so keys holding a type with its own `==` aren't lowered yet.
    fn dicts_equal(
        &mut self,
        (first, second): (LocalId, LocalId),
        (key, value): (&Type, &Type),
        span: Span,
    ) -> Lowered<LocalId> {
        if self.context.signatures.own_equality(key) {
            return Err(OWN_EQUALITY.to_owned());
        }
        let length = |lowering: &mut Self, dict: LocalId| {
            let dest = lowering.temporary(Type::Int);
            let (name, args) = ("dict.len".to_owned(), vec![Operand::Local(dict)]);
            lowering.emit(InstKind::Builtin { dest: Some(dest), name, args, changes: false }, span);
            dest
        };
        let (mine, theirs) = (length(self, first), length(self, second));
        let same = self.temporary(Type::Bool);
        let lengths = (Operand::Local(mine), Operand::Local(theirs));
        self.emit(InstKind::Binary { dest: same, op: BinOp::Eq, lhs: lengths.0, rhs: lengths.1 }, span);
        // Values are read only from dicts of one length.
        let (values, done) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(same), then: values, otherwise: done });
        self.current = values;
        let keys = self.temporary(Type::List(Box::new(key.clone())));
        let (name, args) = ("dict.keys".to_owned(), vec![Operand::Local(first)]);
        self.emit(InstKind::Builtin { dest: Some(keys), name, args, changes: false }, span);
        // No name a program can write.
        let names = ["\0key".to_owned()];
        self.count_through(&names, (keys, key.clone()), None, span, |lowering| {
            let each = lowering.lookup("\0key").ok_or("a dict's key has no name")?;
            let out = lowering.loops.last().map(|within| within.exit).ok_or("a loop went missing")?;
            let there = lowering.temporary(Type::Bool);
            let (name, args) =
                ("dict.contains".to_owned(), vec![Operand::Local(second), Operand::Local(each)]);
            lowering.emit(InstKind::Builtin { dest: Some(there), name, args, changes: false }, span);
            // A key of the first missing from the second: they differ, and nothing more is read.
            let (found, missing) = (lowering.new_block(), lowering.new_block());
            lowering.finish(Terminator::Branch {
                cond: Operand::Local(there),
                then: found,
                otherwise: missing,
            });
            lowering.current = missing;
            lowering.emit(InstKind::Copy { dest: same, value: Operand::Bool(false) }, span);
            lowering.finish(Terminator::Jump(out));
            lowering.current = found;
            let (mine, theirs) = (lowering.temporary(value.clone()), lowering.temporary(value.clone()));
            let index = Operand::Local(each);
            lowering.emit(
                InstKind::GetIndex { dest: mine, object: Operand::Local(first), index: index.clone() },
                span,
            );
            lowering.emit(InstKind::GetIndex { dest: theirs, object: Operand::Local(second), index }, span);
            lowering.and_equal(same, (Operand::Local(mine), Operand::Local(theirs)), out, span)
        })?;
        self.finish(Terminator::Jump(done));
        self.current = done;
        Ok(same)
    }

    /// Two `Table`s: the same slots in use, with the same tags, and equal items in them.
    fn tables_equal(
        &mut self,
        (first, second): (LocalId, LocalId),
        item: &Type,
        span: Span,
    ) -> Lowered<LocalId> {
        let read = |lowering: &mut Self, table: LocalId, name: &str, held: Type| {
            let dest = lowering.temporary(Type::List(Box::new(held)));
            let (name, args) = (name.to_owned(), vec![Operand::Local(table)]);
            lowering.emit(InstKind::Builtin { dest: Some(dest), name, args, changes: false }, span);
            Operand::Local(dest)
        };
        let slots =
            |lowering: &mut Self, table| read(lowering, table, "intrinsics.table_slot_tags", Type::Int);
        let same = self.temporary(Type::Bool);
        let (lhs, rhs) = (slots(self, first), slots(self, second));
        self.emit(InstKind::Binary { dest: same, op: BinOp::Eq, lhs, rhs }, span);
        // Items are read only from tables with the same slots in use.
        let (items, done) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(same), then: items, otherwise: done });
        self.current = items;
        let pair = (
            read(self, first, "Table.values", item.clone()),
            read(self, second, "Table.values", item.clone()),
        );
        self.and_equal(same, pair, done, span)?;
        self.finish(Terminator::Jump(done));
        self.current = done;
        Ok(same)
    }

    /// Makes both sides of `==` one type: a value and an optional compare as optionals.
    pub(super) fn one_type(&mut self, lhs: Operand, rhs: Operand, span: Span) -> Lowered<(Operand, Operand)> {
        // A number written out beside a sized one is of its size, as the checker found.
        let sized = |operand: &Operand| matches!(type_in(&self.locals, operand), Some(Type::Sized(_)));
        let written = |operand: &Operand| matches!(operand, Operand::Int(_) | Operand::Float(_));
        if (written(&lhs) && sized(&rhs)) || (sized(&lhs) && written(&rhs)) {
            return Ok((lhs, rhs));
        }
        let left = type_in(&self.locals, &lhs).ok_or("a value has no type")?;
        let right = type_in(&self.locals, &rhs).ok_or("a value has no type")?;
        if left == right {
            return Ok((lhs, rhs));
        }
        // A member compared with its union is compared as the union: the same member, then
        // equal values.
        let member_of =
            |union: &Type, member: &Type| matches!(union, Type::Union(members) if members.contains(member));
        if member_of(&right, &left) {
            return Ok((self.as_type(lhs, &right, span)?, rhs));
        }
        if member_of(&left, &right) {
            return Ok((lhs, self.as_type(rhs, &left, span)?));
        }
        // Tuples and collections are compared as what holds every item of both, so `(4, "x")` and an
        // `(int?, str)` are the same on either side.
        if let Some(both) = both_held(&left, &right) {
            return Ok((self.as_type(lhs, &both, span)?, self.as_type(rhs, &both, span)?));
        }
        if fits(&right, &left) && !fits(&left, &right) {
            let lhs = self.as_type(lhs, &right, span)?;
            return Ok((lhs, rhs));
        }
        // A value compared with an optional of its type, as in `"kit" == found`, or of a union it's in,
        // is compared as that optional, as it is when it's on the right.
        if either(&left, &right).as_ref() == Some(&right) {
            return Ok((self.as_type(lhs, &right, span)?, rhs));
        }
        let rhs = self.as_type(rhs, &left, span)?;
        Ok((lhs, rhs))
    }

    /// A value held as exactly this type, in a temporary if it fits as it is.
    fn as_type(&mut self, value: Operand, ty: &Type, span: Span) -> Lowered<Operand> {
        let value = self.coerce(value, ty, span)?;
        if type_in(&self.locals, &value).as_ref() == Some(ty) {
            return Ok(value);
        }
        let dest = self.temporary(ty.clone());
        self.emit(InstKind::Copy { dest, value }, span);
        Ok(Operand::Local(dest))
    }

    /// A call to the left side's own method for an operator, if it has one. A type orders
    /// by its `<`, which gives the other comparisons by swapping sides and flipping.
    fn own_operator(
        &mut self,
        op: BinOp,
        (lhs, rhs): (&Operand, &Operand),
        ty: &Type,
        span: Span,
    ) -> Lowered<Option<Operand>> {
        let left = type_in(&self.locals, lhs).ok_or("a value has no type")?;
        let (method, swap, flip) = match op {
            BinOp::Gt => ("<", true, false),
            BinOp::LtEq => ("<", true, true),
            BinOp::GtEq => ("<", false, true),
            _ => match op.method_name() {
                Some(method) => (method, false, false),
                None => return Ok(None),
            },
        };
        let Some(key) = owner_name(&left).map(|owner| format!("{owner}.{method}")) else {
            return Ok(None);
        };
        let right = type_in(&self.locals, rhs);
        let key = match (&right, swap) {
            (Some(right), false) => self.operator_taking(key, right),
            _ => key,
        };
        let given = if swap { [right, Some(left)] } else { [Some(left), right] };
        let Some((function, signature)) = self.resolve(&key, &given, None) else { return Ok(None) };
        let own = self.context.functions.contains(self.context.base_key(&key).as_str());
        let param = signature.params.get(usize::from(!swap));
        let rhs = match param {
            Some(param) if own => self.coerce(rhs.clone(), &param.ty, span)?,
            _ => rhs.clone(),
        };
        let args = if swap { vec![rhs, lhs.clone()] } else { vec![lhs.clone(), rhs] };
        let dest = self.temporary(if flip { Type::Bool } else { ty.clone() });
        self.emit(InstKind::Call { dest: Some(dest), function, args }, span);
        if !flip {
            return Ok(Some(Operand::Local(dest)));
        }
        let flipped = self.temporary(Type::Bool);
        let value = Operand::Local(dest);
        self.emit(InstKind::Unary { dest: flipped, op: UnaryOp::Not, value }, span);
        Ok(Some(Operand::Local(flipped)))
    }

    /// The key of the definition of an operator that takes `right` on its right, `key` being its
    /// first's: a type can define one again for another type, and a generic type's are told apart by
    /// what they take in this copy of it.
    fn operator_taking(&self, key: String, right: &Type) -> String {
        let context = self.context;
        let base = context.base_key(&key);
        if context.signatures.operator_again(&base).next().is_none() {
            return key;
        }
        let subst = key
            .rsplit_once('.')
            .and_then(|(owner, _)| context.type_instance(owner))
            .map(|instance| instance.subst)
            .unwrap_or_default();
        let takes = |signature: &Signature| {
            context.instantiate(signature, &subst).params.get(1).is_some_and(|param| param.ty == *right)
        };
        if context.signatures.get(&base).is_some_and(takes) {
            return key;
        }
        let again = context.signatures.operator_again(&base).find(|(_, signature)| takes(signature));
        match again.and_then(|(found, _)| found.strip_prefix(&base)) {
            Some(other_right) => format!("{key}{other_right}"),
            None => key,
        }
    }

    /// Whether an operator on these values is built in.
    pub(super) fn check_operands(&self, op: BinOp, lhs: &Operand, rhs: &Operand) -> Lowered<()> {
        let (mut left, mut right) = (type_in(&self.locals, lhs), type_in(&self.locals, rhs));
        // A number written out beside a sized one is of its size, as the checker found.
        if matches!(lhs, Operand::Int(_) | Operand::Float(_)) && matches!(right, Some(Type::Sized(_))) {
            left.clone_from(&right);
        }
        if matches!(rhs, Operand::Int(_) | Operand::Float(_)) && matches!(left, Some(Type::Sized(_))) {
            right.clone_from(&left);
        }
        // A shift's amount can be an integer of any size.
        let shift = matches!(op, BinOp::ShiftLeft | BinOp::ShiftRight)
            && matches!(right, Some(Type::Int | Type::Sized(_)));
        let fits = left.as_ref().zip(right.as_ref()).is_some_and(|(left, right)| shift || fits(left, right))
            && match op {
                BinOp::Eq | BinOp::NotEq => true,
                BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
                    left.as_ref().is_some_and(plainly_ordered)
                }
                BinOp::Add => matches!(
                    left,
                    Some(Type::Int | Type::Float | Type::Sized(_) | Type::Str | Type::Bytes | Type::List(_))
                ),
                BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::FloorDiv | BinOp::Mod | BinOp::Pow => {
                    matches!(left, Some(Type::Int | Type::Float | Type::Sized(_)))
                }
                BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::ShiftLeft | BinOp::ShiftRight => {
                    matches!(left, Some(Type::Int | Type::Sized(_)))
                }
                BinOp::And | BinOp::Or | BinOp::In | BinOp::NotIn | BinOp::Is | BinOp::IsNot => false,
            };
        if fits { Ok(()) } else { Err(format!("it uses `{}` in a way that isn't lowered yet", op.symbol())) }
    }
}

/// The tuple or collection type that holds every value of two others, as `(int?, str)` does for
/// `(int, str)` and `(None, str)`, or `None` when they aren't two of one kind.
fn both_held(left: &Type, right: &Type) -> Option<Type> {
    let boxed = |left: &Type, right: &Type| either(left, right).map(Box::new);
    Some(match (left, right) {
        (Type::Tuple(lefts), Type::Tuple(rights)) if lefts.len() == rights.len() => Type::Tuple(
            lefts.iter().zip(rights).map(|(left, right)| either(left, right)).collect::<Option<_>>()?,
        ),
        (Type::List(left), Type::List(right)) => Type::List(boxed(left, right)?),
        (Type::Set(left), Type::Set(right)) => Type::Set(boxed(left, right)?),
        (Type::Array(left, size), Type::Array(right, other)) if size == other => {
            Type::Array(boxed(left, right)?, *size)
        }
        (Type::Dict(key, left), Type::Dict(other, right)) if key == other => {
            Type::Dict(key.clone(), boxed(left, right)?)
        }
        _ => return None,
    })
}

/// The type that holds a value of either type: an optional where one side may be missing, and a union
/// where one side is a member of the other.
fn either(left: &Type, right: &Type) -> Option<Type> {
    if left == right {
        return Some(left.clone());
    }
    let holds = |union: &Type, member: &Type| match (union, member) {
        (Type::Union(members), Type::Union(some)) => some.iter().all(|one| members.contains(one)),
        (Type::Union(members), one) => members.contains(one),
        _ => false,
    };
    match (left, right) {
        // `None` beside an `int?` is one, not an `int??`, whose `None`s are of two kinds.
        (Type::None, held @ Type::Optional(_)) | (held @ Type::Optional(_), Type::None) => Some(held.clone()),
        (Type::None, some) | (some, Type::None) => Some(Type::Optional(Box::new(some.clone()))),
        (Type::Optional(left), Type::Optional(right)) => Some(Type::Optional(Box::new(either(left, right)?))),
        (Type::Optional(held), some) | (some, Type::Optional(held)) => {
            Some(Type::Optional(Box::new(either(held, some)?)))
        }
        _ if holds(left, right) => Some(left.clone()),
        _ if holds(right, left) => Some(right.clone()),
        _ => both_held(left, right),
    }
}
