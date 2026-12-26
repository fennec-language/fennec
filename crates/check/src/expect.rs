//! The type expected where an expression is written: a parameter's, a field's, the return
//! type, a name's declared type, or the other side of `==`. It decides which enum a
//! leading-dot case belongs to when more than one enum has a case by that name:
//!
//! ```fennec
//! def literal(tok: Tok) -> ExprKind:
//!     match tok:
//!         case .Int(value): .Int(value)   # the return type makes it ExprKind.Int
//! ```

use fennec_syntax::visit::dotted_case;
use fennec_syntax::{Arg, BinOp, CompKind, Diagnostic, Expr, ExprKind, Span, Stmt, StmtKind};

use crate::checker::Checker;
use crate::function::FnCx;
use crate::program::TypeKind;
use crate::types::{Type, a};

impl FnCx<'_> {
    /// An expression's type, where a value of type `expected` goes.
    pub(crate) fn expr_as(&mut self, expr: &Expr, expected: &Type) -> Type {
        self.expecting = Some(expected.clone());
        self.expr(expr)
    }

    /// The type of what's given to a name whose written type was refused, which is told of there.
    pub(crate) fn expr_untyped(&mut self, expr: &Expr) -> Type {
        self.types_refused += 1;
        let ty = self.expr(expr);
        self.types_refused -= 1;
        ty
    }

    /// An expression's type, where a value of type `expected` goes if that's known, as in the sides of
    /// `a if c else b`, a default after `else`, what a function yields and an arrow gives back. A
    /// case may be written with its enum's name here too.
    pub(crate) fn expr_where(&mut self, expr: &Expr, expected: Option<&Type>) -> Type {
        let Some(expected) = expected else { return self.expr(expr) };
        self.cases_may_be_named(expr);
        self.expr_as(expr, expected)
    }

    /// Lets each case this is, or is written out with, be written with its enum's name.
    pub(crate) fn cases_may_be_named(&mut self, expr: &Expr) {
        if named_case(expr).is_some() {
            self.named_cases.insert((expr.span.start, expr.span.end));
        }
        for part in parts_written_out(expr) {
            self.cases_may_be_named(part);
        }
    }

    /// An expression's type, given what's expected of it. Only leading-dot cases, `match`es and
    /// lists use what's expected. A list written where a list of optionals goes is one of those,
    /// since it can come to hold `None`.
    pub(crate) fn expected_kind(&mut self, expr: &Expr, expected: &Type) -> Type {
        self.note_named_case(expr, expected);
        if let Some(ty) = self.sized_literal(expr, expected) {
            return ty;
        }
        if let Some(ty) = self.sized_collection(expr, expected) {
            return ty;
        }
        if let Some(ty) = self.union_literal(expr, expected) {
            return ty;
        }
        if matches!(self.checker.settled(expected).without_none(), Type::LiteralStr)
            && let Some(ty) = self.literal_str(expr)
        {
            return ty;
        }
        if let Some(ty) = self.case_from_elsewhere(expr, expected) {
            return ty;
        }
        if let Some(ty) = self.named_case_where(expr, expected) {
            return ty;
        }
        match &expr.kind {
            ExprKind::Variant(case) => self.case_where((case, expr.span), &[], expected, expr.span),
            ExprKind::Call { callee, args } if let ExprKind::Variant(case) = &callee.kind => {
                self.case_where((case, callee.span), args, expected, expr.span)
            }
            ExprKind::Match { subject, arms } => {
                self.match_expr(subject, arms, expr.span, Some(expected.clone()))
            }
            // Each side of `a if c else b` goes where the whole does.
            ExprKind::Cond { then, cond, otherwise } => {
                self.cond_value((then, cond, otherwise), Some(expected), expr.span)
            }
            // `Box(value=1)` where a `Box[int | str]` goes: a generic type built where one of it
            // is expected takes its types from there, so each field is checked against them.
            ExprKind::Call { callee, args }
                if let ExprKind::Name(name) = &callee.kind
                    && let Some(types) = self.expected_generics(name, expected) =>
            {
                self.construct_with(name, (args, &types), expr.span)
            }
            // `step: (int) -> int = n => n + 1`: an arrow takes its parameters' types from the
            // function type expected of it, or a union's one function member.
            ExprKind::Lambda { params, body }
                if let Some(arrow @ Type::Arrow(..)) =
                    self.checker.settled(expected).without_none().arrow_member()
                    && let Type::Arrow(types, returns) = &arrow =>
            {
                let ty = self.lambda(params, body, (types, Some(returns)), expr.span);
                match self.widened_arrow(&ty, Some(&arrow)) {
                    Some(widened) => {
                        self.record(expr.span, &widened);
                        widened
                    }
                    None => ty,
                }
            }
            // `[.One for k in keys]`: each item goes where one of what's expected does.
            ExprKind::Comprehension { kind, elem, value, names, iter, cond } => {
                let parts = (elem.as_ref(), value.as_deref(), cond.as_deref());
                let expected = self.checker.settled(expected).without_none();
                let goes = items_go(*kind, &expected);
                self.comprehension_value(*kind, parts, (names, iter), goes, expr.span)
            }
            ExprKind::List(items)
                if let Type::Array(item, size) = self.checker.settled(expected).without_none() =>
            {
                self.array_literal(items, &item, size, expr.span)
            }
            ExprKind::List(_) | ExprKind::Dict(_)
                if let Some(ty) = self.items_where_they_go(expr, expected) =>
            {
                ty
            }
            ExprKind::List(_) => {
                let ty = self.expr_kind(expr);
                let wanted = self.checker.settled(expected);
                let of_optionals = matches!(&wanted, Type::List(item) if matches!(&**item, Type::Optional(held)
                    if matches!(**held, Type::Int | Type::Float | Type::Bool | Type::Str | Type::Named(_))));
                if of_optionals && self.checker.fits(&wanted, &ty) { wanted } else { ty }
            }
            _ => self.expr_kind(expr),
        }
    }

    /// A list, set, dict or tuple literal written where one holding sized numbers or optionals
    /// goes, or holding a leading-dot case: each item goes where its own type does, so it takes
    /// that size, becomes that optional, or is a case of that enum, and is checked to fit, as in
    /// `bytes: list[u8] = [1, 2, 255]`, `pair: (u8, int) = (3, 1)`, `batch: dict[str, list[(int,
    /// Parcel?)]] = {"a": [(1, Parcel(...))]}` and `lights: list[Light] = [.Broken("bulb")]`.
    /// `None` for anything else.
    fn sized_collection(&mut self, expr: &Expr, expected: &Type) -> Option<Type> {
        let wanted = self.checker.settled(expected).without_none();
        let whole = holds_float(&wanted) && written_with_whole(expr);
        if !holds_sized(&wanted) && !holds_optional(&wanted) && !written_with_cases(expr) && !whole {
            return None;
        }
        match (&expr.kind, wanted) {
            // `slots: list[float] = [0] * 100`: the list repeated is what goes there.
            (ExprKind::Binary { op, lhs, rhs }, wanted @ Type::List(_)) if repeated(expr).is_some() => {
                let left = self.expr_as(lhs, &wanted);
                let right = self.expr(rhs);
                Some(self.binary(*op, &left, &right, expr.span, (lhs.span, rhs.span)))
            }
            (ExprKind::List(items), Type::List(item)) => {
                for each in items {
                    self.item_as(each, &item);
                }
                Some(Type::List(item))
            }
            (ExprKind::Set(items), Type::Set(item)) => {
                for each in items {
                    self.item_as(each, &item);
                }
                Some(Type::Set(item))
            }
            (ExprKind::Dict(pairs), Type::Dict(key, value)) => {
                for (each_key, each_value) in pairs {
                    self.item_as(each_key, &key);
                    self.item_as(each_value, &value);
                }
                Some(Type::Dict(key, value))
            }
            (ExprKind::Tuple(items), Type::Tuple(types)) if items.len() == types.len() => {
                for (each, ty) in items.iter().zip(&types) {
                    self.item_as(each, ty);
                }
                Some(Type::Tuple(types))
            }
            _ => None,
        }
    }

    /// A number literal written where a sized number goes takes that size, checked to fit:
    /// `pixel: u8 = 255`, `speed: f32 = 1.5`, and so do sums of them (`sized_literal_sum`). A whole
    /// one is a `float` where that goes, or an `f32`: `speed: float = 5`. `None` for anything else.
    fn sized_literal(&mut self, expr: &Expr, expected: &Type) -> Option<Type> {
        let ty = self.checker.settled(expected).without_none();
        let num = match &ty {
            Type::Sized(num) => *num,
            Type::Float if holds_whole(expr) => return self.whole_as_float(expr, &ty),
            _ => return None,
        };
        let (negated, value) = match &expr.kind {
            ExprKind::Unary { op: fennec_syntax::UnaryOp::Neg, expr: inner } => (true, &inner.kind),
            kind => (false, kind),
        };
        match (value, num.range()) {
            (ExprKind::Int(_), None) => return self.whole_as_float(expr, &ty),
            (ExprKind::Int(written), Some((least, most))) => {
                let value = if negated { -i128::from(*written) } else { i128::from(*written) };
                if value < least || value > most {
                    let message = format!("{value} doesn't fit in {ty}");
                    let help = format!("{} holds {least} to {most}", a(&ty));
                    self.error(Diagnostic::new(message, expr.span).with_help(help));
                }
            }
            (ExprKind::Float(written), None) => {
                if crate::types::past_f32(*written) {
                    let message = format!("{written} is too big for an f32");
                    let help = "an f32 holds up to about 3.4e38; use `float` for more";
                    self.error(Diagnostic::new(message, expr.span).with_help(help));
                }
            }
            _ => return self.sized_literal_sum(expr, expected),
        }
        if negated && let ExprKind::Unary { expr: inner, .. } = &expr.kind {
            self.record(inner.span, &ty);
        }
        Some(ty)
    }

    /// A whole number written where a `float` or an `f32` goes, `5` or `-5`, or a sum with one in
    /// it: it's that number as one, and is written into the program so (`whole_floats`). One a
    /// `float` can't hold exactly is refused, since `5.0` written out is how to ask for the nearest.
    fn whole_as_float(&mut self, expr: &Expr, ty: &Type) -> Option<Type> {
        let (at, whole) = match &expr.kind {
            ExprKind::Int(whole) => (expr.span, *whole),
            ExprKind::Unary { op: fennec_syntax::UnaryOp::Neg, expr: inner }
                if let ExprKind::Int(whole) = &inner.kind =>
            {
                self.record(inner.span, ty);
                (inner.span, *whole)
            }
            _ => return self.sized_literal_sum(expr, ty),
        };
        if !crate::types::exact_float(whole, *ty != Type::Float) {
            let message = format!("{whole} is too big to be exact as {}", a(ty));
            let help = format!("write `{whole}.0` for the nearest number {} holds", a(ty));
            self.error(Diagnostic::new(message, expr.span).with_help(help));
        }
        self.checker.whole_floats.insert((at.start, at.end));
        Some(ty.clone())
    }

    /// Numbers written out joined by arithmetic, as `16.0 / 9.0` or `-(2 + 3) * 4`, where a sized
    /// number or a `float` goes: each number takes that type, as one written alone does, so it's
    /// worked out in it, as `small / 9.0` is. Each has to be one that takes it alone: any for a
    /// `float` or an `f32`, as `16.0 / 9`, and a whole number for the others.
    fn sized_literal_sum(&mut self, expr: &Expr, expected: &Type) -> Option<Type> {
        let sized = self.checker.settled(expected).without_none();
        let floats = match &sized {
            Type::Sized(num) => num.is_float(),
            Type::Float => true,
            _ => return None,
        };
        if !literal_sum(expr, floats) {
            return None;
        }
        match &expr.kind {
            ExprKind::Binary { op, lhs, rhs } => {
                let left = self.expr_as(lhs, &sized);
                let right = self.expr_as(rhs, &sized);
                Some(self.binary(*op, &left, &right, expr.span, (lhs.span, rhs.span)))
            }
            // `-(2 + 3)`: what's negated is checked first, as that size.
            ExprKind::Unary { op, expr: inner } => {
                self.expecting = Some(sized);
                Some(self.unary(*op, inner, expr.span))
            }
            _ => None,
        }
    }

    /// `x in items`: a leading-dot case on the left is a case of what the right side holds, as
    /// `.Broken("bulb") in lights` is a `Light` for a `list[Light]`, a set's item or a dict's key.
    pub(crate) fn contained(&mut self, lhs: &Expr, rhs: &Expr) -> (Type, Type) {
        if !self.takes_its_type(lhs) {
            return self.in_written(lhs, rhs);
        }
        let right = self.expr(rhs);
        (self.looked_up(lhs, &right, &["in"]), right)
    }

    /// `light in [.Red, .Green]`: what's written on the right holds what's on the left, where a case or a
    /// number in it takes its type from where it goes.
    fn in_written(&mut self, lhs: &Expr, rhs: &Expr) -> (Type, Type) {
        if !matches!(rhs.kind, ExprKind::List(_) | ExprKind::Set(_)) || !self.takes_its_type(rhs) {
            return self.operands(lhs, rhs);
        }
        let left = self.expr(lhs);
        let item = self.checker.settled(&left).without_none();
        let wanted = (item.is_known() || item == Type::Unknown).then(|| {
            let item = Box::new(item);
            if matches!(rhs.kind, ExprKind::Set(_)) { Type::Set(item) } else { Type::List(item) }
        });
        (left, self.expr_where(rhs, wanted.as_ref()))
    }

    /// Whether where this goes can decide its type: a leading-dot case, a number, a generic type built,
    /// as `Box(value=1)`, or a collection or tuple written out with one of them in it.
    fn takes_its_type(&mut self, expr: &Expr) -> bool {
        leading_dot(expr)
            || number_literal(expr)
            || self.builds_a_generic(expr)
            || parts_written_out(expr).into_iter().any(|part| self.takes_its_type(part))
    }

    /// Whether this builds a generic struct, or a generic enum's case by the enum's name.
    fn builds_a_generic(&mut self, expr: &Expr) -> bool {
        let object = match (&expr.kind, named_case(expr)) {
            (_, Some((object, _))) => object,
            (ExprKind::Call { callee, .. }, None) => callee,
            _ => return false,
        };
        let Some(name) = self.type_named_by(object).map(str::to_owned) else { return false };
        self.checker.program.type_info(&name).is_some_and(|info| !info.def.generics.is_empty())
    }

    /// What `held[key]` or `key in held` looks up. A leading-dot case, or a number written out, is
    /// of the type `held` is looked up by, so `prices[.Large]` is a case of the enum whose cases are
    /// the dict's keys. `methods` are the names of a type's own `def []` or `def in`, the first it
    /// has deciding.
    pub(crate) fn looked_up(&mut self, key: &Expr, held: &Type, methods: &[&str]) -> Type {
        let wanted = if self.takes_its_type(key) { self.looked_up_by(held, methods) } else { None };
        self.expr_where(key, wanted.as_ref())
    }

    fn looked_up_by(&mut self, held: &Type, methods: &[&str]) -> Option<Type> {
        let held = self.checker.settled(held);
        match &held {
            Type::Unknown => Some(Type::Unknown),
            Type::Dict(key, _) => Some(key.as_ref().clone()),
            Type::List(item) | Type::Set(item) | Type::Array(item, _) if methods.contains(&"in") => {
                Some(item.as_ref().clone())
            }
            Type::Named(name) | Type::Generic(name, _) => {
                let (method, _) =
                    methods.iter().find_map(|method| self.checker.program.method(name, method))?;
                let signature = self.method_signature(&held, &method)?;
                signature.params.get(1).map(|param| param.ty.clone())
            }
            _ => None,
        }
    }

    /// The two sides of an operator that may be a type's own, like a struct's `def *`. A number
    /// literal on the right of one whose definition takes a sized number takes that size, as
    /// `velocity * 2.0` does where `def *(self, scale: f32)`. Any other pair is `operands`'.
    pub(crate) fn operator_operands(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr) -> (Type, Type) {
        if op == BinOp::Add {
            match (&lhs.kind, &rhs.kind) {
                (ExprKind::List(_), ExprKind::List(_)) => {}
                (_, ExprKind::List(_)) => {
                    let left = self.expr(lhs);
                    let right = self.added(&left, rhs);
                    return (left, right);
                }
                (ExprKind::List(_), _) => {
                    let right = self.expr(rhs);
                    let left = self.added(&right, lhs);
                    return (left, right);
                }
                _ => {}
            }
        }
        if number_literal(lhs) || !number_literal(rhs) {
            return self.operands(lhs, rhs);
        }
        let left = self.expr(lhs);
        let right = match self.operator_takes_sized(op, &left) {
            Some(sized) => self.expr_as(rhs, &sized),
            None if sizes_literals(&left) => self.expr_as(rhs, &left),
            None => self.expr(rhs),
        };
        (left, right)
    }

    /// What's added to a value of type `held`: a list written out beside a list holds what it does, as
    /// `lights + [.Red]` and `sizes += [None]` do.
    pub(crate) fn added(&mut self, held: &Type, value: &Expr) -> Type {
        let list = Some(self.checker.settled(held))
            .filter(|held| matches!(held, Type::List(item) if item.is_known()))
            .filter(|_| matches!(value.kind, ExprKind::List(_)));
        self.expr_where(value, list.as_ref())
    }

    /// The sized number or `float` a struct's own operator takes on its right, if its first
    /// definition is written to take one: `f32` for `def *(self, scale: f32)`. It reads only what's written, so
    /// it asks for no signature, which would note a call the operator's own check notes later.
    pub(crate) fn operator_takes_sized(&mut self, op: BinOp, left: &Type) -> Option<Type> {
        let (Type::Named(owner) | Type::Generic(owner, _)) = self.checker.settled(left) else { return None };
        let (_, entry) = self.checker.program.method(&owner, op.method_name()?)?;
        let written = entry.def.params.get(1)?.ty.as_ref()?;
        if !written.args.is_empty() || written.optional {
            return None;
        }
        if written.name == "float" {
            return Some(Type::Float);
        }
        crate::types::Num::named(&written.name).map(Type::Sized)
    }

    /// The two sides of an operator. A number literal on one side, opposite a sized number,
    /// takes its size, as in `small + 1` or `2 * small`.
    pub(crate) fn operands(&mut self, lhs: &Expr, rhs: &Expr) -> (Type, Type) {
        if number_literal(lhs) && !number_literal(rhs) {
            let right = self.expr(rhs);
            let left = if sizes_literals(&right) { self.expr_as(lhs, &right) } else { self.expr(lhs) };
            return (left, right);
        }
        // `9 / 16.0`: with a float on either side, both are.
        if number_literal(lhs) && floating(lhs) != floating(rhs) {
            return (self.expr_as(lhs, &Type::Float), self.expr_as(rhs, &Type::Float));
        }
        let left = self.expr(lhs);
        let right = if sizes_literals(&left) && number_literal(rhs) {
            self.expr_as(rhs, &left)
        } else {
            self.expr(rhs)
        };
        (left, right)
    }

    /// Values that have to be of one type, as a list's items or both sides of an `if` are, each
    /// with what's written for it. Where one is a `float` or a sized number, a number written out
    /// for another is one too: `[0, speed]`, or `0.5 if stopped else speed` with an `f32`.
    pub(crate) fn whole_beside_floats(&mut self, written: &[Vec<&Expr>], types: &mut [Type]) {
        let literal =
            |values: &[&Expr]| !values.is_empty() && values.iter().all(|value| number_literal(value));
        let sizes: Vec<(bool, Type)> = written
            .iter()
            .zip(types.iter())
            .map(|(values, ty)| (literal(values), self.checker.settled(ty)))
            .filter(|(_, ty)| sizes_literals(ty))
            .collect();
        // One that isn't written out says which, so `[0.5, small]` is of `small`'s type.
        let Some((_, wanted)) = sizes.iter().find(|(literal, _)| !literal).or(sizes.first()) else {
            return;
        };
        let small = matches!(wanted, Type::Sized(num) if num.is_float());
        for (values, ty) in written.iter().zip(types) {
            let takes = match self.checker.settled(ty) {
                Type::Int => true,
                Type::Float => small,
                _ => false,
            };
            if takes && literal(values) {
                for value in values {
                    self.expr_as(value, wanted);
                }
                ty.clone_from(wanted);
            }
        }
    }

    /// `whole_beside_floats` for expressions, each giving what it's written to.
    pub(crate) fn whole_items(&mut self, items: &[&Expr], types: &mut [Type]) {
        let written: Vec<Vec<&Expr>> = items
            .iter()
            .map(|item| {
                let mut found = Vec::new();
                given_by(item, &mut found);
                found
            })
            .collect();
        let before = types.to_vec();
        self.whole_beside_floats(&written, types);
        for ((item, ty), before) in items.iter().zip(types).zip(before) {
            if *ty != before {
                self.record(item.span, ty);
            }
        }
    }

    /// What's written where a `LiteralStr` goes, if it's one by how it's written: a string
    /// literal, literals joined with `+`, or `a if c else b` of them. Anything else, like a name typed `LiteralStr`, is
    /// one by its type.
    fn literal_str(&mut self, expr: &Expr) -> Option<Type> {
        match &expr.kind {
            ExprKind::Str(_) => Some(Type::LiteralStr),
            ExprKind::Binary { op: op @ BinOp::Add, lhs, rhs } => {
                let left = self.expr_as(lhs, &Type::LiteralStr);
                let right = self.expr_as(rhs, &Type::LiteralStr);
                if matches!((&left, &right), (Type::LiteralStr, Type::LiteralStr)) {
                    return Some(Type::LiteralStr);
                }
                let sides = (left.without_literal(), right.without_literal());
                Some(self.binary(*op, &sides.0, &sides.1, expr.span, (lhs.span, rhs.span)))
            }
            ExprKind::Cond { then, cond, otherwise } => {
                Some(self.cond_value((then, cond, otherwise), Some(&Type::LiteralStr), expr.span))
            }
            _ => None,
        }
    }

    /// The types for a generic struct's parameters, where `name` builds one and `expected` is
    /// one of the same struct, like `Box[int | str]` where `Box(value=1)` goes.
    fn expected_generics(&mut self, name: &str, expected: &Type) -> Option<Vec<Type>> {
        if self.lookup(name).is_some() || self.names_function(name) {
            return None;
        }
        let Type::Generic(wanted, types) = self.checker.settled(expected).without_none() else {
            return None;
        };
        let info = self.checker.program.type_info(name)?;
        let fits = wanted == name
            && info.kind == TypeKind::Struct
            && info.def.cases.is_empty()
            && info.def.generics.len() == types.len();
        fits.then_some(types)
    }

    /// A list, set, dict or tuple written where one holding a union goes: each item is checked as a
    /// member, as `[Circle(...), Square(...)]` is where a `list[Shape]` goes. So is one holding
    /// a generic type, so `[Box(value=1)]` where a `list[Box[int | str]]` goes builds each
    /// item as one, and one holding an array or a function in a collection of its own, as in
    /// `start: (array[int, 2], str) = ([0, 0], "up")`.
    fn union_literal(&mut self, expr: &Expr, expected: &Type) -> Option<Type> {
        let checker = &mut *self.checker;
        match (&expr.kind, checker.settled(expected).without_none()) {
            (ExprKind::List(items), Type::List(item)) if items_written_as(checker, &item) => {
                for each in items {
                    self.item_as(each, &item);
                }
                Some(Type::List(item))
            }
            (ExprKind::Set(items), Type::Set(item)) if items_written_as(checker, &item) => {
                for each in items {
                    self.item_as(each, &item);
                }
                Some(Type::Set(item))
            }
            (ExprKind::Dict(pairs), Type::Dict(key, value))
                if items_written_as(checker, &key) || items_written_as(checker, &value) =>
            {
                for (each_key, each_value) in pairs {
                    self.item_as(each_key, &key);
                    self.item_as(each_value, &value);
                }
                Some(Type::Dict(key, value))
            }
            // A tuple is what its items are, so `pair: (int, Shape) = (5, Circle(...))` is still
            // known to hold a `Circle`.
            (ExprKind::Tuple(items), Type::Tuple(types))
                if items.len() == types.len() && types.iter().any(|ty| written_as(checker, ty)) =>
            {
                Some(Type::Tuple(items.iter().zip(&types).map(|(each, ty)| self.expr_as(each, ty)).collect()))
            }
            _ => None,
        }
    }

    /// The two sides of `==` or `!=`. A leading-dot case on one side takes its enum from the other
    /// side, and so does what's written with one in it, as `(.Red, 1) == key`.
    pub(crate) fn compared(&mut self, lhs: &Expr, rhs: &Expr) -> (Type, Type) {
        let has_case = |side: &Expr| leading_dot(side) || written_with_cases(side);
        let goes = !number_literal(lhs) && self.takes_its_type(lhs) && !self.takes_its_type(rhs);
        if goes || has_case(lhs) && !has_case(rhs) {
            let right = self.expr(rhs);
            (self.expr_where(lhs, Some(&right)), right)
        } else if number_literal(lhs) {
            // `0 == pixel`: a number literal takes the type of the number it's compared with.
            self.operands(lhs, rhs)
        } else {
            let left = self.expr(lhs);
            let right = self.expr_as(rhs, &left);
            (left, right)
        }
    }

    /// Notes an enum's case written with the enum's name where `expected` says it already, which
    /// a leading dot would mean the same as: `expected_kind` gives it this same expected type.
    fn note_named_case(&mut self, expr: &Expr, expected: &Type) {
        let Some((object, case)) = named_case(expr) else { return };
        // Lowering can write a value in where its type is said, as `shared light = Light.Red`'s is.
        if self.checker.as_rewritten() || self.named_cases.contains(&(expr.span.start, expr.span.end)) {
            return;
        }
        // One that leaves out a field it needs is told that alone.
        if matches!(expr.kind, ExprKind::Attr { .. }) && self.case_needs_a_field(object, case) {
            return;
        }
        // An enum a kit has written in for a leading dot covers no source, so there it is one.
        if object.span.start == object.span.end {
            return;
        }
        let Some(written) = self.type_named_by(object) else { return };
        let wanted = match self.checker.settled(expected) {
            Type::Optional(inner) => *inner,
            wanted => wanted,
        };
        if matches!(&wanted, Type::Named(name) if name == written) && self.has_case(written, case) {
            // Code the checker writes, like a generated `serialize`, has its spans in the prelude.
            if self.checker.lets_off(object.span) {
                return;
            }
            let shown = match &object.kind {
                ExprKind::Name(name) => name.as_str(),
                _ => written,
            };
            let message = format!("the type here is known, so write `.{case}` without `{shown}`");
            self.error(
                Diagnostic::new(message, object.span)
                    .with_help("`fennec fix` makes this change")
                    .with_fix(object.span, ""),
            );
        }
    }

    /// Whether `case` of the enum `object` names has a field with no default.
    fn case_needs_a_field(&mut self, object: &Expr, case: &str) -> bool {
        let Some(owner) = self.as_type_name(object) else { return false };
        let info = self.checker.program.type_info(owner);
        info.and_then(|info| info.def.cases.iter().find(|has| has.name == case))
            .is_some_and(|case| case.fields.iter().any(|field| field.default.is_none()))
    }

    fn has_case(&self, owner: &str, case: &str) -> bool {
        let info = self.checker.program.type_info(owner);
        info.is_some_and(|info| info.def.cases.iter().any(|written| written.name == case))
    }

    /// The type a bare name means, not one reached through a module, which a dot leaves out too.
    fn type_named_by<'e>(&mut self, object: &'e Expr) -> Option<&'e str> {
        self.as_type_name(object).filter(|_| matches!(object.kind, ExprKind::Name(_)))
    }

    /// The generic enum with a case by this name that `expected` is, or that's the one of a union's
    /// types with it, and its types.
    fn generic_with_case(&mut self, expected: &Type, case: &str) -> Option<(String, Vec<Type>)> {
        let expected = self.checker.settled(expected).without_none();
        let members = if let Type::Union(members) = expected { members } else { vec![expected] };
        let owner = self.member_with_case(&members, case)?;
        members.into_iter().find_map(|member| match member {
            Type::Generic(name, types) if name == owner => Some((name, types)),
            _ => None,
        })
    }

    /// The one type among a union's with a case by this name, so `.Red` where a `Light | str` goes is
    /// a `Light`.
    fn member_with_case(&self, members: &[Type], case: &str) -> Option<String> {
        let mut having = members.iter().filter_map(|member| match member {
            Type::Named(name) | Type::Generic(name, _) if self.has_case(name, case) => Some(name.clone()),
            _ => None,
        });
        having.next().filter(|_| having.next().is_none())
    }

    /// A leading-dot case where `expected` goes. One of a generic enum takes its types from there, as
    /// a generic struct does, so `.Picked(7)` where a `Choice[u8]` goes holds a `u8`.
    fn case_where(&mut self, (case, at): (&str, Span), args: &[Arg], expected: &Type, span: Span) -> Type {
        let owner = self.case_owner(case, expected, at);
        if owner.is_none() && self.generic_with_case(expected, case).is_none() {
            self.one_enum_meant(case, at);
        }
        self.case_of(owner.as_deref(), case, args, expected, span)
    }

    /// A leading-dot case of an enum this file doesn't import, where what's expected is that enum,
    /// as `.Red` in `Paint(hue=.Red)`. Loading a kit gives such a case the one enum with it that its
    /// file can see, which is right only where nothing says the type. `None` for anything else.
    fn case_from_elsewhere(&mut self, expr: &Expr, expected: &Type) -> Option<Type> {
        let (object, case) = named_case(expr)?;
        let ExprKind::Name(seen) = &object.kind else { return None };
        if object.span.start != object.span.end || self.checker.once_again() {
            return None;
        }
        if goes_where(&self.checker.settled(expected), seen) {
            return None;
        }
        let (at, args) = match &expr.kind {
            ExprKind::Call { callee, args } => (callee.span, args.as_slice()),
            _ => (expr.span, [].as_slice()),
        };
        let owner = self.case_owner(case, expected, at)?;
        Some(self.case_of(Some(&owner), case, args, expected, expr.span))
    }

    /// A case of `owner`, or of the one enum with it when that's `None`, where `expected` goes.
    fn case_of(
        &mut self,
        owner: Option<&str>,
        case: &str,
        args: &[Arg],
        expected: &Type,
        span: Span,
    ) -> Type {
        match self.generic_with_case(expected, case) {
            Some((name, types)) => self.construct_variant_with(Some(&name), case, (args, &types), span),
            // Where it goes was refused, so which enum it's of can't be told, and is told there.
            None if owner.is_none()
                && self.checker.settled(expected) == Type::Unknown
                && self.checker.program.enums_meant_by_case(case, span).len() > 1 =>
            {
                self.ignore_args(args);
                Type::Unknown
            }
            None => self.construct_variant(owner, case, args, span),
        }
    }

    /// The same for one written with its enum's name, `Choice.Picked(7)`, as running the program
    /// writes each, and `None` for anything else.
    fn named_case_where(&mut self, expr: &Expr, expected: &Type) -> Option<Type> {
        let (object, case) = named_case(expr)?;
        let (name, types) = self.generic_with_case(expected, case)?;
        if self.as_type_name(object) != Some(name.as_str()) {
            return None;
        }
        let args = if let ExprKind::Call { args, .. } = &expr.kind { args.as_slice() } else { &[] };
        Some(self.construct_variant_with(Some(&name), case, (args, &types), expr.span))
    }

    /// The enum or error a leading-dot case belongs to, when the expected type is the error, or
    /// is one of the enums when more than one has a case by that name. Without one, the case is
    /// looked up by its name alone, among the enums.
    pub(crate) fn case_owner(&mut self, case: &str, expected: &Type, span: Span) -> Option<String> {
        let owner = match self.checker.settled(expected) {
            Type::Named(name) | Type::Generic(name, _) => name,
            // `fail .Bad(text)` in a function that `fails ParseError | RangeError`: the one of
            // them with that case.
            Type::Errors(names) => {
                let having: Vec<String> =
                    names.into_iter().filter(|name| self.has_case(name, case)).collect();
                // More than one has it: which is meant has to be written. It's checked on as the
                // first, so nothing more is said of it.
                if having.len() > 1 {
                    self.error(crate::messages::shared_case(&having, case, span));
                }
                let owner = having.first()?;
                self.checker.cases.insert((span.start, span.end), owner.clone());
                return Some(owner.clone());
            }
            Type::Optional(inner) => match *inner {
                Type::Named(name) | Type::Generic(name, _) => name,
                Type::Union(members) => self.member_with_case(&members, case)?,
                _ => return None,
            },
            Type::Union(members) => self.member_with_case(&members, case)?,
            _ => return None,
        };
        let is_error =
            self.checker.program.type_info(&owner).is_some_and(|info| info.kind == TypeKind::Error);
        let owners = self.checker.program.enums_with_case(case, span);
        let chosen =
            if is_error { self.has_case(&owner, case) } else { owners.len() > 1 && owners.contains(&owner) };
        chosen.then(|| {
            self.checker.cases.insert((span.start, span.end), owner.clone());
            owner
        })
    }

    /// One item of a literal where `item` is expected, reporting one that doesn't fit.
    /// A list or dict literal where one of arrays or of functions goes: each item is written where
    /// its own type goes. So `[array[int, 3](), [1, 2, 3]]` makes the list literal among them an
    /// array, and in `[doubled, tripled]` functions of one function type join, and an arrow among
    /// them takes its parameters' types from it. `None` for any other literal, or another type.
    fn items_where_they_go(&mut self, expr: &Expr, expected: &Type) -> Option<Type> {
        // Whether items go where a function type goes, or where an array does.
        let functions = |cx: &mut Self, ty: &Type| match cx.checker.settled(ty) {
            Type::Arrow(..) => Some(true),
            ty if ty.without_none().kind() == "array" => Some(false),
            _ => None,
        };
        match (&expr.kind, self.checker.settled(expected).without_none()) {
            (ExprKind::List(items), Type::List(item)) => {
                let functions = functions(self, &item)?;
                for each in items {
                    self.item_where_it_goes(each, &item, functions);
                }
                Some(Type::List(item))
            }
            (ExprKind::Dict(pairs), Type::Dict(key, value)) => {
                let functions = functions(self, &value)?;
                for (each_key, each_value) in pairs {
                    self.item_as(each_key, &key);
                    self.item_where_it_goes(each_value, &value, functions);
                }
                Some(Type::Dict(key, value))
            }
            _ => None,
        }
    }

    fn item_where_it_goes(&mut self, each: &Expr, item: &Type, function: bool) {
        if function {
            self.function_item(each, item);
        } else {
            self.item_as(each, item);
        }
    }

    /// An item where a function type goes, as in a `list[(int) -> int]`: a function that takes or
    /// gives back something else, or has type parameters or a `ref` parameter, is said not to fit,
    /// with what it has to take and give back.
    fn function_item(&mut self, each: &Expr, item: &Type) {
        let got = self.expr_as(each, item);
        if !self.checker.fits(item, &got) {
            self.mismatched("an item here", item, &got, each.span);
        }
    }

    fn item_as(&mut self, each: &Expr, item: &Type) {
        let got = self.expr_as(each, item);
        if !self.checker.fits(item, &got) {
            let got = self.checker.with_function_types(&got);
            let message = format!("this holds {}, not {}", a(item), a(&got));
            let mut diagnostic = Diagnostic::new(message, each.span);
            if matches!(item, Type::LiteralStr) {
                diagnostic = diagnostic.with_help(crate::messages::LITERAL_HELP);
            } else if got.maybe_none() && got != Type::None {
                diagnostic = diagnostic.with_help(crate::messages::CHECK_FOR_NONE);
            }
            diagnostic = crate::messages::converted(diagnostic, item, &got, each.span);
            self.error(self.inside_converted(diagnostic, item, each.span));
        }
    }

    /// `[1.0, 0.0, 0.0, 1.0]` where an `array[float, 4]` goes: every item fits, and there are
    /// exactly as many as the array holds.
    fn array_literal(&mut self, items: &[Expr], item: &Type, size: u64, span: Span) -> Type {
        for each in items {
            let got = self.expr_as(each, item);
            if !self.checker.fits(item, &got) {
                let message = format!("this array holds {}, not {}", a(item), a(&got));
                let diagnostic = Diagnostic::new(message, each.span);
                let diagnostic = crate::messages::converted(diagnostic, item, &got, each.span);
                self.error(self.inside_converted(diagnostic, item, each.span));
            }
        }
        let written = u64::try_from(items.len()).unwrap_or(u64::MAX);
        if written != size {
            let plural = if written == 1 { "item" } else { "items" };
            self.error(
                Diagnostic::new(
                    format!("this array holds {size} items, but this list has {written} {plural}"),
                    span,
                )
                .with_help(format!(
                    "write all {size}, or make it with `{}()` and set the ones you need",
                    Type::Array(Box::new(item.clone()), size)
                )),
            );
        }
        Type::Array(Box::new(item.clone()), size)
    }
}

