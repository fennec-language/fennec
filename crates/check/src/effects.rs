//! What a function body does, found without checking it: whether it can fail (it contains
//! `fail` or `?`) and whether it's a generator (it contains `yield`). This is part of a
//! function's signature, so it's known before its body is checked, even when it calls itself.
//! Nested functions and arrow functions are their own bodies, so they aren't searched.

pub(crate) use fennec_syntax::read::children;
use fennec_syntax::read::line_cases;
use fennec_syntax::{Expr, ExprKind, Span, Stmt, StmtKind};

use crate::loops::blocks;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Effects {
    pub(crate) fails: bool,
    pub(crate) yields: bool,
}

pub(crate) fn of_body(body: &[Stmt]) -> Effects {
    let mut effects = Effects::default();
    block(body, &mut effects);
    effects
}

/// The `yield`s of a body inside a `with launch` block (`inside` when the body is one), which
/// aren't built yet (#3243): a task's failure is caught where its block ends, on the stack of the
/// code that made it, and a generator's block isn't on its caller's.
pub(crate) fn yields_in_launch_blocks(body: &[Stmt], inside: bool) -> Vec<Span> {
    let mut found = Vec::new();
    for stmt in body {
        for block in line_cases(stmt) {
            found.extend(yields_in_launch_blocks(block, inside));
        }
        match &stmt.kind {
            StmtKind::Yield(_) if inside => found.push(stmt.span),
            StmtKind::If { branches, otherwise } => {
                for (_, block) in branches {
                    found.extend(yields_in_launch_blocks(block, inside));
                }
                found.extend(yields_in_launch_blocks(otherwise.as_deref().unwrap_or_default(), inside));
            }
            StmtKind::With { value, body, .. } => {
                found.extend(yields_in_launch_blocks(body, inside || launches(value)));
            }
            StmtKind::While { body, .. } | StmtKind::For { body, .. } | StmtKind::OnFailure { body, .. } => {
                found.extend(yields_in_launch_blocks(body, inside));
            }
            _ => {}
        }
    }
    found
}

/// Whether a `with`'s value launches a task: a call of `launch`, with its `?` or without, or
/// several values, one of them such a call.
fn launches(value: &Expr) -> bool {
    match &value.kind {
        ExprKind::Try { value, .. } => launches(value),
        ExprKind::Call { callee, .. } => matches!(&callee.kind, ExprKind::Name(name) if name == "launch"),
        ExprKind::Tuple(items) => items.iter().any(launches),
        _ => false,
    }
}

fn block(body: &[Stmt], effects: &mut Effects) {
    for stmt in body {
        statement(stmt, effects);
    }
}

fn statement(stmt: &Stmt, effects: &mut Effects) {
    match &stmt.kind {
        StmtKind::Expr(expr) | StmtKind::Assert(expr) | StmtKind::Return(Some(expr)) => {
            expression(expr, effects);
        }
        StmtKind::Fail(expr) => {
            effects.fails = true;
            expression(expr, effects);
        }
        StmtKind::Yield(expr) => {
            effects.yields = true;
            expression(expr, effects);
        }
        StmtKind::Lend { value, otherwise, .. } => {
            expression(value, effects);
            block(otherwise, effects);
        }
        StmtKind::Assign { target, value, .. } => {
            expression(target, effects);
            expression(value, effects);
        }
        StmtKind::If { branches, otherwise } => {
            for (cond, body) in branches {
                expression(cond, effects);
                block(body, effects);
            }
            block(otherwise.as_deref().unwrap_or_default(), effects);
        }
        StmtKind::While { cond: expr, body }
        | StmtKind::For { iter: expr, body, .. }
        | StmtKind::With { value: expr, body, .. } => {
            expression(expr, effects);
            block(body, effects);
        }
        StmtKind::OnFailure { cleanup, body, .. } => {
            block(cleanup, effects);
            block(body, effects);
        }
        StmtKind::Return(None) | StmtKind::Def(_) | StmtKind::Break | StmtKind::Continue | StmtKind::Pass => {
        }
    }
}

fn expression(expr: &Expr, effects: &mut Effects) {
    // `loaded[int?]()`, `array[str?, 3]()` or `SortedMap[str, int?].of(pairs)`: that `?` is part of
    // a type, not a failure passed up.
    if let ExprKind::Call { callee, args } = &expr.kind
        && let Some(object) = typed_through(callee)
    {
        expression(object, effects);
        for arg in args {
            expression(&arg.value, effects);
        }
        return;
    }
    for inner in children(expr) {
        expression(inner, effects);
    }
    match &expr.kind {
        ExprKind::Try { .. } => effects.fails = true,
        ExprKind::Match { arms, .. } => {
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    expression(guard, effects);
                }
                block(&arm.body, effects);
            }
        }
        _ => {}
    }
}

/// What a call's callee is written through when it names a type with its parameters, as
/// `loaded[int?]` or `SortedMap[str, int?].of`: the name the types are given to.
pub(crate) fn typed_through(callee: &Expr) -> Option<&Expr> {
    let indexed = match &callee.kind {
        ExprKind::Attr { object, .. } => object,
        _ => callee,
    };
    match &indexed.kind {
        ExprKind::Index { object, index } if index.as_type().is_some() || indexed.as_type().is_some() => {
            Some(object)
        }
        _ => None,
    }
}

/// Whether a loop body contains a `break` for this loop: not one inside a nested loop's body, but
/// one written in a line counts, as in `item = first(items) else break`.
pub(crate) fn breaks(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| {
        line_cases(stmt).into_iter().any(breaks)
            || match &stmt.kind {
                StmtKind::Break => true,
                StmtKind::While { .. } | StmtKind::For { .. } => false,
                _ => blocks(stmt).into_iter().any(breaks),
            }
    })
}
