//! A generator is used once, and a second use is a compile error where that can be proved: the
//! same generator, by any of its names, used again on every way on from its first use, with no
//! new value given to the name between. `b = a` is two names for one generator. A use in only
//! some branches of an `if`, on one side of an `and`, or inside a loop's body, doesn't prove one
//! after it, so it's left to the run, which stops the program with the same message.

use std::collections::{BTreeSet, HashMap};

use fennec_syntax::read::blocks_under;
use fennec_syntax::{Also, BinOp, Diagnostic, Expr, ExprKind, MatchArm, Span, Stmt, StmtKind};

use crate::Body;
use crate::checker::Checker;
use crate::loops::{exprs, given_new_values};
use crate::pattern::pattern_names;
use crate::types::Type;

/// Each provable second use of a generator in a body.
pub(crate) fn check_body(checker: &Checker, key: &str, stmts: &[Stmt]) -> Vec<Diagnostic> {
    let Some(body) = checker.typed.get(key) else { return Vec::new() };
    let mut walk = Walk { body, problems: Vec::new(), groups: 0, first: HashMap::new() };
    let mut state = State::default();
    for stmt in stmts {
        // A type's fields' defaults come as one body, each a line that gives its value back.
        if !walk.stmt(stmt, &mut state) {
            state = State::default();
        }
    }
    walk.problems
}

/// What's known along one way through a body: the generator each name holds, by a number shared
/// between names for one generator, and where each generator was first used.
#[derive(Clone, Default)]
struct State {
    names: HashMap<String, usize>,
    used: HashMap<usize, Span>,
}

struct Walk<'b> {
    body: &'b Body,
    problems: Vec<Diagnostic>,
    groups: usize,
    /// The generator a name holds where no line walked so far gave it another: a parameter, a
    /// name a loop, a `with` or a `case` gives, or one assigned before anything used it.
    first: HashMap<String, usize>,
}