/// What's before the dot and after it, in `Shape.Circle` or `Shape.Circle(radius=1.0)`.
fn named_case(expr: &Expr) -> Option<(&Expr, &str)> {
    let at = match &expr.kind {
        ExprKind::Call { callee, .. } => callee,
        _ => expr,
    };
    match &at.kind {
        ExprKind::Attr { object, name, optional: false } => Some((object, name)),
        _ => None,
    }
}

/// The items of a collection or tuple written out, the sides of `a if c else b` and what a
/// comprehension makes: what each is goes where one of the whole's does.
pub(crate) fn parts_written_out(expr: &Expr) -> Vec<&Expr> {
    match &expr.kind {
        ExprKind::List(items) | ExprKind::Set(items) | ExprKind::Tuple(items) => items.iter().collect(),
        ExprKind::Dict(pairs) => pairs.iter().flat_map(|(key, value)| [key, value]).collect(),
        ExprKind::Cond { then, otherwise, .. } => vec![then, otherwise],
        ExprKind::Comprehension { elem, value, .. } => {
            std::iter::once(elem.as_ref()).chain(value.as_deref()).collect()
        }
        _ => repeated(expr).map(parts_written_out).unwrap_or_default(),
    }
}

/// The list written out in `[0] * 100`.
pub(crate) fn repeated(expr: &Expr) -> Option<&Expr> {
    match &expr.kind {
        ExprKind::Binary { op: BinOp::Mul, lhs, .. } if matches!(lhs.kind, ExprKind::List(_)) => Some(lhs),
        _ => None,
    }
}

