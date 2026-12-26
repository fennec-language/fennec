//! Checking expressions and working out their types: names, operators, fields, indexing,
//! comprehensions, arrow functions, `?` and `else`.

use fennec_syntax::{BinOp, CompKind, Diagnostic, Edit, Expr, ExprKind, FStrPart, Span, StmtKind, UnaryOp};

use crate::builtins;
use crate::function::FnCx;
use crate::infer::Hole;
use crate::messages::{Inside, bad_spec, describe, might_be_none, unhandled_result, unknown_name};
use crate::parallel::Rounds;
use crate::program::TypeKind;
use crate::stmt::path;
use crate::types::{Type, a, article};

/// What `module.name` means, when `module` is an imported module.
pub(crate) enum Member {
    /// The name to look up instead, like `json.loads` or `Path`.
    Name(String),
    /// The module has nothing by that name, which has been reported.
    Missing,
}

/// What a `t"..."` whose values have no one type is told, before their types.
const TEMPLATE_MIXES: &str = "this t-string mixes";

impl FnCx<'_> {
    /// An expression's type, recorded for the typed tree.
    pub(crate) fn expr(&mut self, expr: &Expr) -> Type {
        let expected = self.expecting.take();
        // A `LiteralStr` is one only where one is asked for: used for anything else, like
        // `name = literal`, it's a `str`.
        let literal = expected.as_ref().is_some_and(|expected| self.checker.settled(expected).has_literal());
        let ty = match expected {
            Some(expected) if self.arrow_of_several(expr, &expected) => Type::Unknown,
            Some(expected) => self.expected_kind(expr, &expected),
            None => self.expr_kind(expr),
        };
        let ty = self.checker.settled(&ty);
        let ty = if literal { ty } else { ty.without_literal() };
        // A source called outside a `with` is said to be once, and what it lends is taken to be
        // what's there, so `conn.write(...)` after `conn = net.connect(...)?` says nothing more.
        let ty = match crate::lend::lent(&ty) {
            Some(lent)
                if matches!(expr.kind, ExprKind::Call { .. } | ExprKind::Try { .. })
                    && !self.with_values.contains(&(expr.span.start, expr.span.end)) =>
            {
                let lent = lent.clone();
                self.source_outside_with(expr, &ty);
                lent
            }
            _ => ty,
        };
        self.record(expr.span, &ty);
        // An empty list is one still to be worked out itself, not one that's read.
        if matches!(expr.kind, ExprKind::Name(_) | ExprKind::Attr { .. } | ExprKind::Index { .. }) {
            self.checker.note_read(&ty);
        }
        ty
    }

    pub(crate) fn expr_kind(&mut self, expr: &Expr) -> Type {
        let span = expr.span;
        match &expr.kind {
            ExprKind::Int(_) => Type::Int,
            ExprKind::Float(_) => Type::Float,
            ExprKind::Duration(_) => Type::named("Duration"),
            ExprKind::Bytes(_) => Type::Bytes,
            ExprKind::Folder(_) => Type::named("EmbeddedFolder"),
            ExprKind::Str(_) => Type::Str,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::None => Type::None,
            ExprKind::FStr(_)
            | ExprKind::List(_)
            | ExprKind::Set(_)
            | ExprKind::Tuple(_)
            | ExprKind::Dict(_)
            | ExprKind::Comprehension { .. } => self.written_out(expr),
            ExprKind::Name(name) => self.name(name, span),
            ExprKind::Variant(name) => self.dotted_case(name, span, &[], span),
            ExprKind::Unary { op, expr: inner } => self.unary(*op, inner, span),
            ExprKind::Binary { op: BinOp::And, lhs, rhs } if self.types_in_angles(lhs, rhs) => Type::Unknown,
            ExprKind::Binary { op: op @ (BinOp::And | BinOp::Or), lhs, rhs } => {
                let left = self.expr(lhs);
                if *op == BinOp::Or && self.default_with_or((&left, lhs), rhs) {
                    return Type::Unknown;
                }
                self.is_condition(&left, lhs, op.symbol());
                self.track(lhs);
                let before = self.snapshot();
                let shown = self.shown_by(lhs, *op == BinOp::And);
                self.learn(&shown);
                let mark = self.ended.len();
                self.condition(rhs, op.symbol());
                self.right_side_ended(span, mark);
                self.come_back(&before, mark);
                Type::Bool
            }
            ExprKind::Binary { op: op @ (BinOp::Eq | BinOp::NotEq), lhs, rhs } => {
                let (left, right) = self.compared(lhs, rhs);
                if self.needs_a_value("this compares", lhs) {
                    return Type::Bool;
                }
                if *op == BinOp::NotEq && left == Type::Float {
                    self.not_a_nan_test(lhs, rhs, span);
                }
                self.binary(*op, &left, &right, span, (lhs.span, rhs.span))
            }
            ExprKind::Binary { op: op @ (BinOp::Is | BinOp::IsNot), lhs, rhs } => {
                self.is_test(*op, lhs, rhs, span)
            }
            ExprKind::Binary { op: op @ (BinOp::In | BinOp::NotIn), lhs, rhs } => {
                let (left, right) = self.contained(lhs, rhs);
                self.binary(*op, &left, &right, span, (lhs.span, rhs.span))
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let (left, right) = self.operator_operands(*op, lhs, rhs);
                self.note_shift(*op, lhs, span);
                if let Some(joined) = self.text_joined(*op, (lhs, &left), (rhs, &right), span) {
                    self.error(joined);
                    return Type::Unknown;
                }
                self.binary(*op, &left, &right, span, (lhs.span, rhs.span))
            }
            ExprKind::Cond { then, cond, otherwise } => self.cond_value((then, cond, otherwise), None, span),
            ExprKind::Else { value, default, except } => self.else_value(value, default, *except, span),
            ExprKind::Try { value, context } => self.try_value(value, context.as_deref(), span),
            ExprKind::Call { callee, args } => self.call(callee, args, span),
            ExprKind::Attr { object, name, optional } => {
                let ty = self.read_attr(object, name, *optional, span);
                self.known_in_place(expr).unwrap_or(ty)
            }
            ExprKind::Index { object, index } => {
                let ty = self.index(object, index, span);
                self.known_in_place(expr).unwrap_or(ty)
            }
            ExprKind::Slice { object, start, end } => {
                self.slice(object, start.as_deref(), end.as_deref(), span)
            }
            ExprKind::Lambda { params, body } => self.lambda(params, body, (&[], None), span),
            ExprKind::Match { subject, arms } => self.match_expr(subject, arms, span, None),
        }
    }

    /// `shape is Circle`, `seen is None` and `None is seen`.
    fn is_test(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, span: Span) -> Type {
        if let ExprKind::Name(written) = &rhs.kind
            && let Some(member) = self.member_named(written, rhs.span)
        {
            return self.is_member(lhs, member, rhs.span);
        }
        if let Some(case) = self.case_written(rhs) {
            return self.is_case(op, (lhs, rhs, &case), span);
        }
        if let Some(refused) = self.is_generic(lhs, rhs) {
            self.expr(lhs);
            self.error(refused);
            return Type::Bool;
        }
        if op == BinOp::Is && self.names_what_it_holds(lhs, rhs, false) {
            return Type::Bool;
        }
        // `work is None` reads only whether there's a function, so it calls none.
        let tested = match (&lhs.kind, &rhs.kind) {
            (ExprKind::Name(_), ExprKind::None) => Some(lhs.span),
            (ExprKind::None, ExprKind::Name(_)) => Some(rhs.span),
            _ => None,
        };
        let outer = self.direct_read;
        if let Some(tested) = tested {
            self.direct_read = Some((tested.start, tested.end));
        }
        let reported = self.reported;
        self.operator_operands(op, lhs, rhs);
        self.direct_read = outer;
        if self.reported == reported {
            self.is_with_none(op, lhs, rhs, span);
        }
        Type::Bool
    }

    /// `shape is Box` or `shape is Box[int]`, where a `Box` takes types in brackets: `is` can't ask
    /// for one yet, and a `match` can, but for a built-in type.
    fn is_generic(&self, lhs: &Expr, rhs: &Expr) -> Option<Diagnostic> {
        let name = match &rhs.kind {
            ExprKind::Name(name) => name,
            ExprKind::Index { object, .. } => match &object.kind {
                ExprKind::Name(name) => name,
                _ => return None,
            },
            _ => return None,
        };
        if self.lookup(name).is_some() {
            return None;
        }
        let asked = fennec_syntax::short_text(lhs).unwrap_or_else(|| "value".to_owned());
        let help = if self.checker.program.type_info(name).is_some_and(|info| !info.def.generics.is_empty()) {
            format!("ask with `match {asked}:` and `case {name}():`")
        } else if matches!(name.as_str(), "list" | "dict" | "set") {
            format!("ask about the union's other types, as `{asked} is not int` where the rest is an int")
        } else {
            return None;
        };
        let message =
            format!("`is` can't ask for a type that takes types in brackets, as `{name}` does, yet");
        Some(Diagnostic::new(message, rhs.span).with_help(help))
    }

    /// `queue.pop() is item`, or `is (first, last)` or `is Pos(x, y)`, written to give what's there a
    /// name, which `is` doesn't: says what does, and whether it was that. The names go on holding
    /// something, so that what reads them below isn't refused too.
    pub(crate) fn names_what_it_holds(&mut self, lhs: &Expr, rhs: &Expr, in_while: bool) -> bool {
        let mut names = Vec::new();
        if !names_given(rhs, &mut names) {
            return false;
        }
        names.retain(|(name, _)| self.lookup(name).is_none());
        let value = fennec_syntax::short_text(lhs).unwrap_or_else(|| "...".to_owned());
        // `spots.pop() is spot` names one of `spots`, where `maybe is mayb` is a slip.
        let one_of_them = |like: &str| {
            path(lhs).is_none()
                && value.split(|c: char| !c.is_alphanumeric() && c != '_').any(|word| word == like)
        };
        let slip = |(name, at): &(String, Span)| {
            let dropped = name.starts_with(&format!("_{}", fennec_syntax::visit::HIDDEN));
            !dropped
                && (unknown_name(name, *at).help.is_some()
                    || self.similar_name(name).is_some_and(|like| !one_of_them(&like)))
        };
        if names.is_empty() || names.iter().any(slip) {
            return false;
        }
        let asked = self.peek_type(lhs);
        let may_be_none = matches!(self.checker.settled(&asked), Type::Optional(_));
        let by_type = matches!(rhs.kind, ExprKind::Call { .. });
        if !may_be_none && !by_type {
            return false;
        }
        self.expr(lhs);
        let given = match &rhs.kind {
            ExprKind::Tuple(items) => items.iter().map(names_shown).collect::<Vec<_>>().join(", "),
            _ => names_shown(rhs),
        };
        let help = if by_type {
            format!("ask with `match {value}:` and `case {given}:`")
        } else if in_while {
            format!("write `while True:`, with `{given} = {value} else break` as its first line")
        } else if matches!(rhs.kind, ExprKind::Name(_)) && path(lhs).is_some() {
            format!("ask `{value} is not None`, and read `{value}` itself after it")
        } else if matches!(rhs.kind, ExprKind::Name(_)) {
            format!("write `{given} = {value}` on a line above, and ask `{given} is not None`")
        } else {
            format!(
                "write `found = {value}` on a line above, ask `found is not None`, and then `{given} = found`"
            )
        };
        let message = "`is` asks whether something is None, or which type it is, and gives nothing a name";
        self.error(Diagnostic::new(message, rhs.span).with_help(help));
        for (name, at) in names {
            self.declare(&name, Type::Unknown, true, at);
        }
        true
    }

    /// The enum's case `expr` names, as `.Free`, `Seat.Free` or `.Taken(by)` do.
    fn case_written(&self, expr: &Expr) -> Option<String> {
        match &expr.kind {
            ExprKind::Variant(name) => Some(name.clone()),
            ExprKind::Attr { object, name, .. } => {
                let ExprKind::Name(owner) = &object.kind else { return None };
                let info = self.checker.program.type_info(owner)?;
                info.def.cases.iter().any(|case| case.name == *name).then(|| name.clone())
            }
            ExprKind::Call { callee, .. } => self.case_written(callee),
            _ => None,
        }
    }

    /// Whether `value` is one written out or a name in sight, which `==` can compare a case with, and
    /// not a new name for what the case holds.
    fn is_written_out(&self, value: &Expr) -> bool {
        match &value.kind {
            ExprKind::Name(name) => self.lookup(name).is_some(),
            _ => fennec_syntax::short_text(value).is_some(),
        }
    }

    /// What a `case` would write for what `case` holds, as `(by)` in `seat is .Taken(by)`. The names
    /// it gives, however far inside, are declared, so what reads them below isn't refused too.
    fn names_held(&mut self, case: &Expr) -> String {
        let ExprKind::Call { args, .. } = &case.kind else { return String::new() };
        let mut called = Vec::new();
        let mut names = Vec::new();
        fennec_syntax::read::in_expr(case, &mut |expr| match &expr.kind {
            ExprKind::Call { callee, .. } => called.push(callee.span),
            ExprKind::Name(name) => names.push((name, expr.span)),
            _ => {}
        });
        for (name, at) in names {
            if !called.contains(&at) && self.lookup(name).is_none() {
                self.declare(name, Type::Unknown, true, at);
            }
        }
        let written: Option<Vec<String>> = args
            .iter()
            .map(|arg| fennec_syntax::short_text(&arg.value).filter(|_| arg.name.is_none()))
            .collect();
        match written {
            Some(written) if written.is_empty() => String::new(),
            Some(written) => format!("({})", written.join(", ")),
            None => "(...)".to_owned(),
        }
    }

    /// `seat is .Free`, refused: `==` asks that, and a `match` where the case holds something.
    fn is_case(&mut self, op: BinOp, (lhs, rhs, case): (&Expr, &Expr, &str), span: Span) -> Type {
        let asked = self.expr(lhs);
        let asked = self.checker.settled(&asked).without_none();
        let owners = match asked.clone() {
            Type::Named(owner) | Type::Generic(owner, _) => vec![owner],
            // Of several errors, the one the case is written with.
            Type::Errors(owners) => match owner_written(rhs) {
                Some(owner) => vec![owner.to_owned()],
                None => owners,
            },
            _ => Vec::new(),
        };
        // Of a type that isn't known, because of a mistake before this one, what's written says it.
        let guessed = owners.is_empty() && matches!(&rhs.kind, ExprKind::Call { .. });
        let holds = guessed
            || owners.iter().any(|owner| {
                let mut cases =
                    self.checker.program.type_info(owner).into_iter().flat_map(|info| &info.def.cases);
                cases.any(|known| known.name == case && !known.fields.is_empty())
            });
        let written = |expr: &Expr| match &expr.kind {
            ExprKind::Variant(name) => format!(".{name}"),
            ExprKind::Call { .. } if self.case_written(expr).is_some() => {
                fennec_syntax::short_text(expr).unwrap_or_else(|| format!(".{case}(...)"))
            }
            _ => fennec_syntax::short_text(expr).unwrap_or_else(|| "value".to_owned()),
        };
        let whole = matches!(&rhs.kind, ExprKind::Call { args, .. }
            if !args.is_empty() && args.iter().all(|arg| self.is_written_out(&arg.value)));
        let help = if holds && !whole {
            // Several errors may each have a case of that name, so theirs is written with its type.
            let owner = owner_written(rhs).filter(|_| matches!(asked, Type::Errors(_))).unwrap_or_default();
            format!("ask with `match {}:` and `case {owner}.{case}{}:`", written(lhs), self.names_held(rhs))
        } else {
            let equal = if op == BinOp::Is { "==" } else { "!=" };
            format!("write `{} {equal} {}`", written(lhs), written(rhs))
        };
        let message = format!("`{}` asks which type something is, and `{case}` is a case", op.symbol());
        self.error(Diagnostic::new(message, span).with_help(help));
        Type::Bool
    }

    /// Reports an `is` that asks neither whether something is None nor which of a union's types it
    /// is: `count is total`, which only `==` answers.
    fn is_with_none(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, span: Span) {
        let asked = match (&lhs.kind, &rhs.kind) {
            (_, ExprKind::None) => lhs,
            (ExprKind::None, _) => rhs,
            _ => {
                let equal = if op == BinOp::Is { "==" } else { "!=" };
                let message =
                    format!("`{}` asks whether something is None, or which type it is", op.symbol());
                let help = format!("compare two values with `{equal}`");
                self.error(Diagnostic::new(message, span).with_help(help));
                return;
            }
        };
        self.needs_a_value("this asks about", asked);
    }

    /// Reports a `value` that's a call giving back nothing, where `what` needs one, as "this list
    /// would hold" does, and says whether it was: there's nothing there to hold or compare.
    pub(crate) fn needs_a_value(&mut self, what: &str, value: &Expr) -> bool {
        let given = self.recorded(value.span).map(|ty| self.checker.settled(&ty));
        if given != Some(Type::Unit) {
            return false;
        }
        let message = format!("{what} nothing: what it calls gives back nothing");
        self.error(Diagnostic::new(message, value.span).with_help("call it on a line of its own"));
        true
    }

    /// An f-string, or a collection written out or built by a comprehension. A function by name in
    /// one is held as its function type, so another that takes and gives back the same can go where
    /// it is.
    fn written_out(&mut self, expr: &Expr) -> Type {
        let said = self.checker.diagnostics.len();
        let ty = self.written_out_kind(expr);
        if let ExprKind::Dict(pairs) = &expr.kind {
            self.keys_without_quotes(pairs, said);
        }
        let (what, parts): (&str, Vec<&Expr>) = match &expr.kind {
            ExprKind::List(items) => ("this list", items.iter().collect()),
            ExprKind::Set(items) => ("this set", items.iter().collect()),
            ExprKind::Tuple(items) => ("this tuple", items.iter().collect()),
            ExprKind::Dict(pairs) => {
                ("this dict", pairs.iter().flat_map(|(key, value)| [key, value]).collect())
            }
            ExprKind::Comprehension { elem, value, .. } => {
                ("this", std::iter::once(elem.as_ref()).chain(value.as_deref()).collect())
            }
            _ => ("", Vec::new()),
        };
        if parts.into_iter().any(|part| self.needs_a_value(&format!("{what} would hold"), part)) {
            return Type::Unknown;
        }
        let ty = self.checker.with_function_types(&ty);
        if let Some(problem) = self.checker.program.optional_inside(&self.checker.settled(&ty), expr.span) {
            // What it goes in would only say that it's no dict of what can't be missing.
            self.error(problem);
            return Type::Unknown;
        }
        ty
    }

    /// Has the keys of a dict that name nothing told of their quotes, as `{ada: 36}` is, written as
    /// JavaScript does. Only what was said since there were `said` mistakes is looked at.
    fn keys_without_quotes(&mut self, pairs: &[(Expr, Expr)], said: usize) {
        for problem in self.checker.diagnostics.iter_mut().skip(said) {
            let key = pairs.iter().map(|(key, _)| key).find(|key| key.span == problem.span);
            if let Some(ExprKind::Name(name)) = key.map(|key| &key.kind)
                && problem.help.as_ref().is_some_and(|help| help.starts_with("give it a value first"))
            {
                problem.help = Some(format!("a key that's text goes in quotes, as `{{\"{name}\": ...}}`"));
            }
        }
    }

    fn written_out_kind(&mut self, expr: &Expr) -> Type {
        let span = expr.span;
        match &expr.kind {
            ExprKind::FStr(parts) => {
                for part in parts {
                    if let FStrPart::Expr { expr, spec } = part {
                        let ty = self.expr(expr);
                        self.shown(&ty, "this f-string", expr.span);
                        if let Some(problem) = spec.as_deref().and_then(|spec| bad_spec(spec, &ty, expr.span))
                        {
                            self.error(problem);
                        }
                    }
                }
                Type::Str
            }
            ExprKind::List(items) => {
                let in_a_template = self.template_values.contains(&(span.start, span.end));
                let what = if in_a_template { TEMPLATE_MIXES } else { "this list mixes" };
                Type::list(self.join_items(items, span, Hole::EmptyList, what))
            }
            ExprKind::Set(items) => {
                Type::Set(Box::new(self.join_items(items, span, Hole::EmptySet, "this set mixes")))
            }
            ExprKind::Tuple(items) => Type::Tuple(items.iter().map(|item| self.expr(item)).collect()),
            ExprKind::Dict(pairs) => {
                let (keys, values): (Vec<Expr>, Vec<Expr>) = pairs.iter().cloned().unzip();
                let key = self.join_items(&keys, span, Hole::EmptyDictKeys, "this dict's keys mix");
                let value = self.join_items(&values, span, Hole::EmptyDict, "this dict's values mix");
                Type::Dict(Box::new(key), Box::new(value))
            }
            ExprKind::Comprehension { kind, elem, value, names, iter, cond } => {
                let parts = (elem.as_ref(), value.as_deref(), cond.as_deref());
                self.comprehension_value(*kind, parts, (names, iter), (None, None), span)
            }
            _ => Type::Unknown,
        }
    }

    /// A comprehension's type. Where its items go, if that's known, is `goes`: a dict's keys and
    /// values, or any other's items first.
    pub(crate) fn comprehension_value(
        &mut self,
        kind: CompKind,
        parts: (&Expr, Option<&Expr>, Option<&Expr>),
        (names, iter): (&[String], &Expr),
        goes: (Option<&Type>, Option<&Type>),
        span: Span,
    ) -> Type {
        let kept = kind == CompKind::Generator && !self.worked_out_here.contains(&(span.start, span.end));
        self.kept_generators += usize::from(kept);
        let failed_before = self.errors.len();
        let (elem, value) = self.comprehension(parts, (names, iter), goes, span, kept);
        self.kept_generators -= usize::from(kept);
        match kind {
            CompKind::List => Type::list(elem),
            CompKind::Generator => {
                // It fails as what it loops over does, and as each `?` inside it does, when it's
                // asked for an item. Each item may be a generator that can fail, or hold one,
                // which it can loop over: it fails as that does too.
                let mut failures = self.errors.get(failed_before..).unwrap_or_default().to_vec();
                let looped = self.recorded(iter.span).map(|ty| self.checker.settled(&ty));
                failures.extend(looped.iter().flat_map(Type::held_generator_failures).cloned());
                let failure = (!failures.is_empty()).then(|| self.joined(&failures, span, "fails with"));
                let shown = Type::iterator(elem.clone()).to_string();
                self.checker.generator_types.insert((span.start, span.end), shown);
                Type::generating(elem, failure)
            }
            CompKind::Set => Type::Set(Box::new(elem)),
            CompKind::Dict => Type::Dict(Box::new(elem), Box::new(value)),
        }
    }

    /// The type of the items of a list, set or dict written out: what they all fit, or a
    /// type still to be worked out when there are none.
    fn join_items(&mut self, items: &[Expr], span: Span, hole: Hole, what: &str) -> Type {
        let mut types: Vec<Type> = items.iter().map(|item| self.expr(item)).collect();
        if types.is_empty() {
            return self.checker.fresh(span, hole);
        }
        let items: Vec<&Expr> = items.iter().collect();
        self.whole_items(&items, &mut types);
        self.join_written(&items, &types, span, what)
    }

    /// `join_or_report` for values written out in `items`: one that can fail doesn't fit the
    /// others for that alone, so it's said there, and not as a value of another type.
    pub(crate) fn join_written(&mut self, items: &[&Expr], types: &[Type], span: Span, what: &str) -> Type {
        let failing =
            items.iter().zip(types).find(|(_, ty)| matches!(self.checker.settled(ty), Type::Result(..)));
        if let Some((item, ty)) = failing
            && self.checker.join_all(types).is_none()
        {
            let ty = self.checker.settled(ty);
            self.error(crate::messages::unhandled(item, Some(&ty)));
            return Type::Unknown;
        }
        self.join_or_report(types, span, what)
    }

    /// What the paths of a `match` or an `if` all give, each with the values `written` last on it:
    /// where some can fail and some can't, each that can is told where it's written.
    pub(crate) fn join_paths(
        &mut self,
        written: &[Vec<&Expr>],
        types: &[Type],
        span: Span,
        what: &str,
    ) -> Type {
        let fails = |ty: &Type| matches!(ty, Type::Result(..));
        let types: Vec<Type> = types.iter().map(|ty| self.checker.settled(ty)).collect();
        if self.checker.join_all(&types).is_some() || !types.iter().any(fails) {
            return self.join_or_report(&types, span, what);
        }
        for (values, ty) in written.iter().zip(&types).filter(|(_, ty)| fails(ty)) {
            for value in values {
                self.error(crate::messages::unhandled(value, Some(ty)));
            }
        }
        Type::Unknown
    }

    /// What values from several places all fit, or `Unknown` after reporting that they
    /// don't: "this list mixes an int and a str".
    pub(crate) fn join_or_report(&mut self, types: &[Type], span: Span, what: &str) -> Type {
        if let Some(joined) = self.checker.join_all(types) {
            return joined;
        }
        if types.iter().any(|ty| matches!(self.checker.settled(ty), Type::Result(..))) {
            self.error(unhandled_result(span));
            return Type::Unknown;
        }
        if self.types_refused > 0 {
            return Type::Unknown;
        }
        let mut kinds: Vec<String> = Vec::new();
        for ty in types {
            // A function is said as its type, `(int) -> int`, so two that don't mix read apart.
            let ty = match self.checker.settled(ty) {
                Type::Function(key) => {
                    self.checker.signature(&key).map_or(Type::Function(key), |signature| {
                        let params = signature.params.iter().map(|param| param.ty.clone()).collect();
                        Type::Arrow(params, Box::new(signature.returns))
                    })
                }
                other => other,
            };
            let kind = a(&ty);
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        let functions =
            types.iter().all(|ty| matches!(self.checker.settled(ty), Type::Function(_) | Type::Arrow(..)));
        let help = if kinds.iter().all(|kind| kind == "an int" || kind == "a float") {
            "ints and floats don't mix: convert the int with `float(...)`"
        } else if types.iter().all(|ty| matches!(self.checker.settled(ty), Type::Generic(..))) {
            "write the type they go in, as `boxes: list[Box[int?]] = [...]` says, and each is built as one of it"
        } else if functions {
            "functions held together take and give back the same, with no type parameters or `ref` parameter: wrap one that doesn't in an arrow that does, and calls it"
        } else {
            "a value has one type: convert one side, as `str(count)` or `int.parse(text)?`, or make an enum with a case for each"
        };
        let help = self.union_of_items(types, what).unwrap_or_else(|| help.to_owned());
        self.error(Diagnostic::new(format!("{what} {}", kinds.join(" and ")), span).with_help(help));
        Type::Unknown
    }

    /// The type to write for a collection of several types, as `row: dict[str, bool | int]`, when
    /// each can be one of a union's. Numbers are converted instead, and so is one side of an `if`.
    fn union_of_items(&self, types: &[Type], what: &str) -> Option<String> {
        let (named, before) = match what {
            "this list mixes" => ("items", "list["),
            TEMPLATE_MIXES => ("query", "Template["),
            "this set mixes" => ("items", "set["),
            "this dict's values mix" => ("row", "dict[str, "),
            _ => return None,
        };
        let types: Vec<Type> = types.iter().map(|ty| self.checker.settled(ty).without_literal()).collect();
        let number = |ty: &Type| matches!(ty, Type::Int | Type::Float | Type::Sized(_));
        let plain = |ty: &Type| number(ty) || matches!(ty, Type::Bool | Type::Str | Type::Named(_));
        if types.iter().all(number) || !types.iter().all(plain) {
            return None;
        }
        let mut written: Vec<String> = types.iter().map(ToString::to_string).collect();
        written.sort();
        written.dedup();
        Some(format!(
            "a value has one type: say each one it may hold, as `{named}: {before}{}] = ...`, or convert one side, as `str(count)`",
            written.join(" | ")
        ))
    }

    /// A name that doesn't exist, and what was probably meant if there's nothing else to say.
    pub(crate) fn unknown(&self, name: &str, span: Span) -> Diagnostic {
        if let Some(problem) = self.missing_capability(name, span) {
            return problem;
        }
        if let Some(problem) = self.newcomer_name(name, span) {
            return problem;
        }
        if self.generics.iter().any(|generic| generic.name == name) {
            return Diagnostic::new(
                format!("`{name}` could be any type, so nothing here can make one"),
                span,
            )
            .with_help(format!("take one, or a function that makes one, as `make: () -> {name}`"));
        }
        let mut problem = unknown_name(name, span);
        if problem.help.is_none()
            && let Some(owner) = self.owner_of_case(name)
        {
            return problem.with_help(format!("a case of `{owner}` is written with a dot: `.{name}`"));
        }
        // One a std module written in Fennec exports, imported to be used.
        if problem.help.is_none()
            && let [first, ..] = self.std_exporters(name, span).as_slice()
        {
            let modules = self.std_exporters(name, span).join(" or std.");
            problem = problem
                .with_help(format!("import it from std.{modules}, like `from std.{first} import {name}`"));
        }
        match self.similar_name(name).filter(|_| problem.help.is_none()) {
            Some(similar) => problem.with_help(format!("did you mean `{similar}`?")),
            None if problem.help.is_none() => {
                let help = format!("give it a value first, as `{name} = ...`, or check the spelling");
                problem.with_help(match self.std_own(name, span) {
                    Some(owner) => format!("{help}: the `{name}` in {owner} is for its own code only"),
                    None => help,
                })
            }
            None => problem,
        }
    }

    /// The program's one enum or error with a case of this name, as `Open` is written for `.Open`.
    fn owner_of_case(&self, name: &str) -> Option<&str> {
        let types = self.checker.program.types.iter().filter(|(_, info)| !info.prelude);
        let mut owners = types.filter(|(_, info)| info.def.cases.iter().any(|case| case.name == name));
        let (owner, _) = owners.next()?;
        owners.next().is_none().then_some(owner)
    }

    /// A function called above the one written inside this function by that name, or a name read in
    /// a function inside another above where the one around it writes it.
    fn written_below(&self, name: &str, span: Span) -> Option<Diagnostic> {
        let below = |(given, at): &&(String, Span)| given == name && at.start > span.start;
        if self.written.iter().any(|each| below(&each)) {
            let message = format!("`{name}` is called above the line that writes it");
            return Some(
                Diagnostic::new(message, span).with_help(format!("move `def {name}` above this line")),
            );
        }
        self.checker.around.iter().find(below)?;
        let message = format!("`{name}` is written below `{}`, which sees only what's above it", self.name);
        Some(Diagnostic::new(message, span).with_help(format!(
            "write it above `{}`: two functions that call each other go at the top of the file",
            self.name
        )))
    }

    /// A field or a method of the type whose method this is, named without its `self.`.
    fn of_self(&self, name: &str, span: Span) -> Option<Diagnostic> {
        let owner = self.checker.program.functions.get(&self.key)?.owner.as_deref()?;
        let is_field =
            self.checker.program.type_info(owner)?.def.fields.iter().any(|field| field.name == name);
        let is_method =
            || self.checker.program.method(owner, name).is_some_and(|(_, found)| found.def.takes_self());
        if !is_field && !is_method() {
            return None;
        }
        let what = if is_field { "field" } else { "method" };
        if self.lookup("self").is_none() {
            return Some(unknown_name(name, span).with_help(format!(
                "a {what} is one value's own, and `{}` has none: write `self` first in its parameters, then `self.{name}`, or give it a `{name}` of its own",
                self.name
            )));
        }
        let start = Span { start: span.start, end: span.start };
        Some(
            unknown_name(name, span)
                .with_help(format!("a {what} of `self`'s is written with it: `self.{name}`"))
                .with_fix(start, "self."),
        )
    }

    /// A name read above the line that gives it its value, or after the block one was given it in,
    /// or one a Python programmer reaches for that Fennec spells another way: what to write instead.
    fn newcomer_name(&self, name: &str, span: Span) -> Option<Diagnostic> {
        if let Some(problem) = self.written_below(name, span).or_else(|| self.of_self(name, span)) {
            return Some(problem);
        }
        if let Some((_, at)) = self.assigned.iter().find(|(given, at)| given == name && at.start > span.start)
        {
            return Some(
                Diagnostic::new(format!("`{name}` is used before it's given a value"), span)
                    .with_help(format!("give `{name}` its value above this line"))
                    .also_at_the(fennec_syntax::Also::GivenValue, *at),
            );
        }
        // One read in the line that gives it its value has none yet, in a block or not.
        if let Some((_, at)) = self.assigned.iter().find(|(given, at)| given == name && at.end <= span.start)
        {
            return Some(
                Diagnostic::new(
                    format!("`{name}` is given a value only inside a block that has ended"),
                    span,
                )
                .with_help(format!(
                    "give it one before the block, as `mut {name} = ...`, for the block to change"
                ))
                .also_at_the(fennec_syntax::Also::GivenValue, *at),
            );
        }
        let help = match name {
            // A method written without `self`, which reads it all the same.
            "self" => {
                let function = &self.name;
                let Some(owner) = self.checker.program.functions.get(&self.key)?.owner.clone() else {
                    return Some(unknown_name(name, span).with_help(format!(
                        "only a method has a `self`: write `def {function}` under a type's fields, with `self` first"
                    )));
                };
                return Some(Diagnostic::new(format!("`{function}` has no `self`"), span).with_help(format!(
                    "write `self` first among its parameters, as `def {function}(self, ...)`, to call it on {}",
                    crate::types::a_named(&owner)
                )));
            }
            "open" => {
                "files are reached through `fs: Fs` in `main`'s parameters, as `text = fs.read_text(path)?`; a database is `from std.sqlite import open`"
            }
            "input" => {
                "standard input comes through `stdin: Stdin` in `main`'s parameters, as `line = stdin.read_line()? else \"\"`"
            }
            "exit" => {
                "`main` gives the exit code: write `def main(...) -> int:` and `return 1`, or `fail` out of `main`"
            }
            "isinstance" => {
                "write `value is Circle`, which also narrows `value` to a `Circle` inside the `if`"
            }
            "type" => "write `value is int` to test what a value is",
            "dict" => {
                "write it out, as `{\"ada\": 36}`, or make one from pairs, as `{key: value for key, value in pairs}`: an empty one is `dict[str, int]()`"
            }
            "tuple" => {
                "a tuple is written with how many it holds, as `(first, second)`: a `list` holds any number"
            }
            "frozenset" => "a set is a value, so nothing else changes one that's kept: write `set(items)`",
            "fields" => {
                "a type's fields are gone over in a loop of their own, as `for field in fields(T):`, with `field.name` and `field.get(value)`. `T` is a type's name or a type parameter: one like `Box[int]` goes to a generic function as its `T`"
            }
            "del" => {
                "take one out with a method: `items.pop(at)` for a list, `names.discard(key)` for a dict"
            }
            _ => match crate::habits::function_help(name) {
                Some(help) => help,
                // `json.dumps(player)` in a file that doesn't import it.
                None if fennec_syntax::std_module(name).is_some() => {
                    return Some(
                        unknown_name(name, span)
                            .with_help(format!("import it at the top of the file: `from std import {name}`")),
                    );
                }
                None => return None,
            },
        };
        Some(unknown_name(name, span).with_help(help))
    }

    /// `print` or `console`, which a newcomer writes first: what to write instead, in the function
    /// it's written in. With a `Stdout` already in the signature, it's only a matter of using it.
    fn no_global_output(&self, name: &str, span: Span) -> Diagnostic {
        const WHY: &str = "a function reaches outside itself only through what's in its signature";
        let diagnostic = Diagnostic::new(format!("there's no global `{name}`"), span);
        if let Some(held) = self.name_holding(&Type::named("Stdout")) {
            let diagnostic = diagnostic.with_help(format!("{WHY}: write `{held}.print(...)`"));
            return if name == "print" {
                diagnostic.with_fix(span, format!("{held}.print"))
            } else {
                diagnostic
            };
        }
        let to_add = self.give_it("stdout: Stdout");
        diagnostic.with_help(format!("{WHY}, {to_add}, then `stdout.print(...)`"))
    }

    /// A capability read by its usual name, like `stdout` or `fs`, in a function that wasn't given
    /// it: how to give it one, or what it's called here when it has one under another name.
    fn missing_capability(&self, name: &str, span: Span) -> Option<Diagnostic> {
        let mut letters = name.chars();
        let first = letters.next()?;
        let ty: String = first.to_uppercase().chain(letters).collect();
        if !first.is_lowercase() || !crate::shared::is_capability(&ty) {
            return None;
        }
        let diagnostic = Diagnostic::new(format!("`{name}` doesn't exist"), span);
        if let Some(held) = self.name_holding(&Type::named(&ty)) {
            let help = format!("this function's `{ty}` is called `{held}`");
            return Some(diagnostic.with_help(help).with_fix(span, held));
        }
        let to_add = self.give_it(&format!("{name}: {ty}"));
        let kind = fennec_syntax::Kind::NotGiven { name: name.to_owned() };
        Some(diagnostic.with_help(format!("{}, {to_add}", crate::threading::NOT_GIVEN)).with_kind(kind))
    }

    /// How to give the function being checked a parameter, written as `param`: in `main`'s
    /// signature, beside what it already takes, after a test's name, or in a function's
    /// parameters and passed from `main`.
    fn give_it(&self, param: &str) -> String {
        let takes_some =
            self.checker.program.functions.get(&self.key).is_some_and(|main| !main.def.params.is_empty());
        if self.key == "main" && takes_some {
            format!("so add `{param}` to `main`'s parameters")
        } else if self.key == "main" {
            format!("so write `def main({param}):`")
        } else if self.in_a_test() {
            format!("so give this test a `({param})` after its name")
        } else {
            format!("so give `{}` a `{param}` parameter and pass it from `main`", self.key)
        }
    }

    /// The type of a name that's the function `key`, read at `span`. One with type parameters or a
    /// `ref` parameter, or a `with` source, is only called by its name: native code holds no one
    /// function for it, and a function's type, as `(int) -> int`, says none of these.
    fn function_read(&mut self, name: &str, key: String, span: Span) -> Type {
        let called = self.direct_read == Some((span.start, span.end));
        let signature = if called { None } else { self.checker.signature(&key) };
        let generic = signature.as_ref().is_some_and(|signature| !signature.generics.is_empty());
        let why = signature.and_then(|signature| {
            let by_modify = self.changer == Some((span.start, span.end));
            let changed = signature.params.iter().find(|param| param.is_mut && !by_modify);
            if generic {
                Some("has type parameters".to_owned())
            } else if crate::lend::is_source(&signature.returns) {
                Some("is a `with` source".to_owned())
            } else {
                changed.map(|param| format!("takes `ref {}`", param.name))
            }
        });
        let Some(why) = why else { return Type::Function(key) };
        let message = format!("`{name}` {why}, so it can't be held as a value");
        let help = if generic {
            format!(
                "write a function that calls `{name}` with a type of its own, or an arrow function where one is called right there, as `key=item => {name}(item)`"
            )
        } else {
            format!("call `{name}` by its name where it's needed, as `{name}(...)`")
        };
        self.error(Diagnostic::new(message, span).with_help(help));
        Type::Unknown
    }

    fn name(&mut self, name: &str, span: Span) -> Type {
        // A `with` source's own function or constant, written into its caller where something
        // there names it too, is the top-level one.
        let (name, outer) = match fennec_syntax::sight::outer(name) {
            Some(meant) => (meant, true),
            None => (name, false),
        };
        if outer {
            self.note_outer();
        }
        if !outer && let Some((ty, _)) = self.lookup(name) {
            self.note_function_read(name, span);
            self.note_generator_read(name, &ty, span);
            // A generator that can fail passes its failure up from where it's looped over, so only
            // the function that made it, and counts its failure, may loop over it: not one around
            // it, from a name that is one or that holds one in a list, a tuple or a struct.
            let settled = self.checker.settled(&ty);
            let maybe = !settled.is_known() || !settled.held_generator_failures().is_empty();
            if maybe && self.came_from_around(name) {
                self.no_failing_generator_here(name, &ty, span, false);
            }
            if let Some(declared) = self.optional_holding_nothing(name, &settled) {
                return declared;
            }
            return match settled {
                Type::Function(key) => self.function_read(name, key, span),
                _ => ty,
            };
        }
        if self.names_function(name) {
            return self.function_read(name, name.to_owned(), span);
        }
        if let Some(function) = self.std_function(name, span) {
            return self.function_read(name, function, span);
        }
        if let Some(constant) = self.named_constant(name, span)
            && let Some(ty) = self.checker.constant_type(&constant)
        {
            // One a check has asked about, as `if TITLE is not None:`, is what it was shown to be.
            let followed = self.followed_as(name);
            return if *followed == *name { ty } else { self.lookup(&followed).map_or(ty, |(ty, _)| ty) };
        }
        if name == "PI" {
            return Type::Float;
        }
        // A name an import that failed would have bound was reported at the import.
        if self.checker.program.imported_by(span, |imports| imports.failed.get(name)).is_some() {
            return Type::Unknown;
        }
        let modules = self.checker.program.modules_at(span);
        let problem = if let Some(module) = modules.get(name) {
            fennec_syntax::module_as_value(name, module, span)
        } else if let Some((path, module)) =
            modules.iter().find(|(path, _)| path.split_once('.').is_some_and(|(package, _)| package == name))
        {
            fennec_syntax::module_as_value(path, module, span)
        } else if modules.contains_key(&format!("std.{name}")) {
            fennec_syntax::short_module(name, span)
        } else if self.checker.program.is_type_name(name) {
            self.checker.program.type_as_value(name, span)
        } else if let Some(problem) = self.checker.program.name_for_types(name, span) {
            problem
        } else if builtins::is_builtin(name) || self.checker.program.imported(name, span).is_some() {
            Diagnostic::new(format!("`{name}` can only be called"), span)
                .with_help(format!("call it, like `{name}(...)`, or pass an arrow function that calls it"))
        } else if matches!(name, "print" | "console") {
            self.no_global_output(name, span)
        } else {
            self.unknown(name, span)
        };
        self.error(problem);
        Type::Unknown
    }

    /// For `json.loads` where `json` is an imported module, the name it means: a module
    /// function like `json.loads`, or a type like `Path`. A name the module doesn't have is
    /// reported here.
    pub(crate) fn module_member(&mut self, object: &Expr, name: &str, span: Span) -> Option<Member> {
        let written = fennec_syntax::dotted(object)?;
        let first = written.split('.').next().unwrap_or_default();
        // A module a `with` source names, written into its caller where something there names it
        // too, is the module.
        let alias = match fennec_syntax::sight::outer(first) {
            Some(meant) => {
                self.note_outer();
                written.replacen(first, meant, 1)
            }
            None if self.lookup(first).is_some() => return None,
            None => written.clone(),
        };
        let modules = self.checker.program.modules_at(span);
        let Some(&module) = modules.get(&alias) else {
            // `std.toml` after `import std.json`, which binds `std` but not `std.toml`.
            let path = format!("{alias}.{name}");
            let package = format!("{alias}.");
            if !modules.keys().any(|bound| bound.starts_with(&package)) {
                return None;
            }
            let problem = fennec_syntax::package_member(&path, modules.get(&path).copied(), span);
            self.error(problem);
            return Some(Member::Missing);
        };
        if let Err(problem) = fennec_syntax::std_member(module, name, span) {
            self.error(problem);
            return Some(Member::Missing);
        }
        let qualified = format!("{module}.{name}");
        if self.checker.program.functions.contains_key(&qualified)
            || self.checker.program.constants.contains_key(&qualified)
            || builtins::is_builtin(&qualified)
        {
            self.checker.std_names.insert((span.start, span.end), qualified.clone());
            return Some(Member::Name(qualified));
        }
        Some(Member::Name(name.to_owned()))
    }

    /// The standard library function written in Fennec that a name was imported as.
    pub(crate) fn std_function(&mut self, name: &str, span: Span) -> Option<String> {
        // Std's own code names its functions as they're qualified, never by what a program imports.
        if span.in_prelude() {
            return None;
        }
        let function = self.checker.program.imported_by(span, |imports| imports.functions.get(name))?.clone();
        self.checker.std_names.insert((span.start, span.end), function.clone());
        Some(function)
    }

    /// A name used as a type, like `Enemy` in `Enemy.at(...)` or `collections.Table` in
    /// `collections.Table[Enemy]()`, rather than as a value. A type or module a `with` source
    /// names, written into its caller where something there names it too (`sight::outer`), is the
    /// type or module.
    pub(crate) fn as_type_name<'e>(&mut self, expr: &'e Expr) -> Option<&'e str> {
        let (name, outer) = match &expr.kind {
            ExprKind::Name(name) => self.meant(name),
            ExprKind::Attr { object, name, optional: false } => {
                let written = fennec_syntax::dotted(object)?;
                let first = written.split('.').next().unwrap_or_default();
                let alias = match self.meant(first) {
                    (meant, true) => written.replacen(first, meant, 1),
                    (_, false) if self.lookup(first).is_some() => return None,
                    (_, false) => written.clone(),
                };
                let module = *self.checker.program.modules_at(expr.span).get(&alias)?;
                fennec_syntax::std_member(module, name, expr.span).ok()?;
                (name.as_str(), false)
            }
            _ => return None,
        };
        ((outer || self.lookup(name).is_none()) && self.checker.program.is_type_name(name)).then_some(name)
    }

    /// `x != x` on a float: how other languages ask about NaN, but here NaN equals NaN, so it's
    /// always False, and a program relying on it would go on as if nothing were wrong.
    fn not_a_nan_test(&mut self, lhs: &Expr, rhs: &Expr, span: Span) {
        let Some(name) =
            fennec_syntax::dotted(lhs).filter(|name| Some(name) == fennec_syntax::dotted(rhs).as_ref())
        else {
            return;
        };
        let message = format!("`{name} != {name}` is always False, since NaN equals NaN here");
        self.error(
            Diagnostic::new(message, span).with_help(format!("write `{name}.is_nan()` to ask about NaN")),
        );
    }

    /// An operator on two values. `spans` are the two sides', for pointing at one of them.
    /// What to do about an int and a float mixed: `//` when the float is an int `/` an int,
    /// which always gives a float, or else convert one side.
    /// Text joined with `+` to what isn't text, as `"total: " + count`: said with the f-string
    /// that writes it, built from the two sides, and the change that makes it. `None` where one
    /// side is too long to show, or both or neither are text.
    fn text_joined(
        &self,
        op: BinOp,
        (lhs, left): (&Expr, &Type),
        (rhs, right): (&Expr, &Type),
        span: Span,
    ) -> Option<Diagnostic> {
        let text = |ty: &Type| matches!(self.checker.settled(ty), Type::Str | Type::LiteralStr);
        // A side that can fail or be None is told that instead.
        let known = |ty: &Type| {
            let ty = self.checker.settled(ty);
            !matches!(ty, Type::Unknown | Type::Var(_) | Type::Result(..)) && !ty.maybe_none()
        };
        if op != BinOp::Add || text(left) == text(right) || !known(left) || !known(right) {
            return None;
        }
        // Text put after a list is one more item of it.
        if matches!(self.checker.settled(left), Type::List(_)) {
            return None;
        }
        let piece = |side: &Expr| match &side.kind {
            ExprKind::Str(written) if !written.contains(['"', '\\', '\n', '{', '}']) => Some(written.clone()),
            _ => fennec_syntax::short_text(side).map(|shown| format!("{{{shown}}}")),
        };
        let written = format!("f\"{}{}\"", piece(lhs)?, piece(rhs)?);
        let message = format!(
            "can't use `+` on {} and {}",
            article(&self.checker.settled(left).kind()),
            article(&self.checker.settled(right).kind())
        );
        Some(
            Diagnostic::new(message, span)
                .with_help(format!("write it as an f-string: `{written}`"))
                .with_hint(format!("write `{written}`"), span, written),
        )
    }

    /// An int and a float that meet, `int_side` being where the int is: the help, and the change
    /// that makes the int a float, since `int(...)` on the float would drop what's after its point.
    fn mixed(&self, message: String, span: Span, (left, right): (Span, Span), int_side: Span) -> Diagnostic {
        let divided = |span: Span| self.int_divisions.contains(&(span.start, span.end));
        if divided(left) || divided(right) {
            return Diagnostic::new(message, span).with_help(
                "`/` always gives a float, even between ints; `//` divides ints and gives an int",
            );
        }
        // `count += 1.5` changes a place, which no `float(...)` goes round, and which stays an int.
        if span == int_side {
            return Diagnostic::new(message, span).with_help(
                "what this changes is an int and stays one: make it a float where it starts, as `0.0` rather than \
                 `0`, or give it an int, as `round(...)` does",
            );
        }
        let edits = vec![
            Edit { span: Span { start: int_side.start, end: int_side.start }, text: "float(".to_owned() },
            Edit { span: Span { start: int_side.end, end: int_side.end }, text: ")".to_owned() },
        ];
        Diagnostic::new(message, span)
            .with_help("make the int a float with `float(...)`: `int(...)` on the float would drop what's after its point")
            .with_hint_edits("write `float(...)` around the int", edits)
    }

    /// `a if c else b`, each side narrowed by the condition, and checked as what's `expected`: a
    /// `LiteralStr` when both are, `.Two` a case of the enum that goes there, and `255` a `u8`. A
    /// case may still be written with its enum's name on a side.
    pub(crate) fn cond_value(
        &mut self,
        (then, cond, otherwise): (&Expr, &Expr, &Expr),
        expected: Option<&Type>,
        span: Span,
    ) -> Type {
        self.condition(cond, "if");
        self.track(cond);
        let before = self.snapshot();
        let side = |cx: &mut Self, value: &Expr, holds: bool| {
            let shown = cx.shown_by(cond, holds);
            cx.learn(&shown);
            let ty = cx.expr_where(value, expected);
            cx.restore(&before);
            ty
        };
        let mark = self.ended.len();
        let then_ty = side(self, then, true);
        let otherwise_ty = side(self, otherwise, false);
        // Only one of them ran, and which can't be told, so what either changed may have.
        self.come_back(&before, mark);
        if matches!((&then_ty, &otherwise_ty), (Type::LiteralStr, Type::LiteralStr)) {
            return Type::LiteralStr;
        }
        let mut sides = [then_ty.without_literal(), otherwise_ty.without_literal()];
        self.whole_items(&[then, otherwise], &mut sides);
        self.join_written(&[then, otherwise], &sides, span, "the two sides of this `if` give")
    }

    /// `==` or `!=`: a type's own, or one the checker knows how to compare.
    fn equality(&mut self, left: &Type, right: &Type, op: BinOp, (span, right_span): (Span, Span)) -> Type {
        // What can fail is read only through `?` or `else`: compared as it is, the failure would
        // be read as a value.
        if matches!(left, Type::Result(..)) || matches!(right, Type::Result(..)) {
            self.error(unhandled_result(span));
        } else if !self.own_equality(left, right, op, span, right_span) {
            self.comparable(left, right, op, span);
            self.note_run_inside(left, "==", span);
        }
        Type::Bool
    }

    /// `==` or `!=`, which never compares a `shared` value.
    fn equal_sides(
        &mut self,
        op: BinOp,
        (left, right): (&Type, &Type),
        (span, spans): (Span, (Span, Span)),
    ) -> Type {
        if self.compares_handle(&format!("`{}`", op.symbol()), (left, right), spans) {
            return Type::Bool;
        }
        self.equality(left, right, op, (span, spans.1))
    }

    pub(crate) fn binary(
        &mut self,
        op: BinOp,
        left: &Type,
        right: &Type,
        span: Span,
        spans: (Span, Span),
    ) -> Type {
        let (left, right) = self.settle_sides(left, right);
        // Literals joined are a literal; with anything else a `LiteralStr` is a `str`.
        if op == BinOp::Add && matches!((&left, &right), (Type::LiteralStr, Type::LiteralStr)) {
            return Type::LiteralStr;
        }
        let (left, right) = (left.without_literal(), right.without_literal());
        match op {
            BinOp::Eq | BinOp::NotEq => return self.equal_sides(op, (&left, &right), (span, spans)),
            BinOp::In | BinOp::NotIn => {
                self.contains((&left, spans.0), (&right, spans.1), span);
                return Type::Bool;
            }
            BinOp::Is | BinOp::IsNot | BinOp::And | BinOp::Or => return Type::Bool,
            BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
                if self.usable_operands(&left, &right, spans) {
                    self.ordered(&left, &right, op, span, spans);
                }
                return Type::Bool;
            }
            _ => {}
        }
        if !self.usable_operands(&left, &right, spans) {
            return Type::Unknown;
        }
        // `[1.5] * 2.0` is meant for the items, so it's told how to do that, not that it repeats.
        let for_items =
            op == BinOp::Mul && matches!(left, Type::List(_)) && right.is_known() && right != Type::Int;
        // A type's own operator, like a struct's `def +` or `str`'s `def *` from std.
        if !for_items
            && let (Some(name), Some(method)) = (left.method_owner(), op.method_name())
            && let Some((key, _)) = self.checker.program.method(name, method)
        {
            let Some(key) = self.operator_for(&left, key, &right) else { return Type::Unknown };
            return self.call_operator(&left, &key, &right, spans.1);
        }
        if let Some(method) = op.method_name()
            && let Some(result) = self.interface_operator(&left, method, &right, spans.1)
        {
            return result;
        }
        if matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::ShiftLeft | BinOp::ShiftRight) {
            return self.bits(op, (&left, &right), span, spans);
        }
        match (&left, &right) {
            (Type::Int, Type::Int) if op == BinOp::Div => {
                self.int_divisions.insert((span.start, span.end));
                Type::Float
            }
            (Type::Int, Type::Int) => Type::Int,
            (Type::Float, Type::Float) => Type::Float,
            (Type::Sized(num), Type::Sized(other)) if num == other => self.sized_arithmetic(op, &left, span),
            _ if sizes_mixed(&left, &right) => {
                self.error(mixed_sizes(op, &left, &right, span));
                Type::Unknown
            }
            (Type::Str, Type::Str) if op == BinOp::Add => Type::Str,
            (Type::Bytes, Type::Bytes) if op == BinOp::Add => Type::Bytes,
            (Type::List(a), Type::List(b)) if op == BinOp::Add => {
                let item = self.join_or_report(&[*a.clone(), *b.clone()], span, "these lists hold");
                Type::list(item)
            }
            (Type::Unknown, _) | (_, Type::Unknown) => Type::Unknown,
            // What `T: Nope` could do was for the bound to say, and it was refused.
            (Type::Param(name), _) | (_, Type::Param(name)) if self.bound_was_refused(name) => Type::Unknown,
            (Type::Int, Type::Float) | (Type::Float, Type::Int) => {
                let int_side = if left == Type::Int { spans.0 } else { spans.1 };
                let message = format!("can't mix int and float in `{}`", op.symbol());
                self.error(self.mixed(message, span, spans, int_side));
                Type::Unknown
            }
            _ => {
                let message = format!(
                    "can't use `{}` on {} and {}",
                    op.symbol(),
                    article(&left.kind()),
                    article(&right.kind())
                );
                let help = self
                    .own_operator_help(op, &left, &right)
                    .unwrap_or_else(|| operator_help(op, &left, &right).to_owned());
                self.error(Diagnostic::new(message, span).with_help(help));
                Type::Unknown
            }
        }
    }

    /// Whether a type parameter is bound to what isn't an interface, which is told of there.
    fn bound_was_refused(&self, name: &str) -> bool {
        self.generics
            .iter()
            .filter(|generic| generic.name == name)
            .any(|generic| generic.bounds.iter().any(|bound| !self.checker.program.is_interface(&bound.name)))
    }

    /// Reports `first<int>(items)`, which reads as `first < int and int > (items)`: types go in square
    /// brackets.
    fn types_in_angles(&mut self, lhs: &Expr, rhs: &Expr) -> bool {
        let ExprKind::Binary { op: BinOp::Lt, lhs: called, rhs: given } = &lhs.kind else { return false };
        let ExprKind::Binary { op: BinOp::Gt, lhs: again, rhs: args } = &rhs.kind else { return false };
        let (ExprKind::Name(name), ExprKind::Name(ty)) = (&called.kind, &given.kind) else { return false };
        let is_type = matches!(ty.as_str(), "int" | "float" | "bool" | "str" | "bytes")
            || self.as_type_name(given).is_some();
        if again.span != given.span || !is_type || self.lookup(name).is_some() {
            return false;
        }
        let span = Span { start: called.span.start, end: args.span.end };
        self.error(
            Diagnostic::new("a call's types go in square brackets", span)
                .with_help(format!("write `{name}[{ty}](...)`")),
        );
        true
    }

    /// What to write for an operator on a value of a declared type, which has the operators its
    /// methods give it: `value * (1.0 / by)` for a `Vec2` over a number, or a `def -` of its own.
    fn own_operator_help(&self, op: BinOp, left: &Type, right: &Type) -> Option<String> {
        let program = &self.checker.program;
        let has = |ty: &Type, op: BinOp| {
            ty.method_owner()
                .zip(op.method_name())
                .is_some_and(|(owner, name)| program.method(owner, name).is_some())
        };
        let declared = |ty: &Type| ty.type_name().and_then(|name| program.type_info(name));
        let number = |ty: &Type| matches!(ty, Type::Int | Type::Float | Type::Sized(_));
        // `operator_help` says it of a duration, in its own words.
        let duration = matches!(right, Type::Named(name) if name == "Duration");
        if number(left) && declared(right).is_some() && has(right, op) && !duration {
            return Some(format!(
                "the one on the left says what `{0}` does: put {1} first, as `value {0} by`",
                op.symbol(),
                article(&right.kind())
            ));
        }
        if let (Type::Param(name), Some(method), true) = (left, op.method_name(), left == right) {
            return Some(format!(
                "write `{name}: Number`, with an `interface Number:` that has a `def {method}(self, other: Self) -> Self`"
            ));
        }
        let info = declared(left)?;
        // Whether it can be multiplied by a part of a number: a `Duration` takes whole numbers only.
        let by_a_part = || {
            let (_, times) = program.method(left.method_owner()?, BinOp::Mul.method_name()?)?;
            Some(times.def.params.get(1)?.ty.as_ref()?.name != "int")
        };
        if op == BinOp::Div && number(right) {
            if left.type_name() == Some("Duration") {
                return Some("divide its seconds, as `Duration.seconds(value.as_seconds() / by)`".to_owned());
            }
            if by_a_part() == Some(true) {
                return Some("multiply it instead, as `value * (1.0 / by)`".to_owned());
            }
        }
        if !info.def.span.in_prelude() {
            return Some(format!(
                "give `{}` one of its own, as `def {}(self, other: {right}) -> {left}:`",
                left.type_name()?,
                op.method_name()?
            ));
        }
        let found: Vec<String> =
            ARITHMETIC.iter().filter(|op| has(left, **op)).map(|op| format!("`{}`", op.symbol())).collect();
        let (last, rest) = found.split_last()?;
        let name = left.type_name()?;
        if rest.is_empty() {
            return Some(format!("`{name}` has only {last}"));
        }
        Some(format!("`{name}` has {} and {last}", rest.join(", ")))
    }

    /// An operator between two numbers of one size, which gives that size. `/` always gives a
    /// float, between integers of any size as between ints, and `//` keeps the size.
    fn sized_arithmetic(&mut self, op: BinOp, ty: &Type, span: Span) -> Type {
        if op == BinOp::Div && !matches!(ty, Type::Sized(num) if num.is_float()) {
            self.int_divisions.insert((span.start, span.end));
            return Type::Float;
        }
        ty.clone()
    }

    /// Both sides of an operator, settled. A side still being worked out takes the other
    /// side's type when that's a plain value, as in `items[0] + 1`.
    fn settle_sides(&mut self, left: &Type, right: &Type) -> (Type, Type) {
        let (left, right) = (self.checker.settled(left), self.checker.settled(right));
        if let (Type::Var(_), other) | (other, Type::Var(_)) = (&left, &right)
            && matches!(other, Type::Int | Type::Float | Type::Str | Type::Bool)
        {
            self.checker.fits(&left, &right);
        }
        (self.checker.settled(&left), self.checker.settled(&right))
    }

    /// `==` and `!=` need two values that could be equal. A value of a type parameter can
    /// be compared only if its bounds say so.
    /// `==` or `!=` on a type with its own `def ==`, which they call. `!=` is written in as
    /// `not (a == b)`. Whether there was one.
    fn own_equality(&mut self, left: &Type, right: &Type, op: BinOp, span: Span, at: Span) -> bool {
        let Some(name) = left.method_owner() else { return false };
        let Some((key, _)) = self.checker.program.method(name, "==") else { return false };
        // Refused whatever the other side is, so nothing more is said of that.
        if !self.secrets_compared(left, span) {
            return true;
        }
        self.call_operator(left, &key, right, at);
        if op == BinOp::NotEq {
            self.checker.not_equals.insert((span.start, span.end));
        }
        true
    }

    fn comparable(&mut self, left: &Type, right: &Type, op: BinOp, span: Span) {
        if let Type::Param(name) = left
            && let Err((_, fix)) = self.fits_bound(left, "Eq")
        {
            let message = format!("`{name}` could be any type, so `{}` might not work on it", op.symbol());
            self.error(Diagnostic::new(message, span).with_help(fix));
            return;
        }
        let function = |ty: &Type| matches!(ty, Type::Function(_) | Type::Arrow(..));
        if (function(left) && function(right))
            || self.checker.fits(left, right)
            || self.checker.fits(right, left)
        {
            return;
        }
        let diagnostic = Diagnostic::new(
            format!("`{}` compares {} with {}, which are never equal", op.symbol(), a(left), a(right)),
            span,
        );
        self.error(match (left, right) {
            (Type::Int, Type::Float) | (Type::Float, Type::Int) => {
                diagnostic.with_help("convert one side with `float(...)` or `int(...)`")
            }
            _ if sizes_mixed(left, right) => diagnostic.with_help(convert_help(right)),
            _ if a(right) == "None" || a(left) == "None" => diagnostic.with_help(format!(
                "take the test out: {} always holds a value, as its type has no `?`",
                a(if a(left) == "None" { right } else { left })
            )),
            _ => diagnostic.with_help("convert one side so both are one type, as `str(count) == text`"),
        });
    }

    /// `&`, `|`, `^`, `<<` and `>>` on a type that doesn't define them, which only work on ints, both
    /// sides of one size.
    fn bits(&mut self, op: BinOp, sides: (&Type, &Type), span: Span, spans: (Span, Span)) -> Type {
        let (left, right) = sides;
        if let Type::Sized(num) = left
            && !num.is_float()
        {
            // A shift's amount can be an integer of any size: what's shifted keeps its own.
            let shift = matches!(op, BinOp::ShiftLeft | BinOp::ShiftRight)
                && matches!(right, Type::Int | Type::Sized(_))
                && !matches!(right, Type::Sized(by) if by.is_float());
            if left == right || *right == Type::Unknown || shift {
                return left.clone();
            }
            self.error(self.inside_converted(mixed_sizes(op, left, right, span), left, spans.1));
            return Type::Unknown;
        }
        if *left == Type::Int && matches!(right, Type::Sized(num) if !num.is_float()) {
            self.error(self.inside_converted(mixed_sizes(op, left, right, span), right, spans.0));
            return Type::Unknown;
        }
        for side in [left, right] {
            if !matches!(side, Type::Int | Type::Unknown) {
                self.error(not_bits(op, op.symbol(), side, span));
                return Type::Unknown;
            }
        }
        Type::Int
    }

    /// `x in items`: `x` has to be the kind of thing `items` holds.
    fn contains(&mut self, item: (&Type, Span), collection: (&Type, Span), span: Span) {
        let ((item, item_at), (collection, collection_at)) = (item, collection);
        // A type's own `def in`, which `item in value` calls, as `def <` is called for `<`.
        if let Some(name) = collection.type_name()
            && let Some((key, _)) = self.checker.program.method(name, "in")
        {
            self.call_operator(collection, &key, item, span);
            return;
        }
        let held = match collection {
            Type::List(held) | Type::Array(held, _) | Type::Set(held) | Type::Dict(held, _) => {
                held.as_ref().clone()
            }
            Type::Table(held) => Type::Id(held.clone()),
            Type::Str => Type::Str,
            Type::Bytes => Type::Int,
            Type::Unknown | Type::Var(_) => return,
            Type::Optional(_) => {
                self.error(might_be_none(collection_at));
                return;
            }
            Type::Result(..) => {
                self.error(unhandled_result(collection_at));
                return;
            }
            other => {
                let message = format!("`in` looks inside a collection, but this is {}", a(other));
                let help = match other {
                    Type::Named(name) if name == "Args" => {
                        "make a list of it first, as `\"--quiet\" in list(args)`"
                    }
                    _ => "look in a list, set, dict or str, as `x in [1, 2]`, or compare one value with `==`",
                };
                self.error(Diagnostic::new(message, span).with_help(help));
                return;
            }
        };
        let settled = self.checker.settled(&held);
        if self.compares_handle("`in`", (&settled, &settled), (span, span)) {
            return;
        }
        self.note_run_inside(&settled, "==", span);
        if !self.checker.fits(&held, item) {
            if matches!(item, Type::Result(..)) {
                self.error(unhandled_result(span));
                return;
            }
            // `str(maybe)` would look for the text "None".
            if matches!(item, Type::Optional(given) if self.checker.fits(&held, given)) {
                self.error(might_be_none(item_at));
                return;
            }
            let message = format!("can't look for {} in {}", a(item), a(collection));
            let convert = match (&held, item) {
                (Type::Int | Type::Float | Type::Sized(_), Type::Str) => {
                    format!(", converting it first, as `{held}.parse(text)?`")
                }
                (Type::Int | Type::Float | Type::Sized(_), Type::Int | Type::Float | Type::Sized(_))
                | (Type::Str, _) => format!(", converting it first, as `{held}(x)`"),
                _ => String::new(),
            };
            let fix = format!("look for {} instead{convert}", a(&held));
            self.error(Diagnostic::new(message, span).with_help(fix));
        }
    }

    /// `<`, `<=`, `>` and `>=` need two values of a type with an order.
    fn ordered(&mut self, left: &Type, right: &Type, op: BinOp, span: Span, spans: (Span, Span)) {
        let right_span = spans.1;
        if let Some(name) = left.type_name()
            && let Some((key, _)) = self.checker.program.method(name, "<")
        {
            self.call_operator(left, &key, right, right_span);
            return;
        }
        self.note_run_inside(left, "<", span);
        if let Type::Param(name) = left
            && !self.is_ordered(left)
        {
            let message = format!("`{name}` could be any type, so it might not have an order");
            let help = format!("write `{name}: Ordered` where `{name}` is declared");
            self.error(Diagnostic::new(message, span).with_help(help));
            return;
        }
        match (left, right) {
            (Type::Unknown, _) | (_, Type::Unknown) => {}
            _ if sizes_mixed(left, right) => self.error(mixed_sizes(op, left, right, span)),
            (Type::Int, Type::Float) | (Type::Float, Type::Int) => {
                let int_side = if *left == Type::Int { spans.0 } else { spans.1 };
                let message = format!("can't mix int and float in `{}`", op.symbol());
                self.error(self.mixed(message, span, spans, int_side));
            }
            _ if left == right && self.is_ordered(left) => {}
            _ if left.has_refused() || right.has_refused() => {}
            _ => {
                let message = format!("can't order {} and {} with `{}`", a(left), a(right), op.symbol());
                let help = format!("define `def <(self, other: ...)` to order {}", describe(left));
                self.error(Diagnostic::new(message, span).with_help(help));
            }
        }
    }

    /// Refuses `name or "nobody"`, which gives a default where `name` is empty or None in
    /// languages with truthiness, and says how to write that. Whether it was one.
    fn default_with_or(&mut self, (ty, value): (&Type, &Expr), default: &Expr) -> bool {
        // Only a default with nothing to check twice, as it's checked again if it isn't one.
        let plain = matches!(
            default.kind,
            ExprKind::Name(_) | ExprKind::Str(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::List(_)
        );
        let ty = self.checker.settled(ty);
        if !plain || !ty.is_known() || self.checker.fits(&Type::Bool, &ty) {
            return false;
        }
        let given = self.expr(default);
        // `int.parse(text) or 0`: what can fail is told how a value goes in its place.
        if matches!(ty, Type::Result(..)) {
            let default = given.is_known() && !self.checker.fits(&Type::Bool, &given);
            if default {
                self.is_condition(&ty, value, "or");
            }
            return default;
        }
        let missing = ty.maybe_none();
        let holds = if let Type::Optional(inner) = &ty { inner } else { &ty };
        if !given.is_known() || !self.checker.fits(holds, &given) || !missing && !self.counted(&ty) {
            return false;
        }
        let (shown, other) = (fennec_syntax::short_text(value), fennec_syntax::short_text(default));
        let (shown, other) = shown.zip(other).unwrap_or_else(|| ("x".to_owned(), "y".to_owned()));
        let help = if missing {
            format!("for what to use when it's None, write `{shown} else {other}`")
        } else {
            format!("for what to use when it's empty, write `{shown} if len({shown}) > 0 else {other}`")
        };
        let message = format!("`or` needs a bool, but this is {}", article(&ty.kind()));
        self.error(Diagnostic::new(message, value.span).with_help(help));
        true
    }

    /// Checks neither side of an operator is an unhandled result or might be None.
    fn usable_operands(&mut self, left: &Type, right: &Type, spans: (Span, Span)) -> bool {
        self.usable(left, spans.0) && self.usable(right, spans.1)
    }

    /// Checks a value isn't an unhandled result and can't be None.
    pub(crate) fn usable(&mut self, ty: &Type, span: Span) -> bool {
        let problem = match ty {
            Type::Result(..) => unhandled_result(span),
            ty if ty.maybe_none() => might_be_none(span),
            _ => return true,
        };
        self.error(problem);
        false
    }

    /// Whether `len(...)` takes a value of this type: a collection, or a type with a `len`.
    pub(crate) fn counted(&self, ty: &Type) -> bool {
        ty.is_collection() || !ty.maybe_none() && self.has_method(ty, "len")
    }

    /// Keeps where the `1` of `1 << count` is, for `sizing`.
    fn note_shift(&mut self, op: BinOp, shifted: &Expr, span: Span) {
        if op == BinOp::ShiftLeft && matches!(shifted.kind, ExprKind::Int(_)) {
            self.sizing.insert((span.start, span.end), Inside::Shifted(shifted.span));
        }
    }

    pub(crate) fn unary(&mut self, op: UnaryOp, inner: &Expr, span: Span) -> Type {
        let ty = self.expr(inner);
        if op == UnaryOp::BitNot && matches!(inner.kind, ExprKind::Int(_)) {
            self.sizing.insert((span.start, span.end), Inside::Flipped(inner.span));
        }
        match (op, &ty) {
            (_, Type::Unknown)
            | (UnaryOp::Not, Type::Bool)
            | (UnaryOp::Neg, Type::Int | Type::Float)
            | (UnaryOp::BitNot, Type::Int) => ty,
            (UnaryOp::Neg, Type::Sized(num)) if !num.is_unsigned() => ty,
            (UnaryOp::BitNot, Type::Sized(num)) if !num.is_float() => ty,
            (UnaryOp::Neg, Type::Sized(_)) => {
                let message = format!("can't negate {}, which is never below 0", a(&ty));
                let help = "convert it to a signed size first, like `i64(x)`";
                self.error(Diagnostic::new(message, span).with_help(help));
                Type::Unknown
            }
            (UnaryOp::Not, _) => {
                let counted = self.counted(&ty);
                self.error(crate::messages::not_bool("not", (&ty, counted), (inner, span)));
                Type::Bool
            }
            (UnaryOp::Neg | UnaryOp::BitNot, Type::Result(..)) => {
                self.error(unhandled_result(inner.span));
                Type::Unknown
            }
            (UnaryOp::Neg | UnaryOp::BitNot, ty) if ty.maybe_none() => {
                self.error(might_be_none(inner.span));
                Type::Unknown
            }
            (UnaryOp::Neg, _) => {
                let help = match &ty {
                    Type::Bool => "a bool is turned around with `not`, as `not done`".to_owned(),
                    Type::Named(name) if name == "Duration" => {
                        "take it from no time at all, as `0s - wait`".to_owned()
                    }
                    Type::Named(name) => format!(
                        "only a number is negated: a type says its own in a method, as `def negated(self) -> {name}:`"
                    ),
                    Type::Str | Type::LiteralStr => {
                        "only a number is negated, as `-count`: convert it first, as `-int.parse(text)?`"
                            .to_owned()
                    }
                    _ => "only a number is negated, as `-count`".to_owned(),
                };
                self.error(
                    Diagnostic::new(format!("can't negate {}", article(&ty.kind())), span).with_help(help),
                );
                Type::Unknown
            }
            (UnaryOp::BitNot, _) => {
                self.error(not_bits(BinOp::BitXor, "~", &ty, span));
                Type::Unknown
            }
        }
    }

    /// `object.name`, which takes a `shared` handle's lock to read it.
    pub(crate) fn read_attr(&mut self, object: &Expr, name: &str, optional: bool, span: Span) -> Type {
        let ty = self.attr(object, name, optional, span);
        if let Some(held) = self.recorded(object.span) {
            self.locks_again(object, &held, &format!("reading `{name}`"));
        }
        ty
    }

    fn attr(&mut self, object: &Expr, name: &str, optional: bool, span: Span) -> Type {
        match self.module_member(object, name, span) {
            Some(Member::Name(member)) => {
                let ty = self.name(&member, span);
                // A constant that's been checked for None through its module, as `config.TITLE`.
                let checked = path(object).and_then(|path| self.lookup(&format!("{path}.{name}")));
                return checked.map_or(ty, |(ty, _)| ty);
            }
            Some(Member::Missing) => return Type::Unknown,
            None => {}
        }
        if let Some(type_name) = self.as_type_name(object) {
            return self.type_attr(type_name, name, span);
        }
        // `Choice[int].Nothing`: a case of a generic enum, with its parameters written.
        if let ExprKind::Index { object: written, index } = &object.kind
            && let Some(type_name) = self.as_type_name(written)
            && self
                .checker
                .program
                .type_info(type_name)
                .is_some_and(|info| info.def.cases.iter().any(|case| case.name == name))
        {
            let type_name = type_name.to_owned();
            return self.written_case(&type_name, index, name, span);
        }
        let ty = self.expr(object);
        // A field path that's been checked for None, like `player.weapon`: what it was shown to be,
        // while what it's read from is there, as `player` is or `player.weapon` for its `name`.
        if !optional
            && !self.checker.settled(&ty).maybe_none()
            && let Some(path) = path(object)
            && let Some(checked) = self.held_there(&format!("{path}.{name}"))
        {
            return checked;
        }
        if let Some(field) = self.field_attr(&ty, name, span) {
            return field;
        }
        if self.outside_lock(object, &ty, span) {
            return Type::Unknown;
        }
        let ty = self.failing_step(ty, object.span, span);
        let optional = optional || self.chained_step(&ty, span);
        if !optional
            && self.checker.settled(&ty).maybe_none()
            && let Some(problem) = self.changed_since_checked(object, span)
        {
            self.error(problem);
            return Type::Unknown;
        }
        // `player.name` where `player` might be None: said with the code, before `field_of`, which
        // has only the type.
        if !optional
            && self.checker.settled(&ty).maybe_none()
            && let Some(written) = fennec_syntax::short_text(object)
        {
            let inner = self.checker.settled(&ty).without_none();
            let field = inner
                .type_name()
                .and_then(|owner| self.checker.field_type_known(owner, None, name))
                .map_or(Type::Unknown, |field| self.checker.settled(&field));
            let checked = fennec_syntax::dotted(object).is_some();
            self.error(crate::messages::missing_field((&written, checked), name, &field, span));
            return Type::Unknown;
        }
        if name == "message" && self.words_are_a_method(&ty) {
            let what = ty
                .type_name()
                .map_or_else(|| "a failure of several errors".to_owned(), |name| format!("`{name}`"));
            self.error(
                Diagnostic::new(format!("{what} has no field `message`: its words are a method"), span)
                    .with_help("call it, as `.message()`")
                    .with_fix(Span { start: span.end, end: span.end }, "()"),
            );
            return Type::Str;
        }
        let settled = self.checker.settled(&ty);
        let union = matches!(settled, Type::Union(_)) && crate::stmt::followed(object).is_none();
        if !optional && (union || settled.is_collection()) {
            return self.no_field(&settled, (name, Some(object)), span);
        }
        self.field_of(&ty, name, optional, span)
    }

    /// A field or method of something that can fail, read in the chain before an `else`: refused,
    /// as `else` doesn't handle a failure. The chain goes on as if the step might be missing, so
    /// nothing after it is reported too.
    pub(crate) fn failing_step(&mut self, ty: Type, object: Span, step: Span) -> Type {
        // A call that can fail after a step that might be missing gives one or the other.
        let inner = match &ty {
            Type::Result(inner, _) => inner,
            Type::Optional(held) if let Type::Result(inner, _) = held.as_ref() => inner,
            _ => return ty,
        };
        let step = (step.start, step.end);
        if !self.else_chain.contains(&step) {
            return ty;
        }
        // An `except` is told where it goes, by `what_except_follows`.
        if self.except_chain.contains(&step) {
            return inner.as_ref().clone();
        }
        self.error(crate::messages::else_through_failure(object));
        Type::or_none(inner.as_ref().clone())
    }

    /// Whether a field or method of a value that might be missing is read in the chain before
    /// an `else`, which stops at the first missing step. Those are written in as optional.
    pub(crate) fn chained_step(&mut self, ty: &Type, step: Span) -> bool {
        let chained =
            matches!(ty, Type::Optional(_) | Type::None) && self.else_chain.contains(&(step.start, step.end));
        if chained {
            self.checker.optional_steps.insert((step.start, step.end));
        }
        chained
    }

    /// Reports a field of a type with cases, which only a `match` can reach.
    fn depends_on_its_case(&mut self, type_name: &str, kind: TypeKind, name: &str, span: Span) {
        let info = self.checker.program.type_info(type_name);
        let cases = info.map(|info| info.def.cases.as_slice()).unwrap_or_default();
        let help = crate::messages::field_of_a_case(cases, name, "value");
        let what = if kind == TypeKind::Enum { "is an enum" } else { "has cases" };
        let message = format!("`{type_name}` {what}, so its fields depend on its case");
        self.error(Diagnostic::new(message, span).with_help(help));
    }

    pub(crate) fn field_of(&mut self, ty: &Type, name: &str, optional: bool, span: Span) -> Type {
        match ty {
            Type::Unknown => Type::Unknown,
            Type::None if optional => Type::None,
            Type::Optional(inner) if optional => Type::or_none(self.field_of(inner, name, false, span)),
            ty if ty.maybe_none() => {
                self.error(crate::messages::missing_step(span));
                Type::Unknown
            }
            Type::Result(..) => {
                self.error(unhandled_result(span));
                Type::Unknown
            }
            Type::Named(type_name) if type_name == "Args" && name == "program" => Type::Str,
            Type::Named(type_name) | Type::Generic(type_name, _) => {
                let info = self.checker.program.type_info(type_name);
                match info.map(|info| (info.kind, info.def.cases.is_empty())) {
                    Some((kind, false)) => {
                        self.depends_on_its_case(type_name, kind, name, span);
                        Type::Unknown
                    }
                    Some(_) => {
                        let has_field = self
                            .checker
                            .program
                            .type_info(type_name)
                            .is_some_and(|info| info.def.fields.iter().any(|field| field.name == name));
                        if has_field {
                            self.private_member(type_name, name, span);
                            let field = self.checker.field_type(type_name, None, name);
                            return field.substitute(&self.checker.program.type_args(ty));
                        }
                        // Another file's `_` fields are no help: they can't be reached from here.
                        let inside = self.inside(type_name, span);
                        let fields: Vec<String> = self
                            .checker
                            .program
                            .type_info(type_name)
                            .map(|info| info.def.fields.iter().map(|field| field.name.clone()))
                            .into_iter()
                            .flatten()
                            .filter(|field| inside || !field.starts_with('_'))
                            .collect();
                        let help =
                            match crate::messages::spelled_most_like(name, fields.iter().map(String::as_str))
                            {
                                Some(similar) => format!("did you mean `.{similar}`?"),
                                None if let Some(help) = crate::habits::std_type_help(ty, name) => {
                                    help.to_owned()
                                }
                                None if self.has_method(ty, name) => {
                                    format!("`{name}` is a method: call it, as `.{name}()`")
                                }
                                None if fields.is_empty() => {
                                    self.methods_like(ty, name).unwrap_or_else(|| {
                                        format!("`{type_name}` has no fields: take `.{name}` off")
                                    })
                                }
                                None => {
                                    let shown: Vec<String> =
                                        fields.iter().map(|field| format!("`.{field}`")).collect();
                                    format!("its fields are {}", shown.join(", "))
                                }
                            };
                        self.error(
                            Diagnostic::new(format!("`{type_name}` has no field `{name}`"), span)
                                .with_help(help),
                        );
                        Type::Unknown
                    }
                    None => self.no_field(ty, (name, None), span),
                }
            }
            _ => self.no_field(ty, (name, None), span),
        }
    }

    /// Whether a value of this type is a failure with no field `message`, whose words come from
    /// the method every error has, `message()`.
    fn words_are_a_method(&self, ty: &Type) -> bool {
        match ty {
            Type::Errors(_) => true,
            ty if self.checker.is_error_type(ty) => ty.type_name().is_none_or(|owner| {
                !self.checker.program.type_info(owner).is_some_and(|info| {
                    info.def.fields.iter().any(|field| field.name == "message")
                        || info
                            .def
                            .cases
                            .iter()
                            .any(|case| case.fields.iter().any(|field| field.name == "message"))
                })
            }),
            _ => false,
        }
    }

    /// A field asked of a failure that's one of several `errors`, which a `case` tells apart first.
    fn no_field_of_several(&self, errors: &[String], name: &str, span: Span) -> Diagnostic {
        let fields = |error: &str| -> Vec<&str> {
            let info = self.checker.program.type_info(error);
            info.map_or_else(Vec::new, |info| {
                info.def.fields.iter().map(|field| field.name.as_str()).collect()
            })
        };
        let shown: Vec<String> = errors.iter().map(|error| format!("`{error}`")).collect();
        let which = shown
            .split_last()
            .map_or_else(String::new, |(last, before)| format!("it's {} or {last}", before.join(", ")));
        let help = match errors.iter().find(|error| fields(error).contains(&name)) {
            Some(error) => format!(
                "{which}: tell them apart with a `case` for each under the `except`, as `case {error}({}):`",
                fields(error).join(", ")
            ),
            None => format!("{which}, and none has a `.{name}`: `str(...)` gives any of them as text"),
        };
        Diagnostic::new(format!("a failure of several errors has no field `{name}`"), span).with_help(help)
    }

    /// Refuses a field `ty` doesn't have, of `object`, where that's not a name a check follows.
    fn no_field(&mut self, ty: &Type, (name, object): (&str, Option<&Expr>), span: Span) -> Type {
        if let Type::Errors(errors) = ty
            && errors.len() > 1
        {
            self.error(self.no_field_of_several(errors, name, span));
            return Type::Unknown;
        }
        // A union some of whose members have it, as one known to hold one member was, until a
        // `ref` call that could change its member: it's read once it's known to be one again.
        let having: Vec<String> = match ty {
            Type::Union(members) => members
                .iter()
                .filter(|member| {
                    member.type_name().and_then(|owner| self.checker.program.type_info(owner)).is_some_and(
                        |info| {
                            info.def.cases.is_empty()
                                && info.def.fields.iter().any(|field| field.name == name)
                        },
                    )
                })
                .map(|member| format!("`{member}`"))
                .collect(),
            _ => Vec::new(),
        };
        let again = having
            .first()
            .and_then(|member| self.asked_again(object?, member.trim_matches('`')))
            .filter(|_| !self.has_method(ty, name));
        if let Some((help, at)) = again {
            let message = format!("{} has no field `{name}`", describe(ty));
            self.error(
                Diagnostic::new(message, span).with_help(help).also_at_the(fennec_syntax::Also::Changed, at),
            );
            return Type::Unknown;
        }
        let help = if self.has_method(ty, name) {
            let of = object.map_or_else(|| "value".to_owned(), crate::loops::shown_place);
            format!(
                "`{name}` is a method: call it, as `.{name}()`, or pass a function that calls it, as `(x) => {of}.{name}(x)`"
            )
        } else if matches!(ty, Type::Union(members) if members.len() == having.len()) {
            format!(
                "each of its types has `.{name}`, and it's read from one at a time: use a `match` with a case for each, or give each a method that gives it, which the union then has too"
            )
        } else if let [first, rest @ ..] = having.as_slice() {
            let (which, has) = match (rest, having.split_last()) {
                ([], _) | (_, None) => (first.clone(), "has"),
                (_, Some((last, before))) => (format!("{} and {last}", before.join(", ")), "have"),
            };
            match object {
                Some(object) => {
                    let named = named_first(object, &[first.trim_matches('`').to_owned()], true);
                    format!("only {which} {has} `.{name}`: {named} and read `.{name}` there")
                }
                None => format!(
                    "only {which} {has} `.{name}`: read it where it's known to be one, after an `is` check or in a `match` case for it"
                ),
            }
        } else if let Type::Param(param) = ty {
            format!(
                "`{param}` could be any type, and not all have fields: write the type it has to be in its place, or have an interface ask for a method that gives it"
            )
        } else {
            let holds = matches!(ty, Type::Str | Type::LiteralStr) || ty.is_collection();
            match name {
                "length" | "size" | "len" | "count" if holds => "write `len(x)`".to_owned(),
                _ if matches!(ty, Type::Dict(key, _) if **key == Type::Str) => {
                    let table = object.map_or_else(|| "table".to_owned(), crate::loops::shown_place);
                    format!("look a key up with brackets, as `{table}[\"{name}\"]`")
                }
                _ if let Some(help) = crate::habits::std_type_help(ty, name) => help.to_owned(),
                _ => format!("take `.{name}` off: {} has no fields", describe(ty)),
            }
        };
        self.error(Diagnostic::new(format!("{} has no field `{name}`", describe(ty)), span).with_help(help));
        Type::Unknown
    }

    /// `Shape.Empty`: a case. A function on the type is called with its brackets, even one that
    /// takes nothing, so `Vec3.zero` is refused, and its fix writes `Vec3.zero()`.
    fn type_attr(&mut self, type_name: &str, name: &str, span: Span) -> Type {
        let info = self.checker.program.type_info(type_name);
        if info.is_some_and(|info| info.def.cases.iter().any(|case| case.name == name)) {
            return self.construct_variant(Some(type_name), name, &[], span);
        }
        let takes_nothing = self
            .checker
            .program
            .method(type_name, name)
            .filter(|(_, entry)| entry.def.params.is_empty())
            .map(|(key, _)| key);
        if let Some(key) = takes_nothing {
            let message = format!("`{type_name}.{name}` is a function: call it, as `{type_name}.{name}()`");
            self.error(
                Diagnostic::new(message, span).with_fix(Span { start: span.end, end: span.end }, "()"),
            );
            return self.checker.signature(&key).map_or(Type::Unknown, |signature| signature.returns);
        }
        let message = format!("`{type_name}` has nothing called `{name}`");
        let info = self.checker.program.type_info(type_name);
        let is_field = info.is_some_and(|info| info.def.fields.iter().any(|field| field.name == name));
        let help = if self.checker.program.method(type_name, name).is_some() {
            Some(format!("call it with its arguments, like `{type_name}.{name}(...)`"))
        } else if is_field {
            Some(format!("each `{type_name}` has its own: read it from one, as `value.{name}`"))
        } else {
            self.type_has(type_name, name)
        };
        let problem = Diagnostic::new(message, span);
        self.error(match help {
            Some(help) => problem.with_help(help),
            None => problem,
        });
        Type::Unknown
    }

    /// The type of each item when looping over a value.
    pub(crate) fn item_type(&mut self, ty: &Type, span: Span) -> Type {
        match self.checker.settled(ty) {
            Type::List(item)
            | Type::Array(item, _)
            | Type::Set(item)
            | Type::Iterator(item, _)
            | Type::Table(item)
            | Type::Dict(item, _) => *item,
            Type::Tuple(items) => {
                if items.is_empty() {
                    self.error(
                        Diagnostic::new("there's nothing in `()` to loop over", span)
                            .with_help("write an empty list with what it would hold, as `list[int]()`"),
                    );
                    return Type::Unknown;
                }
                if let Some(joined) = self.checker.join_all(&items) {
                    return joined;
                }
                self.error(
                    Diagnostic::new("can't loop over a tuple whose items have different types", span)
                        .with_help("unpack it instead: `first, second = pair`"),
                );
                Type::Unknown
            }
            Type::Str => Type::Str,
            Type::Bytes => Type::Int,
            Type::Unknown | Type::Var(_) => Type::Unknown,
            Type::Result(..) => {
                self.error(unhandled_result(span));
                Type::Unknown
            }
            ty if ty.maybe_none() => {
                self.error(might_be_none(span));
                Type::Unknown
            }
            // `for arg in args` gives the command-line arguments.
            Type::Named(name) if name == "Args" => Type::Str,
            ty @ (Type::Named(_) | Type::Generic(..)) => self.iterated(&ty, span),
            other => {
                let help = if matches!(other, Type::Int | Type::Sized(_)) {
                    "loop over a range of numbers, as `for at in range(count):`"
                } else {
                    "loop over a list, set, dict, str or range, as `for item in items:`"
                };
                self.error(
                    Diagnostic::new(format!("can't loop over {}", article(&other.kind())), span)
                        .with_help(help),
                );
                Type::Unknown
            }
        }
    }

    /// The items of a type looped over with its own `def iter`.
    fn iterated(&mut self, ty: &Type, span: Span) -> Type {
        let name = ty.type_name().unwrap_or_default();
        if let Some((key, _)) = self.checker.program.method(name, "iter") {
            self.note_lock_call(&key, "iter", span);
            return match self.method_signature(ty, &key).map(|signature| signature.returns) {
                Some(Type::List(item) | Type::Iterator(item, _)) => *item,
                Some(Type::Unknown) | None => Type::Unknown,
                Some(other) => {
                    let message =
                        format!("`{name}.iter` gives back {}, so it can't be looped over", a(&other));
                    self.error(Diagnostic::new(message, span).with_help("make `iter` yield its items"));
                    Type::Unknown
                }
            };
        }
        let std_has = self.checker.program.type_info(name).is_some_and(|info| info.prelude);
        let help = crate::habits::std_type_help(ty, "iter")
            .map(str::to_owned)
            .or_else(|| self.methods_like(ty, "iter").filter(|_| std_has))
            .unwrap_or_else(|| "define `def iter(self)` that yields its items".to_owned());
        self.error(Diagnostic::new(format!("can't loop over {}", article(name)), span).with_help(help));
        Type::Unknown
    }

    /// What a comprehension makes each time, going where `goes` says. One that can fail with
    /// nothing after it is told so there: a `list[result of int]` that doesn't fit where the whole
    /// goes says nothing of the `?` it needs.
    fn comprehended(&mut self, item: &Expr, goes: Option<&Type>) -> Type {
        let ty = self.expr_where(item, goes);
        match self.checker.settled(&ty) {
            Type::Result(held, _)
                if !matches!(item.kind, ExprKind::Name(_))
                    && crate::gone::written_by_hand(item.span)
                    && !item.span.in_prelude() =>
            {
                self.error(crate::messages::unhandled(item, Some(&ty)));
                *held
            }
            _ => ty,
        }
    }

    /// A comprehension's element and, for a dict, value types. `parts` are the element,
    /// the value for a dict, and the condition.
    fn comprehension(
        &mut self,
        parts: (&Expr, Option<&Expr>, Option<&Expr>),
        (names, iter): (&[String], &Expr),
        goes: (Option<&Type>, Option<&Type>),
        span: Span,
        kept: bool,
    ) -> (Type, Type) {
        let gone_before = self.gone_through.len();
        self.gone_through.extend(crate::stmt::paired_args(iter));
        self.runs_rounds_of(iter);
        let iter_ty = self.expr(iter);
        self.gone_through.truncate(gone_before);
        let item = self.item_type(&iter_ty, iter.span);
        let before = self.snapshot();
        let mark = self.ended.len();
        // One kept for later runs after this line, so it can't change what's around it.
        self.push(kept);
        if let Some(items) = self.parallel_over(iter) {
            self.no_failing_generator_apart(&item, items.span);
            self.set_apart(Rounds::Comprehension);
        }
        self.value_functions += 1;
        self.bind_looped(names, (iter, &item), false, span);
        let (start, said) = (self.snapshot(), self.checker.diagnostics.len());
        let mut given = self.one_round(parts, goes);
        // What one round changes, the next starts with changed.
        if self.lost_since(mark) && self.checker.diagnostics.len() == said {
            self.come_back(&start, mark);
            given = self.one_round(parts, goes);
        }
        self.value_functions -= 1;
        self.pop();
        self.come_back(&before, mark);
        given
    }

    /// What one round of a comprehension gives: its item, or a dict's key and value.
    fn one_round(
        &mut self,
        (elem, value, cond): (&Expr, Option<&Expr>, Option<&Expr>),
        goes: (Option<&Type>, Option<&Type>),
    ) -> (Type, Type) {
        if let Some(cond) = cond {
            self.condition(cond, "if");
            self.track(cond);
            let shown = self.shown_by(cond, true);
            self.learn(&shown);
        }
        let elem = self.comprehended(elem, goes.0);
        (elem, value.map_or(Type::Unit, |value| self.comprehended(value, goes.1)))
    }

    /// What a name was declared to hold, if it isn't `None`: `f32` for `found: f32?`.
    fn declared_held(&mut self, value: &Expr) -> Option<Type> {
        let ExprKind::Name(name) = &value.kind else { return None };
        let declared = self.declared_type(name)?;
        Some(self.checker.settled(&declared).without_none())
    }

    /// The value after `else` that isn't a block, which goes where what's before it does: `speed
    /// else 0.5` on an `f32?` is an `f32`, and `found else .One` on a `Kind?` is a `Kind`.
    fn default_value(&mut self, value: &Type, value_expr: &Expr, default: &Expr) -> Type {
        match self.checker.settled(value) {
            Type::Optional(inner) | Type::Result(inner, _) => self.expr_where(default, Some(&inner)),
            // A name known to be `None` here, as `found: f32? = None` is, still stands for what
            // it was declared to hold, so the default is that, as it would be with nothing known.
            Type::None => {
                let held = self.declared_held(value_expr);
                self.expr_where(default, held.as_ref())
            }
            Type::Unknown => self.expr_where(default, Some(&Type::Unknown)),
            _ => self.expr(default),
        }
    }

    /// The type of what's before an `else` or an `except`, whose chain knows that it is.
    fn before_a_default(&mut self, value: &Expr, except: bool) -> Type {
        let mut steps = Vec::new();
        else_steps(value, &mut steps);
        self.else_chain.extend(steps.iter().copied());
        if except {
            self.except_chain.extend(steps.iter().copied());
        }
        let ty = self.with_failure_taken(value);
        for step in &steps {
            self.else_chain.remove(step);
            self.except_chain.remove(step);
        }
        ty
    }

    /// `value else default`: what's inside the value, or the default, or nothing more if the default
    /// leaves.
    fn else_value(&mut self, value: &Expr, default: &Expr, except: bool, span: Span) -> Type {
        if except {
            self.except_rules(value, default);
        }
        let (value_expr, written) = (value, value.span);
        let value = self.before_a_default(value, except);
        // On `T? fails E`, `?` handles the failure and `else` the `None`: a plain `else` would
        // handle both, so only `except why:` takes the failure, giving a `T?`.
        if let Type::Result(inner, _) = self.checker.settled(&value)
            && matches!(self.checker.settled(&inner), Type::Optional(_) | Type::None)
            && default.failure_named().is_none()
        {
            self.error(swallows_failure(written, &inner));
        }
        let mut leaves = default.leaves();
        if leaves && self.value_functions > 0 {
            let message = "an arrow function or comprehension can't leave with `else`";
            self.error(
                Diagnostic::new(message, default.span)
                    .with_help("write a loop, or give a value after `else`"),
            );
        }
        if except {
            self.what_except_follows(&value, value_expr);
            self.else_after_one_case(&value, default);
            let made = self.checker.settled(&value);
            if matches!(made, Type::Result(made, _) if !made.held_generator_failures().is_empty()) {
                self.except_on_failing_generator(value_expr);
            }
        }
        let mut gives_nothing = false;
        let before = self.snapshot();
        let otherwise = match default.else_block() {
            Some((failure, block)) => {
                // On `_ = f() except why:`, the block needn't give a value, as nothing reads it.
                let discarded = except && self.discarded.contains(&(span.start, span.end));
                let given =
                    self.else_block((failure, except, discarded), block, (&value, value_expr), written);
                leaves |= given.is_none();
                gives_nothing = discarded && given == Some(Type::Unit);
                let given = given.unwrap_or(Type::Unit);
                // The block is an expression too, typed as what it gives, over the value nothing
                // wrote that it's written in with.
                self.record(default.span, &given);
                if let ExprKind::Match { subject, .. } = &default.kind {
                    self.record(subject.span, &Type::Bool);
                }
                given
            }
            None => self.default_value(&value, value_expr, default),
        };
        // The default runs only when there's no value, so what it changed holds after it only where
        // it goes on: past one that leaves, each name holds what it did before.
        if leaves {
            self.restore(&before);
        } else {
            let after = self.snapshot();
            self.merge(&[before, after]);
        }
        if gives_nothing {
            return Type::Unit;
        }
        match value {
            Type::Optional(inner) if matches!(*inner, Type::Result(..)) => {
                self.error(crate::messages::else_through_failure(written));
                Type::Unknown
            }
            Type::Optional(inner) | Type::Result(inner, _) if leaves => *inner,
            Type::Optional(inner) | Type::Result(inner, _) => {
                self.else_sides([*inner, otherwise], (value_expr, default), except, span)
            }
            Type::None => otherwise,
            other => {
                if !except {
                    self.nothing_to_else(&other, value_expr, (default, leaves));
                }
                other
            }
        }
    }

    /// An `else` after what's never `None`, as `1 else 2`, which nothing would run: `if ready: n = 1
    /// else: n = 2` reads as an `if` with an `else`, and that's what it would be instead. One on a
    /// name that may be `None`, and is known not to be here, is only not needed, and `unused-else`
    /// says so of an item and of `max`, unless a block that goes on follows it.
    fn nothing_to_else(&mut self, ty: &Type, value: &Expr, (default, leaves): (&Expr, bool)) {
        let block = default.else_block().is_some();
        let linted = match &value.kind {
            ExprKind::Index { .. } => leaves || !block,
            ExprKind::Call { callee, .. } => {
                !block
                    || leaves
                        && matches!(&callee.kind, ExprKind::Name(name) if name == "max" || name == "min")
            }
            _ => false,
        };
        let unsure = matches!(
            self.checker.settled(ty),
            Type::Unknown | Type::Var(_) | Type::Param(_) | Type::None | Type::Optional(_) | Type::Result(..)
        );
        let nothing = matches!(ty, Type::Unit);
        if self.checker.as_rewritten() || unsure || linted && !nothing {
            return;
        }
        if let Some(path) = path(value) {
            let declared = self.declared_type(&path).unwrap_or_else(|| self.path_type(&path, value.span));
            if matches!(self.checker.settled(&declared), Type::Optional(_) | Type::None | Type::Unknown) {
                return;
            }
        }
        let message = if nothing {
            "this gives nothing back, so it has no `else`"
        } else {
            "this is never None, so its `else` never runs"
        };
        let help = if block {
            "an `if`'s `else:` goes on a line of its own, under the `if`: after a value, `else` says what goes where it's `None`"
        } else {
            "take the `else` off, or write `a if ready else b` to pick one of two values"
        };
        self.error(Diagnostic::new(message, value.span).with_help(help));
    }

    /// Reports `find(name) else 0 == 5`, whose default is `0 == 5`, where what it's compared with was
    /// meant to follow the whole.
    fn default_takes_the_rest(
        &mut self,
        (value, default): (&Expr, &Expr),
        sides: &[Type; 2],
        span: Span,
    ) -> bool {
        let ExprKind::Binary { op, lhs, rhs } = &default.kind else { return false };
        let [given, default_gives] = sides;
        let compares = *default_gives == Type::Bool && !matches!(op, BinOp::And | BinOp::Or);
        let known = self.checker.settled(given).is_known();
        if !compares || !known || self.checker.join_all(sides).is_some() {
            return false;
        }
        let text = |expr: &Expr| fennec_syntax::short_text(expr).unwrap_or_else(|| "...".to_owned());
        let help = format!(
            "all that follows `else` is its default: put brackets round the rest, as `({} else {}) {} {}`",
            text(value),
            text(lhs),
            op.symbol(),
            text(rhs)
        );
        self.error(Diagnostic::new("this `else` gives the answer of a comparison", span).with_help(help));
        true
    }

    /// What an `else` or `except` gives: what's inside the value on its left and what's given in its
    /// place, which have to fit together.
    fn else_sides(
        &mut self,
        mut sides: [Type; 2],
        (value, default): (&Expr, &Expr),
        except: bool,
        span: Span,
    ) -> Type {
        let what =
            if except { "the call and this `except` give" } else { "the two sides of this `else` give" };
        self.whole_items(&[value, default], &mut sides);
        if self.default_takes_the_rest((value, default), &sides, span) {
            return Type::Bool;
        }
        // A block's last line is a value of its own, inside what's written here.
        let items = if default.else_block().is_none() { vec![value, default] } else { Vec::new() };
        self.join_written(&items, &sides, span, what)
    }

    /// An `else:` block, or `except failure:`, whose block sees what failed under that name. It
    /// leaves, and then gives `None` here, or its last line is the value in place of the one that
    /// failed or was `None`, of that one's type. An `except` block on a value given to `_`
    /// needn't give one, as nothing reads it.
    fn else_block(
        &mut self,
        (failure, except, discarded): (Option<&str>, bool, bool),
        block: &[fennec_syntax::Stmt],
        (value, value_expr): (&Type, &Expr),
        written: Span,
    ) -> Option<Type> {
        let settled = self.checker.settled(value);
        let error =
            failure.map(|_| match &settled {
                Type::Result(_, error) => (**error).clone(),
                Type::Unknown => Type::Unknown,
                // `except` says so itself, in `nothing_to_except`.
                _ if except => Type::Unknown,
                _ => {
                    let message = "this can't fail, so `else as` has no failure to name";
                    self.error(Diagnostic::new(message, written).with_help(
                        "write `else:` for a value that's `None`, or call something that can fail",
                    ));
                    Type::Unknown
                }
            });
        let instead = match &settled {
            Type::Optional(inner) | Type::Result(inner, _) => Some((**inner).clone()),
            _ => None,
        };
        self.push(false);
        if let (Some(failure), Some(error)) = (failure, error) {
            self.declare(failure, error.clone(), false, written);
            self.lent_bound(value_expr, &error);
        }
        let tail = std::mem::replace(&mut self.tail, instead.clone());
        let flow = self.stmts(block, true);
        self.tail = tail;
        self.pop();
        if flow.exits {
            return None;
        }
        let gives_nothing = matches!(self.checker.settled(&flow.ty), Type::Unit)
            || !matches!(block.last().map(|last| &last.kind), Some(StmtKind::Expr(_)));
        match instead {
            // Given to `_`, the whole `except` gives nothing, and the value is only run.
            Some(_) if gives_nothing && discarded => Some(Type::Unit),
            Some(instead) if gives_nothing && !matches!(self.checker.settled(&instead), Type::Unit) => {
                if let Some(last) = last_line(block) {
                    self.error(gives_nothing_or_leaves(&instead, last, except));
                }
                Some(instead)
            }
            _ => Some(flow.ty),
        }
    }

    /// `except` on a call whose value is, or holds, a generator that can fail. That generator's
    /// failure is counted only where a `?` takes it out, so `except` leaves it with nowhere to go,
    /// unless what's called is a plain `def`, which gives back only what its caller made and
    /// counted: no function giving back one can be given to it (`FnCx::maker_given`). A generator
    /// function's call runs none of its body, so its `except` would never run; an arrow
    /// function's `?` counted the generator as its own failure, not this function's.
    fn except_on_failing_generator(&mut self, value: &Expr) {
        let written = value.span;
        let ExprKind::Call { callee, .. } = &value.kind else {
            self.error(crate::messages::except_on_a_generator(written));
            return;
        };
        let called = self.recorded(callee.span).map(|ty| self.checker.settled(&ty));
        if let Some(Type::Arrow(..)) = called {
            self.error(crate::messages::except_on_an_arrow_giving_one(written));
            return;
        }
        let def = match (&callee.kind, &called) {
            (_, Some(Type::Function(key))) => self.checker.program.functions.get(key),
            (ExprKind::Attr { object, name, .. }, _) => self
                .recorded(object.span)
                .map(|ty| self.checker.settled(&ty))
                .and_then(|ty| ty.type_name().map(str::to_owned))
                .and_then(|owner| self.checker.program.method(&owner, name).map(|(_, entry)| entry)),
            _ => None,
        };
        let plain_def = def.is_some_and(|entry| !crate::effects::of_body(&entry.def.body).yields);
        if !plain_def {
            self.error(crate::messages::except_on_a_generator(written));
        }
    }

    /// An arrow function. Its parameters' types come from where it's passed, so it has to
    /// be passed straight to something that says what it receives.
    pub(crate) fn lambda(
        &mut self,
        params: &[String],
        body: &Expr,
        (types, returned): (&[Type], Option<&Type>),
        span: Span,
    ) -> Type {
        self.push(true);
        // Its parameters' types may differ each time it's looked at, and so what's inside it.
        let peeked = self.peeked.take();
        let mut known = Vec::new();
        for (at, param) in params.iter().enumerate() {
            let given = types.get(at).cloned();
            let ty = given.clone().unwrap_or(Type::Unknown);
            // A type that's unknown because of a mistake already reported says nothing new.
            if given.is_none() && !types.is_empty() {
                if at == types.len() {
                    self.error(crate::messages::arrow_given_fewer(params, types, span));
                }
            } else if given.is_none() {
                self.error(
                    Diagnostic::new(format!("can't tell the type of `{param}`"), span).with_help(
                        "pass the arrow function straight to a call that gives it values, like `sorted(items, key=(x) => ...)`, or write a nested `def` with its parameters' types",
                    ),
                );
            }
            // One given a generator that can fail, or a value holding one, would loop over it
            // where its failure can't pass up: the arrow is a function of its own.
            self.no_failing_generator_here(param, &ty, span, true);
            self.declare(param, ty.clone(), true, span);
            known.push(ty);
        }
        self.value_functions += 1;
        self.arrows += 1;
        self.arrows_open.push((span.start, span.end));
        // What its `?`s pass up is the arrow's own failure, not the function's around it.
        let around = std::mem::take(&mut self.errors);
        // What it gives back goes where the function type's own result does.
        let returned = returned.map(|returned| match self.checker.settled(returned) {
            Type::Result(value, _) => *value,
            returned => returned,
        });
        let said = self.checker.diagnostics.len();
        let mut returns = self.expr_where(body, returned.as_ref());
        self.untold_param(params, &known, said, span);
        self.peeked = peeked;
        let errors = std::mem::replace(&mut self.errors, around);
        self.arrows_open.pop();
        self.arrows -= 1;
        self.value_functions -= 1;
        self.pop();
        // A task's arrow gives its call's failure as the task's own, with no `?`, and `launch`
        // takes it apart; any other's failure passes up only with `?`, as from a `def`.
        let task = self.task_arrow == Some((span.start, span.end));
        if !task && matches!(self.checker.settled(&returns), Type::Result(..)) {
            let end = Span { start: body.span.end, end: body.span.end };
            self.error(
                Diagnostic::new("this can fail, and a failure passes up only with `?`", body.span)
                    .with_help("write `?` after it: `fennec fix` makes this change")
                    .with_fix(end, "?"),
            );
        } else if !errors.is_empty() {
            // A task's call can fail itself, and a `?` in what it's given can too: the task fails
            // with either.
            let (value, own) = match self.checker.settled(&returns) {
                Type::Result(value, own) => (*value, Some(*own)),
                _ => (returns, None),
            };
            let error = self.checker.join_all(own.iter().chain(&errors)).unwrap_or(Type::Unknown);
            returns = Type::Result(Box::new(value), Box::new(error));
        }
        self.note_arrow_made(span, params, body, &known);
        let ty = Type::Arrow(known, Box::new(returns));
        self.record(span, &ty);
        ty
    }

    /// Where nothing says what an arrow function's parameter is, as in `Column(read=sale => sale.name)`,
    /// that's what's wrong with it, not what the body does with the parameter: said in place of
    /// what's been said of the body since there were `said` errors.
    fn untold_param(&mut self, params: &[String], types: &[Type], said: usize, span: Span) {
        if self.checker.diagnostics.len() == said {
            return;
        }
        let mut given = params.iter().zip(types);
        let untold = given.find(|(_, ty)| matches!(self.checker.settled(ty), Type::Var(_)));
        if let Some((param, _)) = untold {
            self.checker.diagnostics.truncate(said);
            self.error(Diagnostic::new(format!("can't tell the type of `{param}`"), span).with_help(
                "write the type parameters of what it's passed to, as `Column[Sale](read=sale => sale.name)`, or a nested `def` with its parameters' types",
            ));
        }
    }

    /// The type of a value with a `?`, an `else` or an `except` of its own.
    fn with_failure_taken(&mut self, value: &Expr) -> Type {
        let at = (value.span.start, value.span.end);
        self.failure_taken.insert(at);
        let ty = self.expr(value);
        self.failure_taken.remove(&at);
        ty
    }

    /// `value?`: the value inside a result, passing its error up.
    fn try_value(&mut self, value: &Expr, context: Option<&Expr>, span: Span) -> Type {
        // Inside an arrow function, what's passed up is the arrow's failure.
        let ty = self.with_failure_taken(value);
        let inner = match &ty {
            Type::Result(inner, error) => {
                if context.is_none() {
                    // It leaves the block it's in, as what's given to `fail` does. Inside an arrow
                    // function it's the arrow's.
                    if self.arrows_open.is_empty() {
                        self.lent_not_given(value, error, "can fail with");
                    }
                    self.errors.push(error.as_ref().clone());
                }
                inner.as_ref().clone()
            }
            Type::Unknown => Type::Unknown,
            other => {
                let help = if other.maybe_none() {
                    "`?` passes failures up, not None: take it off and end the chain with `else` and a default, or check with `is not None` first"
                } else {
                    "take the `?` off: only something that can fail gives a result to pass up"
                };
                let message = format!("`?` needs a result, but this is {}", a(other));
                self.error(Diagnostic::new(message, value.span).with_help(help));
                Type::Unknown
            }
        };
        if let Some(context) = context {
            let error = self.expr(context);
            if error != Type::Unknown && !self.checker.is_error_type(&error) {
                let message = format!("`from` needs an error, but this is {}", a(&error));
                let help = "give it an error, as `? from LoadError(why=\"no file\")`";
                self.error(Diagnostic::new(message, context.span).with_help(help));
            }
            self.errors.push(error);
            // What a generator fails with later is wrapped only where a loop goes over it right
            // here; anywhere else, nothing would wrap it, and nothing counts what it fails with.
            if self.checker.settled(&inner).generator_failure().is_some() && !self.looped_here.contains(&span)
            {
                let message =
                    "`? from` wraps a generator's failure only where a `for` loops over it right there";
                let help = "write it as the loop's own, `for item in made()? from E(...):`, or take the `from` off and handle the failure where it's looped over";
                self.error(Diagnostic::new(message, value.span).with_help(help));
            }
        }
        inner
    }
}

