//! Indexing and slicing: lists and strings by position, dicts by key, `Table`s by `Id`,
//! tuples by a position written as a number, and types with their own `def []`.

use fennec_syntax::{Diagnostic, Expr, ExprKind, Span, UnaryOp};

use crate::function::FnCx;
use crate::messages::{might_be_none, unhandled_result};
use crate::types::{Type, a, article};

impl FnCx<'_> {
    /// Whether what's in brackets is a type, as in `json.parse[Order](text)`: after a function that
    /// isn't there, it's right as it is.
    fn names_a_type(&mut self, index: &Expr) -> bool {
        let named = if let ExprKind::Index { object, .. } = &index.kind { object } else { index };
        let built_in = matches!(&named.kind, ExprKind::Name(name) if crate::program::is_built_in_type(name));
        built_in || self.as_type_name(named).is_some()
    }

    /// What to write for an index on a type with no `def []`: `job["id"]` reads a field, and one of
    /// std's types can't be given the method.
    fn not_indexed_help(&self, ty: &Type, name: &str, (object, index): (&Expr, &Expr)) -> String {
        let info = self.checker.program.type_info(name);
        if let ExprKind::Str(field) = &index.kind
            && info.is_some_and(|info| info.def.fields.iter().any(|has| has.name == *field))
        {
            let place = fennec_syntax::short_text(object).unwrap_or_default();
            return format!("read a field as `{place}.{field}`");
        }
        if let Some(help) = crate::habits::std_type_help(ty, "[]") {
            return help.to_owned();
        }
        match self.methods_like(ty, "[]").filter(|_| info.is_some_and(|info| info.prelude)) {
            Some(has) => has,
            None => "define `def [](self, index: ...)` to index it".to_owned(),
        }
    }

    /// Reports `Box[int]` or `Box[0]` where a value goes: a type, with the call that makes one.
    fn indexed_type(&mut self, type_name: &str, object: &Expr, index: &Expr, span: Span) {
        let info = self.checker.program.type_info(type_name);
        let takes_types = info.is_none_or(|info| !info.def.generics.is_empty());
        let given = fennec_syntax::short_text(index).filter(|_| self.names_a_type(index));
        self.error(if takes_types {
            let given = given.unwrap_or_else(|| "int".to_owned());
            Diagnostic::new(format!("`{type_name}[...]` is a type, not a value"), span)
                .with_help(format!("call it to make one, like `{type_name}[{given}](...)`"))
        } else {
            self.checker.program.type_as_value(type_name, object.span)
        });
    }

    /// Reports a type with brackets where a value goes, as in `Names = list[str]`, if `object` is one.
    fn indexes_a_type(&mut self, object: &Expr, index: &Expr, span: Span) -> bool {
        if let Some(type_name) = self.as_type_name(object) {
            self.indexed_type(type_name, object, index, span);
            return true;
        }
        let ExprKind::Name(name) = &object.kind else { return false };
        if !matches!(name.as_str(), "list" | "dict" | "set") || self.lookup(name).is_some() {
            return false;
        }
        let kind = ExprKind::Index { object: Box::new(object.clone()), index: Box::new(index.clone()) };
        let written = Expr { kind, span }
            .as_type()
            .map_or_else(|| format!("{name}[int]"), |ty| fennec_syntax::written_type(&ty));
        let help =
            format!("call it to make one, as `{written}()`, or name the type, as `type Held = {written}`");
        self.error(Diagnostic::new(format!("`{name}[...]` is a type, not a value"), span).with_help(help));
        true
    }

    pub(crate) fn index(&mut self, object: &Expr, index: &Expr, span: Span) -> Type {
        if self.indexes_a_type(object, index, span) {
            return Type::Unknown;
        }
        let ty = self.expr(object);
        if ty == Type::Unknown && self.names_a_type(index) {
            return Type::Unknown;
        }
        let at = self.looked_up(index, &ty, &["[]", "[]mut"]);
        match &ty {
            Type::Unknown | Type::Var(_) => Type::Unknown,
            Type::Result(..) => {
                self.error(unhandled_result(span));
                Type::Unknown
            }
            ty if ty.maybe_none() => {
                self.error(might_be_none(object.span));
                Type::Unknown
            }
            // `rows[0, 1]` means an item of an item, whose type isn't this one's.
            Type::List(_) | Type::Array(..) if matches!(at, Type::Tuple(_)) => {
                self.key_fits(&Type::Int, &at, index.span);
                Type::Unknown
            }
            Type::List(item) => {
                self.key_fits(&Type::Int, &at, index.span);
                item.as_ref().clone()
            }
            Type::Array(item, size) => {
                self.key_fits(&Type::Int, &at, index.span);
                self.array_index_in_range(index, *size);
                item.as_ref().clone()
            }
            Type::Str => {
                self.key_fits(&Type::Int, &at, index.span);
                Type::Str
            }
            Type::Bytes => {
                self.key_fits(&Type::Int, &at, index.span);
                Type::Int
            }
            Type::Tuple(items) => self.tuple_item(items, index, &at),
            Type::Dict(key, item) => {
                self.key_fits(key, &at, index.span);
                item.as_ref().clone()
            }
            Type::Table(item) => {
                self.key_fits(&Type::Id(item.clone()), &at, index.span);
                item.as_ref().clone()
            }
            Type::Named(name) if name == "Args" => {
                self.key_fits(&Type::Int, &at, index.span);
                Type::Str
            }
            Type::Named(name) | Type::Generic(name, _) => {
                if let Some((key, _)) = self.checker.program.method(name, "[]") {
                    return self.call_operator(&ty, &key, &at, index.span);
                }
                // With only the `mut` form, reaching an item takes a `mut` name.
                if let Some((key, _)) = self.checker.program.method(name, "[]mut") {
                    let what = format!("`{name}` has only the `ref` form of `def []`, so index a mut name");
                    self.mut_place(object, &what);
                    return self.call_operator(&ty, &key, &at, index.span);
                }
                let help = self.not_indexed_help(&ty, name, (object, index));
                self.error(Diagnostic::new(format!("`{name}` can't be indexed"), span).with_help(help));
                Type::Unknown
            }
            other => {
                let help = match other {
                    Type::Set(_) => {
                        "a set has no order: check for an item with `item in items`, or index `sorted(items)`"
                    }
                    Type::Iterator(..) => "make a list of it first, as `list(items)[0]`",
                    _ => "index a list, str, dict, tuple or array, as `items[0]`",
                };
                let message = format!("{} can't be indexed", article(&other.kind()));
                self.error(Diagnostic::new(message, span).with_help(help));
                Type::Unknown
            }
        }
    }

    /// Checks an index or key fits what's indexed: an int for a list, a key for a dict.
    fn key_fits(&mut self, expected: &Type, actual: &Type, span: Span) {
        if self.checker.fits(expected, actual) {
            return;
        }
        if matches!(actual, Type::Result(..)) {
            self.error(unhandled_result(span));
            return;
        }
        let message = match expected {
            Type::Int => format!("an index must be an int, not {}", article(&actual.kind())),
            other => format!("this is looked up by {}, not {}", a(other), a(actual)),
        };
        self.error(Diagnostic::new(message, span).with_help(convert_help(expected, actual)));
    }

    /// `slots[20]` on an `array[Item?, 20]`: a position written as a number has to be inside
    /// the array, counting from the end when it's below 0 as for a list.
    fn array_index_in_range(&mut self, index: &Expr, size: u64) {
        let written = match &index.kind {
            ExprKind::Int(n) => *n,
            ExprKind::Unary { op: UnaryOp::Neg, expr } => match expr.kind {
                ExprKind::Int(n) => n.saturating_neg(),
                _ => return,
            },
            _ => return,
        };
        let size_signed = i64::try_from(size).unwrap_or(i64::MAX);
        if written < size_signed && written >= -size_signed {
            return;
        }
        let last = size - 1;
        self.error(
            Diagnostic::new(format!("this array has {size} items, so there's no item {written}"), index.span)
                .with_help(format!("its items are 0 to {last}: write one of those, or `-1` for the last")),
        );
    }

    /// `pair[0]`: the item's type. The index has to be written as a number, unless every
    /// item has the same type.
    fn tuple_item(&mut self, items: &[Type], index: &Expr, given: &Type) -> Type {
        let at = match index.kind {
            ExprKind::Int(at) => usize::try_from(at).ok(),
            _ => None,
        };
        if let Some(item) = at.and_then(|at| items.get(at)) {
            return item.clone();
        }
        if at.is_some() {
            let message =
                format!("this tuple has {} items, so there's no item {}", items.len(), at.unwrap_or(0));
            let help = format!("its items are 0 to {}: write one of those", items.len().saturating_sub(1));
            self.error(Diagnostic::new(message, index.span).with_help(help));
            return Type::Unknown;
        }
        if let Some(joined) = self.checker.join_all(items) {
            self.key_fits(&Type::Int, given, index.span);
            return joined;
        }
        self.error(
            Diagnostic::new(
                "a tuple whose items have different types needs its index written as a number",
                index.span,
            )
            .with_help("write it like `pair[0]`, or unpack it: `first, second = pair`"),
        );
        Type::Unknown
    }

    pub(crate) fn slice(
        &mut self,
        object: &Expr,
        start: Option<&Expr>,
        end: Option<&Expr>,
        span: Span,
    ) -> Type {
        let ty = self.expr(object);
        for bound in start.into_iter().chain(end) {
            let at = self.expr(bound);
            if matches!(at, Type::Result(..)) {
                self.error(crate::messages::unhandled(bound, Some(&at)));
            } else if !self.checker.fits(&Type::Int, &at) {
                let message = format!("a slice position must be an int, not {}", article(&at.kind()));
                self.error(Diagnostic::new(message, bound.span).with_help(convert_help(&Type::Int, &at)));
            }
        }
        match ty {
            Type::List(_) | Type::Str | Type::Bytes | Type::Unknown => ty,
            Type::Tuple(items) => self.tuple_slice(&items, start, end, span),
            Type::Result(..) => {
                self.error(crate::messages::result_used(object, &ty));
                Type::Unknown
            }
            other => {
                let help = match &other {
                    Type::Array(..) => "make a list of it first, as `list(items)[1:3]`",
                    Type::Named(name) if name == "Args" => "make a list of it first, as `list(args)[1:]`",
                    _ => "slice a list, str, bytes or tuple, as `items[1:3]`",
                };
                let message = format!("{} can't be sliced", article(&other.kind()));
                self.error(Diagnostic::new(message, span).with_help(help));
                Type::Unknown
            }
        }
    }

    /// `pair[1:]`: a shorter tuple. Its bounds have to be written as numbers, so its items'
    /// types are known.
    fn tuple_slice(&mut self, items: &[Type], start: Option<&Expr>, end: Option<&Expr>, span: Span) -> Type {
        let len = i64::try_from(items.len()).unwrap_or(i64::MAX);
        // A bound below 0 counts from the end, as in Python.
        let bound = |at: Option<&Expr>, default: usize| {
            let written = match at.map(|at| &at.kind) {
                None => return Some(default),
                Some(ExprKind::Int(n)) => *n,
                Some(ExprKind::Unary { op: UnaryOp::Neg, expr }) => match expr.kind {
                    ExprKind::Int(n) => n.checked_neg()?,
                    _ => return None,
                },
                Some(_) => return None,
            };
            let from_start = if written < 0 { written.saturating_add(len).max(0) } else { written.min(len) };
            usize::try_from(from_start).ok()
        };
        if let (Some(from), Some(to)) = (bound(start, 0), bound(end, items.len())) {
            return Type::Tuple(items.get(from..to.max(from)).unwrap_or_default().to_vec());
        }
        self.error(
            Diagnostic::new("a tuple's slice needs its positions written as numbers", span)
                .with_help("write it like `triple[1:]`"),
        );
        Type::Unknown
    }
}

/// How to turn `actual` into the `expected` index or key.
fn convert_help(expected: &Type, actual: &Type) -> String {
    match (expected, actual) {
        (other, Type::Optional(held)) if **held == *other => crate::messages::CHECK_FOR_NONE.to_owned(),
        (Type::Int, Type::Str | Type::LiteralStr) => {
            "read the text as a number, as `items[int.parse(text)?]`".to_string()
        }
        (Type::Int, Type::Float) => "turn it into an int, as `items[int(position)]`".to_string(),
        (Type::Str, Type::Int | Type::Float | Type::Sized(_)) => {
            "turn it into text, as `table[str(key)]`".to_string()
        }
        (Type::Int, Type::Tuple(_)) => "index one at a time, as `rows[0][1]`".to_string(),
        (Type::Int, _) => "write an int, as `items[0]`".to_string(),
        (other, _) => format!("look it up by {}", a(other)),
    }
}
