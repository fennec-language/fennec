//! `parallel(xs)` for a backend that runs it on threads. The work for a range of the list's
//! positions is lifted into a function of its own, as an arrow function is: its first
//! parameters take what it captures, then the list, then where the range starts and ends. The
//! function goes through its range one position at a time, as an ordinary counted loop, so the
//! backend compiles it like any other. Then a builtin, given the list and a closure of that
//! function, runs it over ranges covering the list, on as many threads as the backend likes:
//! - `for x in parallel(xs): body` becomes `parallel.for(xs, range)`. The checker has made sure
//!   the body writes only its own item and names, so its iterations are independent. A
//!   `for mut x` puts each changed item back where it came from, with `list.put_back`, and
//!   `parallel.for` then changes the list, as `list.append` does. The list is made the loop's
//!   own first (`list.own`), so the change reaches only it.
//! - `[f(x) for x in parallel(xs)]` becomes `parallel.map(xs, range)`. The range takes the new
//!   list too, and puts each item's result at its position, with `parallel.put`.
//! - `sum(f(x) for x in parallel(xs))` becomes `parallel.sum(xs, range, start)`. The range gives
//!   back its partial, folded from its first item, and the backend adds them in the runtime's
//!   fixed tree, so it's the same bit for bit however many threads run.
//!
//! `put` and `put_back` write the list in place, never copying it, yet say `changes: false`.
//! That's sound only because the list is the call's alone before any range runs (the runtime
//! makes `put`'s list new, and `list.own` makes `put_back`'s the loop's own) and the
//! runtime's ranges never overlap, so no position is written twice and nothing else holds the
//! list to see the write. A backend has to treat them as these stores, not as changes it may
//! make a copy for.
//!
//! A sum's range starts its partial from its first item, reading `xs[from]` before anything
//! else, so it must never be given an empty range. The runtime never does:
//! `fennec_parallel_reduce` gives back the start at once for an empty list, and splits only
//! ranges longer than a leaf, at their middle, so each half holds at least one position.
//!
//! - One with an `if`, or that makes a set or a dict, becomes `parallel.keep`: each range puts one
//!   list, of what it kept, in the runtime's list for them. After the call they're put together in
//!   order, a list by `parallel.joined`, which moves their items.
//! - A `break` says so in a list of one number that every range reads (`parallel.stop`), and a round
//!   asks before it starts (`parallel.stopped`). The rounds that are running finish.
//!
//! This is done only when the backend asks (`Options::outline_parallel`), and only where the
//! lifted function can hold what's written: a generator whose item can fail is lowered as before,
//! which runs its rounds in order (#3210). The checker refuses a `return` or `yield` in a round.

use std::collections::HashMap;

use fennec_check::Type;
use fennec_syntax::{BinOp, CompKind, Expr, ExprKind, Span, Stmt, StmtKind, visit};

use super::collections::Parts;
use super::generics::FunctionInstance;
use super::lists::{Back, Counting};
use super::where_it_is::OWN;
use super::{Lowered, Lowering, Tail};
use crate::{InstKind, LocalId, Operand};

/// What a loop goes over when it's `parallel(xs)` with one plain argument: `xs`.
pub(super) fn parallel_items(iter: &Expr) -> Option<&Expr> {
    only_given(iter, "parallel")
}

/// What `enumerate` counts in `enumerate(parallel(xs))`: `parallel(xs)`.
pub(super) fn numbered_rounds(iter: &Expr) -> Option<&Expr> {
    only_given(iter, "enumerate").filter(|call| parallel_items(call).is_some())
}

/// Whether what a loop goes over is `parallel(xs)`, each item's position with it or not.
pub(super) fn has_rounds(iter: &Expr) -> bool {
    parallel_items(numbered_rounds(iter).unwrap_or(iter)).is_some()
}

/// What a call to `called` is given, where that's one plain argument.
fn only_given<'e>(call: &'e Expr, called: &str) -> Option<&'e Expr> {
    let ExprKind::Call { callee, args } = &call.kind else { return None };
    let ExprKind::Name(name) = &callee.kind else { return None };
    let [first] = args.as_slice() else { return None };
    (name == called && first.name.is_none() && !first.is_mut).then_some(&first.value)
}

/// What each round of a `parallel` loop, comprehension or sum takes.
#[derive(Clone)]
struct Rounds<'e> {
    /// The name its item's position goes by, in `for at, item in enumerate(parallel(items))`.
    at: Option<&'e String>,
    /// The names its item goes by, or its item's parts do.
    names: &'e [String],
    /// The list the items are in, and what they are.
    items: &'e Expr,
    item: Type,
}

impl Rounds<'_> {
    /// Every name a round has of its own.
    fn own(&self) -> Vec<&str> {
        self.at.into_iter().chain(self.names).map(String::as_str).collect()
    }
}

/// Whether a body can be lifted into a function: it doesn't leave the function, or yield, and it
/// fails, with `?` or `fail`, only when `failing` says it may. A nested function's or arrow
/// function's own body doesn't count.
fn liftable(body: &[Stmt], failing: bool) -> bool {
    body.iter().all(|stmt| match &stmt.kind {
        StmtKind::Return(_) | StmtKind::Yield(_) => false,
        StmtKind::Fail(_) => failing,
        StmtKind::If { branches, otherwise } => {
            branches.iter().all(|(_, block)| liftable(block, failing))
                && otherwise.as_deref().is_none_or(|block| liftable(block, failing))
        }
        StmtKind::While { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::With { body, .. }
        | StmtKind::OnFailure { body, .. } => liftable(body, failing),
        _ => true,
    }) && (failing || !tries(body))
        && arm_blocks(body).iter().all(|block| liftable(block, failing))
}

/// Whether a body fails anywhere outside a nested function's own body: with `?`, or with `fail`.
fn fails_in(body: &[Stmt]) -> bool {
    tries(body)
        || body.iter().any(|stmt| match &stmt.kind {
            StmtKind::Fail(_) => true,
            StmtKind::If { branches, otherwise } => {
                branches.iter().any(|(_, block)| fails_in(block))
                    || otherwise.as_deref().is_some_and(fails_in)
            }
            StmtKind::While { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. }
            | StmtKind::OnFailure { body, .. } => fails_in(body),
            _ => false,
        })
        || arm_blocks(body).iter().any(|block| fails_in(block))
}

/// Which of `break` and `continue` may end a round of a loop with this body: those outside its own
/// loops. One in an expression's block, as in `except why: break`, counts wherever it is.
fn ends_rounds(body: &[Stmt]) -> Ends {
    let mut ends = Ends::default();
    ends.find_in(body);
    for block in arm_blocks(body) {
        ends.find_in(&block);
    }
    ends
}

/// How a body may end its loop's round before the body's own end.
#[derive(Clone, Copy, Default)]
struct Ends {
    breaks: bool,
    continues: bool,
}

impl Ends {
    fn find_in(&mut self, body: &[Stmt]) {
        for stmt in body {
            match &stmt.kind {
                StmtKind::Break => self.breaks = true,
                StmtKind::Continue => self.continues = true,
                StmtKind::If { branches, otherwise } => {
                    for (_, block) in branches {
                        self.find_in(block);
                    }
                    self.find_in(otherwise.as_deref().unwrap_or_default());
                }
                StmtKind::With { body, .. } | StmtKind::OnFailure { body, .. } => self.find_in(body),
                _ => {}
            }
        }
    }
}

/// The blocks of statements the expressions in `body` hold, however deep: each case of a `match`,
/// which an `except why:` is written in as. A `return` there, as in
/// `line = conn.read_line() except why: return`, leaves the function as one written as a
/// statement does. A function written inside `body`, as a `with launch` is written in with, is
/// left out: a `return` in it leaves only it.
fn arm_blocks(body: &[Stmt]) -> Vec<Vec<Stmt>> {
    let mut blocks = Vec::new();
    let mut written = body.to_vec();
    without_functions(&mut written);
    visit::in_stmts(&mut written, &mut |seen| {
        if let ExprKind::Match { arms, .. } = &seen.kind {
            blocks.extend(arms.iter().map(|arm| arm.body.clone()));
        }
    });
    blocks
}

/// Takes out of `body` the functions written inside it, at any depth, those in a `match`'s cases
/// included.
fn without_functions(body: &mut Vec<Stmt>) {
    body.retain(|stmt| !matches!(stmt.kind, StmtKind::Def(_)));
    for stmt in body.iter_mut() {
        match &mut stmt.kind {
            StmtKind::If { branches, otherwise } => {
                for (_, block) in branches.iter_mut() {
                    without_functions(block);
                }
                if let Some(block) = otherwise {
                    without_functions(block);
                }
            }
            StmtKind::While { body, .. } | StmtKind::For { body, .. } | StmtKind::With { body, .. } => {
                without_functions(body);
            }
            StmtKind::OnFailure { cleanup, body, .. } => {
                without_functions(cleanup);
                without_functions(body);
            }
            _ => {}
        }
        for value in visit::stmt_exprs(stmt) {
            visit::all_outer_cases(value, &mut without_functions);
        }
    }
}

/// The names what a range runs mentions, and what its function gives back.
fn named_in(runs: &Runs<'_>) -> (Vec<String>, Type) {
    let mut names = Vec::new();
    let mut record = |seen: &mut Expr| {
        if let ExprKind::Name(found) = &seen.kind {
            names.push(found.clone());
        }
    };
    let returns = match runs {
        Runs::Body(body, _) => {
            visit::in_stmts(&mut body.to_vec(), &mut record);
            if ends_rounds(body).breaks {
                names.push(BROKE.to_owned());
            }
            Type::Unit
        }
        Runs::Each(elem, _) | Runs::Chunk(elem, _) => {
            visit::in_expr(&mut (*elem).clone(), &mut record);
            Type::Unit
        }
        Runs::Sum(elem, ty, cond) => {
            for part in std::iter::once(*elem).chain(*cond) {
                visit::in_expr(&mut part.clone(), &mut record);
            }
            ty.clone()
        }
        Runs::Kept(parts, _) | Runs::KeptChunk(parts, _) => {
            for part in std::iter::once(parts.elem).chain(parts.value).chain(parts.cond) {
                visit::in_expr(&mut part.clone(), &mut record);
            }
            Type::Unit
        }
    };
    (names, returns)
}

/// Whether an expression uses `?` outside a nested function's own body.
fn expr_tries(expr: &Expr) -> bool {
    let mut found = false;
    visit::in_expr(&mut expr.clone(), &mut |seen| found |= matches!(seen.kind, ExprKind::Try { .. }));
    found
}

/// Whether a body uses `?` outside a nested function's own body.
fn tries(body: &[Stmt]) -> bool {
    let mut found = false;
    let mut written = body.to_vec();
    visit::in_stmts(&mut written, &mut |seen| found |= matches!(seen.kind, ExprKind::Try { .. }));
    found
}

/// The names an assignment writes through: `a` for `a`, `a.x` and `a[i]`, each of a tuple's.
pub(super) fn assigned_roots<'e>(target: &'e Expr, roots: &mut Vec<&'e str>) {
    match &target.kind {
        ExprKind::Name(name) => roots.push(name),
        ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } => assigned_roots(object, roots),
        ExprKind::Tuple(items) => items.iter().for_each(|item| assigned_roots(item, roots)),
        _ => {}
    }
}

