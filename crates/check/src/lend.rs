//! `with` sources: a function that gives back `with T` lends a `T` to its caller's `with`
//! block, with exactly one `lend`. Setup goes above the `lend` and cleanup below it, and
//! `lend x except:` runs when the caller's block fails. The end of the block is the finish: code
//! after the `lend` may fail, and its failure is the `with` statement's. Once checked,
//! `lend_lowering` writes each `with` over a source in as the source's own body.

use fennec_syntax::{Diagnostic, Expr, ExprKind, FnDef, Span, Stmt, StmtKind};

use crate::function::{FnCx, Lending};
use crate::stmt::Flow;
use crate::types::{Type, a};

/// The name `with T` has as a type, the return type of a source.
pub(crate) const WITH: &str = "with";

/// What a source lends, if `ty` is one's `with T`.
pub(crate) fn lent(ty: &Type) -> Option<&Type> {
    match ty {
        Type::Generic(name, args) if name == WITH => args.first(),
        _ => None,
    }
}

/// Whether a function that gives back `returns` is a `with` source, one that can fail included.
pub(crate) fn is_source(returns: &Type) -> bool {
    match returns {
        Type::Result(value, _) => lent(value).is_some(),
        other => lent(other).is_some(),
    }
}

impl FnCx<'_> {
    /// `lend value`, or `lend value except:` with what runs when the caller's block fails.
    pub(crate) fn lend(&mut self, value: &Expr, otherwise: &[Stmt], span: Span) -> Flow {
        self.not_under_lock(
            "a `lend` runs its caller's block, which can wait,",
            span,
            "lend after the lock's block ends, and take the lock again after the `lend` if it's needed",
        );
        let Some(lends) = self.lends.clone() else {
            self.expr(value);
            self.error(
                Diagnostic::new("`lend` is only in a function that gives back `with T`", span).with_help(
                    format!("write `-> with T` as `{}`'s return type, where `T` is what it lends", self.name),
                ),
            );
            return Flow::unit();
        };
        let ty = self.expr_as(value, &lends);
        if !self.checker.fits(&lends, &ty) {
            let message = format!("`{}` lends {}, but this is {}", self.name, a(&lends), a(&ty));
            self.error(Diagnostic::new(message, value.span));
        }
        if let ExprKind::Name(name) = &value.kind {
            // What it's declared to hold decides, not what a check or its last value shows it holds
            // here, as `place` after `if place is None: place = Spot()`: it can take whatever the
            // caller's block gives it.
            let declared = self.declared_type(name).unwrap_or(ty);
            if self.lends_wider(&lends, &declared) {
                self.checker.widened_lends.insert((value.span.start, value.span.end));
            }
            // The caller's block runs before the cleanup, and may change it.
            self.forget_changing(value);
        }
        self.lent += 1;
        self.lent_here = Lending::Lent;
        if self.loops > 0 {
            self.lend_in_loop = Some(span);
            self.error(
                Diagnostic::new("this `lend` is in a loop, so it could lend more than once", span).with_help(
                    "lend once, outside the loop: a `with` source lends one value for its caller's block",
                ),
            );
        }
        if self.lent > 1 {
            self.error(
                Diagnostic::new(format!("`{}` lends twice, but a `with` source lends once", self.name), span)
                    .with_help("lend in one place, with setup above it and cleanup below"),
            );
        }
        if !otherwise.is_empty() {
            self.push(false);
            self.stmts(otherwise, false);
            self.pop();
        }
        Flow::unit()
    }

    /// Whether a source that lends a `lends` is given a name that holds less, as an `int` where it
    /// lends an `int?` or an `int | str`.
    fn lends_wider(&self, lends: &Type, held: &Type) -> bool {
        let (lends, held) = (self.checker.settled(lends), self.checker.settled(held).without_literal());
        matches!(lends, Type::Optional(_) | Type::Union(_)) && lends != held && held != Type::Unknown
    }

    /// Keeps a call to a source, by its span, for lowering to write in where it's used.
    pub(crate) fn note_source(&mut self, key: &str, returns: &Type, method: bool, span: Span) {
        let gives = match returns {
            Type::Result(value, _) => value.as_ref(),
            other => other,
        };
        if lent(gives).is_none() {
            return;
        }
        if let Some(entry) = self.checker.program.functions.get(key) {
            // A method's type parameters start with its type's: `T` in `Pool[T].lent`.
            let owner = entry.owner.as_deref().and_then(|owner| self.checker.program.type_info(owner));
            let generics = owner
                .iter()
                .flat_map(|info| &info.def.generics)
                .chain(&entry.def.generics)
                .map(|generic| generic.name.clone())
                .collect();
            let source = crate::lend_lowering::Source {
                def: entry.def.shared(),
                method,
                gives: gives.clone(),
                generics,
                task: None,
                lends_copy: false,
            };
            self.checker.sources.insert((span.start, span.end), source);
        }
    }

    /// The type of what a `with` takes, where a source may be called.
    pub(crate) fn with_value(&mut self, value: &Expr) -> Type {
        let before = self.with_values.len();
        self.with_values.extend(Self::with_values_of(value));
        let ty = self.expr(value);
        self.with_values.truncate(before);
        ty
    }

    /// What a `with` block's name holds: what a source lends, or the value itself.
    pub(crate) fn lent_to(&mut self, ty: Type, body: &[Stmt]) -> Type {
        match lent(&ty).cloned() {
            Some(lent) => {
                self.unplaced_try_in(body);
                lent
            }
            None => ty,
        }
    }

    /// Reports a `?` in a source's caller's block where its failure couldn't run the `else:`.
    pub(crate) fn unplaced_try_in(&mut self, body: &[Stmt]) {
        if let Some(span) = unplaced_try(body) {
            self.error(
                Diagnostic::new("a `?` that might not run isn't built yet in a source's block", span)
                    .with_help("take it to its own line first, like `got = f()?`, and use `got` here"),
            );
        }
    }

    /// A source called anywhere but as what a `with` takes. Its help writes the `with` out, with
    /// the source's call as it's named and the name a plain `=` was giving it.
    pub(crate) fn source_outside_with(&mut self, call: &Expr, ty: &Type) {
        let lent = lent(ty).map_or_else(|| "something".to_owned(), a);
        let name = match &self.naming {
            Some((name, at)) if *at == (call.span.start, call.span.end) => name.clone(),
            _ => "name".to_owned(),
        };
        let (callee, tried) = match &call.kind {
            ExprKind::Try { value, .. } => (value.as_ref(), "?"),
            _ => (call, ""),
        };
        let written = match &callee.kind {
            ExprKind::Call { callee, .. } => crate::loops::place_text(callee),
            _ => "...".to_owned(),
        };
        let with = match written.as_str() {
            "..." => "with ...".to_owned(),
            written => format!("with {written}(...){tried}"),
        };
        self.error(
            Diagnostic::new(format!("this lends {lent} for a block, so it's used in a `with`"), call.span)
                .with_help(format!("write `{with} as {name}:`, and use `{name}` inside the block")),
        );
    }

    /// The values a `with` takes, where a source may be called: each one, and what's in a `?` or
    /// an `else` that leaves, as in `with launch(...) else fail E:`.
    pub(crate) fn with_values_of(value: &Expr) -> Vec<(u32, u32)> {
        let items: Vec<&Expr> = match &value.kind {
            ExprKind::Tuple(items) => items.iter().collect(),
            _ => vec![value],
        };
        let mut spans = vec![(value.span.start, value.span.end)];
        for item in items {
            spans.push((item.span.start, item.span.end));
            match &item.kind {
                ExprKind::Try { value: inner, .. } => spans.push((inner.span.start, inner.span.end)),
                ExprKind::Else { value: inner, default, .. } if default.leaves() => {
                    spans.push((inner.span.start, inner.span.end));
                }
                _ => {}
            }
        }
        spans
    }

    /// What's checked of a source once its body is, whose `flow` that is: it lends once, on
    /// every way through it that doesn't fail. The caller's block runs at the `lend`, so a way
    /// that ends without one would skip the block with nothing said, where the rest of the check
    /// takes it that the block ran once the source's call worked.
    pub(crate) fn source_finished(&mut self, def: &FnDef, flow: &Flow) {
        if self.lent == 1 && self.lend_in_loop.is_none() && self.lent_here == Lending::NotYet && !flow.exits {
            self.error(
                Diagnostic::new(
                    format!(
                        "`{}` can finish without lending: every way through a `with` source that doesn't fail reaches its `lend`",
                        self.name
                    ),
                    def.span,
                )
                .with_help(
                    "on a way that shouldn't lend, `fail` with an error, so the caller's `with` fails rather than skipping its block",
                ),
            );
        }
        if self.lent == 0 {
            let lends = self.lends.clone().map_or_else(|| "something".to_owned(), |ty| a(&ty));
            self.error(
                Diagnostic::new(
                    format!("`{}` gives back `with`, so it lends {lends} with `lend`", self.name),
                    def.span,
                )
                .with_help("write `lend value` where the caller's block runs"),
            );
        }
    }
}

