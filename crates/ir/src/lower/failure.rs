//! Optionals and results: wrapping a value going where one goes, unwrapping a name known not
//! to be `None`, and `is None`, `else`, `fail` and `?`.

use fennec_check::{Signatures, Type};
use fennec_syntax::{Arg, BinOp, Expr, ExprKind, FnDef, MatchArm, Pattern, Span, Stmt, StmtKind, UnaryOp};

use super::places::Leaving;
use super::{Lowered, Lowering, Options, Tail};
use crate::validate::fits;
use crate::{
    Block, BlockId, Function, Inst, InstKind, Local, LocalId, Operand, Program, StructDef, Terminator,
    type_in,
};

/// Every error type the IR can hold: not ones with `where` rules, which are checked
/// whenever a value is made.
pub(super) fn definitions(signatures: &Signatures) -> Vec<StructDef> {
    signatures
        .error_types()
        // An error with cases is held like an enum, with the other enums.
        .filter(|name| signatures.enumeration(name).is_none())
        .filter_map(|name| {
            let found = signatures.error_type(name).filter(|found| !found.rules)?;
            Some(StructDef { name: name.to_owned(), fields: found.fields.clone(), shared: false })
        })
        .collect()
}

/// A `with` block's cleanup, run with the failure in `name` when one leaves from inside what the
/// block calls.
pub(super) struct OnFailure<'a> {
    pub(super) name: String,
    pub(super) cleanup: Vec<Stmt>,
    /// Where the cleanup is written: the names in sight there, the types of what it's checked
    /// with, and what its type parameters stand for. It's lowered with those, wherever the failure
    /// leaves from: inside a loop or a case that names something the same, a `ref` case is put back
    /// with its own names, and inside a field's default or a `where` rule, lowered with their own
    /// names and types, it's still lowered with its own.
    pub(super) scopes: Vec<std::collections::HashMap<String, LocalId>>,
    pub(super) body: &'a fennec_check::Body,
    pub(super) subst: super::generics::Subst,
    /// How many things to leave there were where the block starts. A failure from inside leaves
    /// what was entered since before the cleanup runs, so a `for ref` loop inside a `ref` case
    /// writes its item back before the case is put back.
    pub(super) leaving: usize,
}

