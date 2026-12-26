//! What's only `except`'s, beside what it shares with an `else` block. It follows the call it
//! handles, there's a failure for it to handle, and the failure it names goes somewhere on every
//! way out of its block, so nothing is dropped without a word.

use fennec_syntax::{BinOp, Diagnostic, Expr, ExprKind, MatchArm, Pattern, Span, Stmt, StmtKind};

use crate::function::FnCx;
use crate::types::Type;

/// The name the one-case form, `except InvalidValue(): 8080`, gives the failure, which nobody
/// can write.
const ONE_CASE: &str = "except'failure";

/// Whether an `except` handles one case, named or `_`, by the name its failure has. One inside
/// another's block has the name used again, told apart as `except'failure'1`.
pub(crate) fn is_one_case(name: &str) -> bool {
    name.starts_with(ONE_CASE)
}

impl FnCx<'_> {
    /// What a block that drops its failure is told to do: show it through the `Stdout` the
    /// function was given, if it was, or pass it on. A program has a `log` only if it makes one.
    fn use_it(&self, name: &str) -> String {
        let printer = ["stdout", "out"].into_iter().find(|printer| {
            self.lookup(printer).is_some_and(|(ty, _)| self.checker.settled(&ty) == Type::named("Stdout"))
        });
        match printer {
            Some(printer) => {
                format!("use it, as `{printer}.print(f\"{{{name}}}\")`, or pass it on with `fail {name}`")
            }
            None => format!("pass it on with `fail {name}`, or show it with what the function was given"),
        }
    }

    /// What `except` follows, of type `ty`: something that can fail, or it's told it has nothing to
    /// handle, and a call, or it's told where `except` goes.
    pub(crate) fn what_except_follows(&mut self, ty: &Type, value: &Expr) {
        let misplaced = |call: String| {
            Diagnostic::new("`except` goes right after the call it handles", value.span).with_help(format!(
                "{call} in this can fail: give it a line of its own, as `got = f() except why:`, and use `got` here"
            ))
        };
        if let Some(call) = self.fails_on_the_way(value) {
            return self.error(misplaced(call));
        }
        // `1 + f() except why:`: the sum was told that `f()` can fail and to add a `?`, which would
        // leave the `except` with nothing to handle.
        let told = |said: &Diagnostic| {
            crate::messages::unhandled_failure(said)
                && value.span.start <= said.span.start
                && said.span.end <= value.span.end
        };
        if matches!(value.kind, ExprKind::Binary { .. } | ExprKind::Unary { .. })
            && self.checker.diagnostics.iter().any(told)
            && let Some(call) = self.fails_inside(value)
        {
            self.checker.diagnostics.retain(|said| !told(said));
            return self.error(misplaced(call));
        }
        if !matches!(self.checker.settled(ty), Type::Result(..) | Type::Unknown) {
            match self.fails_inside(value) {
                Some(call) => self.error(misplaced(call)),
                None => self.nothing_to_except(ty, value),
            }
        }
        self.not_after_a_call(value, ty);
    }

    /// The first call that can fail in the chain `value` is the last step of, as `open_box()` in
    /// `open_box().send(5)`, whose own failure is another.
    fn fails_on_the_way(&mut self, value: &Expr) -> Option<String> {
        let mut at = value;
        let mut found = None;
        loop {
            at = match &at.kind {
                ExprKind::Call { callee, .. } => callee,
                ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } => {
                    found = self.failing_call(object).or(found);
                    object
                }
                _ => return found,
            };
        }
    }

    /// A call that can fail, as a message says it.
    fn failing_call(&mut self, call: &Expr) -> Option<String> {
        let ExprKind::Call { callee, .. } = &call.kind else { return None };
        let ty = self.peek_type(call);
        matches!(self.checker.settled(&ty), Type::Result(..)).then(|| match fennec_syntax::short_text(call) {
            Some(call) => format!("`{call}`"),
            None => format!("the call to `{}`", crate::loops::shown_place(callee)),
        })
    }

    /// The first call inside `value` whose failure nothing in it handles, as `cross(at)` in
    /// `f"at {cross(at)}"`: what an `except` after the whole was written for.
    fn fails_inside(&mut self, value: &Expr) -> Option<String> {
        let mut left = fennec_syntax::read::children(value);
        left.reverse();
        while let Some(part) = left.pop() {
            if matches!(part.kind, ExprKind::Else { .. }) {
                continue;
            }
            // Its `?` handles the call's own failure, and none of what it's given.
            if let ExprKind::Try { value: handled, .. } = &part.kind {
                left.extend(fennec_syntax::read::children(handled).into_iter().rev());
                continue;
            }
            if let Some(call) = self.failing_call(part) {
                return Some(call);
            }
            left.extend(fennec_syntax::read::children(part).into_iter().rev());
        }
        None
    }

    /// `except` after what isn't a call, as `total + f() except why:`, which can fail: it goes
    /// right after the call. What can't fail at all is told that instead, by `nothing_to_except`.
    pub(crate) fn not_after_a_call(&mut self, value: &Expr, ty: &Type) {
        if matches!(value.kind, ExprKind::Call { .. } | ExprKind::Else { .. })
            || !matches!(self.checker.settled(ty), Type::Result(..))
        {
            return;
        }
        self.error(
            Diagnostic::new("`except` goes right after the call it handles", value.span)
                .with_help("give the call a line of its own, as `got = f() except why:`, and use `got` here"),
        );
    }

    /// Checks `value except ...` for what's only `except`'s, before its block is checked as an
    /// `else` block is.
    pub(crate) fn except_rules(&mut self, value: &Expr, handler: &Expr) {
        // `except` after what isn't a call is said once its value is known, by `not_after_a_call`:
        // what can't fail is told only that.
        if let ExprKind::Else { .. } = &value.kind {
            self.error(except_beside_else(value.span));
        }
        let Some((name, body)) = handler.failure_named() else { return };
        if let Some((subject, arms)) = arms_under(name, body) {
            let at = (subject.span.start, subject.span.end);
            self.except_subjects.insert(at);
            for arm in arms {
                if self.except_arm(name, arm) {
                    self.except_refused.insert(at);
                }
            }
            return;
        }
        // A `match name:` right under it is refused with the old forms (`old_forms::nested_matches`),
        // which say to write its arms under the `except`: its ways out are looked at then.
        if nested_match(name, body).is_some() {
            return;
        }
        // What lowering writes in after a `with`'s block takes its way out again, which was looked at
        // as written.
        if !self.checker.again
            && let Some(span) = unused_way_out(body, name, handler.span)
        {
            let message = format!("`{name}` isn't used on this way out, so it drops the failure");
            let help = match self.only_failure(value) {
                _ if assigned_match(name, body) => format!(
                    "a `match` on it doesn't count as using it: write its `case`s right under `except {name}:`, with what each does"
                ),
                // Leaving without the failure is written by naming it, on the line.
                Some(error) => format!(
                    "{}; or, to leave without it, name it on the line: `except {error}(): {}`",
                    self.use_it(name),
                    way_out_at(body, span)
                ),
                None => self.use_it(name),
            };
            self.error(Diagnostic::new(message, span).with_help(help));
        }
    }

    /// `find(name) except LookupError(): None else "nobody"`, where the call gives a `T?`: the `else`
    /// is the case's own, so it never reaches the call's `None`, though the line reads as if it did.
    pub(crate) fn else_after_one_case(&mut self, value: &Type, handler: &Expr) {
        let Type::Result(given, _) = self.checker.settled(value) else { return };
        if !matches!(self.checker.settled(&given), Type::Optional(_)) {
            return;
        }
        let Some((name, body)) = handler.failure_named().filter(|(name, _)| is_one_case(name)) else {
            return;
        };
        let Some((_, [arm])) = arms_under(name, body) else { return };
        if let [Stmt { kind: StmtKind::Expr(gives), .. }] = arm.body.as_slice()
            && let ExprKind::Else { except: false, .. } = &gives.kind
            && on_the_line(arm)
        {
            self.error(except_beside_else(gives.span));
        }
    }

    /// The one error `value` fails with, when it has no cases, so `except E(): ...` handles all of
    /// it by name.
    fn only_failure(&mut self, value: &Expr) -> Option<String> {
        let ty = self.peek_type(value);
        let Type::Result(_, error) = self.checker.settled(&ty) else { return None };
        let Type::Named(error) = self.checker.settled(&error) else { return None };
        let info = self.checker.program.type_info(&error)?;
        (info.def.cases.is_empty() && !error.contains('.')).then_some(error)
    }

    /// The failure `except` handles, when `written` can't fail: there's nothing to handle. Building
    /// a value with `where` rules is said by name, as it once could fail.
    pub(crate) fn nothing_to_except(&mut self, value: &Type, written: &Expr) {
        let span = written.span;
        let settled = self.checker.settled(value);
        if let (ExprKind::Call { callee, .. }, Type::Named(built)) = (&written.kind, &settled)
            && matches!(&callee.kind, ExprKind::Name(name) if name == built)
            && self
                .checker
                .program
                .type_info(built)
                .is_some_and(|info| info.def.fields.iter().any(|field| field.rule.is_some()))
        {
            let message = format!(
                "building {} can't fail, so `except` has nothing to handle: a value that breaks a `where` rule stops the program",
                crate::types::a_named(built)
            );
            let help = "take `except` and its block off, and check what comes from outside before building with it; a load that breaks a rule fails cleanly";
            self.error(Diagnostic::new(message, span).with_help(help));
            return;
        }
        let help = match settled {
            Type::Optional(_) | Type::None => {
                "a value that may be `None` takes `else`, as `x = f() else default`".to_owned()
            }
            _ => "take `except` and its block off".to_owned(),
        };
        self.error(
            Diagnostic::new("this can't fail, so `except` has nothing to handle", span).with_help(help),
        );
    }

    /// One `case` arm under `except why:`, or the one case of `except Case(): value`. Whether it
    /// takes a whole type of error, which is refused.
    fn except_arm(&mut self, name: &str, arm: &MatchArm) -> bool {
        let one_case = is_one_case(name);
        let mut whole_type = false;
        for pattern in alternatives(&arm.pattern) {
            match pattern {
                Pattern::Bind(other) if !one_case => {
                    let message =
                        format!("`case {other}:` names the failure again, which `{name}` already names");
                    self.error(
                        Diagnostic::new(message, arm.header())
                            .with_help(format!("write `case _:` and use `{name}` in it")),
                    );
                }
                Pattern::Wildcard if one_case => {
                    self.error(Diagnostic::new("`except _` drops every failure", arm.span).with_help(
                        "name the failure, as `except why:`, and use it, or name the case it handles",
                    ));
                }
                Pattern::Wildcard => {
                    if let Some(span) = unused_way_out(&arm.body, name, arm.span) {
                        let message = format!("`case _:` takes every other failure, so it uses `{name}`");
                        self.error(Diagnostic::new(message, span).with_help(self.use_it(name)));
                    }
                }
                Pattern::Variant { name: owner, dotted: false, .. } if self.has_cases(owner) => {
                    whole_type = true;
                    let message = format!("`{owner}()` takes every case of `{owner}`, which drops them all");
                    self.error(Diagnostic::new(message, arm.header()).with_help(format!(
                        "name the cases it handles, as `case .{}():`, or write `except why:` and use `why`",
                        self.first_case(owner).unwrap_or_else(|| "Other".to_owned())
                    )));
                }
                _ => {}
            }
        }
        whole_type
    }

    fn has_cases(&self, owner: &str) -> bool {
        !owner.contains('.')
            && self.checker.program.type_info(owner).is_some_and(|info| !info.def.cases.is_empty())
    }

    fn first_case(&self, owner: &str) -> Option<String> {
        self.checker.program.type_info(owner)?.def.cases.first().map(|case| case.name.clone())
    }

    /// Whether this `match` is the one an `except`'s arms are written in as, by its subject's span:
    /// then a case it leaves out is the `except`'s.
    pub(crate) fn is_except_subject(&self, span: Span) -> bool {
        self.except_subjects.contains(&(span.start, span.end))
    }

    /// Whether this is such a `match` whose arms were refused already, so what it leaves out
    /// says nothing more.
    pub(crate) fn is_refused_except(&self, span: Span) -> bool {
        self.except_refused.contains(&(span.start, span.end))
    }
}