/// Whether a collection written out has a leading-dot case among its items, at any depth, as
/// `[.Broken("bulb")]` or `{"hall": [.Off]}` do.
pub(crate) fn written_with_cases(expr: &Expr) -> bool {
    parts_written_out(expr).into_iter().any(|item| leading_dot(item) || written_with_cases(item))
}

/// Whether an expression is a leading-dot case: `.Circle` or `.Circle(radius=1.0)`. One a kit's
/// loading gave an enum is too: its enum's name covers no source.
pub(crate) fn leading_dot(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Call { callee, .. } => dotted_case(callee).is_some(),
        _ => dotted_case(expr).is_some(),
    }
}

/// Whether a value of the enum or error `name` goes where `expected` does, by itself or as one of
/// a union's.
fn goes_where(expected: &Type, name: &str) -> bool {
    match expected {
        Type::Named(held) | Type::Generic(held, _) => held == name,
        Type::Optional(inner) => goes_where(inner, name),
        Type::Union(members) => members.iter().any(|member| goes_where(member, name)),
        Type::Errors(names) => names.iter().any(|held| held == name),
        _ => false,
    }
}

/// Whether a number written out takes its type from one of this type beside it, or where it goes: a
/// sized number, or a `float`, which a whole number written out can be.
pub(crate) fn sizes_literals(ty: &Type) -> bool {
    matches!(ty, Type::Sized(_) | Type::Float)
}