/// The operators messages name when they say which ones a type has.
const ARITHMETIC: [BinOp; 7] =
    [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div, BinOp::FloorDiv, BinOp::Mod, BinOp::Pow];

/// How to fix an operator used on values it doesn't work on.
fn operator_help(op: BinOp, left: &Type, right: &Type) -> &'static str {
    match (left, right) {
        (Type::Unit, _) | (_, Type::Unit) => "what gives back nothing is called on a line of its own",
        // Python's `"%d items" % count`.
        (Type::Str | Type::LiteralStr, _) if op == BinOp::Mod => crate::messages::F_STRINGS,
        (Type::List(_), Type::Str | Type::LiteralStr) if op == BinOp::Add => {
            "put one more item in with `items.append(item)`, or join lists, as `items + [item]`"
        }
        (Type::Str, _) | (_, Type::Str) if op == BinOp::Add => {
            "join text with an f-string, with each value that isn't text in `{...}`"
        }
        (Type::Str, Type::Str) => "change text with its methods, as `text.replace(old, new)`",
        (Type::List(_), Type::List(_)) => {
            "work on a list's items, as `[item * 2 for item in items]`, or join lists with `+`"
        }
        (Type::List(_), _) if op == BinOp::Add => {
            "put one more item in with `items.append(item)`, or join lists, as `items + [item]`"
        }
        (Type::Set(_), Type::Set(_)) if op == BinOp::Sub => "for sets, write `left.difference(right)`",
        (Type::Set(_), Type::Set(_)) if op == BinOp::Add => "for sets, write `left.union(right)`",
        (Type::List(_), _) if op == BinOp::Mul => {
            "work on a list's items, as `[item * 2 for item in items]`, or repeat it, as `items * 3`"
        }
        (Type::Bytes, Type::Int) if op == BinOp::Mul => "repeat them as a list, as `bytes(list(data) * 3)`",
        (Type::Bytes, Type::Bytes) => "join bytes with `+`, or go through their numbers with `for`",
        (Type::Int, Type::List(_) | Type::Str) if op == BinOp::Mul => {
            "put the number after what it repeats, as `[0] * 3`"
        }
        (Type::Int | Type::Float, Type::Named(name)) if op == BinOp::Mul && name == "Duration" => {
            "put the number after the duration, as `24h * days`"
        }
        (Type::Generic(name, _), _) | (_, Type::Generic(name, _)) if name == crate::lock::SHARED => {
            "a `shared` value is read inside a `lock`, as `lock scores:` and what uses it under that"
        }
        (Type::Tuple(_), _) | (_, Type::Tuple(_)) => {
            "work on a tuple's parts, each with a name of its own, as `x, y = pair`"
        }
        (Type::Iterator(..), _) | (_, Type::Iterator(..)) => {
            "go through its items with `for`, or make a list of them first, as `list(items)`"
        }
        (Type::Dict(..), Type::Dict(..)) if matches!(op, BinOp::Add) => {
            "put one's items in the other, as `left.update(right)`"
        }
        (Type::Dict(..) | Type::Set(_), _) | (_, Type::Dict(..) | Type::Set(_)) => {
            "work on its items one at a time, in a `for`"
        }
        (Type::Bool, Type::Int | Type::Float) | (Type::Int | Type::Float, Type::Bool) => {
            "a bool isn't a number: write `int(ready)`, which is 1 or 0"
        }
        _ => "convert one side so both are numbers, as `int.parse(text)?` or `float(count)`",
    }
}