/// Whether the one case of `except Case(): value` gives its value on the same line: it starts with
/// the `:`, and an indented block starts at least a line's end and one column further on.
fn on_the_line(arm: &MatchArm) -> bool {
    arm.body.first().is_some_and(|first| first.span.start <= arm.span.start + 2)
}

fn except_beside_else(at: Span) -> Diagnostic {
    Diagnostic::new("`except` and `else` don't go on one line", at).with_help(
        "handle the failure on a line of its own, as `found = f() except why:`, then the `None`, as `x = found else ...`",
    )
}

/// The `match` an `except`'s arms are written in as: one statement that's a `match` over the
/// failure's name, which is written before the arms, after `except`. A `match` written in the
/// block has its subject after its own `match`.
pub(crate) fn arms_under<'h>(name: &str, body: &'h [Stmt]) -> Option<(&'h Expr, &'h [MatchArm])> {
    let [Stmt { kind: StmtKind::Expr(matched), .. }] = body else { return None };
    let ExprKind::Match { subject, arms } = &matched.kind else { return None };
    let named = matches!(&subject.kind, ExprKind::Name(found) if found == name);
    (named && subject.span.start < matched.span.start).then_some((subject.as_ref(), arms.as_slice()))
}

/// A `match` over the failure written in an `except` block, as its own statement.
pub(crate) fn nested_match(name: &str, body: &[Stmt]) -> Option<Span> {
    body.iter().find_map(|stmt| match &stmt.kind {
        StmtKind::Expr(Expr { kind: ExprKind::Match { subject, .. }, span })
            if matches!(&subject.kind, ExprKind::Name(found) if found == name) =>
        {
            Some(*span)
        }
        _ => None,
    })
}