/// Whether this is a number written out, or a sum of them, with a whole one in it: what a `float`
/// expected of it changes.
pub(crate) fn holds_whole(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_) => true,
        ExprKind::Unary { op: fennec_syntax::UnaryOp::Neg, expr: inner } => holds_whole(inner),
        ExprKind::Binary { lhs, rhs, .. } => {
            literal_sum(expr, true) && (holds_whole(lhs) || holds_whole(rhs))
        }
        _ => false,
    }
}

/// Whether this is a number written out, or a sum of them, with one that isn't whole in it.
pub(crate) fn floating(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Float(_) => true,
        ExprKind::Unary { op: fennec_syntax::UnaryOp::Neg, expr: inner } => floating(inner),
        ExprKind::Binary { lhs, rhs, .. } => literal_sum(expr, true) && (floating(lhs) || floating(rhs)),
        _ => false,
    }
}

/// Whether this is numbers written out joined by arithmetic and maybe negated, as `16.0 / 9.0`, all
/// of them whole unless `floats` allows both kinds: one sum of them at least, since a number alone
/// is `number_literal`'s.
fn literal_sum(expr: &Expr, floats: bool) -> bool {
    use fennec_syntax::BinOp::{Add, Div, FloorDiv, Mod, Mul, Pow, Sub};
    let part = |expr: &Expr| {
        let written = match &expr.kind {
            ExprKind::Unary { op: fennec_syntax::UnaryOp::Neg, expr: inner } => &inner.kind,
            kind => kind,
        };
        match written {
            ExprKind::Float(_) => floats,
            ExprKind::Int(_) => true,
            _ => literal_sum(expr, floats),
        }
    };
    match &expr.kind {
        ExprKind::Binary { op: Add | Sub | Mul | Div | FloorDiv | Mod | Pow, lhs, rhs } => {
            part(lhs) && part(rhs)
        }
        ExprKind::Unary { op: fennec_syntax::UnaryOp::Neg, expr: inner } => literal_sum(inner, floats),
        _ => false,
    }
}

