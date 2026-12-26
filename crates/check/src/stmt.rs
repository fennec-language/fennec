//! Checking statements: blocks and their values, `if` and loops (and how they narrow
//! optionals), `return`, `fail`, `yield`, `with`, and nested functions.

use fennec_syntax::{BinOp, Diagnostic, Expr, ExprKind, FnDef, Span, Stmt, StmtKind, TypeExpr, UnaryOp};

use crate::effects;
use crate::function::{Binding, FnCx, Origin, Snapshot};
use crate::messages::unhandled;
use crate::parallel::Rounds;
use crate::types::{Type, article};

/// How a block or statement finishes: its value, and whether it always leaves early
/// (`return`, `fail`, `break` or `continue`), so nothing after it runs.
pub(crate) struct Flow {
    pub(crate) ty: Type,
    pub(crate) exits: bool,
}

impl Flow {
    pub(crate) fn unit() -> Flow {
        Flow { ty: Type::Unit, exits: false }
    }

    fn exit() -> Flow {
        Flow { ty: Type::Unknown, exits: true }
    }
}

impl FnCx<'_> {
    /// Checks a block in its own scope. `used` says whether its value is used, as a function
    /// body's or a `match` arm's is.
    pub(crate) fn block(&mut self, stmts: &[Stmt], used: bool) -> Flow {
        self.push(false);
        // A loop's body may be looked at more than once, with its names' types known better.
        let peeked = self.peeked.take();
        let flow = self.stmts(stmts, used);
        self.peeked = peeked;
        self.pop();
        flow
    }

    /// Checks statements in the current scope. A block's value is its last statement's.
    pub(crate) fn stmts(&mut self, stmts: &[Stmt], used: bool) -> Flow {
        let mut flow = Flow::unit();
        for (at, stmt) in stmts.iter().enumerate() {
            let last = at + 1 == stmts.len();
            if last && used && matches!(stmt.kind, StmtKind::Expr(_)) {
                self.expecting = self.tail.clone();
            }
            self.puts_first.extend(crate::put_first::come_first(stmt));
            let this = self.stmt(stmt, last && used);
            if matches!(stmt.kind, StmtKind::Expr(_)) && !(last && used) && !this.exits {
                match self.checker.settled(&this.ty) {
                    ty @ Type::Result(..) => {
                        if let StmtKind::Expr(expr) = &stmt.kind {
                            if let Type::Result(value, _) = &ty
                                && !matches!(**value, Type::Unit | Type::None)
                            {
                                self.checker.unused_failures.insert((expr.span.start, expr.span.end));
                            }
                            self.error(unhandled(expr, Some(&ty)));
                        }
                    }
                    _ if is_text_alone(stmt) => self.error(text_alone(stmt.span)),
                    ty if gives_something(&ty) => self.value_unused(stmt, &ty),
                    _ => {}
                }
            }
            // Code after leaving early never runs, but it's still checked. A value it ends on
            // isn't the block's, but takes what's expected of it where it can, so `[]` there
            // knows what it holds.
            if !flow.exits {
                flow = this;
            } else if last
                && used
                && let Some(tail) = self.tail.clone()
            {
                _ = self.checker.fits(&tail, &this.ty);
            }
        }
        flow
    }

    /// Reports a statement that gives a value nothing uses.
    fn value_unused(&mut self, stmt: &Stmt, ty: &Type) {
        match (self.discarding(stmt), self.only_gives(stmt)) {
            (Some(name), _) => self.error(removed_unused(ty, stmt.span, name)),
            (None, Some(said)) => self.error(new_value_unused(said, stmt.span)),
            (None, None) => self.error(unused(ty, stmt.span)),
        }
    }

    /// Reports the value a function's last line gives where the function gives nothing back, as
    /// `line.pop()` under `def shorten(ref line: list[int]):`. One whose last line only works out a
    /// value is told to write its return type instead, unless a bare `return` says it has none.
    pub(crate) fn last_value_unused(&mut self, body: &[Stmt], flow: &mut Flow, bare: bool) {
        let mut last = body.last();
        while let Some(StmtKind::With { body, .. }) = last.map(|stmt| &stmt.kind) {
            last = body.last();
        }
        let Some((stmt, expr)) = last.and_then(|stmt| Some((stmt, stmt_expr(stmt)?))) else { return };
        let ty = self.checker.settled(&flow.ty);
        if flow.exits || !gives_something(&ty) || matches!(ty, Type::Result(..)) {
            return;
        }
        if bare || self.changes_something(expr) || self.discarding(stmt).is_some() {
            self.value_unused(stmt, &ty);
            flow.ty = Type::Unit;
        }
    }

    /// Whether a line is a call made for what it changes: one that takes something as `ref`, or a
    /// method that changes what it's called on, as `board.add(score)` does.
    fn changes_something(&self, expr: &Expr) -> bool {
        let (callee, args) = match &expr.kind {
            ExprKind::Try { value, .. } | ExprKind::Else { value, .. } => {
                return self.changes_something(value);
            }
            ExprKind::Call { callee, args } => (callee, args),
            _ => return false,
        };
        if args.iter().any(|arg| arg.is_mut) {
            return true;
        }
        let ExprKind::Attr { object, name, .. } = &callee.kind else { return false };
        let Some(ty) = self.recorded(object.span).map(|ty| self.checker.settled(&ty)) else { return false };
        if let Some(found) = crate::builtins::method(&ty, name) {
            return found.changes;
        }
        let found = ty.type_name().and_then(|owner| self.checker.program.method(owner, name));
        found.is_some_and(|(_, entry)| entry.def.params.first().is_some_and(|param| param.is_mut))
    }

    fn stmt(&mut self, stmt: &Stmt, used: bool) -> Flow {
        match &stmt.kind {
            StmtKind::Expr(expr) => {
                if matches!(expr.kind, ExprKind::Match { .. }) {
                    self.statement_matches.push((expr.span.start, expr.span.end));
                }
                let ty = self.expr(expr);
                if crate::lend_lowering::never_passed(expr) {
                    Flow::exit()
                } else {
                    Flow { ty, exits: false }
                }
            }
            StmtKind::Assign { value, ty, .. } if crate::only_checked(stmt) => {
                self.known_from_here(value, ty.as_ref(), crate::ref_lowering::forgets(stmt));
                Flow::unit()
            }
            StmtKind::Assign { target, value, ty: Some(written), .. }
                if written.name == fennec_syntax::REF && written.args.is_empty() =>
            {
                if let ExprKind::Name(name) = &target.kind {
                    self.local_ref(name, value, target.span);
                }
                Flow::unit()
            }
            StmtKind::Assign { target, value, ty: Some(written), .. }
                if written.name == crate::lock::SHARED && written.args.is_empty() =>
            {
                if let ExprKind::Name(name) = &target.kind {
                    self.shared_declaration(name, value, target.span);
                }
                Flow::unit()
            }
            StmtKind::Assign { target, op, value, declare_mut, ty } => {
                self.assign_naming(target, *op, value, *declare_mut, ty.as_ref());
                Flow::unit()
            }
            StmtKind::If { branches, otherwise } => {
                self.if_stmt(branches, otherwise.as_deref(), used, stmt.span)
            }
            StmtKind::While { cond, body } => self.while_stmt(cond, body),
            StmtKind::For { names, is_mut, iter, body } => {
                self.for_loop(names, *is_mut, iter, body, stmt.span);
                Flow::unit()
            }
            StmtKind::Return(value) => self.return_stmt(value.as_ref(), stmt.span),
            StmtKind::Fail(error) => {
                self.fail(error);
                Flow::exit()
            }
            StmtKind::Yield(value) => self.yield_stmt(value, stmt.span),
            StmtKind::Assert(cond) => {
                if let Some((value, pattern)) = cond.asserted_failure() {
                    self.assert_fails(value, pattern, stmt.span);
                    self.record(cond.span, &Type::Bool);
                } else {
                    self.assert_shown_in_lock(cond);
                    // What an `assert` holds holds after it, as after `if not cond: fail`:
                    // `assert problem is not None` lets `problem.message` be read.
                    self.condition(cond, "assert");
                    self.track(cond);
                    let shown = self.shown_by(cond, true);
                    self.learn(&shown);
                }
                Flow::unit()
            }
            StmtKind::OnFailure { name, cleanup, body } => {
                self.on_failure(name, cleanup, stmt.span);
                self.block(body, used)
            }
            StmtKind::With { value, names, body, lock: true } => self.lock_block(value, names, body, used),
            StmtKind::With { value, names, body, .. } => self.with_block(value, names, body, used, stmt.span),
            StmtKind::Def(def) => {
                self.nested(def);
                Flow::unit()
            }
            StmtKind::Break | StmtKind::Continue => self.leave_loop(stmt),
            StmtKind::Pass => Flow::unit(),
            StmtKind::Lend { value, otherwise, .. } => self.lend(value, otherwise, stmt.span),
        }
    }

    /// `return`, with a value or not, against what the function says it gives back.
    fn return_stmt(&mut self, value: Option<&Expr>, span: Span) -> Flow {
        if self.lends.is_some() {
            if let Some(value) = value {
                self.expr(value);
            }
            self.error(
                Diagnostic::new(format!("`{}` is a `with` source, so it doesn't `return`", self.name), span)
                    .with_help(
                        "it gives its caller what it lends with `lend`; to stop before lending, `fail`",
                    ),
            );
            return Flow::exit();
        }
        if self.returns_from_nothing(span) {
            return Flow::exit();
        }
        if let Some(Expr { kind: ExprKind::Call { callee, .. }, span: call }) = value
            && matches!(&callee.kind, ExprKind::Name(name) if name == "Err")
        {
            self.returned_errs.insert((call.start, call.end), span);
        }
        let declared = self.declared.clone().filter(|_| !self.generator);
        // `return Err(...)` in a function that says `fails E` makes a result of both.
        let declared = match (value.as_ref().map(|value| &value.kind), &self.fails) {
            (Some(ExprKind::Call { callee, .. }), Some(error)) if matches!(&callee.kind, ExprKind::Name(name) if name == "Err" || name == "Ok") => {
                Some(Type::result(declared.unwrap_or(Type::Unit), error.clone()))
            }
            _ => declared,
        };
        let ty = match (value, &declared) {
            (Some(value), Some(declared)) => self.expr_as(value, declared),
            (Some(value), None) => self.expr(value),
            (None, _) => Type::Unit,
        };
        if let Some(value) = value {
            self.passes_up_unmarked(value, &ty);
            self.lent_not_given(value, &ty, "gives back");
            self.test_gives_nothing("return", value.span);
        }
        // A function that says `fails E` returns nothing without an arrow, or fails. A plain value
        // it returns anyway is told once, with the return type to write.
        let settled = self.checker.settled(&ty);
        let plain = settled.is_known()
            && !matches!(settled, Type::None | Type::Result(..))
            && !self.checker.is_error_type(&settled);
        let unsaid = self.fails.as_ref().filter(|_| !plain).map(|_| Type::Unit);
        let checked = self.declared.clone().or(unsaid);
        if let (Some(declared), Some(value)) = (checked, value) {
            match self.returned_failure(value, &ty, &declared) {
                Some(said) => self.error(said),
                None => match self.changed_where_it_is(value, &ty, &declared) {
                    Some(said) => self.error(said),
                    None => self.check_return(&declared, &ty, value.span),
                },
            }
        }
        if let (Some(declared), None) = (declared.filter(|ty| *ty != Type::Unit), value) {
            let declared = crate::types::a(&declared);
            self.error(
                Diagnostic::new(
                    format!("`{}` returns {declared}, but this gives back nothing", self.name),
                    span,
                )
                .with_help(format!("return {declared}, or change the return type")),
            );
        }
        self.returns.push(ty);
        Flow::exit()
    }

    /// `return int.parse(text)` in a function that says no `fails`: what it gives back fits, and
    /// its failure has nowhere to go, so the help says both changes, with the call and the failure.
    fn returned_failure(&mut self, value: &Expr, ty: &Type, declared: &Type) -> Option<Diagnostic> {
        let Type::Result(held, error) = self.checker.settled(ty) else { return None };
        if self.fails.is_some() || matches!(declared, Type::Result(..)) || !self.checker.fits(declared, &held)
        {
            return None;
        }
        let error = match error.as_ref() {
            Type::Errors(names) => names.join(" | "),
            other => other.source()?,
        };
        let written = fennec_syntax::short_text(value)?;
        let name = &self.name;
        Some(
            Diagnostic::new(format!("this can fail, but `{name}` doesn't say it `fails`"), value.span)
                .with_kind(fennec_syntax::Kind::UnhandledFailure)
            .with_help(
                format!(
                    "`{written}` can fail with `{error}`: write `{written}?` and add `fails {error}` after `{name}`'s return type, or handle it with `except`"
                ),
            ),
        )
    }

    /// `return items.sort()`, or `reverse` and the like, of a list or a dict the function gives
    /// back: each changes what it's called on and gives nothing.
    fn changed_where_it_is(&mut self, value: &Expr, ty: &Type, declared: &Type) -> Option<Diagnostic> {
        let ExprKind::Call { callee, .. } = &value.kind else { return None };
        let ExprKind::Attr { object, name, .. } = &callee.kind else { return None };
        if self.checker.settled(ty) != Type::Unit || !declared.is_collection() {
            return None;
        }
        let place = crate::loops::shown_place(object);
        let help = match name.as_str() {
            "sort" => format!(
                "write `return sorted({place})`, which gives a new list and leaves `{place}` as it was"
            ),
            "reverse" => {
                format!(
                    "write `return list(reversed({place}))`, which gives a new list and leaves `{place}` as it was"
                )
            }
            _ => format!("call it on a line of its own, then `return {place}`"),
        };
        let message = format!("`{name}` changes `{place}` where it is, and gives nothing back");
        Some(Diagnostic::new(message, value.span).with_help(help))
    }

    /// Refuses a value given back or yielded, by `word`, in a `test` block's own lines: nothing is
    /// there to take it.
    fn test_gives_nothing(&mut self, word: &str, span: Span) {
        // A function written in a test has the test's key with a name after it.
        if self.key.starts_with("test \"") && self.key.ends_with('"') {
            let message = format!("a test gives nothing back, so there's no value to `{word}` here");
            let help = "check the value with `assert`, and leave a test early with `return` alone";
            self.error(Diagnostic::new(message, span).with_help(help));
        }
    }

    /// `yield`, whose items have to fit `-> Iterator[T]`.
    fn yield_stmt(&mut self, value: &Expr, span: Span) -> Flow {
        self.not_under_lock(
            "`yield` can't pause",
            span,
            "work out the items under the lock, then yield them after the block",
        );
        let declared = match self.declared.clone().map(|declared| self.checker.settled(&declared)) {
            Some(Type::Result(value, _)) => Some(*value),
            declared => declared,
        };
        let item = match &declared {
            Some(Type::Iterator(item, _) | Type::List(item)) => Some(item.as_ref()),
            _ => None,
        };
        let ty = self.expr_where(value, item);
        self.lent_not_given(value, &ty, "yields");
        self.test_gives_nothing("yield", span);
        // A function that yields gives back its items one at a time, so it says so, once.
        if self.yields.is_empty()
            && let Some(other) = declared
            && !matches!(other, Type::Iterator(..) | Type::List(_) | Type::Unknown)
        {
            let item = self.checker.settled(&ty);
            let message = format!(
                "`{}` yields, so it gives back an `Iterator[{item}]`, not {}",
                self.name,
                crate::types::a(&other)
            );
            let help = format!("write `-> Iterator[{item}]`, or `return` a value in place of `yield`");
            self.error(Diagnostic::new(message, span).with_help(help));
        }
        // `-> Iterator[T]` says what each item it yields is.
        if let Some(Type::Iterator(item, _) | Type::List(item)) = self.declared.clone()
            && !self.checker.fits(&item, &ty)
        {
            let what = format!("what `{}` yields", self.name);
            self.mismatched(&what, &item, &ty, value.span);
        }
        self.yields.push(ty);
        Flow::unit()
    }

    /// `break` or `continue`, which only a loop can take.
    fn leave_loop(&mut self, stmt: &Stmt) -> Flow {
        if self.loops == 0 {
            let word = if matches!(stmt.kind, StmtKind::Break) { "break" } else { "continue" };
            self.error(
                Diagnostic::new(
                    format!("`{word}` is only for leaving a loop, and this isn't in one"),
                    stmt.span,
                )
                .with_help("to leave the function, use `return`"),
            );
        }
        Flow::exit()
    }

    /// A block's cleanup for what fails inside what it calls, with the failure in `name`. It
    /// runs instead of what follows, so what it learns goes no further.
    fn on_failure(&mut self, name: &str, cleanup: &[Stmt], at: Span) {
        let failure = self.fails.clone().unwrap_or(Type::Unknown);
        let before = self.snapshot();
        self.push(false);
        self.declare(name, failure, false, at);
        self.stmts(cleanup, false);
        self.pop();
        self.restore(&before);
    }

    fn fail(&mut self, error: &Expr) {
        if self.error_after_a_dot(error) || self.case_of_nothing_named(error) {
            return;
        }
        // A leading-dot case here is a case of the error the function says it fails with.
        let ty = match self.fails.clone().as_ref() {
            // `fails (Lost)`, a tuple of one, was refused where it's written.
            Some(Type::Tuple(only)) if let [one] = only.as_slice() => self.expr_as(error, one),
            Some(fails) => self.expr_as(error, fails),
            None => self.expr(error),
        };
        // A failure leaves every block it's made in, so what a `with` lends can't go in one
        // (fennec#2832).
        self.lent_not_given(error, &ty, "fails with");
        if self.checker.is_error_type(&ty) || matches!(ty, Type::Errors(_)) {
            self.errors.push(ty);
        } else if ty != Type::Unknown {
            self.error(
                Diagnostic::new(
                    format!("`fail` needs an error, but this is {}", article(&ty.kind())),
                    error.span,
                )
                .with_help(self.what_to_fail_with(&ty)),
            );
        }
    }

    /// What a `fail` of something that's no error should be given: the one the function `fails` with.
    fn what_to_fail_with(&self, given: &Type) -> String {
        let says = self.fails.as_ref().and_then(Type::type_name);
        // A struct where the function says no error, or says that very struct, is meant as one.
        if says.is_none_or(|says| given.type_name() == Some(says))
            && let Some((_, help)) = self.checker.program.no_error_yet(given)
        {
            return help;
        }
        let Some(info) = says.and_then(|name| self.checker.program.type_info(name)) else {
            return "declare error types with `error`, like `error NotFound:`".to_owned();
        };
        match info.def.cases.first() {
            Some(case) => format!(
                "give it a case of what the function `fails` with, as `fail .{}`",
                crate::messages::with_its_fields(case, "...")
            ),
            None => format!("give it what the function `fails` with, as `fail {}(...)`", info.def.name),
        }
    }

    /// Refuses `fail .NotFound(path)` in a function that says no `fails`, which is what a case after
    /// a dot is of. Looked for as a case, it would be one of an enum's, the standard library's too.
    fn case_of_nothing_named(&mut self, error: &Expr) -> bool {
        if self.fails.is_some() {
            return false;
        }
        let (named, args) = match &error.kind {
            ExprKind::Call { callee, args } => (&**callee, args.as_slice()),
            _ => (error, [].as_slice()),
        };
        let ExprKind::Variant(case) = &named.kind else { return false };
        let having = self.checker.program.errors_with_case(case, named.span);
        let after = if args.is_empty() { "" } else { "(...)" };
        let help = match having.as_slice() {
            [] => format!("name the error it's a case of, as `fail SaveError.{case}{after}`"),
            [one] if self.name == "main" || self.name == "test" => {
                format!("name it, as `fail {one}.{case}{after}`")
            }
            [one] => format!(
                "write `fails {one}` after the return type of `{}`, or name it here, as `fail {one}.{case}{after}`",
                self.name
            ),
            several => {
                let all: Vec<String> =
                    several.iter().map(|one| format!("`fail {one}.{case}{after}`")).collect();
                format!("name the one it's of: {}", all.join(" or "))
            }
        };
        let message =
            format!("`.{case}` is a case of what the function `fails` with, and this one doesn't say");
        let diagnostic = Diagnostic::new(message, named.span).with_help(help);
        self.unusable(diagnostic, args);
        true
    }

    /// Refuses `fail .Bad(why)` where `Bad` is an error and not a case of what the function fails
    /// with. Looked for as a case, it could be found in an enum of the standard library's.
    fn error_after_a_dot(&mut self, error: &Expr) -> bool {
        let (named, args) = match &error.kind {
            ExprKind::Call { callee, args } => (&**callee, args.as_slice()),
            _ => (error, [].as_slice()),
        };
        let Some(name) = fennec_syntax::visit::dotted_case(named) else { return false };
        let Some(fails) = self.fails.clone() else { return false };
        if !self.checker.is_error_type(&Type::Named(name.to_owned()))
            || self.case_owner(name, &fails, named.span).is_some()
        {
            return false;
        }
        let diagnostic = Diagnostic::new(format!("`{name}` is an error, not a case of one"), named.span)
            .with_help(format!("take out the dot: `fail {name}`"));
        self.unusable(diagnostic, args);
        true
    }

    /// `if`, `elif` and `else`. Each branch sees what the conditions before it ruled out,
    /// and afterwards each name holds what it held on any branch that didn't leave early.
    fn if_stmt(
        &mut self,
        branches: &[(Expr, Vec<Stmt>)],
        otherwise: Option<&[Stmt]>,
        used: bool,
        span: Span,
    ) -> Flow {
        for (cond, _) in branches {
            self.track(cond);
        }
        let mut before = self.snapshot();
        let mut ruled_out = Shown::default();
        let mut paths = Vec::new();
        let mut values = Vec::new();
        let mut written = Vec::new();
        let mut arms: Vec<Arm<'_>> = Vec::new();
        let mut left = None;
        for (cond, body) in branches {
            self.learn(&ruled_out);
            let mark = self.ended.len();
            self.condition(cond, "if");
            // What the condition changes holds in its own body and in all that's after it.
            self.come_back(&before, mark);
            before = self.snapshot();
            ruled_out.forget(&self.ended_since(mark));
            let mut known = ruled_out.clone();
            known.extend(self.shown_by(cond, true));
            arms.push((before.clone(), known, Some(body)));
            ruled_out.extend(self.shown_by(cond, false));
        }
        arms.push((before, ruled_out, otherwise));
        // With no `else`, what a branch ends on goes nowhere. Where a value is wanted, that there's
        // none is said once, of the whole `if`.
        let given = used && (otherwise.is_some() || self.tail.is_some());
        for (before, known, body) in arms {
            self.restore(&before);
            self.learn(&known);
            let flow = match body {
                Some(body) => self.block(body, given),
                None => Flow::unit(),
            };
            if !flow.exits {
                paths.push(self.snapshot());
                values.push(flow.ty);
                let mut last = Vec::new();
                crate::expect::given_last(body.unwrap_or_default(), &mut last);
                written.push(last);
            }
            left = Some(before);
        }
        // Where every path leaves, what follows is checked as from before the last.
        if let Some(before) = left {
            self.restore(&before);
        }
        self.merge(&paths);
        let ty = if otherwise.is_some() && used && !values.is_empty() {
            self.whole_beside_floats(&written, &mut values);
            self.join_paths(&written, &values, span, "the branches of this `if` give")
        } else {
            Type::Unit
        };
        // An `if` that leaves on every path has no value, like any other way of leaving.
        if paths.is_empty() {
            return Flow::exit();
        }
        Flow { ty, exits: false }
    }

    fn while_stmt(&mut self, cond: &Expr, body: &[Stmt]) -> Flow {
        self.forget_changed_in(body);
        self.forget_changed_by(cond);
        let named = matches!(&cond.kind, ExprKind::Binary { op: BinOp::Is, lhs, rhs }
            if self.names_what_it_holds(lhs, rhs, true));
        if !named {
            self.condition(cond, "while");
        }
        self.track(cond);
        let before = self.snapshot();
        let shown = self.shown_by(cond, true);
        self.learn(&shown);
        self.loops += 1;
        self.block(body, false);
        self.loops -= 1;
        let after = self.snapshot();
        self.merge(&[before, after]);
        let forever = matches!(cond.kind, ExprKind::Bool(true)) && !effects::breaks(body);
        if forever { Flow::exit() } else { Flow::unit() }
    }

    /// What a `for` runs for each item. `break` and `continue` are the loop's only here: in what it
    /// goes over, as in a `while`'s condition, they're for the loop around it.
    pub(crate) fn loop_body(&mut self, body: &[Stmt]) {
        self.loops += 1;
        self.stmts(body, false);
        self.loops -= 1;
    }

    /// `for mut` over a type of its own goes through its positions: its `def len` and the
    /// `mut` form of its `def []`, which gives the item's type. A type with only `def iter` makes
    /// copies, so a change to one would be lost. `None` for any other type.
    fn positions_item(&mut self, ty: &Type, in_parallel: bool, span: Span) -> Option<Type> {
        let ty = self.checker.settled(ty);
        let (Type::Named(name) | Type::Generic(name, _)) = &ty else { return None };
        let give_positions = format!(
            "give `{name}` positions: `def len(self) -> int` and the `ref` form, `def [](ref self, i: int)`"
        );
        let Some((key, entry)) = self.checker.program.method(name, "[]mut") else {
            if self.checker.program.method(name, "iter").is_some() {
                let message = format!(
                    "`for ref` can't change the items of {}, since its `iter` makes copies of them",
                    crate::types::a_named(name)
                );
                self.error(Diagnostic::new(message, span).with_help(give_positions));
            }
            return None;
        };
        let own_items = crate::protocols::writes_one_item(&entry.def);
        if self.checker.program.method(name, "len").is_none() {
            let message = format!("`for ref` over {} needs its `def len`", crate::types::a_named(name));
            self.error(Diagnostic::new(message, span).with_help(give_positions));
        } else if in_parallel && !own_items {
            let message = format!(
                "`for ref` over `parallel(...)` needs `{name}`'s `ref` form of `def []` to touch only its own item"
            );
            let help = "write it as `return self.field[i]`, or use a plain `for ref`";
            self.error(Diagnostic::new(message, span).with_help(help));
        }
        // The loop calls `len`, and `is_live` where there is one, so they're reached too, as the
        // ones of a library type have to be when only what's reached is checked.
        for counting in ["len", "is_live"] {
            if let Some((counted, _)) = self.checker.program.method(name, counting) {
                let _ = self.method_signature(&ty, &counted);
                self.note_lock_call(&counted, counting, span);
            }
        }
        self.note_lock_call(&key, "[]", span);
        self.method_signature(&ty, &key).map(|signature| signature.returns)
    }

    /// Checks a `for`. One that changes items and has two names is told apart by what it's over:
    /// the rounds of a `parallel` that `enumerate` counts are a loop as any, each given a position.
    fn for_loop(&mut self, names: &[String], is_mut: bool, iter: &Expr, body: &[Stmt], span: Span) {
        match names {
            [at, item] if is_mut && !self.numbers_rounds(iter) => {
                self.enumerate_ref((at, item), iter, body, span);
            }
            _ => self.for_stmt(names, is_mut, iter, body, span),
        }
    }

    fn for_stmt(&mut self, names: &[String], is_mut: bool, iter: &Expr, body: &[Stmt], span: Span) {
        if !is_mut && self.fields_loop(names, iter, body, span).is_some() {
            return;
        }
        let looped_before = self.looped_here.len();
        self.looped_here.extend(looped_here(iter));
        let gone_before = self.gone_through.len();
        self.gone_through.extend(paired_args(iter));
        self.runs_rounds_of(iter);
        let parallel = self.parallel_over(iter);
        if let (Some(call), Some(_)) = (crate::parallel::parallel_call(iter), parallel) {
            if crate::parallel::called_as_outer(call) {
                self.note_outer();
            }
            self.note_wait("`parallel`", call.span);
        }
        let mut refused = is_mut && parallel.is_none() && self.ref_over_copies(names, iter);
        if is_mut && !refused {
            let what = "`for ref` changes each item, so loop over something held in a mut name";
            self.mut_place(parallel.unwrap_or(iter), what);
        }
        if let Some(items) = parallel {
            self.rounds_at_once((names, is_mut), items, body);
        }
        let positions = match parallel.filter(|_| is_mut) {
            // What's split is `xs` itself, which needs no `def iter`.
            Some(items) => {
                let held = self.expr(items);
                let item = self.positions_item(&held, true, items.span);
                item.map(|item| self.rounds_items(iter, item))
            }
            None if is_mut => {
                let held = self.peek_type(iter);
                refused |= self.no_ref_over_keys(&held, names, iter);
                self.positions_item(&held, false, iter.span)
            }
            None => None,
        };
        let item = if let Some(item) = positions {
            if parallel.is_none() {
                self.expr(iter);
            }
            item
        } else {
            let iter_ty = self.expr(iter);
            self.item_type(&iter_ty, iter.span)
        };
        self.looped_here.truncate(looped_before);
        self.gone_through.truncate(gone_before);
        // Asked before the loop's names are there: one can be the name of what's looped over.
        let written = if is_mut { None } else { self.ref_loop_written(names, iter) };
        self.forget_changed_in(body);
        let before = self.snapshot();
        self.push(false);
        if let Some(items) = parallel {
            self.no_failing_generator_apart(&item, items.span);
            self.set_apart(Rounds::Loop);
        }
        // A `for ref` over text written in the source gives only such text (`literal.rs`). One
        // refused gives what's unknown, so its body says nothing more of a key it didn't mean.
        let item = if refused {
            Type::Unknown
        } else if is_mut && self.items_literal(parallel.unwrap_or(iter)) {
            let text = Type::LiteralStr;
            if self.numbers_rounds(iter) { Type::Tuple(vec![Type::Int, text]) } else { text }
        } else {
            item
        };
        self.bind_looped(names, (iter, &item), is_mut, span);
        self.lent_loop(is_mut, iter);
        self.ref_loops.push((names.to_vec(), written));
        self.loop_body(body);
        self.ref_loops.pop();
        self.pop();
        let after = self.snapshot();
        self.merge(&[before, after]);
    }

    /// The `for ref` that changes each item a plain loop gives, where it is, written out with the
    /// loop's names, when there's one: `for key, ref value in d.items():` for a dict's or a
    /// `Table`'s items or values, `for at, ref item in enumerate(items):`, and `for ref item in
    /// items:` over a list or a `Table` held in a name.
    fn ref_loop_written(&mut self, names: &[String], iter: &Expr) -> Option<String> {
        let by_key = |ty: &Type| matches!(ty, Type::Dict(..) | Type::Table(_));
        if let ([key, value], Some(held)) = (names, items_of(iter)) {
            let ty = self.peek_type(held);
            return by_key(&self.checker.settled(&ty)).then(|| items_loop(Some(key), Some(value), held));
        }
        let ExprKind::Call { callee, args } = &iter.kind else {
            let ty = self.peek_type(iter);
            let [item] = names else { return None };
            let over = fennec_syntax::short_text(iter)?;
            return matches!(self.checker.settled(&ty), Type::List(_) | Type::Table(_))
                .then(|| format!("for ref {item} in {over}:"));
        };
        match (&callee.kind, args.as_slice(), names) {
            (ExprKind::Attr { object, name, optional: false }, [], [value]) if name == "values" => {
                let ty = self.peek_type(object);
                by_key(&self.checker.settled(&ty)).then(|| items_loop(None, Some(value), object))
            }
            (ExprKind::Name(called), [arg], [at, item])
                if called == "enumerate" && arg.name.is_none() && self.lookup("enumerate").is_none() =>
            {
                let over = fennec_syntax::short_text(&arg.value)?;
                Some(format!("for {at}, ref {item} in enumerate({over}):"))
            }
            _ => None,
        }
    }

    /// `for key, ref value in x.items():`: each value of a dict, or item of a `Table`, changed where
    /// it is, with its key or its `Id`. `x` is a place held in a `mut` name. Once checked, it's
    /// written in as a loop over the keys or ids with `ref value = x[key]` (see
    /// `enumerate_lowering`).
    fn items_ref(&mut self, (key, item): (&str, &str), iter: &Expr, body: &[Stmt], span: Span) {
        let Some(held) = items_of(iter) else { return };
        self.mut_place(held, "`for ref` changes each value, so loop over something held in a mut name");
        let ty = self.expr(held);
        let (key_ty, item_ty, table) = match self.checker.settled(&ty) {
            Type::Dict(key, value) => (*key, *value, false),
            Type::Table(item) => (Type::Id(item.clone()), *item, true),
            Type::Unknown => (Type::Unknown, Type::Unknown, false),
            other => {
                let message = format!(
                    "`for key, ref value in x.items()` goes over a dict or a `Table`, but this is {}",
                    crate::types::a(&other)
                );
                self.error(Diagnostic::new(message, held.span).with_help(
                    "loop over `enumerate(items)` for a list's positions, as `for at, ref item in enumerate(items):`",
                ));
                (Type::Unknown, Type::Unknown, false)
            }
        };
        self.record(iter.span, &Type::iterator(Type::Tuple(vec![key_ty.clone(), item_ty.clone()])));
        self.checker.ref_items.insert((span.start, span.end), table);
        self.forget_changed_in(body);
        let before = self.snapshot();
        self.push(false);
        self.declare_as(key, key_ty, false, Origin::Loop, span);
        self.declare_as(item, item_ty, true, Origin::Loop, span);
        self.lent_loop(true, iter);
        self.loop_body(body);
        self.pop();
        let after = self.snapshot();
        self.merge(&[before, after]);
    }

    /// A dict's keys and a set's items are what it finds them by, so `for ref` can't change them
    /// where they are: what it changed would be a copy, and the dict or set would be as it was.
    /// Whether it was refused.
    fn no_ref_over_keys(&mut self, over: &Type, names: &[String], iter: &Expr) -> bool {
        let (message, instead) = match self.checker.settled(over) {
            Type::Dict(..) => (
                "`for ref` can't go over a dict: its keys are what find its values, so they can't change where they are",
                format!(
                    "change each value where it is with `{}`",
                    items_loop(None, names.first().map(String::as_str), iter)
                ),
            ),
            Type::Set(_) => (
                "`for ref` can't go over a set: its items are what it holds them by, so they can't change where they are",
                "make a new set from the changed items, as `{f(item) for item in items}`".to_owned(),
            ),
            _ => return false,
        };
        self.error(Diagnostic::new(message, iter.span).with_help(instead));
        true
    }

    /// `for ref value in d.values():`, or `d.keys()`, on a dict, or `.values()` on a `Table`: each
    /// gives copies, so it's refused, showing `.items()`, which changes each value where it is.
    /// Whether it was one.
    fn ref_over_copies(&mut self, names: &[String], iter: &Expr) -> bool {
        let ExprKind::Call { callee, args } = &iter.kind else { return false };
        let ExprKind::Attr { object, name: called, optional: false } = &callee.kind else { return false };
        if !args.is_empty() {
            return false;
        }
        let holder = self.peek_type(object);
        let message = match (called.as_str(), self.checker.settled(&holder)) {
            ("values", Type::Dict(..) | Type::Table(_)) => {
                "`for ref` can't change what `.values()` gives: each is a copy"
            }
            ("keys", Type::Dict(..)) => {
                "`for ref` can't go over a dict's keys: they're what find its values, so they can't change where they are"
            }
            _ => return false,
        };
        let value = names.first().map(String::as_str).filter(|_| called == "values");
        let help = format!("change each value where it is with `{}`", items_loop(None, value, object));
        self.error(Diagnostic::new(message, iter.span).with_help(help));
        true
    }

    /// `for at, ref item in enumerate(items):`: each item changed where it is, with its position.
    /// `items` needs positions, as a `for ref` over it does. Once checked, it's written in as a
    /// `for ref` that counts.
    fn enumerate_ref(&mut self, (at, item): (&str, &str), iter: &Expr, body: &[Stmt], span: Span) {
        if items_of(iter).is_some() {
            return self.items_ref((at, item), iter, body, span);
        }
        let positions = match &iter.kind {
            ExprKind::Call { callee, args }
                if let [arg] = args.as_slice()
                    && matches!(&callee.kind, ExprKind::Name(name) if name == "enumerate")
                    && self.lookup("enumerate").is_none()
                    && !self.checker.program.functions.contains_key("enumerate")
                    && arg.name.is_none()
                    && !arg.is_mut =>
            {
                Some(&arg.value)
            }
            _ => None,
        };
        let Some(items) = positions else {
            // What isn't known is told below: `for word, ref item in words.items:` forgets the `()`.
            let over = self.peek_type(iter);
            if self.checker.settled(&over) == Type::Unknown {
                let a_place = !matches!(iter.kind, ExprKind::Call { .. });
                return self.for_stmt(&[at.to_owned(), item.to_owned()], a_place, iter, body, span);
            }
            self.error(
                Diagnostic::new("`ref` with two names is for `enumerate(items)` or a dict's or `Table`'s `.items()`", iter.span)
                    .with_help("write `for at, ref item in enumerate(items):`, `for key, ref value in d.items():`, or `for ref item in items:`"),
            );
            return self.for_stmt(&[at.to_owned(), item.to_owned()], false, iter, body, span);
        };
        self.mut_place(items, "`for ref` changes each item, so loop over something held in a mut name");
        let held = self.peek_type(items);
        let item_ty = if let Some(item) = self.positions_item(&held, false, items.span) {
            self.expr(items);
            item
        } else {
            let ty = self.expr(items);
            self.item_type(&ty, items.span)
        };
        self.record(iter.span, &Type::iterator(Type::Tuple(vec![Type::Int, item_ty.clone()])));
        let item_ty = if self.items_literal(items) { Type::LiteralStr } else { item_ty };
        self.forget_changed_in(body);
        let before = self.snapshot();
        self.push(false);
        self.declare_as(at, Type::Int, false, Origin::Loop, span);
        self.declare_as(item, item_ty, true, Origin::Loop, span);
        self.lent_loop(true, iter);
        self.loop_body(body);
        self.pop();
        let after = self.snapshot();
        self.merge(&[before, after]);
    }

    /// Binds a loop's names to an item of `iter`. `for name, age in ages:` over a dict, which a loop
    /// goes over the keys of, is told to go over its `items()`.
    pub(crate) fn bind_looped(
        &mut self,
        names: &[String],
        (iter, item): (&Expr, &Type),
        is_mut: bool,
        span: Span,
    ) {
        // `for at, ref item in enumerate(parallel(items)):`, whose position can't change.
        if let (true, [at, changed], Type::Tuple(parts)) = (is_mut, names, item)
            && let [number, held] = parts.as_slice()
        {
            self.declare_as(at, number.clone(), false, Origin::Loop, span);
            self.declare_as(changed, held.clone(), true, Origin::Loop, span);
            return;
        }
        if let [_, _] = names
            && !matches!(
                self.checker.settled(item),
                Type::Tuple(_) | Type::Unknown | Type::Var(_) | Type::Optional(_)
            )
        {
            let over = self.peek_type(iter);
            let over = self.checker.settled(&over);
            let place = crate::loops::shown_place(iter);
            let names_text = names.join(", ");
            let told = match (&over, over.type_name()) {
                (Type::Dict(..), _) | (_, Some("SortedMap")) => Some((
                    format!("a loop over {} gives its keys, one name each", crate::types::a(&over)),
                    format!("go over both with `for {names_text} in {place}.items()`"),
                )),
                (Type::Table(_), _) => Some((
                    format!("a loop over {} gives its items, one name each", crate::types::a(&over)),
                    format!("go over each `Id` and its item with `for {names_text} in {place}.items()`"),
                )),
                (Type::List(held) | Type::Set(held) | Type::Array(held, _), _) => Some((
                    format!("can't unpack {} into 2 names", crate::types::a(held)),
                    format!("to count them, write `for {names_text} in enumerate({place})`"),
                )),
                _ => None,
            };
            if let Some((message, help)) = told {
                self.error(Diagnostic::new(message, iter.span).with_help(help));
                self.bind_names(names, &Type::Unknown, is_mut, (iter.span, span));
                return;
            }
        }
        self.bind_names(names, item, is_mut, (iter.span, span));
    }

    /// Binds a loop's names to an item: one name, or several unpacking a tuple. `spans`
    /// are what's looped over, for problems, and the loop, where the names are declared.
    pub(crate) fn bind_names(&mut self, names: &[String], item: &Type, is_mut: bool, spans: (Span, Span)) {
        let (span, at) = spans;
        if let [name] = names {
            self.declare_as(name, item.clone(), is_mut, Origin::Loop, at);
            return;
        }
        let parts = if self.checker.settled(item).maybe_none() {
            self.error(
                Diagnostic::new("each item here might be None, which has no parts", span).with_help(
                    "give the item one name, check it with `is not None`, and take its parts then",
                ),
            );
            vec![Type::Unknown; names.len()]
        } else {
            self.unpack(item, names.len(), span)
        };
        for (name, ty) in names.iter().zip(parts) {
            self.declare_as(name, ty, is_mut, Origin::Loop, at);
        }
    }

    /// The types of the parts of a tuple being unpacked into `count` names.
    pub(crate) fn unpack(&mut self, ty: &Type, count: usize, span: Span) -> Vec<Type> {
        match &self.checker.settled(ty) {
            Type::Tuple(items) if items.len() == count => return items.clone(),
            Type::Tuple(items) => {
                let help = if items.len() > count {
                    "give each a name, and `_` to one that isn't used, as `x, y, _ = place`"
                } else {
                    "take out the names it has no value for"
                };
                let message = format!("can't unpack {} values into {count} names", items.len());
                self.error(Diagnostic::new(message, span).with_help(help));
            }
            Type::Unknown => {}
            held if held.maybe_none() => self.error(crate::messages::might_be_none(span)),
            Type::Result(..) => self.error(crate::messages::unhandled_result(span)),
            Type::Var(_) => {
                let parts: Vec<Type> =
                    (0..count).map(|at| self.checker.fresh(span, crate::infer::Hole::Unpacked(at))).collect();
                let tuple = Type::Tuple(parts.clone());
                self.checker.fits(ty, &tuple);
                return parts;
            }
            // A source called outside a `with`, as in `out, into = channel[int](4)`.
            _ if self
                .checker
                .diagnostics
                .last()
                .is_some_and(|said| said.span == span && said.message.starts_with("this lends ")) => {}
            other => {
                let message = format!("can't unpack {} into {count} names", article(&other.kind()));
                let problem = Diagnostic::new(message, span);
                self.error(match other {
                    Type::List(_) | Type::Array(..) => {
                        let taken = if count == 2 { "first, second" } else { "first, second, *rest" };
                        problem.with_help(format!(
                            "a list can hold any number, so say what to do with the others: `match items:` and `case [{taken}]:`, or `first = items[0]`"
                        ))
                    }
                    Type::Named(name) if name == "Args" => problem.with_help(
                        "a program can be given any number, so look at `len(args)` first, then write `first = args[0]`",
                    ),
                    Type::Named(_) | Type::Generic(..) => {
                        problem.with_help("read its fields by name, as `spot.x`")
                    }
                    _ => problem,
                });
            }
        }
        vec![Type::Unknown; count]
    }

    /// An assignment, with the name a plain `name = value` gives noted while its value is
    /// checked, for what's said about the value, as a source called outside a `with`.
    fn assign_naming(
        &mut self,
        target: &Expr,
        op: Option<BinOp>,
        value: &Expr,
        declare_mut: bool,
        ty: Option<&TypeExpr>,
    ) {
        let naming = match (&target.kind, op) {
            (ExprKind::Name(name), None) => Some((name.clone(), (value.span.start, value.span.end))),
            _ => None,
        };
        let before = std::mem::replace(&mut self.naming, naming);
        self.assign_noting_arrows(target, op, value, declare_mut, ty);
        self.naming = before;
    }

    /// An assignment, with the arrow function it gives a name noted: what it may capture, and, for
    /// a name declared with it, the arrow itself (see `keep_function_value`).
    fn assign_noting_arrows(
        &mut self,
        target: &Expr,
        op: Option<BinOp>,
        value: &Expr,
        declare_mut: bool,
        ty: Option<&TypeExpr>,
    ) {
        self.note_arrow(target, value);
        // A value given to `_` is kept apart by span, so an `except` block on it needn't give one.
        let discarded = op.is_none()
            && matches!(&target.kind, ExprKind::Name(name)
                if name == "_" || name.starts_with(&format!("_{}", fennec_syntax::visit::HIDDEN)));
        if discarded {
            self.discarded.insert((value.span.start, value.span.end));
        }
        let reported = self.reported;
        self.making(value, |cx| cx.assign(target, op, value, declare_mut, ty));
        if discarded {
            self.discarded.remove(&(value.span.start, value.span.end));
        }
        // What the assignment refused already, as a type written for the name, is said once.
        if op.is_none() && !discarded && self.reported == reported {
            self.kept_as_a_value(target, value);
        }
        self.keep_function_value(target, value);
        self.keep_generator(target, value);
        self.note_function_value(target, value);
    }

    /// `name = value` where what's given has no value to hold: what a call that gives back
    /// nothing gives. Called where it's needed, it's fine.
    fn kept_as_a_value(&mut self, target: &Expr, value: &Expr) {
        let ExprKind::Name(name) = &target.kind else { return };
        let Some(given) = self.recorded(value.span).map(|ty| self.checker.settled(&ty)) else { return };
        let runs = matches!(
            value.kind,
            ExprKind::Call { .. }
                | ExprKind::Try { .. }
                | ExprKind::Else { .. }
                | ExprKind::Cond { .. }
                | ExprKind::Match { .. }
        );
        if given == Type::Unit && runs {
            let message = format!("`{name}` would hold nothing: what it calls gives back nothing");
            let help = format!("call it on a line of its own, without `{name} =`");
            self.error(Diagnostic::new(message, value.span).with_help(help));
            // Said once: what reads the name after this says nothing more.
            if let Some(binding) = self.binding_mut(name) {
                (binding.ty, binding.declared) = (Type::Unknown, Type::Unknown);
            }
        }
    }

    /// A function defined inside this one. It can read the names around it, but not change them.
    /// `work = () => ...`: an arrow function given to a name, which may capture a handle.
    fn note_arrow(&mut self, target: &Expr, value: &Expr) {
        let (ExprKind::Name(name), ExprKind::Lambda { params, body }) = (&target.kind, &value.kind) else {
            return;
        };
        let mut reads = Vec::new();
        fennec_syntax::visit::in_expr(&mut body.as_ref().clone(), &mut |seen| names_read(seen, &mut reads));
        self.note_closure(name, &reads, params);
    }

    /// What a nested function, `key`, does through each function value it reads from around it,
    /// of the names it `reads` that aren't its `own`.
    /// - A parameter of a function around it, of a function's type, read in any way, counts as
    ///   called by the nested function, as a direct call does (see `note_value_call`): handed on,
    ///   given to a local, or called in an arrow function, it's still called wherever the nested
    ///   function is.
    /// - An arrow function a local name was declared with counts for what its own body does, when
    ///   the name isn't `mut` (see `local_arrow`).
    /// - Anything else, as a `mut` name, or a list, an optional or a field holding function values,
    ///   a parameter's too, is checked as part of the function around it, so the nested function
    ///   counts for all that function does.
    ///
    /// A named function, which a local can hold too, isn't a function value here: calling it is a
    /// call of it, followed as any call is.
    fn captured_values(&mut self, reads: &[String], own: &[String], key: &str) {
        let mut around = false;
        for name in reads.iter().filter(|name| !own.contains(name)) {
            let Some((ty, _)) = self.lookup(name) else { continue };
            // A generator from around it is run wherever the nested function is, if it loops over it.
            if let Some(generator) = self.local_generator(name) {
                self.checker.values.captured_arrows.push((key.to_owned(), generator));
                continue;
            }
            if !self.checker.holds_function_value(&ty) {
                continue;
            }
            // By the type it's declared with, a function's or an optional one's, as callers' values
            // are followed (see `takes_function`), not by what it's narrowed to here.
            let declared = self.declared_type(name);
            let param = self.param_key(name).filter(|_| declared.is_some_and(|ty| self.takes_function(&ty)));
            if let Some((owner, param)) = param {
                self.checker.values.note_captured_param(key, owner, &param);
            } else if let Some(arrow) = self.local_arrow(name) {
                self.checker.values.captured_arrows.push((key.to_owned(), arrow));
            } else {
                around = true;
            }
        }
        if around {
            self.checker.own_callers.entry(self.key.clone()).or_default().insert(key.to_owned());
        }
    }

    /// Refuses what a function inside another can't be: each passes the check, and the build has
    /// no closure to make of it.
    fn not_inside(&mut self, def: &FnDef, reads: &[String]) {
        // A closure is of one type, so one with type parameters has nothing to be built as.
        if !def.generics.is_empty() {
            let message =
                format!("a function inside another can't have type parameters, as `{}` does", def.name);
            self.error(
                Diagnostic::new(message, def.span)
                    .with_help("move it to the top of the file, or write the types it takes here"),
            );
        }
        // A source is written in where its `with` is, whose names aren't the ones it reads.
        if def.ret.as_ref().is_some_and(|ret| ret.name == crate::lend::WITH) {
            let message = format!("a function inside another can't be a `with` source, as `{}` is", def.name);
            self.error(
                Diagnostic::new(message, def.span)
                    .with_help("move it to the top of the file, with what it reads as its parameters"),
            );
        }
        // A generator holds what it reads, and can't hold itself.
        if fennec_syntax::fuse::has_yield(&def.body) && reads.contains(&def.name) {
            let message = format!("a generator inside a function can't call itself, as `{}` does", def.name);
            self.error(
                Diagnostic::new(message, def.span)
                    .with_help("move it to the top of the file, with what it reads as its parameters"),
            );
        }
    }

    /// The key a function written inside this one is checked by: `main.bump`, and `main.bump'2` for a
    /// second one by that name, in another block, which is another function with a type of its own.
    fn nested_key(&mut self, def: &FnDef) -> String {
        let seen = self.nested_at.entry(def.name.clone()).or_default();
        let at = seen.iter().position(|span| *span == def.span).unwrap_or_else(|| {
            seen.push(def.span);
            seen.len() - 1
        });
        crate::program::nested_key(&self.key, &def.name, at)
    }

    fn nested(&mut self, def: &FnDef) {
        let own: Vec<String> = def.params.iter().map(|param| param.name.clone()).collect();
        let reads: Vec<String> =
            fennec_syntax::sight::used_from_outside(&def.body, &own).into_iter().collect();
        self.note_closure(&def.name, &reads, &own);
        self.note_nested_function(def);
        let key = self.nested_key(def);
        // A function written inside another is keyed by both their names, which a std module's
        // function can have, as `core.str.padding`: std's code would call the program's.
        if self.report && self.checker.program.functions.get(&key).is_some_and(|entry| entry.prelude) {
            let message = format!(
                "`{key}` is the standard library's own name, so a function inside `{}` can't be called `{}`",
                self.key, def.name
            );
            self.error(Diagnostic::new(message, def.span).with_help("call it something else"));
        }
        self.not_inside(def, &reads);
        self.captured_values(&reads, &own, &key);
        let mut captured = self.visible();
        let function = Type::Function(key.clone());
        captured.push(Binding {
            name: def.name.clone(),
            ty: function.clone(),
            declared: function.clone(),
            is_mut: false,
            origin: Origin::Captured,
            mut_at: None,
            to_every: false,
            param_of: None,
            stands_at: Vec::new(),
            arrow: None,
            alias: None,
            generator: None,
            in_case: false,
        });
        let report = self.report;
        let inherited = self.generics.clone();
        let handed = self.checker.generators_handed_up.len();
        let around = self.checker.around.len();
        self.checker.around.extend(self.assigned.iter().chain(&self.written).cloned());
        self.checker.check_nested(&key, def, &captured, !report, inherited);
        self.checker.around.truncate(around);
        // What it couldn't tell about a name of this function's, this function looks at again.
        let handed_up: Vec<_> = self.checker.generators_handed_up.drain(handed..).collect();
        self.pending_generators.extend(handed_up);
        self.declare(&def.name, function, false, def.span);
        self.lent_to_nested(&def.name, &reads);
    }

    /// Checks a condition is a bool.
    pub(crate) fn condition(&mut self, cond: &Expr, keyword: &str) {
        let ty = self.expr(cond);
        self.is_condition(&ty, cond, keyword);
    }

    /// Checks a condition of type `ty` is a bool.
    pub(crate) fn is_condition(&mut self, ty: &Type, cond: &Expr, keyword: &str) {
        if !self.checker.fits(&Type::Bool, ty) {
            let counted = self.counted(ty);
            self.error(crate::messages::not_bool(keyword, (ty, counted), (cond, cond.span)));
        }
    }
}