impl Lowering<'_> {
    /// `Ok(value)` or `Err(error)` written out, as a function that says `fails E` can return.
    pub(super) fn written_result(
        &mut self,
        expr: &Expr,
        callee: &Expr,
        args: &[Arg],
    ) -> Lowered<Option<Operand>> {
        let ExprKind::Name(name) = &callee.kind else { return Ok(None) };
        if !matches!(name.as_str(), "Ok" | "Err") || self.lookup(name).is_some() {
            return Ok(None);
        }
        let ty = self.ty(expr)?;
        let value = match args {
            [] => None,
            [arg] if arg.name.is_none() && !arg.is_mut => Some(self.expr(&arg.value)?),
            _ => return Err(format!("it calls `{name}` with more than one value")),
        };
        let dest = self.temporary(ty);
        let kind = match (name.as_str(), value) {
            ("Err", Some(error)) => InstKind::MakeErr { dest, error },
            ("Ok", value) => InstKind::MakeOk { dest, value },
            _ => return Err("it calls `Err` with nothing".to_owned()),
        };
        self.emit(kind, expr.span);
        Ok(Some(Operand::Local(dest)))
    }

    /// Makes a value fit where it's going: wrapped as an optional or a result if it has to
    /// be. The checker has shown it fits, so anything else isn't lowered yet.
    pub(super) fn coerce(&mut self, value: Operand, to: &Type, span: Span) -> Lowered<Operand> {
        let from = type_in(&self.locals, &value).ok_or("a value has no type")?;
        // What an arrow giving back `None` gives holds nothing, so where an optional goes it's the
        // `None` written there, which is laid out as the optional is. A local of type `None` isn't.
        if from == Type::None && matches!(to, Type::Optional(_)) {
            return Ok(Operand::None);
        }
        // An optional a check has shown holds nothing, where only `None` goes, as a generic's
        // `T` given one: it's the word `None`.
        if *to == Type::None && matches!(from, Type::Optional(_)) {
            return Ok(Operand::None);
        }
        if fits(to, &from) {
            return Ok(value);
        }
        // A number written out where a sized one goes, which the checker found fits.
        if matches!(value, Operand::Int(_)) && matches!(to, Type::Sized(_)) {
            return Ok(value);
        }
        // A float written out where an `f32` goes is the nearest `f32`.
        if let (Operand::Float(written), Type::Sized(fennec_check::Num::F32)) = (&value, to) {
            return Ok(Operand::Float(nearest_f32(*written)));
        }
        match to {
            // An optional where an optional of something wider goes, as an `int?` where an
            // `(int | str)?` goes. Where an `int??` goes it's a value, `None` or not, held as one.
            Type::Optional(wanted)
                if let Type::Optional(held) = &from
                    && !matches!(**wanted, Type::Optional(_)) =>
            {
                self.optional_as_optional(value, (held, wanted), span)
            }
            Type::Optional(inner) => {
                let value = self.coerced_inside(value, inner, span)?;
                let dest = self.temporary(to.clone());
                self.emit(InstKind::MakeSome { dest, value }, span);
                Ok(Operand::Local(dest))
            }
            Type::Result(ok, _) => self.as_result(value, (&from, ok, to), span),
            // A member where its union goes, tagged with which member it is.
            Type::Union(members) if let Some(member) = members.iter().position(|member| *member == from) => {
                let dest = self.temporary(to.clone());
                self.emit(InstKind::MakeMember { dest, value, member }, span);
                Ok(Operand::Local(dest))
            }
            // One union where another goes, as what's left after an `is` given where `Pg | Mem`
            // goes, or that given where `Three` goes: remade as the other, member by member.
            Type::Union(members) if let Type::Union(held) = &from => {
                Ok(self.union_as_union(value, held, members, span))
            }
            // A tuple where a tuple of wider items goes, as `(1, Parcel(...))` where
            // `(int, Parcel?)` goes: each item read out and made to fit where it goes.
            Type::Tuple(wanted)
                if let Type::Tuple(held) = &from
                    && held.len() == wanted.len() =>
            {
                let mut items = Vec::with_capacity(wanted.len());
                for (at, (held, wanted)) in held.iter().zip(wanted).enumerate() {
                    let item = self.temporary(held.clone());
                    self.emit(InstKind::GetTupleItem { dest: item, value: value.clone(), at }, span);
                    items.push(self.coerce(Operand::Local(item), wanted, span)?);
                }
                let dest = self.temporary(to.clone());
                self.emit(InstKind::MakeTuple { dest, items }, span);
                Ok(Operand::Local(dest))
            }
            // A list where a list of wider items goes, as a comprehension's `list[list[int]]` where
            // `list[list[int]?]` goes: a new list, each item made to fit where it goes (#2755).
            Type::List(wanted) if let Type::List(held) = &from => {
                let (held, wanted) = ((**held).clone(), (**wanted).clone());
                Ok(self.list_as_list(value, (&held, &wanted), span)?)
            }
            // A dict where a dict of wider values under the same keys goes, as a `dict[str, Circle]`
            // where `dict[str, Circle | Square]` goes: a new dict, each value made to fit (#2833).
            Type::Dict(key, wanted) if matches!(&from, Type::Dict(held_key, _) if held_key == key) => {
                let Type::Dict(_, held) = &from else {
                    return Err(format!("it gives {from} where {to} goes"));
                };
                let (key, held, wanted) = ((**key).clone(), (**held).clone(), (**wanted).clone());
                Ok(self.dict_as_dict(value, (&key, &held, &wanted), span)?)
            }
            // A set or an array where one of wider items goes, as a `set[int]` where
            // `set[int | str]` goes (#3111) or an `array[int, 2]` where `array[int?, 2]` goes.
            Type::Set(_) | Type::Array(..) => self.items_widened(value, &from, to, span),
            // A function where one giving back something wider goes, as one giving an `Answer`
            // where `(int) -> Answer?` goes.
            Type::Arrow(wanted, _) if matches!(&from, Type::Arrow(held, _) if held.len() == wanted.len()) => {
                self.fitted_closure(value, &from, to, span)
            }
            // An iterator where one of wider items goes, as an `Iterator[int]` where
            // `Iterator[int?]` goes: a generator giving each of its items made to fit there.
            Type::Iterator(..) if matches!(&from, Type::Iterator(..)) => {
                self.fitted_generator(value, (&from, to), true, span)
            }
            _ => Err(format!("it gives {from} where {to} goes")),
        }
    }

    /// A value as a result that didn't fail, or a result as one that holds something wider.
    fn as_result(
        &mut self,
        value: Operand,
        (from, ok, to): (&Type, &Type, &Type),
        span: Span,
    ) -> Lowered<Operand> {
        if let (Type::Result(held, error), Type::Result(_, wanted)) = (from, to)
            && !matches!(ok, Type::Result(..))
        {
            return self.result_as_result(value, ((held, error), (ok, wanted)), span);
        }
        let value = self.coerced_inside(value, ok, span)?;
        let dest = self.temporary(to.clone());
        self.emit(InstKind::MakeOk { dest, value: Some(value) }, span);
        Ok(Operand::Local(dest))
    }

    /// A result remade as one of something wider, as an `int` or a failure where an `int?` or that
    /// failure goes: its failure, or what it holds made to fit. A generic is given `None` for what
    /// gives nothing, and gives back `None` for it, so each of the two goes where the other does.
    fn result_as_result(
        &mut self,
        value: Operand,
        ((held, error), (ok, wanted)): ((&Type, &Type), (&Type, &Type)),
        span: Span,
    ) -> Lowered<Operand> {
        let dest = self.temporary(Type::Result(Box::new(ok.clone()), Box::new(wanted.clone())));
        let failed = self.temporary(Type::Bool);
        self.emit(InstKind::IsErr { dest: failed, value: value.clone() }, span);
        let (wrong, fine, join) = (self.new_block(), self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(failed), then: wrong, otherwise: fine });
        self.current = wrong;
        let why = self.temporary(error.clone());
        self.emit(InstKind::GetErr { dest: why, value: value.clone() }, span);
        let why = self.coerced_inside(Operand::Local(why), wanted, span)?;
        self.emit(InstKind::MakeErr { dest, error: why }, span);
        self.finish(Terminator::Jump(join));
        self.current = fine;
        let inside = match (held, ok) {
            (_, Type::Unit) => None,
            (Type::Unit, _) => Some(self.coerced_inside(Operand::None, ok, span)?),
            _ => {
                let inside = self.temporary(held.clone());
                self.emit(InstKind::GetOk { dest: inside, value }, span);
                Some(self.coerced_inside(Operand::Local(inside), ok, span)?)
            }
        };
        self.emit(InstKind::MakeOk { dest, value: inside }, span);
        self.finish(Terminator::Jump(join));
        self.current = join;
        Ok(Operand::Local(dest))
    }

    /// A value made to fit what an optional or a result holds, of exactly that type, which one is
    /// laid out by: an error where a set of errors goes is made one of the set, laid out with a
    /// case for each of its errors, and a number written out where a sized one goes is that size.
    fn coerced_inside(&mut self, value: Operand, inner: &Type, span: Span) -> Lowered<Operand> {
        let value = self.coerce(value, inner, span)?;
        if matches!(inner, Type::Errors(_) | Type::Sized(_))
            && type_in(&self.locals, &value).is_some_and(|held| held != *inner)
        {
            let held = self.temporary(inner.clone());
            self.emit(InstKind::Copy { dest: held, value }, span);
            return Ok(Operand::Local(held));
        }
        Ok(value)
    }

    /// An optional remade as an optional of something wider: `None` as it is, and a value made to fit.
    fn optional_as_optional(
        &mut self,
        value: Operand,
        (held, wanted): (&Type, &Type),
        span: Span,
    ) -> Lowered<Operand> {
        let to = Type::Optional(Box::new(wanted.clone()));
        let dest = self.temporary(to.clone());
        let missing = self.temporary(Type::Bool);
        self.emit(InstKind::IsNone { dest: missing, value: value.clone() }, span);
        let (absent, present, join) = (self.new_block(), self.new_block(), self.new_block());
        let cond = Operand::Local(missing);
        self.finish(Terminator::Branch { cond, then: absent, otherwise: present });
        self.current = absent;
        self.emit(InstKind::Copy { dest, value: Operand::None }, span);
        self.finish(Terminator::Jump(join));
        self.current = present;
        let inside = self.temporary(held.clone());
        self.emit(InstKind::GetSome { dest: inside, value }, span);
        let fitted = self.coerce(Operand::Local(inside), &to, span)?;
        self.emit(InstKind::Copy { dest, value: fitted }, span);
        self.finish(Terminator::Jump(join));
        self.current = join;
        Ok(Operand::Local(dest))
    }

    /// A list remade as a list of wider items, each item read out and made to fit where it goes.
    fn list_as_list(
        &mut self,
        value: Operand,
        (held, wanted): (&Type, &Type),
        span: Span,
    ) -> Lowered<Operand> {
        let list = self.in_local(value, &Type::List(Box::new(held.clone())), span);
        let dest = self.temporary(Type::List(Box::new(wanted.clone())));
        self.emit(InstKind::MakeList { dest, items: Vec::new() }, span);
        let length = self.temporary(Type::Int);
        let (name, args) = ("list.len".to_owned(), vec![Operand::Local(list)]);
        self.emit(InstKind::Builtin { dest: Some(length), name, args, changes: false }, span);
        // No name a program can write.
        let names = ["\0widened".to_owned()];
        let counting = super::lists::Counting {
            names: &names,
            first: Operand::Int(0),
            limit: Operand::Local(length),
            down: false,
            items: None,
            back: None,
        };
        self.counting(counting, span, |lowering| {
            let at = lowering.lookup("\0widened").ok_or("a place in a list has no name")?;
            let each = lowering.temporary(held.clone());
            let index = Operand::Local(at);
            lowering.emit(InstKind::GetIndex { dest: each, object: Operand::Local(list), index }, span);
            let fitted = lowering.coerce(Operand::Local(each), wanted, span)?;
            let args = vec![Operand::Local(dest), fitted];
            lowering.emit(
                InstKind::Builtin { dest: None, name: "list.append".to_owned(), args, changes: true },
                span,
            );
            Ok(())
        })?;
        Ok(Operand::Local(dest))
    }

    /// A set or an array remade as one of wider items, each made to fit where it goes: a set's
    /// items put in a new set in the order they went in, and an array's in a new array of its size.
    fn items_widened(&mut self, value: Operand, from: &Type, to: &Type, span: Span) -> Lowered<Operand> {
        match (from, to) {
            (Type::Set(held), Type::Set(wanted)) => {
                let set = self.in_local(value, from, span);
                let items = self.temporary(Type::List(held.clone()));
                let (name, args) = ("list".to_owned(), vec![Operand::Local(set)]);
                self.emit(InstKind::Builtin { dest: Some(items), name, args, changes: false }, span);
                let fitted = self.list_as_list(Operand::Local(items), (held, wanted), span)?;
                let dest = self.temporary(to.clone());
                let (name, args) = ("set".to_owned(), vec![fitted]);
                self.emit(InstKind::Builtin { dest: Some(dest), name, args, changes: false }, span);
                Ok(Operand::Local(dest))
            }
            (Type::Array(held, size), Type::Array(wanted, wanted_size)) if size == wanted_size => {
                self.array_as_array(value, (held, wanted, *size), span)
            }
            _ => Err(format!("it gives {from} where {to} goes")),
        }
    }

    /// An array remade as an array of wider items of its size: a new one filled with its first item
    /// made to fit, then each item after that read out, made to fit and put in its place. An array
    /// of no items is filled with nothing, which only an optional has to give.
    fn array_as_array(
        &mut self,
        value: Operand,
        (held, wanted, size): (&Type, &Type, u64),
        span: Span,
    ) -> Lowered<Operand> {
        let from = Type::Array(Box::new(held.clone()), size);
        let to = Type::Array(Box::new(wanted.clone()), size);
        let array = self.in_local(value, &from, span);
        let zero = if size > 0 {
            let first = self.temporary(held.clone());
            let (object, index) = (Operand::Local(array), Operand::Int(0));
            self.emit(InstKind::GetIndex { dest: first, object, index }, span);
            self.coerce(Operand::Local(first), wanted, span)?
        } else if matches!(wanted, Type::Optional(_)) {
            Operand::None
        } else {
            return Err(format!("it gives {from} where {to} goes"));
        };
        let count = i64::try_from(size).map_err(|_| "an array too long to count")?;
        let dest = self.temporary(to);
        let (name, args) = ("array.new".to_owned(), vec![zero, Operand::Int(count)]);
        self.emit(InstKind::Builtin { dest: Some(dest), name, args, changes: false }, span);
        // No name a program can write.
        let names = ["\0widened".to_owned()];
        let counting = super::lists::Counting {
            names: &names,
            first: Operand::Int(1),
            limit: Operand::Int(count),
            down: false,
            items: None,
            back: None,
        };
        self.counting(counting, span, |lowering| {
            let at = lowering.lookup("\0widened").ok_or("a place in an array has no name")?;
            let each = lowering.temporary(held.clone());
            let (object, index) = (Operand::Local(array), Operand::Local(at));
            lowering.emit(InstKind::GetIndex { dest: each, object, index }, span);
            let fitted = lowering.coerce(Operand::Local(each), wanted, span)?;
            let index = Operand::Local(at);
            lowering.emit(InstKind::SetIndex { object: dest, path: Vec::new(), index, value: fitted }, span);
            Ok(())
        })?;
        Ok(Operand::Local(dest))
    }

    /// A dict remade as a dict of wider values under the same keys: each key's value read out, made
    /// to fit where it goes and set under that key in a new dict, the keys walked as a `for` loop
    /// over the dict walks them.
    fn dict_as_dict(
        &mut self,
        value: Operand,
        (key, held, wanted): (&Type, &Type, &Type),
        span: Span,
    ) -> Lowered<Operand> {
        let from = Type::Dict(Box::new(key.clone()), Box::new(held.clone()));
        let dict = self.in_local(value, &from, span);
        let dest = self.temporary(Type::Dict(Box::new(key.clone()), Box::new(wanted.clone())));
        self.emit(InstKind::MakeDict { dest, pairs: Vec::new() }, span);
        let keys = self.temporary(Type::List(Box::new(key.clone())));
        let (name, args) = ("list".to_owned(), vec![Operand::Local(dict)]);
        self.emit(InstKind::Builtin { dest: Some(keys), name, args, changes: false }, span);
        let length = self.temporary(Type::Int);
        let (name, args) = ("list.len".to_owned(), vec![Operand::Local(keys)]);
        self.emit(InstKind::Builtin { dest: Some(length), name, args, changes: false }, span);
        // No name a program can write.
        let names = ["\0widened".to_owned()];
        let counting = super::lists::Counting {
            names: &names,
            first: Operand::Int(0),
            limit: Operand::Local(length),
            down: false,
            items: None,
            back: None,
        };
        self.counting(counting, span, |lowering| {
            let at = lowering.lookup("\0widened").ok_or("a place in a list has no name")?;
            let each_key = lowering.temporary(key.clone());
            let index = Operand::Local(at);
            lowering.emit(InstKind::GetIndex { dest: each_key, object: Operand::Local(keys), index }, span);
            let each = lowering.temporary(held.clone());
            let index = Operand::Local(each_key);
            lowering.emit(InstKind::GetIndex { dest: each, object: Operand::Local(dict), index }, span);
            let fitted = lowering.coerce(Operand::Local(each), wanted, span)?;
            let index = Operand::Local(each_key);
            lowering.emit(InstKind::SetIndex { object: dest, path: Vec::new(), index, value: fitted }, span);
            Ok(())
        })?;
        Ok(Operand::Local(dest))
    }

    /// A union's value remade as another union's: a test for each member they share, that
    /// member read out and tagged as the other's. The checker has shown the value holds one of
    /// them; one that doesn't ends the program, as a `match` it gets past does.
    fn union_as_union(&mut self, value: Operand, held: &[Type], to: &[Type], span: Span) -> Operand {
        let union = Type::Union(to.to_vec());
        let dest = self.temporary(union.clone());
        let join = self.new_block();
        for (at, member) in held.iter().enumerate() {
            let Some(into) = to.iter().position(|each| each == member) else { continue };
            let next = self.new_block();
            let test = self.temporary(Type::Bool);
            self.emit(InstKind::IsMember { dest: test, value: value.clone(), member: at }, span);
            self.branch_or(Operand::Local(test), next);
            let one = self.temporary(member.clone());
            self.emit(InstKind::GetMember { dest: one, value: value.clone(), member: at }, span);
            self.emit(InstKind::MakeMember { dest, value: Operand::Local(one), member: into }, span);
            self.finish(Terminator::Jump(join));
            self.current = next;
        }
        self.finish(Terminator::NoMatch { value, span, through: Box::default() });
        self.current = join;
        Operand::Local(dest)
    }

    /// A value read as the type the typed tree has for `expr`, which is narrower than it's
    /// declared with once a check has shown it isn't `None`.
    pub(super) fn narrowed(&mut self, value: Operand, expr: &Expr) -> Lowered<Operand> {
        let from = type_in(&self.locals, &value).ok_or("a value has no type")?;
        // A function named inside what's read, as in `(add, 4)`, is held as its closure.
        let read = self.type_at(expr.span).map(|read| match read {
            Type::Function(_) => read,
            other => self.closures_for_functions(&other).unwrap_or(other),
        });
        let Some(read) = read.filter(|read| *read != from) else {
            return Ok(value);
        };
        self.narrowed_as(value, (&from, read), expr.span)
    }

    /// A value of type `from` read as `read`, the narrower type a check has shown it has.
    pub(super) fn narrowed_as(
        &mut self,
        value: Operand,
        (from, read): (&Type, Type),
        span: Span,
    ) -> Lowered<Operand> {
        match (from, read) {
            // A `() -> T` a generic type holds, where the `T` is what gives nothing: it's held as
            // giving `None`.
            (from, read) if super::calls::none_for_nothing(&read) == *from => self.coerce(value, &read, span),
            // A local given a function by name holds it as a closure. An optional a check has
            // shown holds nothing is read as itself, not as the word `None`: given where a `T??`
            // goes it's the `T?` inside, so its `None` is kept apart from the `T??`'s own
            // (#2830). Where only `None` goes, `coerce` makes it that.
            (Type::Arrow(..), Type::Function(_)) | (Type::Optional(_), Type::None) => Ok(value),
            (Type::Optional(inner), read) if **inner == read => {
                let dest = self.temporary(read);
                self.emit(InstKind::GetSome { dest, value }, span);
                Ok(Operand::Local(dest))
            }
            // A union the checker narrowed to one member, by `is` or a `match`.
            (Type::Union(members), read)
                if let Some(member) = members.iter().position(|member| *member == read) =>
            {
                let dest = self.temporary(read);
                self.emit(InstKind::GetMember { dest, value, member }, span);
                Ok(Operand::Local(dest))
            }
            // A union the checker narrowed to some of its members, as what's left after
            // `if s is Circle: return`, is held as it was: which member it holds, and each
            // member, are read by the union it is.
            (Type::Union(members), Type::Union(left))
                if left.iter().all(|member| members.contains(member)) =>
            {
                Ok(value)
            }
            // An error from a set the checker narrowed to some of it, as what `except why:`'s
            // `case _:` holds after earlier cases took the rest.
            (Type::Errors(members), Type::Errors(left))
                if left.iter().all(|member| members.contains(member)) =>
            {
                Ok(self.errors_narrowed(&value, &left, span))
            }
            // An error from a set the checker narrowed to one, as a `match` whose earlier cases
            // took the others.
            (Type::Errors(members), Type::Named(read)) if members.contains(&read) => {
                let dest = self.temporary(Type::Named(read));
                self.emit(InstKind::AsError { dest, value }, span);
                Ok(Operand::Local(dest))
            }
            // A tuple held with optional items the checker knows are there, as a name given
            // `(5, Parcel(...))` and kept where `(int, Parcel?)` goes too: each item read as it is.
            (Type::Tuple(held), Type::Tuple(wanted)) if held.len() == wanted.len() => {
                self.tuple_narrowed(&value, (held, &wanted), span)
            }
            // An iterator the checker has shown gives narrower items, as a name declared
            // `Iterator[int?]` and given an `Iterator[int]`: each item read as it is.
            (Type::Iterator(..), read @ Type::Iterator(..)) => {
                self.fitted_generator(value, (from, &read), false, span)
            }
            // An optional a check has shown holds something, read as something narrower than what it
            // holds, as a `(Circle | Square)?` after `is not None` and then `is Square`: read out of the
            // optional first, then narrowed as what it holds (#2833).
            (Type::Optional(inner), read) if read != Type::None && **inner != read => {
                let held = self.temporary((**inner).clone());
                self.emit(InstKind::GetSome { dest: held, value }, span);
                self.narrowed_as(Operand::Local(held), (inner, read), span)
            }
            (from, read) => Err(format!("it reads {from} as {read}")),
        }
    }

    /// An error from a set read as one of fewer errors, which the checker showed it is. A set is
    /// laid out with a case for each of its errors, so each it may be is tested for, read as
    /// itself, and put in the smaller set.
    fn errors_narrowed(&mut self, value: &Operand, left: &[String], span: Span) -> Operand {
        let dest = self.temporary(Type::Errors(left.to_vec()));
        let join = self.new_block();
        for member in left {
            let is = self.temporary(Type::Bool);
            let type_name = member.clone();
            self.emit(InstKind::IsError { dest: is, value: value.clone(), type_name }, span);
            let (this, next) = (self.new_block(), self.new_block());
            self.finish(Terminator::Branch { cond: Operand::Local(is), then: this, otherwise: next });
            self.current = this;
            let one = self.temporary(Type::Named(member.clone()));
            self.emit(InstKind::AsError { dest: one, value: value.clone() }, span);
            self.emit(InstKind::Copy { dest, value: Operand::Local(one) }, span);
            self.finish(Terminator::Jump(join));
            self.current = next;
        }
        // The checker showed it's one of those.
        self.finish(Terminator::Unreachable);
        self.current = join;
        Operand::Local(dest)
    }

    /// A tuple read item by item as the tuple the checker narrowed it to, each item narrowed as a
    /// value is: an optional item it knows holds something read out of it, a union item it knows
    /// is one member read as that member, as `(int, Circle)` from `(int, Shape)`, a union item it
    /// knows is one of some of them remade as that union, since the tuple's type says what each
    /// item is held as, and a tuple item the same way. The rest are as they are.
    fn tuple_narrowed(
        &mut self,
        value: &Operand,
        (held, wanted): (&[Type], &[Type]),
        span: Span,
    ) -> Lowered<Operand> {
        let mut items = Vec::with_capacity(wanted.len());
        for (at, (held, wanted)) in held.iter().zip(wanted).enumerate() {
            let item = self.temporary(held.clone());
            self.emit(InstKind::GetTupleItem { dest: item, value: value.clone(), at }, span);
            let item = Operand::Local(item);
            items.push(match wanted {
                wanted if held == wanted => item,
                // One known to hold nothing is the `None` a `(None, int)` is made of.
                Type::None => self.coerce(item, wanted, span)?,
                wanted => {
                    let item = self.narrowed_as(item, (held, wanted.clone()), span)?;
                    if matches!(wanted, Type::Union(_)) { self.coerce(item, wanted, span)? } else { item }
                }
            });
        }
        let dest = self.temporary(Type::Tuple(wanted.to_vec()));
        self.emit(InstKind::MakeTuple { dest, items }, span);
        Ok(Operand::Local(dest))
    }

    /// `s is Circle`: whether a union holds that member. A value the checker already narrowed to
    /// one member is known to, or known not to.
    fn is_member(&mut self, op: BinOp, lhs: &Expr, member: &str, span: Span) -> Lowered<(Operand, Operand)> {
        let value = self.expr(lhs)?;
        let held = type_in(&self.locals, &value).ok_or("a value has no type")?;
        let test = match &held {
            Type::Union(members) => {
                let at = members.iter().position(|each| each.to_string() == member);
                let at = at.ok_or_else(|| format!("`{member}` isn't one of the types in {held}"))?;
                let dest = self.temporary(Type::Bool);
                self.emit(InstKind::IsMember { dest, value: value.clone(), member: at }, span);
                Operand::Local(dest)
            }
            other => Operand::Bool(other.to_string() == member),
        };
        if op == BinOp::Is {
            return Ok((test, value));
        }
        let dest = self.temporary(Type::Bool);
        self.emit(InstKind::Unary { dest, op: UnaryOp::Not, value: test }, span);
        Ok((Operand::Local(dest), value))
    }

    /// `value is None` and `value is not None`.
    pub(super) fn is_none(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, span: Span) -> Lowered<Operand> {
        self.is_none_of(op, lhs, rhs, span).map(|(test, _)| test)
    }

    /// The same, with the value it looked at.
    pub(super) fn is_none_of(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        span: Span,
    ) -> Lowered<(Operand, Operand)> {
        // `None is value` asks what `value is None` does.
        let (lhs, rhs) = if matches!(lhs.kind, ExprKind::None) { (rhs, lhs) } else { (lhs, rhs) };
        if let ExprKind::Name(member) = &rhs.kind {
            return self.is_member(op, lhs, member, span);
        }
        if !matches!(rhs.kind, ExprKind::None) {
            return Err("it uses `is` with something other than `None`".to_owned());
        }
        let value = self.expr(lhs)?;
        let test = match type_in(&self.locals, &value) {
            Some(Type::None) => Operand::Bool(true),
            Some(Type::Optional(_)) => {
                let dest = self.temporary(Type::Bool);
                self.emit(InstKind::IsNone { dest, value: value.clone() }, span);
                Operand::Local(dest)
            }
            _ => Operand::Bool(false),
        };
        if op == BinOp::Is {
            return Ok((test, value));
        }
        let dest = self.temporary(Type::Bool);
        self.emit(InstKind::Unary { dest, op: UnaryOp::Not, value: test }, span);
        Ok((Operand::Local(dest), value))
    }

    /// `value else default` for what it does, where `value` gives nothing back when it doesn't
    /// fail: the default runs only when it fails.
    pub(super) fn else_effect(&mut self, value: &Expr, default: &Expr, span: Span) -> Lowered<()> {
        let value = self.expr(value)?;
        let failed = self.temporary(Type::Bool);
        self.emit(InstKind::IsErr { dest: failed, value: value.clone() }, span);
        let (fallback, join) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(failed), then: fallback, otherwise: join });
        self.current = fallback;
        if default.else_block().is_some() {
            self.else_block(default, &value, Tail::Drop, span)?;
        } else {
            self.effect(default)?;
        }
        if self.is_open() {
            self.finish(Terminator::Jump(join));
        }
        self.current = join;
        Ok(())
    }

    /// The block of an `except`, which `except failure:` runs with what failed. It leaves, or its
    /// last line goes where `tail` says.
    fn else_block(&mut self, default: &Expr, value: &Operand, tail: Tail, span: Span) -> Lowered<()> {
        let Some((failure, block)) = default.else_block() else {
            return self.tail_expr(default, tail);
        };
        self.scopes.push(std::collections::HashMap::new());
        // One case on the line, `except InvalidValue(): 8080`, that binds nothing: the checker has
        // it cover every failure, so its body runs as an `else` does, without taking the failure
        // out to match it.
        if let Some(body) = failure.and_then(|failure| one_case_binding_nothing(failure, block)) {
            // A new failure raised there carries this one's words, though nothing names it.
            let Some(Type::Result(_, error)) = type_in(&self.locals, value) else {
                return Err("it handles the failure of something that can't fail".to_owned());
            };
            let held = self.temporary(*error);
            self.emit(InstKind::GetErr { dest: held, value: value.clone() }, span);
            self.excepts.push((String::new(), held));
            let lowered = self.stmts(body, tail);
            self.excepts.pop();
            self.scopes.pop();
            return lowered;
        }
        if let Some(failure) = failure {
            let Some(Type::Result(_, error)) = type_in(&self.locals, value) else {
                return Err("it names the failure of something that can't fail".to_owned());
            };
            let held = self.declare(failure, *error);
            self.emit(InstKind::GetErr { dest: held, value: value.clone() }, span);
            self.excepts.push((failure.to_owned(), held));
        }
        let lowered = self.stmts(block, tail);
        if failure.is_some() {
            self.excepts.pop();
        }
        self.scopes.pop();
        lowered
    }

    /// `value else default`: the default only runs when the value is `None` or an error.
    pub(super) fn else_value(&mut self, expr: &Expr, value: &Expr, default: &Expr) -> Lowered<Operand> {
        let span = expr.span;
        let ty = self.ty(expr)?;
        let value = self.expr(value)?;
        let held = type_in(&self.locals, &value).ok_or("a value has no type")?;
        // `except` handles only a failure, and in a generic's copy given a function that can't fail
        // there's none: a `None` it gives is its value.
        if matches!(expr.kind, ExprKind::Else { except: true, .. }) && !matches!(held, Type::Result(..)) {
            return self.coerce(value, &ty, span);
        }
        let missing = self.temporary(Type::Bool);
        match &held {
            Type::Optional(_) => self.emit(InstKind::IsNone { dest: missing, value: value.clone() }, span),
            Type::Result(..) => self.emit(InstKind::IsErr { dest: missing, value: value.clone() }, span),
            Type::None => self.emit(InstKind::Copy { dest: missing, value: Operand::Bool(true) }, span),
            _ => return Ok(value),
        }
        let dest = self.temporary(ty.clone());
        let (fallback, present, join) = (self.new_block(), self.new_block(), self.new_block());
        let cond = Operand::Local(missing);
        self.finish(Terminator::Branch { cond, then: fallback, otherwise: present });
        self.current = fallback;
        if default.leaves() {
            self.else_block(default, &value, Tail::Drop, span)?;
        } else if default.else_block().is_some() {
            self.else_block(default, &value, Tail::Into(dest), span)?;
        } else {
            let lowered = self.expr(default)?;
            let lowered = self.coerce(lowered, &ty, default.span)?;
            self.emit(InstKind::Copy { dest, value: lowered }, span);
        }
        if self.is_open() {
            self.finish(Terminator::Jump(join));
        }
        self.current = present;
        // `None else default`, as a `with` source's parameter is when its default is written in,
        // never gets here: it's always the default.
        if held == Type::None {
            self.finish(Terminator::Jump(join));
            self.current = join;
            return Ok(Operand::Local(dest));
        }
        let inside = match held {
            Type::Optional(inner) => {
                let inside = self.temporary(*inner);
                self.emit(InstKind::GetSome { dest: inside, value }, span);
                Operand::Local(inside)
            }
            Type::Result(ok, _) if *ok != Type::Unit => {
                let inside = self.temporary(*ok);
                self.emit(InstKind::GetOk { dest: inside, value }, span);
                Operand::Local(inside)
            }
            _ => return Err("it uses `else` on a result of nothing".to_owned()),
        };
        let inside = self.coerce(inside, &ty, span)?;
        self.emit(InstKind::Copy { dest, value: inside }, span);
        self.finish(Terminator::Jump(join));
        self.current = join;
        Ok(Operand::Local(dest))
    }

    /// Leaves the function with an error, as any way of leaving does: `for mut` loops write their
    /// items back, and `with` blocks clean up.
    pub(super) fn return_error(&mut self, error: Operand, span: Span) -> Lowered<()> {
        // A generator a loop lets go of on the way out may fail closing: that goes on this
        // failure as a note, so it's kept where a note can be added before it leaves.
        let ty = type_in(&self.locals, &error).ok_or("a value has no type")?;
        if self.leaving.iter().any(|entered| matches!(entered, Leaving::Generator { .. }))
            && self.takes_notes(&ty)
        {
            let held = self.temporary(ty);
            self.emit(InstKind::Copy { dest: held, value: error }, span);
            let (out, with) = (self.failing_out, self.failing_with);
            self.failing_out = true;
            self.failing_with = Some(held);
            let undone = self.undo_since(0, span);
            self.failing_out = out;
            self.failing_with = with;
            undone?;
            let dest = self.temporary(self.returns.clone());
            self.emit(InstKind::MakeErr { dest, error: Operand::Local(held) }, span);
            self.finish(Terminator::Return(Some(Operand::Local(dest))));
            return Ok(());
        }
        let dest = self.temporary(self.returns.clone());
        self.emit(InstKind::MakeErr { dest, error }, span);
        self.failing_out = true;
        let left = self.leave(Some(Operand::Local(dest)), span);
        self.failing_out = false;
        left
    }

    /// Whether a failure of this type carries notes: an error, with cases or without, or a union
    /// of those.
    fn takes_notes(&self, ty: &Type) -> bool {
        let signatures = &self.context.signatures;
        let error = |name: &str| signatures.error_type(name).is_some();
        match ty {
            Type::Named(name) => error(name),
            Type::Errors(members) => members.iter().all(|member| error(member)),
            _ => false,
        }
    }

    /// Leaves with a failure that came from inside what's being called: what was entered inside
    /// the `with` block around it is left, and then the block runs its cleanup, which ends by
    /// failing.
    pub(super) fn pass_up_error(&mut self, error: Operand, span: Span) -> Lowered<()> {
        let Some(depth) = self.on_failure.last().map(|around| around.leaving) else {
            return self.return_error(error, span);
        };
        // What was entered inside the block is left first, the last first, and once: the cleanup
        // is lowered with only what's outside the block to leave, and what's inside is put back
        // after, for the code that goes on where nothing failed.
        let entered = self.leaving.clone();
        let lowered = self.leave_inside(depth, error, span).and_then(|error| self.clean_up(error, span));
        self.leaving = entered;
        lowered
    }

    /// Leaves what was entered since there were `depth` things to leave, the last first, as a
    /// failure leaves them: a `for ref` loop's item is written back, a lock's changes are rolled
    /// back before it's given back, and a generator is let go of with a failure of its own cleanup
    /// noted on this one. Each is taken off as it's left, so a failure while letting go of a
    /// generator leaves only what was entered before it.
    fn leave_inside(&mut self, depth: usize, error: Operand, span: Span) -> Lowered<Operand> {
        if self.leaving.len() <= depth {
            return Ok(error);
        }
        let ty = type_in(&self.locals, &error).ok_or("a value has no type")?;
        let generators =
            self.leaving.iter().skip(depth).any(|entered| matches!(entered, Leaving::Generator { .. }));
        let held = if generators && self.takes_notes(&ty) {
            let held = self.temporary(ty);
            self.emit(InstKind::Copy { dest: held, value: error.clone() }, span);
            Some(held)
        } else {
            None
        };
        let (out, with) = (self.failing_out, self.failing_with);
        self.failing_out = true;
        if held.is_some() {
            self.failing_with = held;
        }
        let mut undone = Ok(());
        while undone.is_ok()
            && self.leaving.len() > depth
            && let Some(last) = self.leaving.last().cloned()
        {
            undone = self.undo(&last, span);
            self.leaving.pop();
        }
        self.failing_out = out;
        self.failing_with = with;
        undone.map(|()| held.map_or(error, Operand::Local))
    }

    /// Runs the cleanup of the `with` block a failure leaves, with the failure in its name. It's
    /// lowered with what's in sight where it's written, and ends by failing. It's ordinary code
    /// while it runs, though it's lowered from inside a failure leaving, as when a generator let go
    /// of fails as it closes: a lock it takes is given back with its changes kept.
    fn clean_up(&mut self, error: Operand, span: Span) -> Lowered<()> {
        let Some(around) = self.on_failure.pop() else { return self.return_error(error, span) };
        let failing = (std::mem::take(&mut self.failing_out), self.failing_with.take());
        let rounds = std::mem::take(&mut self.plain_rounds);
        let mut scopes = around.scopes.clone();
        scopes.push(std::collections::HashMap::new());
        let outer_scopes = std::mem::replace(&mut self.scopes, scopes);
        let outer_body = std::mem::replace(&mut self.body, around.body);
        let outer_subst = std::mem::replace(&mut self.subst, around.subst.clone());
        let ty = match &self.returns {
            Type::Result(_, failure) => (**failure).clone(),
            other => other.clone(),
        };
        let held = self.declare(&around.name, ty);
        self.emit(InstKind::Copy { dest: held, value: error }, span);
        let lowered = self.stmts(&around.cleanup, Tail::Drop);
        self.scopes = outer_scopes;
        self.body = outer_body;
        self.subst = outer_subst;
        self.plain_rounds = rounds;
        (self.failing_out, self.failing_with) = failing;
        self.on_failure.push(around);
        lowered
    }

    /// Leaves with a failure written in this function: from a `parallel` loop's round that's
    /// lowered as an ordinary loop it's one whose block hasn't run its cleanup yet, and from a
    /// `with` block's cleanup, it's one the block around that one cleans up after. A `with`
    /// block's own failures leave it to its cleanup in what's written, so none reaches here.
    fn leave_with_error(&mut self, error: Operand, span: Span) -> Lowered<()> {
        if self.plain_rounds > 0 || !self.on_failure.is_empty() {
            return self.pass_up_error(error, span);
        }
        self.return_error(error, span)
    }

    /// `fail error`.
    pub(super) fn fail(&mut self, raised: &Expr, span: Span) -> Lowered<()> {
        // Each side of a condition is raised on its own, so whether it carries the cause is that
        // side's (`Expr::made_already`).
        if let ExprKind::Cond { then, cond, otherwise } = &raised.kind {
            let cond = self.expr(cond)?;
            let (first, second) = (self.new_block(), self.new_block());
            self.finish(Terminator::Branch { cond, then: first, otherwise: second });
            self.current = first;
            self.fail(then, span)?;
            self.current = second;
            return self.fail(otherwise, span);
        }
        let error = self.expr(raised)?;
        // A failure held for a `with` source's cleanup, failed again after it, was raised where
        // it was first failed, or passed up into the block by a `?`: it leaves keeping that
        // place (#2720).
        if matches!(&raised.kind, ExprKind::Name(held) if held.starts_with("failed__")) {
            return self.leave_with_error(error, span);
        }
        let error = self.with_cause_noted(raised, error, span)?;
        let error = self.traced(error, "error.raised", span)?;
        self.leave_with_error(error, span)
    }

    /// An error leaving here, by `fail` (`error.raised`) or `?` (`error.passed`), with this place
    /// put in its call chain, which goes under it if it ends the program. Only an error, which
    /// has notes to keep it in, carries one.
    pub(super) fn traced(&mut self, error: Operand, how: &str, span: Span) -> Lowered<Operand> {
        let ty = type_in(&self.locals, &error).ok_or("a value has no type")?;
        if !self.takes_notes(&ty) {
            return Ok(error);
        }
        let held = match error {
            Operand::Local(local) => local,
            other => {
                let held = self.temporary(ty);
                self.emit(InstKind::Copy { dest: held, value: other }, span);
                held
            }
        };
        let args = vec![Operand::Local(held)];
        self.emit(InstKind::Builtin { dest: None, name: how.to_owned(), args, changes: true }, span);
        Ok(Operand::Local(held))
    }

    /// `value?`, and `value? from wrapper`: leaves the function if it's an error, and gives
    /// the value inside if there's anything there.
    pub(super) fn try_value(
        &mut self,
        value: &Expr,
        context: Option<&Expr>,
        span: Span,
    ) -> Lowered<Option<Operand>> {
        let value = self.expr(value)?;
        let Some(Type::Result(ok, error)) = type_in(&self.locals, &value) else {
            // The checker takes `?` only on what can fail, so a plain value here is a copy of a
            // generic function whose `E` is nothing, given a function that can't fail where one
            // that `fails E` goes: there's nothing to leave with.
            return Ok(Some(value));
        };
        let failed = self.temporary(Type::Bool);
        self.emit(InstKind::IsErr { dest: failed, value: value.clone() }, span);
        let (up, present) = (self.new_block(), self.new_block());
        let cond = Operand::Local(failed);
        self.finish(Terminator::Branch { cond, then: up, otherwise: present });
        // The way out never comes back to the code that goes on, so nothing it changes, as an item
        // a loop writes back or what a lock rolls back, has changed there.
        let changes = self.changed.len();
        self.current = up;
        let cause = self.temporary(*error);
        self.emit(InstKind::GetErr { dest: cause, value: value.clone() }, span);
        let mut passed = Operand::Local(cause);
        if let Some(context) = context {
            let wrapper = self.expr(context)?;
            let ty = type_in(&self.locals, &wrapper).ok_or("a value has no type")?;
            let dest = self.temporary(ty);
            let name = "error.with_cause".to_owned();
            let args = vec![wrapper, passed];
            self.emit(InstKind::Builtin { dest: Some(dest), name, args, changes: false }, span);
            passed = Operand::Local(dest);
        }
        let passed = self.traced(passed, "error.passed", span)?;
        self.leave_with_error(passed, span)?;
        self.changed.truncate(changes);
        self.current = present;
        if *ok == Type::Unit {
            return Ok(None);
        }
        let dest = self.temporary(*ok);
        self.emit(InstKind::GetOk { dest, value }, span);
        Ok(Some(Operand::Local(dest)))
    }

    /// `return value`, or a function's last value. A last line that gives nothing runs, and
    /// the function gives back nothing.
    pub(super) fn return_value(&mut self, expr: &Expr) -> Lowered<()> {
        if self.generating.is_some() || matches!(self.type_at(expr.span), Some(Type::Unit)) {
            self.effect(expr)?;
            return self.return_nothing(expr.span);
        }
        let value = self.expr(expr)?;
        let returns = self.returns.clone();
        let value = self.coerce(value, &returns, expr.span)?;
        self.leave(Some(value), expr.span)
    }

    /// Leaves a function that gives back nothing, which is success if it can fail.
    pub(super) fn return_nothing(&mut self, span: Span) -> Lowered<()> {
        if matches!(self.returns, Type::Result(..)) {
            let dest = self.temporary(self.returns.clone());
            self.emit(InstKind::MakeOk { dest, value: None }, span);
            self.leave(Some(Operand::Local(dest)), span)
        } else {
            self.leave(None, span)
        }
    }

    /// Ends a function's last block. A function with a value to give back has already
    /// returned, or the checker would object.
    pub(super) fn end_function(&mut self, span: Span) -> Lowered<()> {
        if !self.is_open() {
            return Ok(());
        }
        match &self.returns {
            Type::Unit => self.finish(Terminator::Return(None)),
            Type::Result(..) => self.return_nothing(span)?,
            _ => self.finish(Terminator::Unreachable),
        }
        Ok(())
    }

    /// Carries on in a new block when `cond` is false, and goes to `fail` when it's true.
    fn branch_unless(&mut self, cond: Operand, fail: BlockId) {
        let then = self.new_block();
        self.finish(Terminator::Branch { cond, then: fail, otherwise: then });
        self.current = then;
    }

    /// A pattern on a result. `Err` and an error type's name look at the error, and
    /// everything else looks through `Ok`, so a forgotten error can't match a plain name.
    pub(super) fn result_pattern(
        &mut self,
        pattern: &Pattern,
        value: &Operand,
        (ok, error): (&Type, &Type),
        fail: BlockId,
        span: Span,
    ) -> Lowered<()> {
        let failed = self.temporary(Type::Bool);
        self.emit(InstKind::IsErr { dest: failed, value: value.clone() }, span);
        let failed = Operand::Local(failed);
        let (sees_error, inner) = match pattern {
            Pattern::Variant { name, dotted: false, args, .. } if name == "Err" => (true, args.first()),
            Pattern::Variant { name, dotted: false, args, .. } if name == "Ok" => (false, args.first()),
            Pattern::Variant { name, dotted: false, .. } if self.failure_side(name, error) => {
                (true, Some(pattern))
            }
            other => (false, Some(other)),
        };
        if sees_error {
            self.branch_or(failed, fail);
            let dest = self.temporary(error.clone());
            self.emit(InstKind::GetErr { dest, value: value.clone() }, span);
            return match inner {
                Some(inner) => self.pattern(inner, &Operand::Local(dest), error, fail, span),
                None => Ok(()),
            };
        }
        self.branch_unless(failed, fail);
        let Some(inner) = inner else { return Ok(()) };
        if *ok == Type::Unit {
            if matches!(inner, Pattern::Wildcard) {
                return Ok(());
            }
            return Err("it matches what a result of nothing holds".to_owned());
        }
        let dest = self.temporary(ok.clone());
        self.emit(InstKind::GetOk { dest, value: value.clone() }, span);
        self.pattern(inner, &Operand::Local(dest), ok, fail, span)
    }

    /// Whether an undotted name in a `case` over a result is the failure's, as the checker reads it:
    /// an error type, or a case of one it fails with.
    fn failure_side(&self, name: &str, error: &Type) -> bool {
        let failing = match error {
            Type::Named(one) => vec![one.as_str()],
            Type::Errors(names) => names.iter().map(String::as_str).collect(),
            _ => Vec::new(),
        };
        self.context.signatures.error_type(name).is_some()
            || failing.into_iter().any(|owner| {
                self.context
                    .enums
                    .get(owner)
                    .is_some_and(|found| found.cases.iter().any(|case| case.name == name))
            })
    }

    /// A pattern on an optional: `None`, or a pattern for the value inside.
    pub(super) fn optional_pattern(
        &mut self,
        pattern: &Pattern,
        value: &Operand,
        (_, inner): (&Type, &Type),
        fail: BlockId,
        span: Span,
    ) -> Lowered<()> {
        let missing = self.temporary(Type::Bool);
        self.emit(InstKind::IsNone { dest: missing, value: value.clone() }, span);
        let missing = Operand::Local(missing);
        if matches!(pattern, Pattern::Literal(Expr { kind: ExprKind::None, .. })) {
            self.branch_or(missing, fail);
            return Ok(());
        }
        self.branch_unless(missing, fail);
        let dest = self.temporary(inner.clone());
        self.emit(InstKind::GetSome { dest, value: value.clone() }, span);
        self.pattern(pattern, &Operand::Local(dest), inner, fail, span)
    }
}