/// Whether a line of the block gives a name what a `match` over the failure works out.
fn assigned_match(name: &str, body: &[Stmt]) -> bool {
    body.iter().any(|stmt| {
        matches!(&stmt.kind, StmtKind::Assign { value: Expr { kind: ExprKind::Match { subject, .. }, .. }, .. }
            if matches!(&subject.kind, ExprKind::Name(found) if found == name))
    })
}

fn alternatives(pattern: &Pattern) -> Vec<&Pattern> {
    match pattern {
        Pattern::Or(each) => each.iter().collect(),
        other => vec![other],
    }
}

/// The way out at `span`, as it starts: `return ...`, `break` or `continue`, or `...` for a value
/// the block ends with.
fn way_out_at(body: &[Stmt], span: Span) -> &'static str {
    match body.iter().find(|stmt| stmt.span == span).map(|stmt| &stmt.kind) {
        Some(StmtKind::Return(_)) => "return ...",
        Some(StmtKind::Break) => "break",
        Some(StmtKind::Continue) => "continue",
        _ => "...",
    }
}

/// The first way out of `body` on which `name` hasn't been used yet, or where it ends without
/// having used it: `at` when it's the block's end. A `fail` of a new failure is a way out that's
/// fine as it is, since that carries the failure's words along as a note (`Expr::made_already`).
fn unused_way_out(body: &[Stmt], name: &str, at: Span) -> Option<Span> {
    match ways_out(body, name, false) {
        Err(span) => Some(span),
        Ok(true) => None,
        Ok(false) => Some(body.last().map_or(at, |last| last.span)),
    }
}