/// The names a condition shows aren't None, when it's `true` or when it's `false`:
/// `x is not None` when true, `x is None` when false, and `and`, `or` and `not` of those. A
/// field path like `player.weapon` counts as a name.
pub(crate) fn not_none(cond: &Expr, when: bool) -> Vec<String> {
    match &cond.kind {
        ExprKind::Binary { op: op @ (BinOp::Is | BinOp::IsNot), lhs, rhs } => match (path(lhs), &rhs.kind) {
            (Some(path), ExprKind::None) if (*op == BinOp::IsNot) == when => vec![path],
            _ => Vec::new(),
        },
        ExprKind::Binary { op: BinOp::And, lhs, rhs } if when => {
            not_none(lhs, true).into_iter().chain(not_none(rhs, true)).collect()
        }
        ExprKind::Binary { op: BinOp::Or, lhs, rhs } if !when => {
            not_none(lhs, false).into_iter().chain(not_none(rhs, false)).collect()
        }
        ExprKind::Unary { op: UnaryOp::Not, expr } => not_none(expr, !when),
        _ => Vec::new(),
    }
}

/// A name, a member of its union by its written name, and whether the name holds that member.
pub(crate) type Member = (String, String, bool);

/// What a condition shows: the names that aren't None, and what's known of the unions names hold.
#[derive(Clone, Default)]
pub(crate) struct Shown {
    pub(crate) not_none: Vec<String>,
    pub(crate) members: Vec<Member>,
}