/// A bit operator on something other than an int, with the fix for what was probably meant.
fn not_bits(op: BinOp, symbol: &str, ty: &Type, span: Span) -> Diagnostic {
    let diagnostic =
        Diagnostic::new(format!("`{symbol}` works on ints, but this is {}", article(&ty.kind())), span);
    match (ty, op) {
        (Type::Bool, BinOp::BitAnd) => diagnostic.with_help("for bools, write `and`"),
        (Type::Bool, BinOp::BitOr) => diagnostic.with_help("for bools, write `or`"),
        (Type::Bool, _) => diagnostic.with_help("for bools, write `not` or `!=`"),
        (Type::Float, _) => diagnostic.with_help("convert it with int(...)"),
        (Type::Set(_), _) => diagnostic.with_help(match op {
            BinOp::BitAnd => "for sets, write `left.intersection(right)`",
            BinOp::BitOr => "for sets, write `left.union(right)`",
            _ => "for sets, write `left.union(right).difference(left.intersection(right))`",
        }),
        (Type::Dict(..), BinOp::BitOr) => {
            diagnostic.with_help("for dicts, write `mut both = left`, then `both.update(right)`")
        }
        _ => diagnostic,
    }
}

/// The fields and method calls along the chain before an `else`: `a.b().c else d` has `a.b`
/// and `a.b().c`, but nothing inside the arguments.
fn else_steps(expr: &Expr, steps: &mut Vec<(u32, u32)>) {
    match &expr.kind {
        ExprKind::Attr { object, .. } => {
            steps.push((expr.span.start, expr.span.end));
            else_steps(object, steps);
        }
        ExprKind::Call { callee, .. } => else_steps(callee, steps),
        ExprKind::Index { object, .. } => else_steps(object, steps),
        _ => {}
    }
}