/// Walks `body` with `used` saying whether `name` was used before it: the first way out that
/// leaves without using it, or whether it's used by the end.
fn ways_out(body: &[Stmt], name: &str, mut used: bool) -> Result<bool, Span> {
    for stmt in body {
        match &stmt.kind {
            // A new failure carries this one's words as a note. One made already carries what it
            // had, so it uses the failure only when it's made from it, as `why.with_note(...)` is.
            StmtKind::Fail(raised) => {
                let carries = raised
                    .raised_sides()
                    .iter()
                    .all(|side| !side.made_already() || side.made_from() == Some(name));
                return if used || carries || asked_of(raised, name) { Ok(true) } else { Err(stmt.span) };
            }
            StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue => {
                return if used || stmt_uses(stmt, name) { Ok(true) } else { Err(stmt.span) };
            }
            StmtKind::If { branches, otherwise } => {
                let mut every = otherwise.is_some();
                for (at, (cond, body)) in branches.iter().enumerate() {
                    let tested = used || uses(cond, name);
                    if at == 0 {
                        used = tested;
                    }
                    every &= ways_out(body, name, tested)?;
                }
                if let Some(body) = otherwise {
                    every &= ways_out(body, name, used)?;
                }
                used |= every;
            }
            StmtKind::While { cond, body } | StmtKind::For { iter: cond, body, .. } => {
                used |= uses(cond, name);
                ways_out(body, name, used)?;
            }
            _ => used |= stmt_uses(stmt, name),
        }
    }
    Ok(used)
}