impl Walk<'_> {
    fn is_generator(&self, expr: &Expr) -> bool {
        matches!(self.body.expr(expr.span), Some(Type::Iterator(..)))
    }

    /// The generator a name holds.
    fn group(&mut self, name: &str, state: &State) -> usize {
        if let Some(&group) = state.names.get(name).or_else(|| self.first.get(name)) {
            return group;
        }
        self.groups += 1;
        self.first.insert(name.to_owned(), self.groups);
        self.groups
    }

    /// Gives a name another value, which no use so far was of. One no use has named yet needs no
    /// note: its first one is.
    fn renew(&mut self, name: &str, state: &mut State) {
        if state.names.contains_key(name) || self.first.contains_key(name) {
            self.groups += 1;
            state.names.insert(name.to_owned(), self.groups);
        }
    }

    /// The state with new values given to `names`, for the lines those are names in.
    fn within<'n>(&mut self, names: impl IntoIterator<Item = &'n String>, state: &State) -> State {
        let mut inner = state.clone();
        for name in names {
            self.renew(name, &mut inner);
        }
        inner
    }

    /// What's known after one of several ways was taken: what's used on all of them is used, and a
    /// name that holds the same on all of them still does.
    fn meet(&mut self, ways: &[State]) -> State {
        // With no way on, nothing after it runs.
        let Some((one, rest)) = ways.split_first() else { return State::default() };
        let mut met = one.clone();
        met.used.retain(|group, _| rest.iter().all(|other| other.used.contains_key(group)));
        let names: BTreeSet<&String> = ways.iter().flat_map(|way| way.names.keys()).collect();
        for name in names {
            let first = self.first.get(name);
            let held = one.names.get(name).or(first);
            if rest.iter().any(|other| other.names.get(name).or(first) != held) {
                self.renew(name, &mut met);
            }
        }
        met
    }

    /// Lines that may run any number of times, or none: what they use proves nothing after them,
    /// and a name they give a value to may hold another.
    fn maybe(&mut self, body: &[Stmt], mut inner: State, state: &mut State) {
        self.block(body, &mut inner);
        let mut given = Vec::new();
        given_new_values(body, &mut given);
        for (place, _) in given {
            self.renew(&place.root, state);
        }
        for name in handed_as_ref(body) {
            self.renew(&name, state);
        }
    }

    /// Walks a block, giving back whether it goes on past its end.
    fn block(&mut self, stmts: &[Stmt], state: &mut State) -> bool {
        stmts.iter().all(|stmt| self.stmt(stmt, state))
    }

    fn stmt(&mut self, stmt: &Stmt, state: &mut State) -> bool {
        match &stmt.kind {
            StmtKind::Assign { target, value, .. } => {
                self.assign(target, value, state);
                true
            }
            StmtKind::For { iter, body, names, .. } => {
                self.use_or_walk(iter, state);
                let inner = self.within(names, state);
                self.maybe(body, inner, state);
                true
            }
            StmtKind::While { cond, body } => {
                self.uses(cond, state);
                self.maybe(body, state.clone(), state);
                true
            }
            // A `with` block's lines run once, and a name it gives is the block's own.
            StmtKind::With { value, names, body, .. } => {
                self.uses(value, state);
                let outer: Vec<(&String, usize)> =
                    names.iter().map(|given| (&given.name, self.group(&given.name, state))).collect();
                for given in names {
                    self.renew(&given.name, state);
                }
                let on = self.block(body, state);
                for (name, group) in outer {
                    state.names.insert(name.clone(), group);
                }
                on
            }
            StmtKind::If { branches, otherwise } => self.if_stmt(branches, otherwise.as_deref(), state),
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.uses(value, state);
                }
                false
            }
            StmtKind::Fail(value) => {
                self.uses(value, state);
                false
            }
            StmtKind::Break | StmtKind::Continue => false,
            StmtKind::Def(_) => true,
            _ => {
                for expr in exprs(stmt) {
                    self.uses(expr, state);
                }
                for block in blocks_under(stmt) {
                    self.maybe(block, state.clone(), state);
                }
                true
            }
        }
    }

    fn assign(&mut self, target: &Expr, value: &Expr, state: &mut State) {
        self.uses(value, state);
        match &target.kind {
            ExprKind::Name(name) => match &value.kind {
                ExprKind::Name(from) if self.is_generator(value) => {
                    let group = self.group(from, state);
                    state.names.insert(name.clone(), group);
                }
                _ => self.renew(name, state),
            },
            ExprKind::Tuple(items) => {
                for item in items {
                    match &item.kind {
                        ExprKind::Name(name) => self.renew(name, state),
                        _ => self.uses(item, state),
                    }
                }
            }
            _ => self.uses(target, state),
        }
    }

    /// An `if`: each branch on what's known when it's taken. What's used on every way that goes
    /// on past it is used after it.
    fn if_stmt(
        &mut self,
        branches: &[(Expr, Vec<Stmt>)],
        otherwise: Option<&[Stmt]>,
        state: &mut State,
    ) -> bool {
        let mut on: Vec<State> = Vec::new();
        // What's known where every condition so far was false. Each is worked out after the last.
        let mut before = state.clone();
        for (cond, body) in branches {
            self.uses(cond, &mut before);
            let mut taken = before.clone();
            if self.block(body, &mut taken) {
                on.push(taken);
            }
        }
        if self.block(otherwise.unwrap_or_default(), &mut before) {
            on.push(before);
        }
        *state = self.meet(&on);
        !on.is_empty()
    }

    /// A generator named where it's used: looped over, or given to a call or a new stage.
    fn use_or_walk(&mut self, expr: &Expr, state: &mut State) {
        if let ExprKind::Name(name) = &expr.kind
            && self.is_generator(expr)
        {
            self.used(name, expr.span, state);
        } else {
            self.uses(expr, state);
        }
    }

    /// The uses of generators in an expression. Printing one shows it and doesn't use it.
    fn uses(&mut self, expr: &Expr, state: &mut State) {
        match &expr.kind {
            ExprKind::Call { callee, args } => {
                let shows =
                    matches!(&callee.kind, ExprKind::Attr { name, .. } if name == "print" || name == "write");
                self.uses(callee, state);
                for arg in args {
                    if shows || arg.is_mut {
                        self.uses(&arg.value, state);
                    } else {
                        self.use_or_walk(&arg.value, state);
                    }
                }
                // What takes a name by `ref` can give it another generator.
                for arg in args.iter().filter(|arg| arg.is_mut) {
                    if let ExprKind::Name(name) = &arg.value.kind {
                        self.renew(name, state);
                    }
                }
            }
            ExprKind::Comprehension { elem, value, iter, cond, names, .. } => {
                self.use_or_walk(iter, state);
                let mut inner = self.within(names, state);
                for each in cond.iter().chain([elem]).chain(value) {
                    self.uses(each, &mut inner);
                }
            }
            ExprKind::Match { subject, arms } => {
                self.uses(subject, state);
                self.arms(arms, state);
            }
            // The right side is worked out only where the left one doesn't settle it.
            ExprKind::Binary { op: BinOp::And | BinOp::Or, lhs, rhs }
            | ExprKind::Else { value: lhs, default: rhs, .. } => {
                self.uses(lhs, state);
                let mut both = state.clone();
                // `0 < sum(made) < 5` works out its middle once, in the left side.
                let rhs = match &rhs.kind {
                    ExprKind::Binary { rhs: last, .. } if expr.chained_middle().is_some() => last,
                    _ => rhs,
                };
                self.uses(rhs, &mut both);
                *state = self.meet(&[state.clone(), both]);
            }
            ExprKind::Cond { then, cond, otherwise } => {
                self.uses(cond, state);
                let mut other = state.clone();
                self.uses(then, state);
                self.uses(otherwise, &mut other);
                *state = self.meet(&[state.clone(), other]);
            }
            // When an arrow function runs, if it does, isn't known here: only what it uses twice
            // itself is.
            ExprKind::Lambda { params, body } => {
                let mut inner = self.within(params, state);
                inner.used.clear();
                self.uses(body, &mut inner);
            }
            _ => {
                for inner in crate::effects::children(expr) {
                    self.uses(inner, state);
                }
            }
        }
    }

    /// The cases of a `match`, one of which is taken.
    fn arms(&mut self, arms: &[MatchArm], state: &mut State) {
        let mut on = Vec::new();
        for arm in arms {
            let mut taken = self.within(&pattern_names(&arm.pattern), state);
            if let Some(guard) = &arm.guard {
                self.uses(guard, &mut taken);
            }
            if self.block(&arm.body, &mut taken) {
                on.push(taken);
            }
        }
        *state = self.meet(&on);
    }

    fn used(&mut self, name: &str, at: Span, state: &mut State) {
        let group = self.group(name, state);
        match state.used.get(&group) {
            Some(&first) => self.problems.push(
                Diagnostic::new("this generator has already been used", at)
                    .with_help("a generator can be used once: `list(...)` keeps its items to use again")
                    .also_at_the(Also::FirstUse, first),
            ),
            None => {
                state.used.insert(group, at);
            }
        }
    }
}

/// The names some lines hand to calls by `ref`.
fn handed_as_ref(stmts: &[Stmt]) -> Vec<String> {
    let mut found = Vec::new();
    fennec_syntax::read::in_stmts(stmts, &mut |expr| {
        if let ExprKind::Call { args, .. } = &expr.kind {
            for arg in args.iter().filter(|arg| arg.is_mut) {
                if let ExprKind::Name(name) = &arg.value.kind {
                    found.push(name.clone());
                }
            }
        }
    });
    found
}