/// Whether two number types of different sizes meet, one of them `int`, `float` or another size:
/// sizes never mix on their own.
fn sizes_mixed(left: &Type, right: &Type) -> bool {
    let number = |ty: &Type| matches!(ty, Type::Int | Type::Float | Type::Sized(_));
    left != right
        && number(left)
        && number(right)
        && (matches!(left, Type::Sized(_)) || matches!(right, Type::Sized(_)))
}

/// What to write to make one side the other's size.
fn convert_help(to: &Type) -> String {
    format!("convert one side, like `{to}(x)`: numbers of different sizes never mix on their own")
}

/// An operator between numbers of different sizes, like `i32 + i64`.
fn mixed_sizes(op: BinOp, left: &Type, right: &Type, span: Span) -> Diagnostic {
    Diagnostic::new(format!("can't mix {left} and {right} in `{}`", op.symbol()), span)
        .with_help(convert_help(left))
}

/// A block's last line: for `except Case():`, whose block is its one case's, that case's last.
fn last_line(block: &[fennec_syntax::Stmt]) -> Option<&fennec_syntax::Stmt> {
    match block {
        [
            fennec_syntax::Stmt {
                kind: StmtKind::Expr(Expr { kind: ExprKind::Match { arms, .. }, .. }), ..
            },
        ] => match arms.as_slice() {
            [arm] => arm.body.last(),
            _ => block.last(),
        },
        _ => block.last(),
    }
}