impl Shown {
    pub(crate) fn extend(&mut self, other: Shown) {
        self.not_none.extend(other.not_none);
        self.members.extend(other.members);
    }

    /// Takes out what's shown of each of `ended`, which has changed since.
    pub(crate) fn forget(&mut self, ended: &[String]) {
        self.not_none.retain(|name| !ended.contains(name));
        self.members.retain(|(name, ..)| !ended.contains(name));
    }
}

/// One way through an `if`: what every name holds as it starts, what's shown there, and its body,
/// if it has one.
type Arm<'s> = (Snapshot, Shown, Option<&'s [Stmt]>);

/// What a condition shows about which member of a union a name holds, when it's `true` or when
/// it's `false`: `s is Circle` shows `s` holds a `Circle` when true and doesn't when false, and
/// `and`, `or` and `not` combine them as for `None`. Each is the path, the member's written name,
/// and whether it holds that member.
pub(crate) fn members(cond: &Expr, when: bool) -> Vec<Member> {
    match &cond.kind {
        ExprKind::Binary { op: op @ (BinOp::Is | BinOp::IsNot), lhs, rhs } => match (path(lhs), &rhs.kind) {
            // A `with` source's type, written in as its own (`sight::outer`), is the type.
            (Some(path), ExprKind::Name(member)) => {
                let member = fennec_syntax::sight::outer(member).unwrap_or(member);
                vec![(path, member.to_owned(), (*op == BinOp::Is) == when)]
            }
            _ => Vec::new(),
        },
        ExprKind::Binary { op: BinOp::And, lhs, rhs } if when => {
            members(lhs, true).into_iter().chain(members(rhs, true)).collect()
        }
        ExprKind::Binary { op: BinOp::Or, lhs, rhs } if !when => {
            members(lhs, false).into_iter().chain(members(rhs, false)).collect()
        }
        ExprKind::Unary { op: UnaryOp::Not, expr } => members(expr, !when),
        _ => Vec::new(),
    }
}