/// Whether what a one-line `if` in `raised` asks reads `name`, as `fail second if second.at > first.at
/// else first` does: an `if` of its own over two `fail`s uses it there.
fn asked_of(raised: &Expr, name: &str) -> bool {
    match &raised.kind {
        ExprKind::Cond { then, cond, otherwise } => {
            uses(cond, name) || asked_of(then, name) || asked_of(otherwise, name)
        }
        _ => false,
    }
}

/// Whether a statement reads `name` into something that goes somewhere. Throwing it away with
/// `_ =` doesn't count, unless a call is given it first, as in `_ = report(why)`.
pub(crate) fn stmt_uses(stmt: &Stmt, name: &str) -> bool {
    if let StmtKind::Assign { target: Expr { kind: ExprKind::Name(target), .. }, value, .. } = &stmt.kind
        && target.starts_with('_')
    {
        return given_to_a_call(value, name);
    }
    let body = std::slice::from_ref(stmt);
    reads_in(&mut |look| fennec_syntax::read::in_stmts(body, look), name)
}

/// Whether `value` gives some call `name` or what's read from it. `str(why)` and its like only
/// turn it into something else.
fn given_to_a_call(value: &Expr, name: &str) -> bool {
    let mut given = false;
    fennec_syntax::read::in_expr(value, &mut |expr| {
        if let ExprKind::Call { callee, args } = &expr.kind
            && !matches!(&callee.kind, ExprKind::Name(called) if matches!(called.as_str(), "str" | "repr" | "len"))
        {
            given |= args.iter().any(|arg| uses(&arg.value, name));
        }
    });
    given
}

/// Whether `value` reads `name` into something that goes somewhere.
fn uses(value: &Expr, name: &str) -> bool {
    reads_in(&mut |look| fennec_syntax::read::in_expr(value, look), name)
}

/// Walks some code, calling what it's given on each expression in it.
type Walk<'w, 'a> = &'w mut dyn FnMut(&mut dyn FnMut(&'a Expr));

/// Whether what `walk` walks reads `name` anywhere but as what a `match` or an `is` looks at,
/// which says nothing of what failed.
fn reads_in(walk: Walk<'_, '_>, name: &str) -> bool {
    let is_name = |value: &Expr| matches!(&value.kind, ExprKind::Name(found) if found == name);
    let mut looked_at = Vec::new();
    walk(&mut |expr| match &expr.kind {
        ExprKind::Match { subject, .. } if is_name(subject) => looked_at.push(subject.span),
        ExprKind::Binary { op: BinOp::Is | BinOp::IsNot, lhs, .. } if is_name(lhs) => {
            looked_at.push(lhs.span);
        }
        _ => {}
    });
    let mut found = false;
    walk(&mut |expr| found |= is_name(expr) && !looked_at.contains(&expr.span));
    found
}