/// What a lifted value makes: a list, a set or a dict of each item's, or their sum from a start, `0`
/// or `0.0` when none is written.
#[derive(Clone, Copy)]
pub(super) enum Gives<'e> {
    List,
    SetOrDict,
    Sum(Option<&'e Expr>),
}

impl Gives<'_> {
    /// What a comprehension of this kind makes, but a generator, whose items come one at a time.
    pub(super) fn of(kind: CompKind) -> Option<Self> {
        match kind {
            CompKind::List => Some(Gives::List),
            CompKind::Set | CompKind::Dict => Some(Gives::SetOrDict),
            CompKind::Generator => None,
        }
    }
}

/// What each range's list of what it kept is, in the list that holds them: `None` for a position no
/// range has.
fn kept_type(item: &Type) -> Type {
    Type::Optional(Box::new(Type::List(Box::new(item.clone()))))
}

/// What a range runs for each item.
enum Runs<'e> {
    /// A loop's body, which changes its item when it's a `for mut`'s.
    Body(&'e [Stmt], bool),
    /// An expression whose value goes into a new list of this type of item.
    Each(&'e Expr, Type),
    /// The same for a stream's chunk: the list the runtime gives is the range's own, so position
    /// `from + i` goes at `i`.
    Chunk(&'e Expr, Type),
    /// An expression whose values are added up, of this type, over the rounds an `if` keeps.
    Sum(&'e Expr, Type, Option<&'e Expr>),
    /// A comprehension's parts, whose values go into a new list of this type of item for the range,
    /// put at the range's own position in a list with room for one a range. A range can't tell
    /// where its items go when an `if` leaves some out before them.
    Kept(Parts<'e>, Type),
    /// The same for a stream's chunk, whose list has the one at 0.
    KeptChunk(Parts<'e>, Type),
}

/// The hidden names a range function has, which nothing written can name.
const LIST: &str = "\0parallel.list";
const FROM: &str = "\0parallel.from";
const TO: &str = "\0parallel.to";
const OUT: &str = "\0parallel.out";
/// Each item of a list a range made, as it's added up or put with the others.
const EACH: &str = "\0parallel.each";
/// What a range kept, as it's put with the others.
const KEPT: &str = "\0parallel.kept";
/// Whether a round has ended the loop by `break`, for the others to see: a list of one number,
/// the loop's own, which only `parallel.stop` writes.
const BROKE: &str = "\0parallel.broke";

/// What a server's round gives back, for the runtime: it ended normally or by `continue`, so the
/// server goes on.
const ROUND_ON: i64 = 0;
/// It failed, handing its failure's value over first: the server stops, the other rounds are cut
/// short, and the loop fails with it.
const ROUND_FAILED: i64 = 2;
/// It ended by `break`: the server takes no more connections, and lets the running rounds finish.
const ROUND_BREAK: i64 = 3;

impl Lowering<'_> {
    /// `for x in parallel(xs)` over a list, lifted, when the backend asks for it and the body
    /// can be. `None` when it's lowered as an ordinary loop.
    pub(super) fn parallel_for(
        &mut self,
        (names, is_mut): (&[String], bool),
        iter: &Expr,
        body: &[Stmt],
        span: Span,
    ) -> Option<Lowered<()>> {
        // A round's failure is handed over, and passes up after the call, as `?` does.
        let fails = match (fails_in(body), &self.returns) {
            (false, _) => None,
            (true, Type::Result(_, error)) => Some((**error).clone()),
            (true, _) => return None,
        };
        let lifts = liftable(body, fails.is_some());
        if !(self.context.options.outline_parallel && lifts) {
            return None;
        }
        let rounds = self.rounds(names, iter)?;
        // The checker keeps a written body to its own item and names, but a loop the lowering
        // makes up, like a filtered sum's, may add into a name from outside it, which a range
        // would only change a copy of.
        if self.writes_outside(body, &rounds.own()) {
            return None;
        }
        // A `for mut` body changes its item, and the loop changes the list, wherever that is. One
        // over anything else, as a type with a `[]` of its own, goes through its positions in order.
        if is_mut {
            let made_a_list = parallel_items(rounds.items).is_some();
            if made_a_list {
                return None;
            }
        }
        let breaks = ends_rounds(body).breaks;
        if breaks {
            self.scopes.push(HashMap::new());
            self.nothing_broke(span);
        }
        let lowered = if is_mut {
            self.rounds_in_place(&rounds, (body, fails.as_ref()), span)
        } else {
            self.lift((&rounds, None), (&Runs::Body(body, false), fails.as_ref()), span).and_then(|given| {
                let ended = self.run_rounds(given, (false, fails.as_ref()), span);
                self.pass_up_rounds(ended, fails.as_ref(), span)
            })
        };
        if breaks {
            self.scopes.pop();
        }
        Some(lowered)
    }

    /// Makes what a loop's rounds say they broke out of it in.
    fn nothing_broke(&mut self, span: Span) {
        let broke = self.declare(BROKE, Type::List(Box::new(Type::Int)));
        // A replay's says to ask before every round, as its recording says which didn't start.
        let none = self.temporary(Type::Int);
        let name = "parallel.unbroken".to_owned();
        self.emit(InstKind::Builtin { dest: Some(none), name, args: Vec::new(), changes: false }, span);
        self.emit(InstKind::MakeList { dest: broke, items: vec![Operand::Local(none)] }, span);
        let args = vec![Operand::Local(broke)];
        self.emit(InstKind::Builtin { dest: None, name: OWN.to_owned(), args, changes: true }, span);
    }

    /// Runs a loop's rounds over `list` with the closure `range`, which changes its items where they
    /// are when `changes` says so. Gives back how they ended, when they can fail.
    fn run_rounds(
        &mut self,
        (list, range): (Operand, Operand),
        (changes, fails): (bool, Option<&Type>),
        span: Span,
    ) -> Option<LocalId> {
        let ended = fails.map(|_| self.temporary(Type::Int));
        let (name, args) = ("parallel.for".to_owned(), vec![list, range]);
        self.emit(InstKind::Builtin { dest: ended, name, args, changes }, span);
        ended
    }

    /// Passes up the failure of a loop's round, if one failed.
    fn pass_up_rounds(&mut self, ended: Option<LocalId>, fails: Option<&Type>, span: Span) -> Lowered<()> {
        match (ended, fails) {
            (Some(ended), Some(error)) => self.pass_up_failure_of(ended, "parallel.failure", error, span),
            _ => Ok(()),
        }
    }

    /// `for mut x in parallel(xs)`: the list is made the loop's own before the range holds it too, so
    /// changing its items in place reaches only this list. One in a field, or further in, is made its
    /// place's own there, so a body that reads something beside it doesn't have it copied, then read
    /// out, as for a call that changes it, and put back.
    fn rounds_in_place(
        &mut self,
        rounds: &Rounds<'_>,
        (body, fails): (&[Stmt], Option<&Type>),
        span: Span,
    ) -> Lowered<()> {
        let mut write_backs = Vec::new();
        let held = self.place(rounds.items, None, &mut write_backs)?;
        let held = self.made_its_own(held, &mut write_backs, span)?;
        let given = self.lift((rounds, Some(held)), (&Runs::Body(body, true), fails), span)?;
        let ended = self.run_rounds(given, (true, fails), span);
        let again: Vec<LocalId> = write_backs.iter().map(|(_, held, _)| *held).collect();
        self.write_back(write_backs, span)?;
        for held in again {
            self.let_go_of(held, span);
        }
        self.pass_up_rounds(ended, fails, span)
    }

    /// `for conn in parallel(server)`, each connection a task the runtime runs, when the backend
    /// asks for it and the body can be lifted. `?` in the body ends only its task. `None` when it's
    /// lowered as an ordinary loop.
    pub(super) fn parallel_serve(
        &mut self,
        names: &[String],
        iter: &Expr,
        body: &[Stmt],
        span: Span,
    ) -> Option<Lowered<()>> {
        let (true, false, [name], Some(server)) = (
            self.context.options.outline_parallel,
            self.context.options.serve_in_order,
            names,
            parallel_items(iter),
        ) else {
            return None;
        };
        // A round's `continue` and `break` give back their codes; the checker refuses a `return`.
        if self.type_at(server.span)? != Type::Named("Server".to_owned()) {
            return None;
        }
        if self.writes_outside(body, &[name]) {
            return None;
        }
        Some(self.lift_task(name, server, body, span))
    }

    /// Lifts a server's loop body into a function of a connection, and that into the closure the
    /// runtime runs for each, which takes the connection's handle, makes its `Connection`, and
    /// hands over any failure the body passes up, which the loop then fails with.
    fn lift_task(&mut self, name: &str, server: &Expr, body: &[Stmt], span: Span) -> Lowered<()> {
        let server = self.expr(server)?;
        let mut names = Vec::new();
        visit::in_stmts(&mut body.to_vec(), &mut |seen: &mut Expr| {
            if let ExprKind::Name(found) = &seen.kind {
                names.push(found.clone());
            }
        });
        let captures = self.captures(names, &[name]);
        let connection = Type::Named("Connection".to_owned());
        // A round gives back how it ended, as the runtime reads it: `ROUND_ON` when it ended
        // normally or by `continue`, and `ROUND_BREAK` by `break`. A body with `?` makes its
        // enclosing function fail with what it can fail with.
        let returns = match &self.returns {
            Type::Result(_, error) => Type::Result(Box::new(Type::Int), error.clone()),
            _ => Type::Int,
        };
        let inner = self.lifted_name("task");
        let instance =
            FunctionInstance { base: self.base.clone(), name: inner.clone(), subst: self.subst.clone() };
        let mut lifted = self.lifting(&instance, returns.clone());
        for (captured, local) in &captures {
            lifted.declare(captured, self.local_type(*local));
        }
        lifted.declare(name, connection.clone());
        lifted.scopes.push(HashMap::new());
        // `continue` and `break` leave the round, each with its code.
        let (goes_on, breaks) = (lifted.new_block(), lifted.new_block());
        lifted.loops.push(super::Loop { next: goes_on, exit: breaks, depth: lifted.leaving.len() });
        lifted.stmts(body, Tail::Drop)?;
        if lifted.is_open() {
            lifted.finish(crate::Terminator::Jump(goes_on));
        }
        lifted.loops.pop();
        for (block, code) in [(goes_on, ROUND_ON), (breaks, ROUND_BREAK)] {
            lifted.current = block;
            lifted.give_back_code(code, span)?;
        }
        self.lifted.extend(lifted.finished(captures.len() + 1, Vec::new()));

        let key = self.lifted_name("serve");
        let instance =
            FunctionInstance { base: self.base.clone(), name: key.clone(), subst: self.subst.clone() };
        let mut task = self.lifting(&instance, Type::Int);
        let mut args = Vec::with_capacity(captures.len() + 1);
        for (captured, local) in &captures {
            args.push(Operand::Local(task.declare(captured, self.local_type(*local))));
        }
        let handle = task.declare("\0parallel.conn", Type::Int);
        task.scopes.push(HashMap::new());
        let made = served_connection(&mut task, handle, connection, span);
        args.push(Operand::Local(made));
        let result = task.temporary(returns.clone());
        task.emit(InstKind::Call { dest: Some(result), function: inner, args }, span);
        let code = if let Type::Result(_, error) = &returns {
            task.hand_over_failure(result, error, span)?;
            let code = task.temporary(Type::Int);
            task.emit(InstKind::GetOk { dest: code, value: Operand::Local(result) }, span);
            code
        } else {
            result
        };
        task.leave(Some(Operand::Local(code)), span)?;
        self.lifted.extend(task.finished(captures.len() + 1, Vec::new()));

        let arrow = Type::Arrow(vec![Type::Int], Box::new(Type::Int));
        let closure = self.make_closure(key, &captures, arrow, span);
        let args = vec![server, Operand::Local(closure)];
        let ended = self.temporary(Type::Int);
        let call =
            InstKind::Builtin { dest: Some(ended), name: "parallel.serve".to_owned(), args, changes: false };
        self.emit(call, span);
        self.pass_up_round_failure(ended, span)
    }

    /// `intrinsics.launch(task, inbox)`, the task a closure taking nothing: started as a
    /// closure that calls it and gives back how it ended, as the runtime reads it, `0` normally, or
    /// `2` when it failed, its failure handed over first. `inbox` is its inbox's channel, or 0, which
    /// the runtime closes when it ends. `site` is where it's launched, the task's own arrow.
    pub(super) fn launch_task(
        &mut self,
        dest: Option<LocalId>,
        values: &[Operand],
        (span, site): (Span, Span),
    ) -> Lowered<LocalId> {
        let [Operand::Local(closure), inbox] = values else {
            return Err("`launch` given something other than a task".to_owned());
        };
        let arrow = self.local_type(*closure);
        let Type::Arrow(params, returns) = &arrow else {
            return Err("`launch` given something other than a closure".to_owned());
        };
        if !params.is_empty() {
            return Err("`launch` given a task that takes something".to_owned());
        }
        // Each `with launch` is written in from the same source, so its span is the same as the
        // others': each is a new one.
        let key = self.lifted_name("launch");
        let instance =
            FunctionInstance { base: self.base.clone(), name: key.clone(), subst: self.subst.clone() };
        let mut task = self.lifting(&instance, Type::Int);
        let held = task.declare("\0launch.task", arrow.clone());
        task.scopes.push(HashMap::new());
        let result = (**returns != Type::Unit).then(|| task.temporary((**returns).clone()));
        let call = InstKind::CallClosure { dest: result, closure: Operand::Local(held), args: Vec::new() };
        task.emit(call, span);
        if let (Some(result), Type::Result(_, error)) = (result, &**returns) {
            task.hand_over_failure(result, error, span)?;
        }
        task.leave(Some(Operand::Int(0)), span)?;
        self.lifted.extend(task.finished(1, Vec::new()));
        let captures = vec![("\0launch.task".to_owned(), *closure)];
        let started = self.make_closure(key, &captures, Type::Arrow(Vec::new(), Box::new(Type::Int)), span);
        let dest = dest.unwrap_or_else(|| self.temporary(Type::Int));
        let args = vec![Operand::Local(started), inbox.clone()];
        self.emit(
            InstKind::Builtin {
                dest: Some(dest),
                name: "intrinsics.launch".to_owned(),
                args,
                changes: false,
            },
            site,
        );
        Ok(dest)
    }

    /// After serving: a round's failure passes up out of the loop, as a `?` would, when serving
    /// gave back that one failed.
    fn pass_up_round_failure(&mut self, ended: LocalId, span: Span) -> Lowered<()> {
        let Type::Result(_, error) = self.returns.clone() else { return Ok(()) };
        self.pass_up_failure_of(ended, "parallel.serve_failure", &error, span)
    }

    /// Passes up the failure that `takes`, a builtin, gives, when rounds `ended` by one failing.
    fn pass_up_failure_of(&mut self, ended: LocalId, takes: &str, error: &Type, span: Span) -> Lowered<()> {
        let failed = self.temporary(Type::Bool);
        let (lhs, rhs) = (Operand::Local(ended), Operand::Int(ROUND_FAILED));
        self.emit(InstKind::Binary { dest: failed, op: BinOp::Eq, lhs, rhs }, span);
        let (up, on) = (self.new_block(), self.new_block());
        self.finish(crate::Terminator::Branch { cond: Operand::Local(failed), then: up, otherwise: on });
        self.current = up;
        let cause = self.temporary(error.clone());
        let name = takes.to_owned();
        self.emit(InstKind::Builtin { dest: Some(cause), name, args: Vec::new(), changes: false }, span);
        self.pass_up_error(Operand::Local(cause), span)?;
        self.current = on;
        Ok(())
    }

    /// Leaves a round's body with `code`, as success when the body can fail.
    fn give_back_code(&mut self, code: i64, span: Span) -> Lowered<()> {
        if matches!(self.returns, Type::Result(..)) {
            let dest = self.temporary(self.returns.clone());
            self.emit(InstKind::MakeOk { dest, value: Some(Operand::Int(code)) }, span);
            return self.leave(Some(Operand::Local(dest)), span);
        }
        self.leave(Some(Operand::Int(code)), span)
    }

    /// What a server's task does with a failure its body passed up: hands its value over, and
    /// gives back that the round failed.
    fn hand_over_failure(&mut self, result: LocalId, error: &Type, span: Span) -> Lowered<()> {
        let (failed, cause) = (self.temporary(Type::Bool), self.temporary(error.clone()));
        self.emit(InstKind::IsErr { dest: failed, value: Operand::Local(result) }, span);
        let (stops, goes_on) = (self.new_block(), self.new_block());
        self.finish(crate::Terminator::Branch {
            cond: Operand::Local(failed),
            then: stops,
            otherwise: goes_on,
        });
        self.current = stops;
        self.emit(InstKind::GetErr { dest: cause, value: Operand::Local(result) }, span);
        let args = vec![Operand::Local(cause)];
        self.emit(
            InstKind::Builtin { dest: None, name: "task.failed".to_owned(), args, changes: false },
            span,
        );
        self.leave(Some(Operand::Int(ROUND_FAILED)), span)?;
        self.current = goes_on;
        Ok(())
    }

    /// `[f(x) for x in parallel(xs)]`, a set or a dict made so, or `sum(f(x) for x in parallel(xs))`,
    /// lifted, when the backend asks for it: `parallel.map` or `parallel.sum`, as `gives` says. `None`
    /// when it's lowered as before.
    pub(super) fn parallel_value(
        &mut self,
        expr: &Expr,
        (parts, names, iter): (Parts<'_>, &[String], &Expr),
        gives: Gives<'_>,
    ) -> Option<Lowered<Operand>> {
        if !self.context.options.outline_parallel {
            return None;
        }
        // An item that can fail, like `save(fs.read(path)?)?`, makes a list whose failure passes
        // up, as `?` does. A sum of them is made that list first, then added up in order.
        let tries = std::iter::once(parts.elem).chain(parts.value).chain(parts.cond).any(expr_tries);
        let fails = match (tries, &self.returns) {
            (false, _) => None,
            (true, Type::Result(_, error)) => Some((**error).clone()),
            (true, _) => return None,
        };
        let rounds = self.rounds(names, iter)?;
        let ty = self.type_at(expr.span)?;
        let (elem, cond) = (parts.elem, parts.cond);
        let runs = match (&ty, gives, &fails) {
            (Type::List(each), Gives::List, _) if cond.is_none() => Runs::Each(elem, (**each).clone()),
            (Type::List(each), Gives::List, _) | (Type::Set(each), Gives::SetOrDict, _) => {
                Runs::Kept(parts, (**each).clone())
            }
            (Type::Dict(key, value), Gives::SetOrDict, _) => {
                Runs::Kept(parts, Type::Tuple(vec![(**key).clone(), (**value).clone()]))
            }
            (Type::Int | Type::Float, Gives::Sum(_), Some(_)) if cond.is_none() => {
                Runs::Each(elem, ty.clone())
            }
            // A float's sum hangs on what's added to what, so what an `if` keeps is added in order.
            (Type::Int | Type::Float, Gives::Sum(_), Some(_)) | (Type::Float, Gives::Sum(_), None)
                if cond.is_some() =>
            {
                Runs::Kept(parts, ty.clone())
            }
            (Type::Int | Type::Float, Gives::Sum(_), None) => Runs::Sum(elem, ty.clone(), cond),
            _ => return None,
        };
        let span = expr.span;
        let lifted = self.lift((&rounds, None), (&runs, fails.as_ref()), span);
        Some(lifted.and_then(|given| {
            // What a range gives for each position, when it's put in a list.
            let (name, item) = match &runs {
                Runs::Kept(_, item) => ("parallel.keep", kept_type(item)),
                Runs::Each(_, item) => ("parallel.map", item.clone()),
                _ => return self.partials_added(given, (&ty, gives), span),
            };
            let made = self.mapped(name, given, (item, fails.as_ref()), span)?;
            match (&runs, gives) {
                (Runs::Kept(_, item), _) => self.put_together(made, (item, &ty, gives), span),
                (_, Gives::Sum(start)) => self.added_up(made, (&ty, start), span),
                _ => Ok(Operand::Local(made)),
            }
        }))
    }

    /// Runs a sum's ranges over `list` with the closure `range`, whose partials the backend adds.
    fn partials_added(
        &mut self,
        (list, range): (Operand, Operand),
        (ty, gives): (&Type, Gives<'_>),
        span: Span,
    ) -> Lowered<Operand> {
        let Gives::Sum(start) = gives else { return Err("only a sum's ranges give partials".to_owned()) };
        let dest = self.temporary(ty.clone());
        let args = vec![list, range, self.sum_start(start, ty)?];
        let name = "parallel.sum".to_owned();
        self.emit(InstKind::Builtin { dest: Some(dest), name, args, changes: false }, span);
        Ok(Operand::Local(dest))
    }

    /// Runs a comprehension's ranges over `list` with the closure `range`, which put items of this
    /// type in a new list, as `parallel.map` or `parallel.keep` has them do: that list.
    fn mapped(
        &mut self,
        name: &str,
        (list, range): (Operand, Operand),
        (item, fails): (Type, Option<&Type>),
        span: Span,
    ) -> Lowered<LocalId> {
        let made = self.temporary(Type::List(Box::new(item)));
        let (name, args) = (name.to_owned(), vec![list, range]);
        self.emit(InstKind::Builtin { dest: Some(made), name, args, changes: false }, span);
        if let Some(error) = fails {
            self.pass_up_range_failure(made, error, span)?;
        }
        Ok(made)
    }

    /// What a sum starts from: `0` or `0.0` when nothing is written.
    fn sum_start(&mut self, start: Option<&Expr>, ty: &Type) -> Lowered<Operand> {
        match start {
            Some(start) => self.expr(start),
            None if *ty == Type::Float => Ok(Operand::Float(0.0)),
            None => Ok(Operand::Int(0)),
        }
    }

    /// What each range `kept`, in order: in one list, set or dict of type `ty`, or added up.
    fn put_together(
        &mut self,
        kept: LocalId,
        (item, ty, gives): (&Type, &Type, Gives<'_>),
        span: Span,
    ) -> Lowered<Operand> {
        let dest_ty = if let Gives::Sum(_) = gives { Type::List(Box::new(item.clone())) } else { ty.clone() };
        let dest = self.temporary(dest_ty.clone());
        if matches!(dest_ty, Type::List(_)) {
            // `changes` is false: a list a range made is moved out of, and nothing reads it after.
            let (name, args) = ("parallel.joined".to_owned(), vec![Operand::Local(kept)]);
            self.emit(InstKind::Builtin { dest: Some(dest), name, args, changes: false }, span);
            return match gives {
                Gives::Sum(start) => self.added_up(dest, (ty, start), span),
                Gives::List | Gives::SetOrDict => Ok(Operand::Local(dest)),
            };
        }
        self.emit(
            match dest_ty {
                Type::Set(_) => InstKind::MakeSet { dest, items: Vec::new() },
                _ => InstKind::MakeDict { dest, pairs: Vec::new() },
            },
            span,
        );
        let names = [KEPT.to_owned()];
        self.count_through(&names, (kept, kept_type(item)), None, span, |lowering| {
            let range = lowering.lookup(KEPT).ok_or("a range kept nothing")?;
            let list = lowering.kept_in(range, item, span)?;
            lowering.put_with(dest, (list, item), span)
        })?;
        Ok(Operand::Local(dest))
    }

    /// Where a range starting at `from` puts what it kept, in the runtime's list `out` for all the
    /// ranges: that list has a position for every so many items, and no range has as few.
    fn position_of_range(&mut self, out: LocalId, from: LocalId, span: Span) -> Lowered<LocalId> {
        let items = self.lookup(LIST).ok_or("a range has no list")?;
        let [items, room] = [items, out].map(|list| {
            let length = self.temporary(Type::Int);
            let (name, args) = ("list.len".to_owned(), vec![Operand::Local(list)]);
            self.emit(InstKind::Builtin { dest: Some(length), name, args, changes: false }, span);
            Operand::Local(length)
        });
        // `room` goes into the items at least once: how many items a position stands for, rounded up.
        let mut worked_out = |op, lhs, rhs| {
            let dest = self.temporary(Type::Int);
            self.emit(InstKind::Binary { dest, op, lhs, rhs }, span);
            Operand::Local(dest)
        };
        let last = worked_out(BinOp::Sub, items, Operand::Int(1));
        let whole = worked_out(BinOp::FloorDiv, last, room);
        let each = worked_out(BinOp::Add, whole, Operand::Int(1));
        match worked_out(BinOp::FloorDiv, Operand::Local(from), each) {
            Operand::Local(at) => Ok(at),
            _ => Err("a position is a local".to_owned()),
        }
    }

    /// The list a range kept, going on to the next position in the loop here where none starts.
    fn kept_in(&mut self, range: LocalId, item: &Type, span: Span) -> Lowered<LocalId> {
        let next = self.loops.last().ok_or("what a range kept is read in no loop")?.next;
        let none = self.temporary(Type::Bool);
        self.emit(InstKind::IsNone { dest: none, value: Operand::Local(range) }, span);
        let some = self.new_block();
        self.finish(crate::Terminator::Branch { cond: Operand::Local(none), then: next, otherwise: some });
        self.current = some;
        let list = self.temporary(Type::List(Box::new(item.clone())));
        self.emit(InstKind::GetSome { dest: list, value: Operand::Local(range) }, span);
        Ok(list)
    }

    /// Puts the items of `list` in `dest` after what's there: a set, or a dict, whose items
    /// are pairs.
    fn put_with(&mut self, dest: LocalId, (list, item): (LocalId, &Type), span: Span) -> Lowered<()> {
        let names = [EACH.to_owned()];
        self.count_through(&names, (list, item.clone()), None, span, |lowering| {
            let each = lowering.lookup(EACH).map(Operand::Local).ok_or("a range's item has no name")?;
            let (Type::Tuple(pair), Type::Dict(..)) = (item, lowering.local_type(dest)) else {
                let (name, args) = ("set.add".to_owned(), vec![Operand::Local(dest), each]);
                lowering.emit(InstKind::Builtin { dest: None, name, args, changes: true }, span);
                return Ok(());
            };
            let mut parts = Vec::new();
            for (at, ty) in pair.iter().enumerate() {
                let part = lowering.temporary(ty.clone());
                lowering.emit(InstKind::GetTupleItem { dest: part, value: each.clone(), at }, span);
                parts.push(Operand::Local(part));
            }
            let [index, value] = parts.try_into().map_err(|_| "a dict's item isn't a pair")?;
            lowering.emit(InstKind::SetIndex { object: dest, path: Vec::new(), index, value }, span);
            Ok(())
        })
    }

    /// The items of `list`, of type `ty`, added up as a plain `sum` adds them, from `start`, or `0` or
    /// `0.0` when none is written: what a `parallel` sum gives, once its list is made, when its items
    /// can fail or an `if` leaves some out.
    fn added_up(
        &mut self,
        list: LocalId,
        (ty, start): (&Type, Option<&Expr>),
        span: Span,
    ) -> Lowered<Operand> {
        if *ty == Type::Float {
            return self.floats_added_up(list, start, span);
        }
        let start = self.sum_start(start, ty)?;
        let total = self.temporary(ty.clone());
        self.emit(InstKind::Copy { dest: total, value: start }, span);
        let length = self.temporary(Type::Int);
        let args = vec![Operand::Local(list)];
        self.emit(
            InstKind::Builtin { dest: Some(length), name: "list.len".to_owned(), args, changes: false },
            span,
        );
        let names = [EACH.to_owned()];
        let counting = Counting {
            names: &names,
            first: Operand::Int(0),
            limit: Operand::Local(length),
            down: false,
            items: Some((list, ty.clone())),
            back: None,
        };
        self.counting(counting, span, |lowering| {
            let each = lowering.lookup(EACH).ok_or("a sum's item has no name")?;
            let (lhs, rhs) = (Operand::Local(total), Operand::Local(each));
            lowering.emit(InstKind::Binary { dest: total, op: BinOp::Add, lhs, rhs }, span);
            Ok(())
        })?;
        Ok(Operand::Local(total))
    }

    /// `(f(x) for x in parallel(xs))`, lifted when the backend asks for it: a generator of its own
    /// that starts the runtime's stream of the items made in parallel (`parallel.stream`), and
    /// yields each chunk's items in order as `parallel.stream_next` gives them, which holds the
    /// workers to a window ahead of it. It ends the stream (`parallel.stream_end`) when the chunks
    /// run out, and when it's let go before then, which lets the chunks running finish and starts
    /// no more. A chunk that failed ends it in the backend, before the failure passes up. One whose
    /// item can fail isn't lifted: it runs in order. With an `if`, a chunk's first item is the list of
    /// what it kept.
    pub(super) fn parallel_stream(
        &mut self,
        expr: &Expr,
        (elem, cond): (&Expr, Option<&Expr>),
        (names, iter): (&[String], &Expr),
    ) -> Option<Lowered<Operand>> {
        if !self.streams(expr) {
            return None;
        }
        let rounds = self.rounds(names, iter)?;
        let ty = self.type_at(expr.span)?;
        let Type::Iterator(each, _) = &ty else { return None };
        let each = (**each).clone();
        let runs = match cond {
            Some(_) => Runs::KeptChunk(Parts { elem, value: None, cond }, each.clone()),
            None => Runs::Chunk(elem, each.clone()),
        };
        let span = expr.span;
        let lifted = self.lift((&rounds, None), (&runs, None), span);
        Some(lifted.and_then(|(list, range)| {
            self.stream_generator(&ty, (&each, cond.is_some()), (list, range), span)
        }))
    }

    /// Whether `expr` is a generator expression lowered as a stream: over `parallel(xs)`, and
    /// nothing in it can fail, when the backend lifts `parallel`. Such a stage isn't fused into the loop reading it, which would run it in order.
    pub(super) fn streams(&self, expr: &Expr) -> bool {
        let ExprKind::Comprehension { kind: CompKind::Generator, elem, names, iter, cond, .. } = &expr.kind
        else {
            return false;
        };
        self.context.options.outline_parallel
            && !cond.as_deref().is_some_and(expr_tries)
            && !expr_tries(elem)
            && self.rounds(names, iter).is_some()
            && matches!(self.type_at(expr.span), Some(Type::Iterator(..)))
    }

    /// The generator a stream is read through, given the list and the range function's closure,
    /// which it keeps until it ends the stream, as the runtime asks.
    fn stream_generator(
        &mut self,
        ty: &Type,
        (each, kept): (&Type, bool),
        (list, range): (Operand, Operand),
        span: Span,
    ) -> Lowered<Operand> {
        const RANGE: &str = "\0parallel.range";
        let (Operand::Local(list_local), Operand::Local(range_local)) = (&list, &range) else {
            return Err("a stream's list and range aren't locals".to_owned());
        };
        let runs = self.made_of(*range_local).ok_or("a stream's range isn't made here")?;
        let key = self.lifted_name("stream");
        let instance =
            FunctionInstance { base: self.base.clone(), name: key.clone(), subst: self.subst.clone() };
        let mut lifted = self.lifting(&instance, Type::Unit);
        lifted.begin_generator(each.clone());
        let held = lifted.declare(LIST, self.local_type(*list_local));
        let ranged = lifted.declare(RANGE, self.local_type(*range_local));
        lifted.stream_body((held, ranged, runs), (each, kept), span)?;
        lifted.end_function(span)?;
        self.lifted.extend(lifted.finish_generator(&[held, ranged], ty, span)?);
        let dest = self.temporary(ty.clone());
        self.emit(InstKind::Call { dest: Some(dest), function: key, args: vec![list, range] }, span);
        Ok(Operand::Local(dest))
    }

    /// The function that a closure just made here, held in `local`, is of.
    fn made_of(&self, local: LocalId) -> Option<String> {
        let made = self.blocks.get(self.current.0)?.insts.iter().rev();
        made.into_iter().find_map(|inst| match &inst.kind {
            InstKind::MakeClosure { dest, function, .. } if *dest == local => Some(function.clone()),
            _ => None,
        })
    }

    /// What a stream's generator does: starts the stream, then takes each chunk in turn and
    /// yields its items, asking after each whether it's been let go. The call that starts it names the
    /// function the range `runs`, which a backend sees only as a closure here, for how it's cut.
    fn stream_body(
        &mut self,
        (held, ranged, runs): (LocalId, LocalId, String),
        (each, kept): (&Type, bool),
        span: Span,
    ) -> Lowered<()> {
        let builtin = |dest: Option<LocalId>, name: &str, args: Vec<Operand>| InstKind::Builtin {
            dest,
            name: name.to_owned(),
            args,
            changes: false,
        };
        let stream = self.temporary(Type::Int);
        let started = vec![Operand::Local(held), Operand::Local(ranged), Operand::Str(runs)];
        self.emit(builtin(Some(stream), "parallel.stream", started), span);
        let chunk_ty = Type::List(Box::new(if kept { kept_type(each) } else { each.clone() }));
        let (next_chunk, read_chunk, ran_out) = (self.new_block(), self.new_block(), self.new_block());
        self.finish(crate::Terminator::Jump(next_chunk));
        self.current = next_chunk;
        let next = self.temporary(Type::Optional(Box::new(chunk_ty.clone())));
        self.emit(builtin(Some(next), "parallel.stream_next", vec![Operand::Local(stream)]), span);
        let none = self.temporary(Type::Bool);
        self.emit(InstKind::IsNone { dest: none, value: Operand::Local(next) }, span);
        self.finish(crate::Terminator::Branch {
            cond: Operand::Local(none),
            then: ran_out,
            otherwise: read_chunk,
        });
        self.current = read_chunk;
        let chunk = self.temporary(chunk_ty);
        self.emit(InstKind::GetSome { dest: chunk, value: Operand::Local(next) }, span);
        let chunk = if kept {
            let first = self.temporary(kept_type(each));
            let (object, index) = (Operand::Local(chunk), Operand::Int(0));
            self.emit(InstKind::GetIndex { dest: first, object, index }, span);
            let list = self.temporary(Type::List(Box::new(each.clone())));
            self.emit(InstKind::GetSome { dest: list, value: Operand::Local(first) }, span);
            list
        } else {
            chunk
        };
        let (length, at) = (self.temporary(Type::Int), self.temporary(Type::Int));
        self.emit(builtin(Some(length), "list.len", vec![Operand::Local(chunk)]), span);
        self.emit(InstKind::Copy { dest: at, value: Operand::Int(0) }, span);
        let (test, read_item) = (self.new_block(), self.new_block());
        self.finish(crate::Terminator::Jump(test));
        self.current = test;
        let more = self.temporary(Type::Bool);
        let (lhs, rhs) = (Operand::Local(at), Operand::Local(length));
        self.emit(InstKind::Binary { dest: more, op: BinOp::Lt, lhs, rhs }, span);
        self.finish(crate::Terminator::Branch {
            cond: Operand::Local(more),
            then: read_item,
            otherwise: next_chunk,
        });
        self.current = read_item;
        let item = self.temporary(each.clone());
        let read =
            InstKind::GetIndex { dest: item, object: Operand::Local(chunk), index: Operand::Local(at) };
        self.emit(read, span);
        self.yield_operand(Operand::Local(item), span)?;
        let let_go = self.temporary(Type::Bool);
        self.abandoning(let_go, span)?;
        let (leaving, staying) = (self.new_block(), self.new_block());
        self.finish(crate::Terminator::Branch {
            cond: Operand::Local(let_go),
            then: leaving,
            otherwise: staying,
        });
        self.current = leaving;
        self.emit(builtin(None, "parallel.stream_end", vec![Operand::Local(stream)]), span);
        self.leave(None, span)?;
        self.current = staying;
        let (lhs, rhs) = (Operand::Local(at), Operand::Int(1));
        self.emit(InstKind::Binary { dest: at, op: BinOp::Add, lhs, rhs }, span);
        self.finish(crate::Terminator::Jump(test));
        self.current = ran_out;
        self.emit(builtin(None, "parallel.stream_end", vec![Operand::Local(stream)]), span);
        Ok(())
    }

    /// After a `parallel` comprehension whose items can fail: the failure a range handed over
    /// passes up, as a `?` would, when the call made no list.
    fn pass_up_range_failure(&mut self, made: LocalId, error: &Type, span: Span) -> Lowered<()> {
        let failed = self.temporary(Type::Bool);
        let args = vec![Operand::Local(made)];
        let name = "parallel.map_failed".to_owned();
        self.emit(InstKind::Builtin { dest: Some(failed), name, args, changes: false }, span);
        let (up, on) = (self.new_block(), self.new_block());
        self.finish(crate::Terminator::Branch { cond: Operand::Local(failed), then: up, otherwise: on });
        self.current = up;
        let cause = self.temporary(error.clone());
        let name = "parallel.failure".to_owned();
        self.emit(InstKind::Builtin { dest: Some(cause), name, args: Vec::new(), changes: false }, span);
        self.pass_up_error(Operand::Local(cause), span)?;
        self.current = on;
        Ok(())
    }

    /// The function the runtime runs for a range whose items can fail: it calls `inner` with
    /// everything it's given, hands over a failure that passes up, and gives back how it ended.
    fn handing_over(
        &mut self,
        key: &str,
        (inner, inner_returns): (&str, Type),
        (params, error): (Vec<(&str, Type)>, &Type),
        span: Span,
    ) -> Lowered<()> {
        let instance =
            FunctionInstance { base: self.base.clone(), name: key.to_owned(), subst: self.subst.clone() };
        let mut range = self.lifting(&instance, Type::Int);
        let count = params.len();
        let args = params.into_iter().map(|(name, ty)| Operand::Local(range.declare(name, ty))).collect();
        range.scopes.push(HashMap::new());
        let result = range.temporary(inner_returns);
        range.emit(InstKind::Call { dest: Some(result), function: inner.to_owned(), args }, span);
        range.hand_over_failure(result, error, span)?;
        range.leave(Some(Operand::Int(ROUND_ON)), span)?;
        self.lifted.extend(range.finished(count, Vec::new()));
        Ok(())
    }

    /// Whether `body` assigns to a name from outside it other than its `own`, at any depth.
    fn writes_outside(&self, body: &[Stmt], own: &[&str]) -> bool {
        body.iter().any(|stmt| match &stmt.kind {
            StmtKind::Assign { target, .. } => {
                let mut roots = Vec::new();
                assigned_roots(target, &mut roots);
                roots.iter().any(|root| !own.contains(root) && self.lookup(root).is_some())
            }
            StmtKind::If { branches, otherwise } => {
                branches.iter().any(|(_, block)| self.writes_outside(block, own))
                    || otherwise.as_deref().is_some_and(|block| self.writes_outside(block, own))
            }
            StmtKind::While { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. }
            | StmtKind::OnFailure { body, .. } => self.writes_outside(body, own),
            _ => false,
        })
    }

    /// What the rounds of a loop over `iter` take, when that's `parallel(xs)`. A set, a dict or a
    /// generator is made a list first, as its rounds go by position.
    fn rounds<'e>(&self, names: &'e [String], iter: &'e Expr) -> Option<Rounds<'e>> {
        let list = |items: &'e Expr| match self.type_at(items.span)? {
            Type::List(item) => Some((items, *item)),
            _ => None,
        };
        let listed = |call: &'e Expr| {
            let items = parallel_items(call)?;
            let served = self.type_at(items.span) == Some(Type::Named("Server".to_owned()));
            list(items).or_else(|| list(call).filter(|_| !served))
        };
        if let (Some(call), [at, names @ ..]) = (numbered_rounds(iter), names)
            && !names.is_empty()
        {
            let (items, item) = listed(call)?;
            return Some(Rounds { at: Some(at), names, items, item });
        }
        let (items, item) = match numbered_rounds(iter) {
            Some(_) => list(iter)?,
            None => listed(iter)?,
        };
        Some(Rounds { at: None, names, items, item })
    }

    /// Lifts the work for a range of positions into a function of its own, taking what the
    /// item's code captures, the list, and the range's start and end, and for a comprehension
    /// the new list: the list, and a closure of the function.
    fn lift(
        &mut self,
        (rounds, held): (&Rounds<'_>, Option<Operand>),
        (runs, fails): (&Runs<'_>, Option<&Type>),
        span: Span,
    ) -> Lowered<(Operand, Operand)> {
        // The list first, as it's written before the body, then what the body captures.
        let list = held.map_or_else(|| self.expr(rounds.items), Ok)?;
        let (names, returns) = named_in(runs);
        let captures = self.captures(names, &rounds.own());
        let key = self.lifted_name("parallel");
        // A range whose items can fail is a function that can, called by the one the runtime runs,
        // which hands its failure over and gives back that it failed.
        let (inner, inner_returns) = match fails {
            Some(error) => {
                (format!("{key}.inner"), Type::Result(Box::new(Type::Unit), Box::new(error.clone())))
            }
            None => (key.clone(), returns.clone()),
        };
        let instance =
            FunctionInstance { base: self.base.clone(), name: inner.clone(), subst: self.subst.clone() };
        let mut lifted = self.lifting(&instance, inner_returns.clone());
        for (captured, local) in &captures {
            lifted.declare(captured, self.local_type(*local));
        }
        let list_ty = Type::List(Box::new(rounds.item.clone()));
        let held = lifted.declare(LIST, list_ty.clone());
        let (from, to) = (lifted.declare(FROM, Type::Int), lifted.declare(TO, Type::Int));
        let mut params = vec![Type::Int, Type::Int];
        let out = match runs {
            Runs::Each(_, each) | Runs::Chunk(_, each) => {
                let out_ty = Type::List(Box::new(each.clone()));
                params.push(out_ty.clone());
                Some(lifted.declare(OUT, out_ty))
            }
            Runs::Kept(_, item) | Runs::KeptChunk(_, item) => {
                let out_ty = Type::List(Box::new(kept_type(item)));
                params.push(out_ty.clone());
                Some(lifted.declare(OUT, out_ty))
            }
            Runs::Body(..) | Runs::Sum(..) => None,
        };
        lifted.scopes.push(HashMap::new());
        lifted.range_body(rounds, (held, from, to, out), runs, span)?;
        lifted.end_function(span)?;
        let count = captures.len() + 1 + params.len();
        self.lifted.extend(lifted.finished(count, Vec::new()));
        let returns = match fails {
            Some(error) => {
                let types: Vec<Type> = captures.iter().map(|(_, local)| self.local_type(*local)).collect();
                let names =
                    captures.iter().map(|(captured, _)| captured.as_str()).chain([LIST, FROM, TO, OUT]);
                let types = types.into_iter().chain([list_ty.clone()]).chain(params.iter().cloned());
                self.handing_over(&key, (&inner, inner_returns), (names.zip(types).collect(), error), span)?;
                Type::Int
            }
            None => returns,
        };
        let mut held_values: Vec<(String, LocalId)> = captures;
        let list_local = match &list {
            Operand::Local(local) => *local,
            other => {
                let local = self.temporary(list_ty);
                self.emit(InstKind::Copy { dest: local, value: other.clone() }, span);
                local
            }
        };
        held_values.push((LIST.to_owned(), list_local));
        let range = self.make_closure(key, &held_values, Type::Arrow(params, Box::new(returns)), span);
        Ok((Operand::Local(list_local), Operand::Local(range)))
    }

    /// The body of a range function: what `runs` says, for each position from `from` up to
    /// `to` of the list `held`, whose items `rounds` names.
    fn range_body(
        &mut self,
        rounds: &Rounds<'_>,
        (held, from, to, out): (LocalId, LocalId, LocalId, Option<LocalId>),
        runs: &Runs<'_>,
        span: Span,
    ) -> Lowered<()> {
        let each = |first: Operand| Counting {
            names: rounds.names,
            first,
            limit: Operand::Local(to),
            down: false,
            items: Some((held, rounds.item.clone())),
            back: None,
        };
        match runs {
            Runs::Body(body, changes) => {
                let mut counting = each(Operand::Local(from));
                // Its item goes back however its round ends, a failure included.
                counting.back = changes.then(|| Back::into_its_own(held));
                let ends = ends_rounds(body);
                let broke = ends.breaks.then(|| self.lookup(BROKE).ok_or("a loop's rounds can't break"));
                let broke = broke.transpose()?;
                self.counting(counting, span, |lowering| {
                    lowering.position(rounds, span)?;
                    match broke {
                        Some(broke) => lowering.round_that_breaks(body, broke, span),
                        None => lowering.stmts(body, Tail::Drop),
                    }
                })
            }
            Runs::Each(elem, _) => {
                let out = out.ok_or("a comprehension's range has nowhere to put its items")?;
                let counting = each(Operand::Local(from));
                self.counting(counting, span, |lowering| {
                    let at = lowering.position(rounds, span)?;
                    let value = lowering.expr(elem)?;
                    lowering.put("parallel.put", (out, at), value, span);
                    Ok(())
                })
            }
            Runs::Chunk(elem, _) => {
                let out = out.ok_or("a stream's range has nowhere to put its items")?;
                let counting = each(Operand::Local(from));
                self.counting(counting, span, |lowering| {
                    let at = lowering.position(rounds, span)?;
                    let within = lowering.temporary(Type::Int);
                    let (lhs, rhs) = (Operand::Local(at), Operand::Local(from));
                    lowering.emit(InstKind::Binary { dest: within, op: BinOp::Sub, lhs, rhs }, span);
                    let value = lowering.expr(elem)?;
                    lowering.put("parallel.put", (out, within), value, span);
                    Ok(())
                })
            }
            Runs::Kept(parts, item) | Runs::KeptChunk(parts, item) => {
                let out = out.ok_or("a comprehension's range has nowhere to put its items")?;
                let list = self.temporary(Type::List(Box::new(item.clone())));
                self.emit(InstKind::MakeList { dest: list, items: Vec::new() }, span);
                self.counting(each(Operand::Local(from)), span, |lowering| {
                    lowering.position(rounds, span)?;
                    lowering.keep(list, (parts, item), span)
                })?;
                let at = if matches!(runs, Runs::KeptChunk(..)) { None } else { Some(from) };
                self.put_kept(out, at, (list, item), span)
            }
            Runs::Sum(elem, ty, cond) => {
                // The first item starts the partial, so a range adds only what's in it, as the
                // runtime's tree does. One loop, not the first item and then a loop over the
                // rest: what's in `elem` is lowered once, so what it lifts is lifted once. A
                // range is never empty, so the partial is always set.
                let total = self.temporary(ty.clone());
                self.counting(each(Operand::Local(from)), span, |lowering| {
                    // The range's own count, taken before the item, which may count loops of its
                    // own, like an inner `sum` (#2499).
                    let at = lowering.position(rounds, span)?;
                    let value = lowering.added_if(*cond, (elem, ty), span)?;
                    lowering.added_to_partial(total, (at, from), value, span);
                    Ok(())
                })?;
                self.finish(crate::Terminator::Return(Some(Operand::Local(total))));
                Ok(())
            }
        }
    }

    /// Puts `list`, of what a range starting at `from` kept, where it goes in the runtime's list `out`
    /// for all the ranges, or first in a stream's chunk, whose range has no place of its own.
    fn put_kept(
        &mut self,
        out: LocalId,
        from: Option<LocalId>,
        (list, item): (LocalId, &Type),
        span: Span,
    ) -> Lowered<()> {
        let kept = self.temporary(kept_type(item));
        self.emit(InstKind::MakeSome { dest: kept, value: Operand::Local(list) }, span);
        let at = if let Some(from) = from {
            self.position_of_range(out, from, span)?
        } else {
            let first = self.temporary(Type::Int);
            self.emit(InstKind::Copy { dest: first, value: Operand::Int(0) }, span);
            first
        };
        self.put("parallel.put", (out, at), Operand::Local(kept), span);
        Ok(())
    }

    /// A sum's partial in a round: its first `value` starts `total`, and the rest are added.
    fn added_to_partial(
        &mut self,
        total: LocalId,
        (at, from): (LocalId, LocalId),
        value: Operand,
        span: Span,
    ) {
        let first = self.temporary(Type::Bool);
        let (lhs, rhs) = (Operand::Local(at), Operand::Local(from));
        self.emit(InstKind::Binary { dest: first, op: BinOp::Eq, lhs, rhs }, span);
        let (starts, adds, joined) = (self.new_block(), self.new_block(), self.new_block());
        let cond = Operand::Local(first);
        self.finish(crate::Terminator::Branch { cond, then: starts, otherwise: adds });
        self.current = starts;
        self.emit(InstKind::Copy { dest: total, value: value.clone() }, span);
        self.finish(crate::Terminator::Jump(joined));
        self.current = adds;
        let lhs = Operand::Local(total);
        self.emit(InstKind::Binary { dest: total, op: BinOp::Add, lhs, rhs: value }, span);
        self.finish(crate::Terminator::Jump(joined));
        self.current = joined;
    }

    /// What a round adds to an int's sum: `elem`, or 0 where `cond` leaves it out.
    fn added_if(&mut self, cond: Option<&Expr>, (elem, ty): (&Expr, &Type), span: Span) -> Lowered<Operand> {
        let Some(cond) = cond else { return self.expr(elem) };
        let added = self.temporary(ty.clone());
        self.emit(InstKind::Copy { dest: added, value: Operand::Int(0) }, span);
        let cond = self.expr(cond)?;
        let (then, otherwise) = (self.new_block(), self.new_block());
        self.finish(crate::Terminator::Branch { cond, then, otherwise });
        self.current = then;
        let value = self.expr(elem)?;
        self.emit(InstKind::Copy { dest: added, value }, span);
        self.finish(crate::Terminator::Jump(otherwise));
        self.current = otherwise;
        Ok(Operand::Local(added))
    }

    /// A round of a comprehension whose range keeps a list of its own: its item goes in `list`, unless
    /// an `if` leaves it out. A dict's is a pair.
    fn keep(&mut self, list: LocalId, (parts, item): (&Parts<'_>, &Type), span: Span) -> Lowered<()> {
        self.only_if(parts.cond)?;
        let elem = self.expr(parts.elem)?;
        let value = match (parts.value, item) {
            (Some(value), Type::Tuple(pair)) => {
                let [key_ty, value_ty] = pair.as_slice() else {
                    return Err("a dict's item isn't a pair".to_owned());
                };
                let key = self.coerce(elem, key_ty, parts.elem.span)?;
                let held = self.expr(value)?;
                let held = self.coerce(held, value_ty, value.span)?;
                let dest = self.temporary(item.clone());
                self.emit(InstKind::MakeTuple { dest, items: vec![key, held] }, span);
                Operand::Local(dest)
            }
            _ => self.coerce(elem, item, parts.elem.span)?,
        };
        let (name, args) = ("list.append".to_owned(), vec![Operand::Local(list), value]);
        self.emit(InstKind::Builtin { dest: None, name, args, changes: true }, span);
        Ok(())
    }

    /// The position a round is at, under the name it goes by too, if it has one.
    fn position(&mut self, rounds: &Rounds<'_>, span: Span) -> Lowered<LocalId> {
        let at = self.at()?;
        if let Some(name) = rounds.at {
            let dest = self.declare(name, Type::Int);
            self.emit(InstKind::Copy { dest, value: Operand::Local(at) }, span);
        }
        Ok(at)
    }

    /// A round of a loop whose body may `break`: it doesn't start once another has, and a `break` of
    /// its own says so in `broke`, then leaves its range.
    fn round_that_breaks(&mut self, body: &[Stmt], broke: LocalId, span: Span) -> Lowered<()> {
        let super::Loop { next, exit, depth } = *self.loops.last().ok_or("a round is in no loop")?;
        let told = self.temporary(Type::Bool);
        let args = vec![Operand::Local(broke), Operand::Local(self.at()?)];
        let name = "parallel.stopped".to_owned();
        self.emit(InstKind::Builtin { dest: Some(told), name, args, changes: false }, span);
        let (starts, stops) = (self.new_block(), self.new_block());
        self.finish(crate::Terminator::Branch { cond: Operand::Local(told), then: exit, otherwise: starts });
        self.current = stops;
        let (name, args) = ("parallel.stop".to_owned(), vec![Operand::Local(broke)]);
        self.emit(InstKind::Builtin { dest: None, name, args, changes: false }, span);
        self.finish(crate::Terminator::Jump(exit));
        self.current = starts;
        self.loops.push(super::Loop { next, exit: stops, depth });
        let lowered = self.stmts(body, Tail::Drop);
        self.loops.pop();
        lowered
    }

    /// The position the innermost counted loop is at.
    fn at(&self) -> Lowered<LocalId> {
        self.counts.last().map(|count| count.count).ok_or_else(|| "a range has no count".to_owned())
    }

    /// Puts `value` at position `at` of `list`: an item of a new list, or one changed, back into
    /// the list it's from.
    pub(super) fn put(&mut self, builtin: &str, (list, at): (LocalId, LocalId), value: Operand, span: Span) {
        let args = vec![Operand::Local(list), Operand::Local(at), value];
        // Not marked as changing the list: it writes in place, on purpose, where a change would
        // copy a list something else also holds, which the runtime's list and the loop's are.
        self.emit(InstKind::Builtin { dest: None, name: builtin.to_owned(), args, changes: false }, span);
    }
}

/// The `Connection` a task serving a connection makes from its handle: with its peer, and its
/// label, which it prints as. Both only read what the runtime kept as the server accepted it, so
/// connections are numbered in the order they came, whichever task starts first.
fn served_connection(task: &mut Lowering<'_>, handle: LocalId, connection: Type, span: Span) -> LocalId {
    let peer = task.temporary(Type::Str);
    let asked = vec![Operand::Local(handle)];
    task.emit(
        InstKind::Builtin { dest: Some(peer), name: "parallel.peer".to_owned(), args: asked, changes: false },
        span,
    );
    let label = task.temporary(Type::Int);
    task.emit(
        InstKind::Builtin {
            dest: Some(label),
            name: "parallel.label".to_owned(),
            args: vec![Operand::Local(handle)],
            changes: false,
        },
        span,
    );
    let made = task.temporary(connection);
    let fields = vec![Operand::Local(handle), Operand::Local(label), Operand::Local(peer)];
    task.emit(InstKind::Make { dest: made, type_name: "Connection".to_owned(), fields }, span);
    made
}