/// The field path an assignment to `expr` changes: the path itself, or for an item, the path of
/// what holds it, as `holder.items` for `holder.items[0].x`. None when it isn't a place.
pub(crate) fn changed_path(expr: &Expr) -> Option<String> {
    path(expr).or_else(|| match &expr.kind {
        ExprKind::Attr { object, optional: false, .. } | ExprKind::Index { object, .. } => {
            changed_path(object)
        }
        _ => None,
    })
}

/// Whether a path is a place a name stood for before it was written in, which is what a check of
/// that name narrows: a field or an item a `ref` name was, as `held.@at` and `row.[item__place9_0]`,
/// or what a `lock` holds, as `held__lock.value`.
pub(crate) fn stands_for_name(path: &str) -> bool {
    match path.rsplit_once('.') {
        Some((_, last)) if last.starts_with(['[', '@']) => true,
        Some((root, "value")) => {
            crate::lend_lowering::before_hidden(root).ends_with(crate::lock_lowering::HELD)
        }
        _ => false,
    }
}

/// The path of a name, or of a place that stood for one.
pub(crate) fn followed(place: &Expr) -> Option<String> {
    path(place).filter(|path| matches!(place.kind, ExprKind::Name(_)) || stands_for_name(path))
}

/// The places a condition checks with `is` and `is not`.
pub(crate) fn checked_places(cond: &Expr) -> Vec<&Expr> {
    match &cond.kind {
        ExprKind::Binary { op: BinOp::Is | BinOp::IsNot, lhs, .. } => vec![lhs],
        ExprKind::Binary { op: BinOp::And | BinOp::Or, lhs, rhs } => {
            checked_places(lhs).into_iter().chain(checked_places(rhs)).collect()
        }
        ExprKind::Unary { op: UnaryOp::Not, expr } => checked_places(expr),
        _ => Vec::new(),
    }
}

