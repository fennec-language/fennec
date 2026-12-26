//! `sum`: numbers need nothing, and any other type with a `+` passes a start, because only
//! the program knows what its zero is.

use fennec_syntax::{Arg, BinOp, Diagnostic, ExprKind, Span};

use crate::function::FnCx;
use crate::generic::show;
use crate::program::TypeKind;
use crate::types::Type;

/// A call to `sum`, for checking its items once their type is known.
pub(crate) struct SumCall {
    item: Type,
    /// What the items are in: a list of floats is summed by `math.fixed_sum`.
    items_in: Type,
    /// Whether it's a sum over `parallel(...)`, which adds its rounds' partials in a fixed tree of
    /// its own.
    over_parallel: bool,
    has_start: bool,
    /// The first argument as it's written, if it's short enough to repeat in a message.
    items: String,
    span: Span,
}

impl FnCx<'_> {
    pub(crate) fn sum(&mut self, args: &[Arg], plain: &[(Type, Span)], span: Span) -> Type {
        let Some((items, at)) = plain.first() else { return Type::Unknown };
        // A start is passed by name, like any parameter with a default.
        let unnamed = args.iter().filter(|arg| arg.name.is_none()).nth(1);
        if let Some(start) = unnamed {
            let at = start.value.span;
            self.error(
                Diagnostic::new("`sum`'s start is passed by name", at)
                    .with_help("write `start=...`")
                    .with_fix(Span { start: at.start, end: at.start }, "start="),
            );
        }
        let item = self.item_type(items, *at);
        // A number written out as the start of a sum of sized numbers takes their size, a negated
        // one too, as `start=-1` for `i8`s.
        let sized_start =
            match (self.checker.settled(&item), args.iter().find(|arg| arg.name.as_deref() == Some("start")))
            {
                (Type::Sized(_) | Type::Float, Some(start))
                    if crate::expect::number_literal(&start.value) =>
                {
                    Some((self.expr_as(&start.value, &item), start.value.span))
                }
                _ => None,
            };
        let start = sized_start.as_ref().or_else(|| plain.get(1));
        let start_fits = start.is_none_or(|(start, _)| self.checker.fits(&item, start));
        let written = match args.first().map(|arg| &arg.value.kind) {
            Some(ExprKind::Name(name)) => name.clone(),
            _ => "...".to_owned(),
        };
        let over_parallel = args.first().is_some_and(|arg| over_parallel(&arg.value));
        let call = SumCall {
            item: item.clone(),
            items_in: items.clone(),
            over_parallel,
            has_start: start.is_some(),
            items: written,
            span,
        };
        if self.checker.settled(&item).is_known() {
            // Told once: what's done with a sum that can't be made is told of nothing more.
            if !self.check_sum(&call) {
                return Type::Unknown;
            }
        } else {
            self.pending_sums.push(call);
        }
        if let (Some((start, at)), false) = (start, start_fits) {
            let expected = self.checker.settled(&item);
            self.mismatched("`sum`'s start", &expected, start, *at);
        }
        item
    }

    /// Checks the sums left until the end of the function's check.
    pub(crate) fn check_pending_sums(&mut self) {
        for call in std::mem::take(&mut self.pending_sums) {
            if self.checker.settled(&call.item).is_known() {
                self.check_sum(&call);
            }
        }
    }

    /// Whether the items add up to a value of their type.
    fn check_sum(&mut self, call: &SumCall) -> bool {
        let item = self.checker.settled(&call.item);
        if !self.sum_adds(&item, call) {
            return false;
        }
        // A list of floats adds in `math.fixed_sum`'s order, written in Fennec, as a sum one item
        // at a time does when built.
        if item == Type::Float
            && !call.over_parallel
            && matches!(self.checker.settled(&call.items_in), Type::List(held) if *held == Type::Float)
        {
            self.checker.std_calls.insert((call.span.start, call.span.end), "math.fixed_sum".to_owned());
        }
        if call.has_start {
            return true;
        }
        match item {
            Type::Int => {}
            // What runs a program doesn't know types, so it's told an empty list starts at 0.0.
            Type::Float => {
                self.checker.float_sums.insert((call.span.start, call.span.end));
            }
            // Numbers of a size start at that size's zero, written in the same way.
            Type::Sized(num) => {
                self.checker.sized_sums.insert((call.span.start, call.span.end), num.range().is_none());
            }
            other => {
                let start = self.start_hint(&other);
                let message =
                    format!("`sum` of `{other}` needs a starting value: sum({}, start={start})", call.items);
                self.error(Diagnostic::new(message, call.span));
            }
        }
        true
    }

    /// Whether the items can be added with `+`, which has to give back another item.
    fn sum_adds(&mut self, item: &Type, call: &SumCall) -> bool {
        let span = call.span;
        if let Type::Optional(_) = item {
            let message = "`sum` adds its items with `+`, but an item might be None";
            let help = format!(
                "leave the Nones out first, as `sum(item for item in {} if item is not None)`",
                call.items
            );
            self.error(Diagnostic::new(message, span).with_help(help));
            return false;
        }
        let has_plus = match item {
            Type::Int | Type::Float | Type::Sized(_) | Type::Str | Type::Bytes | Type::List(_) => true,
            Type::Param(name) => self.bound_method(name, "+").is_some(),
            other => {
                other.method_owner().is_some_and(|owner| self.checker.program.method(owner, "+").is_some())
            }
        };
        if !has_plus {
            self.error(no_plus(item, span));
            return false;
        }
        let total = self.binary(BinOp::Add, item, item, span, (span, span));
        if self.checker.fits(item, &total) {
            return true;
        }
        let message =
            format!("`sum` needs `+` to give back {}, but `{item}`'s gives {}", show(item), show(&total));
        self.error(Diagnostic::new(message, span));
        false
    }

    /// A start to suggest. Whether zero is the right value is for the program to say.
    fn start_hint(&mut self, item: &Type) -> String {
        let Some(name) = item.type_name().map(str::to_owned) else {
            let start = match item {
                Type::Str => "\"\"",
                Type::List(_) => "[]",
                _ => "...",
            };
            return start.to_owned();
        };
        if name == "Duration" {
            return "0s".to_owned();
        }
        let Some(info) = self.checker.program.type_info(&name) else { return "...".to_owned() };
        if info.kind != TypeKind::Struct {
            return "...".to_owned();
        }
        let required: Vec<String> = info
            .def
            .fields
            .iter()
            .filter(|field| field.default.is_none())
            .map(|field| field.name.clone())
            .collect();
        let fields: Vec<String> = required
            .iter()
            .map(|field| {
                let zero = match self.checker.field_type(&name, None, field) {
                    Type::Int => "0",
                    Type::Float => "0.0",
                    Type::Str => "\"\"",
                    _ => "...",
                };
                format!("{field}={zero}")
            })
            .collect();
        format!("{name}({})", fields.join(", "))
    }
}

