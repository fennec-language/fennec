//! Fixed-size arrays, `array[T, N]`: what lowering does for them beyond what it does for lists.
//! An array's length is known here, so `len` is a number and a loop over one counts to it. What
//! a builtin takes a list for is given an array's items as one.

use fennec_check::Type;
use fennec_syntax::{Arg, BinOp, Expr, ExprKind, Span, UnaryOp};

use super::lists::Counting;
use super::{Lowered, Lowering};
use crate::{InstKind, LocalId, Operand, Terminator, type_in};

/// The name a loop through an array's items gives each, which no name in a program can be.
const ITEM: &str = "\0array item";

/// The builtins that go through what they're given, which take an array as a list of
/// its items.
const TAKE_ITEMS: &[&str] = &[
    "list",
    "set",
    "dict",
    "tuple",
    "sum",
    "min",
    "max",
    "sorted",
    "reversed",
    "any",
    "all",
    "enumerate",
    "zip",
    "parallel",
];

impl Lowering<'_> {
    /// `array[T, N]()` as `array.new[T, N](zero)`, with the zero the checker writes into a
    /// program's own code: 0, 0.0, False, "", None, an array of zeros, or a struct made with all
    /// its defaults. A call still as written is the standard library's, which is lowered as it
    /// was checked, as its `list[T]()` and `len(x)` are.
    pub(super) fn filled_array(&self, expr: &Expr, callee: &Expr, args: &[Arg]) -> Option<Expr> {
        let ExprKind::Index { object, index } = &callee.kind else { return None };
        if !args.is_empty() || !matches!(&object.kind, ExprKind::Name(name) if name == "array") {
            return None;
        }
        let Some(Type::Array(item, _)) = self.type_at(expr.span) else { return None };
        // The item's type as written, which a zero that's an array or a struct is a call of.
        let written = match &index.kind {
            ExprKind::Tuple(parts) => parts.first()?,
            _ => index.as_ref(),
        };
        let kind = match *item {
            Type::Int => ExprKind::Int(0),
            Type::Float => ExprKind::Float(0.0),
            Type::Bool => ExprKind::Bool(false),
            Type::Str => ExprKind::Str(String::new()),
            Type::Optional(_) => ExprKind::None,
            Type::Array(..) | Type::Named(_) => {
                ExprKind::Call { callee: Box::new(written.clone()), args: Vec::new() }
            }
            _ => return None,
        };
        // The zero sits at the span of the array's type, where the checker put its type.
        let mut filled = expr.clone();
        fennec_syntax::visit::filled_array(&mut filled, &Expr { kind, span: callee.span });
        Some(filled)
    }

    /// `len(items)` or `items.len()` on an array, or `len` of a tuple: its size, known here.
    pub(super) fn array_len(&self, name: &str, values: &[Operand]) -> Option<i64> {
        let [items] = values else { return None };
        if !matches!(name, "len" | "array.len" | "tuple.len") {
            return None;
        }
        match type_in(&self.locals, items)? {
            Type::Array(_, size) => i64::try_from(size).ok(),
            Type::Tuple(items) => i64::try_from(items.len()).ok(),
            _ => None,
        }
    }

    /// Gives a builtin that goes through what it's given each array's, tuple's or `bytes`' items as
    /// a new list. A method, as `cells.append(array)` on a list of arrays, takes the array itself:
    /// `list` is only `list(array)`. `max` and `min` compare the tuples or `bytes` they're given
    /// several of, and go through one.
    pub(super) fn arrays_as_lists(&mut self, name: &str, values: &mut [Operand], span: Span) -> Lowered<()> {
        let called = name.split('.').next().unwrap_or(name);
        let method = called != name && matches!(called, "list" | "set" | "dict" | "tuple");
        if method || !TAKE_ITEMS.contains(&called) {
            return Ok(());
        }
        let compared = matches!(called, "max" | "min") && called == name && values.len() > 1;
        let through = if called == "zip" { 2 } else { 1 };
        for (at, value) in values.iter_mut().enumerate() {
            match type_in(&self.locals, value) {
                Some(Type::Array(..)) => *value = self.array_as_list(value.clone(), span)?,
                Some(Type::Tuple(items)) if at < through && !compared => {
                    let item = self.item_gone_through(called, at, span).or_else(|| items.first().cloned());
                    let item = item.ok_or("it goes through a tuple of nothing")?;
                    *value = Operand::Local(self.tuple_as_list_of(value, &items, &item, span)?);
                }
                Some(Type::Bytes) if at < through && !compared && called != "list" => {
                    let ty = Type::List(Box::new(Type::Int));
                    *value = Operand::Local(self.made_by("list", vec![value.clone()], &ty, span));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The items of something a loop goes through that isn't a generator, each an `item`, as a list,
    /// and that list's type.
    pub(super) fn as_list_of(&mut self, value: Operand, item: &Type, span: Span) -> Lowered<(Operand, Type)> {
        let ty = Type::List(Box::new(item.clone()));
        let list = match type_in(&self.locals, &value) {
            Some(Type::Array(..)) => self.array_as_list(value, span)?,
            Some(Type::Tuple(items)) => Operand::Local(self.tuple_as_list_of(&value, &items, item, span)?),
            _ => Operand::Local(self.made_by("list", vec![value], &ty, span)),
        };
        Ok((list, ty))
    }

    /// The type the checker gives each item that the builtin `called` at `span` goes through, of its
    /// argument `at`: what a tuple's items join to, as `int?` for `(1, None)`. It's read from what
    /// the call gives, so `None` where that says nothing of the items, as `len` or `any` of them.
    fn item_gone_through(&self, called: &str, at: usize, span: Span) -> Option<Type> {
        let gives = self.type_at(span)?;
        match (called, gives) {
            ("list" | "sorted" | "reversed" | "parallel", Type::List(item)) | ("set", Type::Set(item)) => {
                Some(*item)
            }
            ("max" | "min", item) => Some(item),
            ("enumerate" | "zip", Type::List(pair)) => match *pair {
                Type::Tuple(parts) => parts.into_iter().nth(if called == "zip" { at } else { 1 }),
                _ => None,
            },
            _ => None,
        }
    }

    /// An array's items, in order, in a new list.
    pub(super) fn array_as_list(&mut self, array: Operand, span: Span) -> Lowered<Operand> {
        let Some(Type::Array(item, _)) = type_in(&self.locals, &array) else {
            return Err("an array that isn't one".to_owned());
        };
        let list = self.temporary(Type::List(item));
        self.emit(InstKind::MakeList { dest: list, items: Vec::new() }, span);
        self.each_item(array, span, |lowering, item| {
            let args = vec![Operand::Local(list), Operand::Local(item)];
            let kind = InstKind::Builtin { dest: None, name: "list.append".to_owned(), args, changes: true };
            lowering.emit(kind, span);
            Ok(())
        })?;
        Ok(Operand::Local(list))
    }

    /// `item in items`, and `not in`, on an array: each item compared in turn, as `==` compares
    /// them.
    pub(super) fn array_contains(
        &mut self,
        op: BinOp,
        item: &Expr,
        items: &Expr,
        span: Span,
    ) -> Lowered<(Operand, Operand, Operand)> {
        let Some(Type::Array(held, _)) = self.type_at(items.span) else {
            return Err("an array that isn't one".to_owned());
        };
        let item = self.expr(item)?;
        let (item, items) = self.both(item, |lowering| lowering.expr(items), span)?;
        let sought = self.coerce(item.clone(), &held, span)?;
        let found = self.temporary(Type::Bool);
        self.emit(InstKind::Copy { dest: found, value: Operand::Bool(false) }, span);
        self.each_item(items.clone(), span, |lowering, each| {
            let pair = (Operand::Local(each), sought);
            let same = lowering.operate(BinOp::Eq, pair, &Type::Bool, span)?;
            let (yes, next) = (lowering.new_block(), lowering.new_block());
            lowering.finish(Terminator::Branch { cond: same, then: yes, otherwise: next });
            lowering.current = yes;
            lowering.emit(InstKind::Copy { dest: found, value: Operand::Bool(true) }, span);
            lowering.finish(Terminator::Jump(next));
            lowering.current = next;
            Ok(())
        })?;
        if op == BinOp::In {
            return Ok((Operand::Local(found), item, items));
        }
        let flipped = self.temporary(Type::Bool);
        self.emit(InstKind::Unary { dest: flipped, op: UnaryOp::Not, value: Operand::Local(found) }, span);
        Ok((Operand::Local(flipped), item, items))
    }

    /// Runs `body` for each item of an array, in order, given the local holding it.
    fn each_item<F>(&mut self, array: Operand, span: Span, body: F) -> Lowered<()>
    where
        F: FnOnce(&mut Self, LocalId) -> Lowered<()>,
    {
        let ty = type_in(&self.locals, &array).ok_or("an array has no type")?;
        let Type::Array(item, size) = &ty else { return Err("an array that isn't one".to_owned()) };
        let items = match array {
            Operand::Local(local) => local,
            other => {
                let local = self.temporary(ty.clone());
                self.emit(InstKind::Copy { dest: local, value: other }, span);
                local
            }
        };
        let limit = Operand::Int(i64::try_from(*size).map_err(|_| "an array too long to count")?);
        let names = [ITEM.to_owned()];
        let counting = Counting {
            names: &names,
            first: Operand::Int(0),
            limit,
            down: false,
            items: Some((items, *item.clone())),
            back: None,
        };
        self.counting(counting, span, |lowering| {
            let each = lowering.lookup(ITEM).ok_or("an array's item has no name")?;
            body(lowering, each)
        })
    }
}