/// A name, or a path of fields from one: `player.weapon`. An item is a step of one only where a
/// `ref` name stood for it before it was written in (`ref_lowering`), as `row.[item__place9_0]`:
/// one a program reaches by an index of its own can be another by the next time it does. A field a
/// `ref` name stood for is a step of its own too, as `held.@at`: what the name was known to hold is
/// kept apart from what a check of `held.at` itself shows.
pub(crate) fn path(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name.clone()),
        ExprKind::Attr { object, name, optional: false } => {
            let named = if crate::ref_lowering::stood_for(expr.span) { "@" } else { "" };
            path(object).map(|object| format!("{object}.{named}{name}"))
        }
        ExprKind::Index { object, index } if crate::compiler_written(expr.span) => {
            let at = match &index.kind {
                ExprKind::Name(name) if name.contains("__") => name.clone(),
                ExprKind::Int(at) => at.to_string(),
                ExprKind::Str(at) => format!("{at:?}"),
                _ => return None,
            };
            path(object).map(|object| format!("{object}.[{at}]"))
        }
        _ => None,
    }
}

fn names_read(expr: &Expr, reads: &mut Vec<String>) {
    if let ExprKind::Name(name) = &expr.kind {
        reads.push(name.clone());
    }
}

/// Whether a value is something, so a statement that gives it and drops it loses it.
fn gives_something(ty: &Type) -> bool {
    !matches!(ty, Type::Unit | Type::Unknown | Type::Var(_) | Type::None)
}

