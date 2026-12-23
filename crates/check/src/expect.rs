//! The type expected where an expression is written: a parameter's, a field's, the return
//! type, a name's declared type, or the other side of `==`. It decides which enum a
//! leading-dot case belongs to when more than one enum has a case by that name:
//!
//! ```fennec
//! def literal(tok: Tok) -> ExprKind:
//!     match tok:
//!         case .Int(value): .Int(value)   # the return type makes it ExprKind.Int
//! ```

use fennec_syntax::{BinOp, CompKind, Diagnostic, Expr, ExprKind, Span};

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
        match &expr.kind {
            ExprKind::Variant(case) => {
                let owner = self.case_owner(case, expected, expr.span);
                self.construct_variant(owner.as_deref(), case, &[], expr.span)
            }
            ExprKind::Call { callee, args } if let ExprKind::Variant(case) = &callee.kind => {
                let owner = self.case_owner(case, expected, callee.span);
                self.construct_variant(owner.as_deref(), case, args, expr.span)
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
        if !holds_sized(&wanted) && !holds_optional(&wanted) && !written_with_cases(expr) {
            return None;
        }
        match (&expr.kind, wanted) {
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
    /// `pixel: u8 = 255`, `speed: f32 = 1.5`, and so do sums of them (`sized_literal_sum`).
    /// `None` for anything else.
    fn sized_literal(&mut self, expr: &Expr, expected: &Type) -> Option<Type> {
        let Type::Sized(num) = self.checker.settled(expected).without_none() else { return None };
        let (negated, value) = match &expr.kind {
            ExprKind::Unary { op: fennec_syntax::UnaryOp::Neg, expr: inner } => (true, &inner.kind),
            kind => (false, kind),
        };
        let ty = Type::Sized(num);
        match (value, num.range()) {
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

    /// Numbers written out joined by arithmetic, as `16.0 / 9.0` or `-(2 + 3) * 4`, where a sized
    /// number goes: each number takes that size, as one written alone does, so it's worked out in
    /// that size, as `small / 9.0` is. Each has to be one that takes it alone, a float for an `f32`
    /// and a whole number for the others, so `16.0 / 9` is still a `float`, refused as one.
    fn sized_literal_sum(&mut self, expr: &Expr, expected: &Type) -> Option<Type> {
        let sized @ Type::Sized(num) = self.checker.settled(expected).without_none() else { return None };
        if !literal_sum(expr, num.is_float()) {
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

    /// The two sides of an operator. A number literal on one side, opposite a sized number,
    /// takes its size, as in `small + 1` or `2 * small`.
    /// `x in items`: a leading-dot case on the left is a case of what the right side holds, as
    /// `.Broken("bulb") in lights` is a `Light` for a `list[Light]`, a set's item or a dict's key.
    pub(crate) fn contained(&mut self, lhs: &Expr, rhs: &Expr) -> (Type, Type) {
        if !leading_dot(lhs) {
            return self.operands(lhs, rhs);
        }
        let right = self.expr(rhs);
        let held = match self.checker.settled(&right) {
            Type::List(item) | Type::Set(item) => Some(*item),
            Type::Dict(key, _) => Some(*key),
            _ => None,
        };
        let left = match held {
            Some(held) => self.expr_as(lhs, &held),
            None => self.expr(lhs),
        };
        (left, right)
    }

    /// The two sides of an operator that may be a type's own, like a struct's `def *`. A number
    /// literal on the right of one whose definition takes a sized number takes that size, as
    /// `velocity * 2.0` does where `def *(self, scale: f32)`. Any other pair is `operands`'.
    pub(crate) fn operator_operands(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr) -> (Type, Type) {
        if number_literal(lhs) || !number_literal(rhs) {
            return self.operands(lhs, rhs);
        }
        let left = self.expr(lhs);
        let right = match self.operator_takes_sized(op, &left) {
            Some(sized) => self.expr_as(rhs, &sized),
            None if matches!(left, Type::Sized(_)) => self.expr_as(rhs, &left),
            None => self.expr(rhs),
        };
        (left, right)
    }

    /// The sized number a struct's own operator takes on its right, if its first definition is
    /// written to take one: `f32` for `def *(self, scale: f32)`. It reads only what's written, so
    /// it asks for no signature, which would note a call the operator's own check notes later.
    pub(crate) fn operator_takes_sized(&mut self, op: BinOp, left: &Type) -> Option<Type> {
        let Type::Named(owner) = self.checker.settled(left) else { return None };
        let (_, entry) = self.checker.program.method(&owner, op.method_name()?)?;
        let written = entry.def.params.get(1)?.ty.as_ref()?;
        if !written.args.is_empty() || written.optional {
            return None;
        }
        crate::types::Num::named(&written.name).map(Type::Sized)
    }

    pub(crate) fn operands(&mut self, lhs: &Expr, rhs: &Expr) -> (Type, Type) {
        if number_literal(lhs) && !number_literal(rhs) {
            let right = self.expr(rhs);
            let left =
                if matches!(right, Type::Sized(_)) { self.expr_as(lhs, &right) } else { self.expr(lhs) };
            return (left, right);
        }
        let left = self.expr(lhs);
        let right = if matches!(left, Type::Sized(_)) && number_literal(rhs) {
            self.expr_as(rhs, &left)
        } else {
            self.expr(rhs)
        };
        (left, right)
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

    /// The two sides of `==` or `!=`. A leading-dot case on one side takes its enum from
    /// the other side.
    pub(crate) fn compared(&mut self, lhs: &Expr, rhs: &Expr) -> (Type, Type) {
        if leading_dot(lhs) && !leading_dot(rhs) {
            let right = self.expr(rhs);
            (self.expr_as(lhs, &right), right)
        } else if number_literal(lhs) && !number_literal(rhs) {
            // `0 == pixel`: a number literal takes a sized number's size, and nothing else's.
            let right = self.expr(rhs);
            let left =
                if matches!(right, Type::Sized(_)) { self.expr_as(lhs, &right) } else { self.expr(lhs) };
            (left, right)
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

    fn has_case(&self, owner: &str, case: &str) -> bool {
        let info = self.checker.program.type_info(owner);
        info.is_some_and(|info| info.def.cases.iter().any(|written| written.name == case))
    }

    /// The type a bare name means, not one reached through a module, which a dot leaves out too.
    fn type_named_by<'e>(&mut self, object: &'e Expr) -> Option<&'e str> {
        self.as_type_name(object).filter(|_| matches!(object.kind, ExprKind::Name(_)))
    }

    /// The enum or error a leading-dot case belongs to, when the expected type is the error, or
    /// is one of the enums when more than one has a case by that name. Without one, the case is
    /// looked up by its name alone, among the enums.
    fn case_owner(&mut self, case: &str, expected: &Type, span: Span) -> Option<String> {
        let owner = match self.checker.settled(expected) {
            Type::Named(name) => name,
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
                Type::Named(name) => name,
                _ => return None,
            },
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
            }
            self.error(diagnostic);
        }
    }

    /// `[1.0, 0.0, 0.0, 1.0]` where an `array[float, 4]` goes: every item fits, and there are
    /// exactly as many as the array holds.
    fn array_literal(&mut self, items: &[Expr], item: &Type, size: u64, span: Span) -> Type {
        for each in items {
            let got = self.expr_as(each, item);
            if !self.checker.fits(item, &got) {
                let message = format!("this array holds {}, not {}", a(item), a(&got));
                self.error(Diagnostic::new(message, each.span));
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
        _ => Vec::new(),
    }
}

/// Whether a collection written out has a leading-dot case among its items, at any depth, as
/// `[.Broken("bulb")]` or `{"hall": [.Off]}` do.
pub(crate) fn written_with_cases(expr: &Expr) -> bool {
    parts_written_out(expr).into_iter().any(|item| leading_dot(item) || written_with_cases(item))
}

/// Whether an expression is a leading-dot case: `.Circle` or `.Circle(radius=1.0)`.
pub(crate) fn leading_dot(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Variant(_) => true,
        ExprKind::Call { callee, .. } => matches!(callee.kind, ExprKind::Variant(_)),
        _ => false,
    }
}

/// Whether this is numbers written out, all floats or all whole numbers as `floats` says, joined
/// by arithmetic and maybe negated, as `16.0 / 9.0`: one sum of them at least, since a number
/// alone is `number_literal`'s.
fn literal_sum(expr: &Expr, floats: bool) -> bool {
    use fennec_syntax::BinOp::{Add, Div, FloorDiv, Mod, Mul, Pow, Sub};
    let part = |expr: &Expr| {
        let written = match &expr.kind {
            ExprKind::Unary { op: fennec_syntax::UnaryOp::Neg, expr: inner } => &inner.kind,
            kind => kind,
        };
        match written {
            ExprKind::Float(_) => floats,
            ExprKind::Int(_) => !floats,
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
/// arithmetic, all floats or all whole numbers: what takes a size from where it goes.
pub(crate) fn number_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_) | ExprKind::Float(_) => true,
        ExprKind::Unary { op: fennec_syntax::UnaryOp::Neg, expr: inner }
            if matches!(inner.kind, ExprKind::Int(_) | ExprKind::Float(_)) =>
        {
            true
        }
        _ => literal_sum(expr, true) || literal_sum(expr, false),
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
