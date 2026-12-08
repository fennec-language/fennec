//! What a function body does, found without checking it: whether it can fail (it contains
//! `fail` or `?`) and whether it's a generator (it contains `yield`). This is part of a
//! function's signature, so it's known before its body is checked, even when it calls itself.
//! Nested functions and arrow functions are their own bodies, so they aren't searched.

use fennec_syntax::{Expr, ExprKind, FStrPart, Span, Stmt, StmtKind};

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
            StmtKind::Expr(value) | StmtKind::Assign { value, .. } => {
                if let ExprKind::Match { arms, .. } = &value.kind {
                    for arm in arms {
                        found.extend(yields_in_launch_blocks(&arm.body, inside));
                    }
                }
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
fn typed_through(callee: &Expr) -> Option<&Expr> {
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

/// The expressions directly inside an expression, except an arrow function's body and a
/// match's arms (which are statements).
pub(crate) fn children(expr: &Expr) -> Vec<&Expr> {
    match &expr.kind {
        ExprKind::FStr(parts) => parts
            .iter()
            .filter_map(|part| match part {
                FStrPart::Expr { expr, .. } => Some(expr),
                FStrPart::Text(_) => None,
            })
            .collect(),
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => items.iter().collect(),
        ExprKind::Dict(pairs) => pairs.iter().flat_map(|(key, value)| [key, value]).collect(),
        ExprKind::Comprehension { elem, value, iter, cond, .. } => {
            [Some(elem.as_ref()), value.as_deref(), Some(iter.as_ref()), cond.as_deref()]
                .into_iter()
                .flatten()
                .collect()
        }
        ExprKind::Unary { expr: inner, .. } | ExprKind::Attr { object: inner, .. } => vec![inner],
        ExprKind::Binary { lhs: a, rhs: b, .. }
        | ExprKind::Else { value: a, default: b, .. }
        | ExprKind::Index { object: a, index: b } => vec![a, b],
        ExprKind::Cond { then, cond, otherwise } => vec![then, cond, otherwise],
        ExprKind::Try { value, context } => {
            [Some(value.as_ref()), context.as_deref()].into_iter().flatten().collect()
        }
        ExprKind::Call { callee, args } => {
            std::iter::once(callee.as_ref()).chain(args.iter().map(|arg| &arg.value)).collect()
        }
        ExprKind::Slice { object, start, end } => {
            [Some(object.as_ref()), start.as_deref(), end.as_deref()].into_iter().flatten().collect()
        }
        ExprKind::Match { subject, .. } => vec![subject],
        ExprKind::Int(_)
        | ExprKind::Bytes(_)
        | ExprKind::Folder(_)
        | ExprKind::Duration(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::None
        | ExprKind::Name(_)
        | ExprKind::Variant(_)
        | ExprKind::Lambda { .. } => Vec::new(),
    }
}

/// Whether a loop body contains a `break` for this loop (not one inside a nested loop).
pub(crate) fn breaks(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match &stmt.kind {
        StmtKind::Break => true,
        StmtKind::If { branches, otherwise } => {
            branches.iter().any(|(_, body)| breaks(body)) || otherwise.as_deref().is_some_and(breaks)
        }
        StmtKind::With { body, .. } | StmtKind::OnFailure { body, .. } => breaks(body),
        StmtKind::Expr(Expr { kind: ExprKind::Match { arms, .. }, .. }) => {
            arms.iter().any(|arm| breaks(&arm.body))
        }
        _ => false,
    })
}