/// Whether a statement is only text, as Python's docstring is.
fn is_text_alone(stmt: &Stmt) -> bool {
    matches!(&stmt.kind, StmtKind::Expr(expr) if matches!(expr.kind, ExprKind::Str(_) | ExprKind::FStr(_)))
}

/// Text on a line of its own, as a docstring: it does nothing, and a doc comment is `##`.
fn text_alone(span: Span) -> Diagnostic {
    Diagnostic::new("a string on its own line does nothing", span)
        .with_help("a doc comment is `##` above what it's about, as `## Doubles a number.` above the `def`")
}

impl FnCx<'_> {
    /// Where `remove` is written in a statement that only takes something out of a list, a set or a
    /// dict, as `items.remove(x)`: `discard` is the one that gives nothing back, so it's the fix.
    /// For a statement that's a call made only for the new value it gives, `sorted(x)`,
    /// `reversed(x)` or a method of text, what to say: that it leaves what it's given as it was,
    /// and what to write.
    fn only_gives(&self, stmt: &Stmt) -> Option<(String, String)> {
        let StmtKind::Expr(Expr { kind: ExprKind::Call { callee, args }, .. }) = &stmt.kind else {
            return None;
        };
        match (&callee.kind, args.as_slice()) {
            (ExprKind::Name(name), [given]) if matches!(name.as_str(), "sorted" | "reversed") => {
                let held = fennec_syntax::short_text(&given.value)?;
                let in_place = if name == "sorted" { "sort" } else { "reverse" };
                let message = format!("`{name}` gives back a new list and leaves `{held}` as it is");
                let said = format!(
                    "use what it gives, as `{held} = {name}({held})` with `{held}` declared `mut`, or {in_place} it in place with `{held}.{in_place}()`"
                );
                Some((message, said))
            }
            // One that gives back text, as `upper` and `strip` do: `name = name.upper()` then fits.
            (ExprKind::Attr { object, name, .. }, _)
                if [object.span, stmt.span].iter().all(|at| {
                    self.recorded(*at).is_some_and(|ty| self.checker.settled(&ty) == Type::Str)
                }) =>
            {
                let held = fennec_syntax::short_text(object)?;
                let written = fennec_syntax::short_text(stmt_expr(stmt)?)?;
                let message = format!("`{name}` gives back new text and leaves `{held}` as it is");
                let said = format!("use what it gives, as `{held} = {written}` with `{held}` declared `mut`");
                Some((message, said))
            }
            _ => None,
        }
    }

    fn discarding(&self, stmt: &Stmt) -> Option<Span> {
        let StmtKind::Expr(expr) = &stmt.kind else { return None };
        let ExprKind::Call { callee, .. } = &expr.kind else { return None };
        let ExprKind::Attr { object, name, optional: false } = &callee.kind else { return None };
        let collection = matches!(self.recorded(object.span)?, Type::List(_) | Type::Set(_));
        let start = callee.span.end.checked_sub(u32::try_from(name.len()).ok()?)?;
        (name == "remove" && collection).then_some(Span { start, end: callee.span.end })
    }
}