/// The copy of a `main` that can fail that's for what calls it in the program.
const CALLED_MAIN: &str = "main.called";

/// If a backend asks, makes `main` end the program when it fails, rather than give a result back,
/// so that it gives back nothing. Only a backend knows how to say what failed, as its text is
/// worked out then. The functions `fennec test` makes of tests, named `test:` and their number,
/// end the same way, so a test's failure says what failed as `main`'s does. A property test's
/// body, `test:` and its number and `_body`, is called with `?` for each input, so it doesn't.
pub(super) fn stop_on_failed_main(program: &mut Program, defs: &[(String, &FnDef)], options: Options) {
    if !options.stop_on_failed_main {
        return;
    }
    let stops = |name: &str| {
        name == "main"
            || name.strip_prefix("test:").is_some_and(|number| number.chars().all(|c| c.is_ascii_digit()))
    };
    keep_main_for_callers(program);
    // `main`'s failure is shown with its words, when it has them.
    let shown = program.functions.iter().any(|function| function.name == super::words::MAIN_SHOWN);
    for (key, def) in defs.iter().filter(|(key, _)| stops(key)) {
        let shown = (shown && key == "main").then_some(super::words::MAIN_SHOWN);
        if let Some(function) = program.functions.iter_mut().find(|function| function.name == *key) {
            stop_on_failure(function, def.span, shown);
        }
    }
}