/// Whether this is a number written out, or one negated, or numbers written out joined by
/// arithmetic: what takes a size from where it goes.
pub(crate) fn number_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_) | ExprKind::Float(_) => true,
        ExprKind::Unary { op: fennec_syntax::UnaryOp::Neg, expr: inner }
            if matches!(inner.kind, ExprKind::Int(_) | ExprKind::Float(_)) =>
        {
            true
        }
        _ => literal_sum(expr, true),
    }
}

/// Whether a type has a sized number in it, as an item, a key, a value or a tuple's part.
/// Whether a collection or tuple type holds an optional somewhere in its items, as
/// `list[(int, Parcel?)]` does, which a literal of it only fits written where it goes.
fn holds_optional(ty: &Type) -> bool {
    match ty {
        Type::List(item) | Type::Set(item) => matches!(**item, Type::Optional(_)) || holds_optional(item),
        Type::Dict(key, value) => {
            matches!(**value, Type::Optional(_)) || holds_optional(key) || holds_optional(value)
        }
        Type::Tuple(items) => {
            items.iter().any(|item| matches!(item, Type::Optional(_)) || holds_optional(item))
        }
        _ => false,
    }
}

/// Whether a collection or tuple literal has a whole number written out in it, as an item, a key, a
/// value or a tuple's part, or in one inside it.
fn written_with_whole(expr: &Expr) -> bool {
    parts_written_out(expr).into_iter().any(|each| holds_whole(each) || written_with_whole(each))
}