/// An `else` or `except` block that ends without a value or a way out, said with what it has to
/// give and what its last line is.
fn gives_nothing_or_leaves(instead: &Type, last: &fennec_syntax::Stmt, except: bool) -> Diagnostic {
    let shown = a(instead);
    let wanted = match shown.split_once(' ') {
        Some((word @ ("a" | "an"), name)) => format!("{word} `{name}`"),
        _ => format!("`{shown}`"),
    };
    let word = if except { "except" } else { "else" };
    let message = format!(
        "this `{word}` block must give {wanted} or leave; its last line{} gives nothing",
        line_shown(last)
    );
    Diagnostic::new(message, last.span).with_help("add a value, or `return`, `fail`, `break` or `continue`")
}

/// A line as a message shows it, short: `log.warn(...)`, `total = ...`, or what kind of line it is,
/// after a space. Nothing for one with no short name.
fn line_shown(line: &fennec_syntax::Stmt) -> String {
    let shown = match &line.kind {
        StmtKind::Expr(Expr { kind: ExprKind::Call { callee, .. }, .. }) => fennec_syntax::dotted(callee)
            .map_or_else(|| "a call".to_owned(), |called| format!("`{called}(...)`")),
        StmtKind::Assign { target, .. } => fennec_syntax::dotted(target)
            .map_or_else(|| "an assignment".to_owned(), |name| format!("`{name} = ...`")),
        StmtKind::If { .. } => "an `if`".to_owned(),
        StmtKind::For { .. } => "a `for` loop".to_owned(),
        StmtKind::While { .. } => "a `while` loop".to_owned(),
        StmtKind::With { .. } => "a `with` block".to_owned(),
        StmtKind::Pass => "`pass`".to_owned(),
        _ => return String::new(),
    };
    format!(" {shown}")
}