/// `items.remove(x)` on a line of its own: `remove` gives back what it took out, which nothing
/// uses, and `discard` is the one that only takes it out.
fn removed_unused(ty: &Type, span: Span, name: Span) -> Diagnostic {
    Diagnostic::new(format!("this gives back {}, and nothing uses it", crate::types::a(ty)), span)
        .with_help(
            "to only take it out, write `discard`, which gives nothing back: `fennec fix` makes this change",
        )
        .with_fix(name, "discard")
}

/// A call made only for the new value it gives, which leaves what it's given as it was, thrown
/// away. `_ = ...` there would keep the mistake, as `_ = sorted(scores)` still prints them
/// unsorted, so it says what to write instead, from the call.
fn new_value_unused((message, help): (String, String), span: Span) -> Diagnostic {
    Diagnostic::new(message, span).with_help(help)
}

/// A statement's value, thrown away without saying so. Throwing it away could hide a mistake,
/// like `sorted(scores)` for `scores.sort()`, so it's a fix to make by hand.
fn unused(ty: &Type, span: Span) -> Diagnostic {
    Diagnostic::new(format!("this gives back {}, and nothing uses it", crate::types::a(ty)), span).with_hint(
        "use it, or throw it away on purpose with `_ = ...`",
        Span { start: span.start, end: span.start },
        "_ = ",
    )
}