/// What an expression gives, by how it's written: each side of a one-line `if`, each case's last
/// line of a `match` and of an `except`'s, and otherwise the expression itself.
fn given_by<'e>(expr: &'e Expr, found: &mut Vec<&'e Expr>) {
    match &expr.kind {
        ExprKind::Cond { then, otherwise, .. } => {
            given_by(then, found);
            given_by(otherwise, found);
        }
        ExprKind::Match { arms, .. } => {
            for arm in arms {
                given_last(&arm.body, found);
            }
        }
        _ => found.push(expr),
    }
}

/// What a block gives, by how it's written: its last line, or each branch's of the `if` that ends it.
pub(crate) fn given_last<'e>(block: &'e [Stmt], found: &mut Vec<&'e Expr>) {
    match block.last().map(|stmt| &stmt.kind) {
        Some(StmtKind::Expr(value)) => given_by(value, found),
        Some(StmtKind::If { branches, otherwise }) => {
            for body in branches.iter().map(|(_, body)| body).chain(otherwise) {
                given_last(body, found);
            }
        }
        _ => {}
    }
}

fn holds_float(ty: &Type) -> bool {
    match ty {
        Type::Float => true,
        Type::List(item) | Type::Set(item) => holds_float(item),
        Type::Dict(key, value) => holds_float(key) || holds_float(value),
        Type::Tuple(items) => items.iter().any(holds_float),
        _ => false,
    }
}