/// A plain `else` on what can fail as well as give `None`, which would handle both.
fn swallows_failure(written: Span, inner: &Type) -> Diagnostic {
    let end = Span { start: written.end, end: written.end };
    Diagnostic::new("this can fail as well as give `None`, and a plain `else` would handle both", written)
        .with_help(format!(
            "pass the failure up with `?` first, so `else` handles the `None`, or handle the failure with `except why:`, whose block gives {}",
            a(inner)
        ))
        .with_hint("pass the failure up", end, "?")
}

/// How to tell which type of a union what's `held` is: `is` follows a name and the fields read from
/// one, as `room.thing`, and anything else, as `rooms[0].thing`, is given a name to ask about. It's
/// asked whether it's the one in `members`, or when it isn't `one_of` them, whether it's none.
pub(crate) fn named_first(held: &Expr, members: &[String], one_of: bool) -> String {
    let last = match &held.kind {
        ExprKind::Attr { name, .. } => name.as_str(),
        _ => "held",
    };
    let whole = fennec_syntax::short_text(held).unwrap_or_else(|| "...".to_owned());
    let (first, asked) = match path(held) {
        Some(_) => (String::new(), whole.as_str()),
        None => (format!("give it a name first, as `{last} = {whole}`, then "), last),
    };
    // `is` can't ask for one that takes types in brackets.
    if let [member] = members
        && let Some((owner, _)) = member.split_once('[')
    {
        return format!("{first}ask with `match {asked}:` and `case {owner}():`");
    }
    let is = if one_of { "is" } else { "is not" };
    let asks: Vec<String> = members.iter().map(|member| format!("{asked} {is} {member}")).collect();
    format!("{first}ask `if {}:`", asks.join(" and "))
}