/// Gives what calls a `main` that can fail, as a test does, a copy of it that gives its failure back.
fn keep_main_for_callers(program: &mut Program) {
    let fails = |function: &Function| matches!(&function.returns, Type::Result(ok, _) if **ok == Type::Unit);
    let Some(at) = program.functions.iter().position(|function| function.name == "main" && fails(function))
    else {
        return;
    };
    if program.call_instead("main", CALLED_MAIN)
        && let Some(main) = program.functions.get(at)
    {
        let copy = Function { name: CALLED_MAIN.to_owned(), ..main.clone() };
        program.functions.push(copy);
    }
}

/// Makes `function`, which gives back a result with nothing in its `Ok`, stop when it fails: shown
/// by the function `shown` names, when there's one.
fn stop_on_failure(function: &mut Function, span: Span, shown: Option<&str>) {
    let Type::Result(ok, error) = function.returns.clone() else { return };
    if *ok != Type::Unit {
        return;
    }
    function.returns = Type::Unit;
    let inst = |kind| Inst::at(kind, span);
    let mut added = Vec::new();
    let first = function.blocks.len();
    for block in &mut function.blocks {
        let Terminator::Return(Some(value)) = block.end.clone() else { continue };
        let (failed, cause) = (LocalId(function.locals.len()), LocalId(function.locals.len() + 1));
        function.locals.push(Local { name: None, ty: Type::Bool, copied: false });
        function.locals.push(Local { name: None, ty: (*error).clone(), copied: false });
        let (then, otherwise) = (BlockId(first + added.len()), BlockId(first + added.len() + 1));
        block.insts.push(inst(InstKind::IsErr { dest: failed, value: value.clone() }));
        block.end = Terminator::Branch { cond: Operand::Local(failed), then, otherwise };
        let mut insts = vec![inst(InstKind::GetErr { dest: cause, value })];
        let mut args = vec![Operand::Local(cause)];
        if let Some(shown) = shown {
            let text = LocalId(function.locals.len());
            function.locals.push(Local { name: None, ty: Type::Str, copied: false });
            let args_of_shown = vec![Operand::Local(cause)];
            let function = shown.to_owned();
            insts.push(inst(InstKind::Call { dest: Some(text), function, args: args_of_shown }));
            args.push(Operand::Local(text));
        }
        let says = InstKind::Builtin { dest: None, name: "main.failed".to_owned(), args, changes: false };
        insts.push(inst(says));
        added.push(Block {
            insts,
            // The text above is what stops it, and what a backend's checks see as stopping.
            end: Terminator::Stop { message: "`main` failed".to_owned(), span, through: Box::default() },
        });
        added.push(Block { insts: Vec::new(), end: Terminator::Return(None) });
    }
    function.blocks.extend(added);
}