fn no_plus(item: &Type, span: Span) -> Diagnostic {
    let written = format!("`{item}`");
    match item {
        Type::Param(_) => Diagnostic::new(format!("`sum` adds with `+`, but {written} has no `def +`"), span)
            .with_help(format!("give {written} an interface with `def +(self, other: Self) -> Self`")),
        other if other.type_name().is_some() => {
            Diagnostic::new(format!("`sum` adds with `+`, but {written} has no `def +`"), span)
                .with_help(format!("add `def +(self, other: {item}) -> {item}` to {written}"))
        }
        Type::Bool => Diagnostic::new("`sum` adds with `+`, but `bool` has no `+`", span)
            .with_help("count the ones that are true, as `sum(1 for each in answers if each)`"),
        _ => Diagnostic::new(format!("`sum` adds with `+`, but {written} has no `+`"), span),
    }
}

/// Whether a sum's items come from `parallel(...)`, as such or through a comprehension over it.
fn over_parallel(items: &fennec_syntax::Expr) -> bool {
    // A `with` source's `parallel`, written into its caller as its own (`sight::outer`), is too.
    let called = |expr: &fennec_syntax::Expr| matches!(&expr.kind, ExprKind::Call { callee, .. } if matches!(&callee.kind, ExprKind::Name(name) if fennec_syntax::sight::outer(name).unwrap_or(name) == "parallel"));
    match &items.kind {
        ExprKind::Comprehension { iter, .. } => called(iter),
        _ => called(items),
    }
}