/// Puts each name that `written` would give a value, if it were a `case`, in `names`, and says
/// whether it could be one: a name, or a tuple or a type's fields made of them.
fn names_given(written: &Expr, names: &mut Vec<(String, Span)>) -> bool {
    match &written.kind {
        // `shape is Cirlce` is a type's name, misspelled.
        ExprKind::Name(name) if !name.starts_with(char::is_uppercase) => {
            names.push((name.clone(), written.span));
            true
        }
        ExprKind::Tuple(items) => items.iter().all(|item| names_given(item, names)),
        ExprKind::Call { callee, args } => {
            let of_a_type =
                matches!(&callee.kind, ExprKind::Name(name) if name.starts_with(char::is_uppercase));
            of_a_type && args.iter().all(|arg| names_given(&arg.value, names))
        }
        _ => false,
    }
}

/// What `names_given` takes, as a program writes it.
fn names_shown(written: &Expr) -> String {
    let listed = |items: Vec<&Expr>| items.into_iter().map(names_shown).collect::<Vec<_>>().join(", ");
    match &written.kind {
        ExprKind::Tuple(items) => format!("({})", listed(items.iter().collect())),
        ExprKind::Call { callee, args } => {
            format!("{}({})", names_shown(callee), listed(args.iter().map(|arg| &arg.value).collect()))
        }
        ExprKind::Name(name) => name.split(fennec_syntax::visit::HIDDEN).next().unwrap_or(name).to_owned(),
        _ => String::new(),
    }
}

/// The type a case is written with: `Light` in `Light.On` or `Light.Dimmed(3)`.
fn owner_written(case: &Expr) -> Option<&str> {
    match &case.kind {
        ExprKind::Attr { object, .. } => match &object.kind {
            ExprKind::Name(owner) => Some(owner),
            _ => None,
        },
        ExprKind::Call { callee, .. } => owner_written(callee),
        _ => None,
    }
}