/// The `f32` nearest a float, as the float it is exactly.
#[expect(clippy::cast_possible_truncation, reason = "rounding to the nearest f32 is what's meant")]
pub(crate) fn nearest_f32(value: f64) -> f64 {
    f64::from(value as f32)
}

/// The body of the one case an `except` on the line wrote, when that case binds nothing: the
/// block is the `match` over the failure's hidden name, with just that arm.
fn one_case_binding_nothing<'b>(failure: &str, block: &'b [Stmt]) -> Option<&'b [Stmt]> {
    if failure != format!("except{}failure", fennec_syntax::visit::HIDDEN) {
        return None;
    }
    let [Stmt { kind: StmtKind::Expr(Expr { kind: ExprKind::Match { subject, arms }, .. }), .. }] = block
    else {
        return None;
    };
    let [MatchArm { pattern, guard: None, body, .. }] = arms.as_slice() else { return None };
    let over_it = matches!(&subject.kind, ExprKind::Name(name) if name == failure);
    (over_it && binds_nothing(pattern)).then_some(body.as_slice())
}

/// Whether a pattern names nothing it matches.
fn binds_nothing(pattern: &Pattern) -> bool {
    match pattern {
        Pattern::Wildcard | Pattern::Literal(_) => true,
        Pattern::Bind(_) | Pattern::RefBind(_) | Pattern::MutBind(_) => false,
        Pattern::Variant { args, fields, .. } => fields.is_empty() && args.iter().all(binds_nothing),
        Pattern::Tuple(patterns) | Pattern::List { items: patterns, .. } | Pattern::Or(patterns) => {
            patterns.iter().all(binds_nothing)
        }
    }
}