/// A `?` in a source's caller's block that might not run where it's written: past `and` or
/// `or`, in a branch of `a if c else b`, after `else`, in a comprehension, in a loop's
/// condition or in an `elif`'s. Its failure has to run the `lend`'s `else:`, which isn't built
/// for those places yet.
pub(crate) fn unplaced_try(body: &[Stmt]) -> Option<Span> {
    body.iter().find_map(|stmt| match &stmt.kind {
        StmtKind::While { cond, body } => conditional_try(cond, true).or_else(|| unplaced_try(body)),
        StmtKind::If { branches, otherwise } => branches
            .iter()
            .enumerate()
            .find_map(|(at, (cond, body))| conditional_try(cond, at > 0).or_else(|| unplaced_try(body)))
            .or_else(|| otherwise.as_deref().and_then(unplaced_try)),
        StmtKind::For { iter, body, .. } => conditional_try(iter, false).or_else(|| unplaced_try(body)),
        StmtKind::With { value, body, .. } => conditional_try(value, false).or_else(|| unplaced_try(body)),
        StmtKind::Assign { target, value, .. } => {
            conditional_try(target, false).or_else(|| conditional_try(value, false))
        }
        StmtKind::Expr(value)
        | StmtKind::Fail(value)
        | StmtKind::Yield(value)
        | StmtKind::Assert(value)
        | StmtKind::Return(Some(value))
        | StmtKind::Lend { value, .. } => conditional_try(value, false),
        _ => None,
    })
}