/// The expression a statement is, if it's one.
fn stmt_expr(stmt: &Stmt) -> Option<&Expr> {
    match &stmt.kind {
        StmtKind::Expr(expr) => Some(expr),
        _ => None,
    }
}

/// The place `x` in `x.items()`, the iterable of `for key, ref value in x.items():`.
fn items_of(iter: &Expr) -> Option<&Expr> {
    let ExprKind::Call { callee, args } = &iter.kind else { return None };
    let ExprKind::Attr { object, name, optional: false } = &callee.kind else { return None };
    (name == "items" && args.is_empty()).then_some(object.as_ref())
}

/// `for key, ref value in d.items():`, which changes each value of a dict where it is, with the
/// names a loop gave where it gave them, over `held` as it's written, or `d`.
pub(crate) fn items_loop(key: Option<&str>, value: Option<&str>, held: &Expr) -> String {
    let held = fennec_syntax::short_text(held).unwrap_or_else(|| "d".to_owned());
    format!("for {}, ref {} in {held}.items():", key.unwrap_or("key"), value.unwrap_or("value"))
}

/// What a `for` over `iter` loops over right there: `iter` itself when it's a `?`, as in
/// `for x in made()?`, and each argument of an `enumerate` or `zip` it is, as a named generator
/// that can fail, or `made()?`, is.
fn looped_here(iter: &Expr) -> Vec<Span> {
    if matches!(iter.kind, ExprKind::Try { .. }) { vec![iter.span] } else { paired_args(iter) }
}

/// Each argument of the `enumerate` or `zip` that `iter` is, by span.
pub(crate) fn paired_args(iter: &Expr) -> Vec<Span> {
    match &iter.kind {
        ExprKind::Call { callee, args } if matches!(&callee.kind, ExprKind::Name(name) if name == "enumerate" || name == "zip") => {
            args.iter().map(|arg| arg.value.span).collect()
        }
        _ => Vec::new(),
    }
}