/// Whether a value written out where a `ty` goes takes its type from there, at any depth: a union's
/// member, a generic type's parts, a list that's an array, an arrow's parameters.
fn written_as(checker: &mut Checker, ty: &Type) -> bool {
    matches!(checker.settled(ty).without_none(), Type::Array(..) | Type::Arrow(..))
        || items_written_as(checker, ty)
}

/// [`written_as`], but for an array or a function itself, which `items_where_they_go` checks when
/// it's a list's or a dict's item.
fn items_written_as(checker: &mut Checker, ty: &Type) -> bool {
    match checker.settled(ty).without_none() {
        Type::Union(_) | Type::Generic(..) | Type::LiteralStr => true,
        Type::List(item) | Type::Set(item) => written_as(checker, &item),
        Type::Dict(key, value) => written_as(checker, &key) || written_as(checker, &value),
        Type::Tuple(items) => items.iter().any(|item| written_as(checker, item)),
        _ => false,
    }
}

fn holds_sized(ty: &Type) -> bool {
    match ty {
        Type::Sized(_) => true,
        Type::List(item) | Type::Set(item) => holds_sized(item),
        Type::Dict(key, value) => holds_sized(key) || holds_sized(value),
        Type::Tuple(items) => items.iter().any(holds_sized),
        _ => false,
    }
}

/// Where a comprehension's items go when the whole goes where an `expected` does: a dict's keys and
/// values, or any other's items alone.
fn items_go(kind: CompKind, expected: &Type) -> (Option<&Type>, Option<&Type>) {
    match (kind, expected) {
        (CompKind::List, Type::List(item))
        | (CompKind::Set, Type::Set(item))
        | (CompKind::Generator, Type::Iterator(item, _)) => (Some(item), None),
        (CompKind::Dict, Type::Dict(key, value)) => (Some(key), Some(value)),
        _ => (None, None),
    }
}