fn conditional_try(value: &Expr, conditional: bool) -> Option<Span> {
    let each = |values: &mut dyn Iterator<Item = &Expr>, conditional: bool| {
        for value in values {
            if let Some(span) = conditional_try(value, conditional) {
                return Some(span);
            }
        }
        None
    };
    match &value.kind {
        ExprKind::Try { value: inner, .. } => {
            if conditional {
                Some(value.span)
            } else {
                conditional_try(inner, false)
            }
        }
        ExprKind::Comprehension { elem, value: held, iter, cond, .. } => {
            let parts = [Some(elem.as_ref()), held.as_deref(), Some(iter.as_ref()), cond.as_deref()];
            each(&mut parts.into_iter().flatten(), true)
        }
        ExprKind::Binary { op: fennec_syntax::BinOp::And | fennec_syntax::BinOp::Or, lhs, rhs } => {
            conditional_try(lhs, conditional).or_else(|| conditional_try(rhs, true))
        }
        ExprKind::Binary { lhs, rhs, .. } => each(&mut [lhs.as_ref(), rhs.as_ref()].into_iter(), conditional),
        ExprKind::Cond { then, cond, otherwise } => conditional_try(cond, conditional)
            .or_else(|| each(&mut [then.as_ref(), otherwise.as_ref()].into_iter(), true)),
        ExprKind::Else { value: held, default, .. } => {
            conditional_try(held, conditional).or_else(|| conditional_try(default, true))
        }
        ExprKind::Match { subject, arms } => conditional_try(subject, conditional)
            .or_else(|| arms.iter().find_map(|arm| unplaced_try(&arm.body))),
        // The `?` in `list[str?]()` is part of a type.
        ExprKind::Call { callee, args } => {
            conditional_try(crate::effects::typed_through(callee).unwrap_or(callee), conditional)
                .or_else(|| each(&mut args.iter().map(|arg| &arg.value), conditional))
        }
        ExprKind::Attr { object, .. } | ExprKind::Unary { expr: object, .. } => {
            conditional_try(object, conditional)
        }
        ExprKind::Index { object, index } => {
            each(&mut [object.as_ref(), index.as_ref()].into_iter(), conditional)
        }
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
            each(&mut items.iter(), conditional)
        }
        ExprKind::Dict(pairs) => each(&mut pairs.iter().flat_map(|(key, value)| [key, value]), conditional),
        ExprKind::FStr(parts) => each(
            &mut parts.iter().filter_map(|part| match part {
                fennec_syntax::FStrPart::Expr { expr, .. } => Some(expr),
                fennec_syntax::FStrPart::Text(_) => None,
            }),
            conditional,
        ),
        _ => None,
    }
}
