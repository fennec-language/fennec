//! Lints about which way code goes: what can't run, what can't differ, and branches that only
//! give back what their condition already says.

use fennec_syntax::read::blocks_under;
use fennec_syntax::{
    BinOp, Diagnostic, Expr, ExprKind, Module, Pattern, Sources, Span, Stmt, StmtKind, UnaryOp,
};

use crate::Lint;
use crate::rewrites::{keeps_texts, operand, raw};
use crate::sizes::{blocks, end_of, functions};

/// Whether code after this statement in its block can never run.
fn leaves(stmt: &Stmt) -> bool {
    matches!(stmt.kind, StmtKind::Return(_) | StmtKind::Fail(_) | StmtKind::Break | StmtKind::Continue)
}

/// Code after a `return`, `fail`, `break` or `continue` in the same block.
fn unreachable(stmts: &[Stmt], found: &mut Vec<Lint>) {
    let dead = stmts.iter().position(leaves).and_then(|at| stmts.get(at + 1..)).unwrap_or_default();
    if let Some(first) = dead.first() {
        let span = Span { start: first.span.start, end: end_of(dead) };
        let diagnostic = Diagnostic::new("nothing can reach this", first.span).with_fix(span, "");
        found.push(Lint::new("unreachable", diagnostic));
    }
    for block in stmts.iter().flat_map(blocks) {
        unreachable(block, found);
    }
}

/// A `match`'s case that one above it leaves nothing for: `case _:` with more after it, or
/// `case .Round(_):` before `case .Round(3):`.
fn unreachable_case(expr: &Expr) -> Option<Lint> {
    let ExprKind::Match { arms, .. } = &expr.kind else { return None };
    arms.iter().enumerate().find_map(|(at, arm)| {
        let mut above = arms.iter().take(at).filter(|above| above.guard.is_none());
        let above = above.find(|above| takes_all_of(&above.pattern, &arm.pattern))?;
        let help = match &above.pattern {
            Pattern::Bind(name) if takes_everything(&above.pattern) => format!(
                "`case {name}:` takes everything, and calls it `{name}`: put it last, or to compare with a \
                 `{name}` from above, write `case other if other == {name}:`"
            ),
            pattern if takes_everything(pattern) => {
                "a case above it takes everything: put that one last".to_owned()
            }
            _ => "a case above it takes everything this one does: put this one first, or take it out"
                .to_owned(),
        };
        let diagnostic = Diagnostic::new("nothing can reach this case", arm.header()).with_help(help);
        Some(Lint::new("unreachable", diagnostic))
    })
}

fn takes_everything(pattern: &Pattern) -> bool {
    match pattern {
        Pattern::Wildcard => true,
        // One with a capital is a constant's name, or a type's.
        Pattern::Bind(name) => name.starts_with(char::is_lowercase),
        _ => false,
    }
}

/// Whether what `narrow` takes is all among what `wide` does, as far as the two are written alike.
fn takes_all_of(wide: &Pattern, narrow: &Pattern) -> bool {
    let each = |wide: &[Pattern], narrow: &[Pattern]| {
        wide.len() == narrow.len() && wide.iter().zip(narrow).all(|(wide, narrow)| takes_all_of(wide, narrow))
    };
    match (wide, narrow) {
        (wide, _) if takes_everything(wide) => true,
        (wide, Pattern::Or(narrow)) => narrow.iter().all(|narrow| takes_all_of(wide, narrow)),
        (Pattern::Or(wide), narrow) => wide.iter().any(|wide| takes_all_of(wide, narrow)),
        (Pattern::Bind(wide), Pattern::Bind(narrow)) => wide == narrow,
        (Pattern::Literal(wide), Pattern::Literal(narrow)) => match (&wide.kind, &narrow.kind) {
            (ExprKind::Int(wide), ExprKind::Int(narrow)) => wide == narrow,
            (ExprKind::Str(wide), ExprKind::Str(narrow)) => wide == narrow,
            (ExprKind::Bool(wide), ExprKind::Bool(narrow)) => wide == narrow,
            (ExprKind::None, ExprKind::None) => true,
            _ => false,
        },
        (
            Pattern::Variant { name, dotted, args, fields },
            Pattern::Variant { name: other, dotted: also, args: parts, fields: named },
        ) => name == other && dotted == also && fields == named && each(args, parts),
        (Pattern::Tuple(wide), Pattern::Tuple(narrow)) => each(wide, narrow),
        _ => false,
    }
}

/// Whether a block always leaves: it ends in `return`, `fail`, `break` or `continue`, or in an
/// `if` with an `else` whose every branch does.
fn always_leaves(stmts: &[Stmt]) -> bool {
    match stmts.last() {
        Some(Stmt { kind: StmtKind::If { branches, otherwise: Some(otherwise) }, .. }) => {
            branches.iter().all(|(_, body)| always_leaves(body)) && always_leaves(otherwise)
        }
        Some(last) => leaves(last),
        None => false,
    }
}

/// How far into its line an offset in `text` is.
fn column(text: &str, at: usize) -> Option<usize> {
    Some(at - text.get(..at)?.rfind('\n').map_or(0, |newline| newline + 1))
}

/// An `else` after branches that all leave, whose body can follow the `if` a level out. It's
/// left alone when moving the body could change it: a comment beside `else:`, a line in the body
/// less indented than the body, or a text of several lines that holds its lines' indents.
fn needless_else(stmt: &Stmt, sources: &Sources) -> Option<Lint> {
    let StmtKind::If { branches, otherwise: Some(otherwise) } = &stmt.kind else { return None };
    if !branches.iter().all(|(_, body)| always_leaves(body)) {
        return None;
    }
    let (_, text, base) = sources.file_at(stmt.span)?;
    let offset = |at: u32| usize::try_from(at.checked_sub(base)?).ok();
    let (start, body_start) = (offset(stmt.span.start)?, offset(otherwise.first()?.span.start)?);
    let else_at = text.get(..body_start)?.rfind("else")?;
    let indent = column(text, start)?;
    let alone = text.get(else_at - column(text, else_at)?..else_at)?.trim().is_empty();
    if text.get(else_at + 4..body_start)?.trim() != ":" || column(text, else_at)? != indent || !alone {
        return None;
    }
    let body = text.get(body_start..offset(end_of(otherwise))?)?.trim_end();
    let deeper = column(text, body_start)? - indent;
    let mut lines = body.split('\n');
    let mut moved = vec![lines.next()?.to_owned()];
    for line in lines {
        let out = line.strip_prefix(&" ".repeat(deeper)).or_else(|| line.trim().is_empty().then_some(""))?;
        moved.push(out.to_owned());
    }
    let at = |offset: usize| u32::try_from(offset).ok().map(|offset| offset + base);
    let span = Span { start: at(else_at)?, end: at(body_start + body.len())? };
    let moved = moved.join("\n");
    if !keeps_texts(sources, span, &moved) {
        return None;
    }
    let diagnostic = Diagnostic::new("every branch above leaves, so this needs no `else`", span)
        .with_help("its body can follow the `if`, a level out")
        .with_fix(span, moved);
    Some(Lint::new("needless-else", diagnostic))
}

/// Every `else` in these statements that needn't be there.
fn needless_elses(stmts: &[Stmt], sources: &Sources, found: &mut Vec<Lint>) {
    for stmt in stmts {
        found.extend(needless_else(stmt, sources));
        for block in blocks(stmt) {
            needless_elses(block, sources, found);
        }
    }
}

/// What a line gives back, if it's only a bool.
fn gives_bool(stmt: &Stmt) -> Option<bool> {
    let (StmtKind::Expr(value) | StmtKind::Return(Some(value))) = &stmt.kind else { return None };
    match value.kind {
        ExprKind::Bool(value) => Some(value),
        _ => None,
    }
}

/// A function that ends in an `if` returning `True` or `False`, whichever way it's written, then
/// gives back the other one.
fn return_bool(body: &[Stmt], sources: &Sources) -> Option<Lint> {
    let (last, before) = body.split_last()?;
    let (cond, then, otherwise, start) = match (&last.kind, before.last()) {
        (StmtKind::If { branches, otherwise: Some(otherwise) }, _) => {
            let [(cond, then)] = branches.as_slice() else { return None };
            let [otherwise] = otherwise.as_slice() else { return None };
            (cond, then, otherwise, last.span.start)
        }
        (_, Some(Stmt { kind: StmtKind::If { branches, otherwise: None }, span })) => {
            let [(cond, then)] = branches.as_slice() else { return None };
            (cond, then, last, span.start)
        }
        _ => return None,
    };
    let [then] = then.as_slice() else { return None };
    let (when_true, when_false) = (gives_bool(then)?, gives_bool(otherwise)?);
    if when_true == when_false {
        return None;
    }
    // A `def` gives its value with `return`, so the condition is returned.
    let fixed = if when_true {
        format!("return {}", raw(sources, cond.span)?)
    } else {
        format!("return not {}", operand(sources, cond)?)
    };
    // A block's span can run on to the end of its last line, which has to stay.
    let whole = Span { start, end: end_of(std::slice::from_ref(last)) };
    let text = raw(sources, whole)?;
    let trailing = u32::try_from(text.len() - text.trim_end().len()).ok()?;
    let span = Span { start, end: whole.end - trailing };
    let diagnostic =
        Diagnostic::new(format!("this `if` only gives back its condition: write `{fixed}`"), span)
            .with_fix(span, fixed);
    Some(Lint::new("return-bool", diagnostic))
}

/// Whether an expression gives the same value every time it's looked at, as far as can be seen.
fn steady(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Attr { object, .. } => steady(object),
        ExprKind::Binary { lhs, rhs, .. } => steady(lhs) && steady(rhs),
        ExprKind::Unary { expr, .. } => steady(expr),
        kind => matches!(
            kind,
            ExprKind::Name(_)
                | ExprKind::Int(_)
                | ExprKind::Float(_)
                | ExprKind::Str(_)
                | ExprKind::Bool(_)
                | ExprKind::None
        ),
    }
}

/// The same condition twice in an `if` chain, so the second branch can never run, and an `if`
/// whose branches are the same.
fn same_branches(stmts: &[Stmt], sources: &Sources, found: &mut Vec<Lint>) {
    for stmt in stmts {
        if let StmtKind::If { branches, otherwise } = &stmt.kind {
            let mut seen: Vec<String> = Vec::new();
            for (cond, _) in branches {
                let Some(text) = raw(sources, cond.span).filter(|_| steady(cond)) else { continue };
                if seen.contains(&text) {
                    let message =
                        format!("`{text}` was already tested earlier in this chain, so this can't run");
                    found.push(Lint::new("duplicate-condition", Diagnostic::new(message, cond.span)));
                }
                seen.push(text);
            }
            if let ([(_, then)], Some(otherwise)) = (branches.as_slice(), otherwise)
                && let (Some(a), Some(b)) = (body_text(then, sources), body_text(otherwise, sources))
                && a == b
            {
                let diagnostic = Diagnostic::new("both branches of this `if` do the same thing", stmt.span);
                found.push(Lint::new("identical-branches", diagnostic));
            }
        }
        for block in blocks(stmt) {
            same_branches(block, sources, found);
        }
    }
}

/// A block's source, to compare it with another at the same depth.
fn body_text(stmts: &[Stmt], sources: &Sources) -> Option<String> {
    let start = stmts.first()?.span.start;
    raw(sources, Span { start, end: end_of(stmts) })
}

/// A comparison read from its smaller side: `x >= 0` is `0 <= x`.
struct Between<'a> {
    low: &'a Expr,
    symbol: &'static str,
    high: &'a Expr,
}

/// `lhs` and `rhs` compared by `op`, read from the smaller side.
fn between<'a>(op: BinOp, lhs: &'a Expr, rhs: &'a Expr) -> Option<Between<'a>> {
    Some(match op {
        BinOp::Lt => Between { low: lhs, symbol: "<", high: rhs },
        BinOp::LtEq => Between { low: lhs, symbol: "<=", high: rhs },
        BinOp::Gt => Between { low: rhs, symbol: "<", high: lhs },
        BinOp::GtEq => Between { low: rhs, symbol: "<=", high: lhs },
        _ => return None,
    })
}

/// The source of one end of a comparison, in brackets unless it's arithmetic or holds together by
/// itself: spans leave out the brackets that were around it.
fn end(sources: &Sources, expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Unary { op: UnaryOp::Neg, .. }
        | ExprKind::Binary { op: BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div, .. } => {
            raw(sources, expr.span)
        }
        _ => operand(sources, expr),
    }
}

/// `0 <= x and x <= 10` as `0 <= x <= 10`, on whichever side of each comparison `x` is written. In a
/// longer `and`, it's any two comparisons beside each other.
fn chained_compare(expr: &Expr, sources: &Sources) -> Option<Lint> {
    let ExprKind::Binary { op: BinOp::And, lhs, rhs } = &expr.kind else { return None };
    // `0 <= a < 10` is read as an `and` too, with the two sides sharing `a`, and it's written already.
    let one_chain = |lhs: &Expr, rhs: &Expr| rhs.span.start < lhs.span.end;
    let left = match &lhs.kind {
        ExprKind::Binary { op: BinOp::And, lhs: before, rhs: last } if !one_chain(before, last) => last,
        _ => lhs,
    };
    if one_chain(left, rhs) {
        return None;
    }
    // Brackets around either, or a comment or a line's end between them, are left as they are.
    if raw(sources, Span { start: left.span.end, end: rhs.span.start })? != " and " {
        return None;
    }
    let ExprKind::Binary { op: first, lhs: low, rhs: middle } = &left.kind else { return None };
    let ExprKind::Binary { op: second, lhs: again, rhs: high } = &rhs.kind else { return None };
    let shared = |one: &Expr, other: &Expr| {
        steady(one) && raw(sources, one.span).is_some_and(|text| raw(sources, other.span) == Some(text))
    };
    let upward = |op: &BinOp| matches!(op, BinOp::Lt | BinOp::LtEq);
    let (from, to) = (between(*first, low, middle)?, between(*second, again, high)?);
    let said = |low: &Expr, first: &str, middle: &Expr, second: &str, high: &Expr| {
        let middle = raw(sources, middle.span)?;
        Some(format!("{} {first} {middle} {second} {}", end(sources, low)?, end(sources, high)?))
    };
    let fixed = if upward(first) == upward(second) && shared(middle, again) {
        said(low, first.symbol(), middle, second.symbol(), high)?
    } else {
        // The ends change places, so neither may be a call, which could tell.
        if ![from.low, from.high, to.low, to.high].into_iter().all(steady) {
            return None;
        }
        let (from, to) = if shared(from.high, to.low) {
            (from, to)
        } else if shared(to.high, from.low) {
            (to, from)
        } else {
            return None;
        };
        said(from.low, from.symbol, to.low, to.symbol, to.high)?
    };
    let span = Span { start: left.span.start, end: rhs.span.end };
    let diagnostic = Diagnostic::new(format!("write this as `{fixed}`"), span).with_fix(span, fixed);
    Some(Lint::new("chained-compare", diagnostic))
}

/// A bare `return` where the function would end anyway: last in its body, or last in a branch of the
/// `if` or `match` that ends it. One alone in its block stays, as the block needs something in it.
fn needless_return(stmts: &[Stmt], found: &mut Vec<Lint>) {
    let Some(last) = stmts.last() else { return };
    match &last.kind {
        StmtKind::Return(None) if stmts.len() > 1 => {
            let diagnostic = Diagnostic::new("the function ends here without this `return`", last.span)
                .with_fix(last.span, "");
            found.push(Lint::new("needless-return", diagnostic));
        }
        StmtKind::If { .. } => {
            for block in blocks_under(last) {
                needless_return(block, found);
            }
        }
        StmtKind::Expr(Expr { kind: ExprKind::Match { arms, .. }, .. }) => {
            for arm in arms {
                needless_return(&arm.body, found);
            }
        }
        _ => {}
    }
}

/// `x if x is not None else d` as `x else d`.
fn manual_default(expr: &Expr, sources: &Sources) -> Option<Lint> {
    let ExprKind::Cond { then, cond, otherwise } = &expr.kind else { return None };
    let ExprKind::Binary { op, lhs: tested, rhs } = &cond.kind else { return None };
    if !matches!(rhs.kind, ExprKind::None) || !steady(tested) {
        return None;
    }
    let (value, default) = match op {
        BinOp::IsNot => (then, otherwise),
        BinOp::Is => (otherwise, then),
        _ => return None,
    };
    let name = raw(sources, tested.span)?;
    if raw(sources, value.span)? != name {
        return None;
    }
    let fixed = format!("{name} else {}", operand(sources, default)?);
    let diagnostic =
        Diagnostic::new(format!("write this as `{fixed}`"), expr.span).with_fix(expr.span, fixed);
    Some(Lint::new("manual-default", diagnostic))
}

pub(crate) fn of(module: &Module, sources: &Sources) -> Vec<Lint> {
    let mut found = Vec::new();
    for def in functions(module) {
        unreachable(&def.body, &mut found);
        same_branches(&def.body, sources, &mut found);
        needless_elses(&def.body, sources, &mut found);
        found.extend(return_bool(&def.body, sources));
        needless_return(&def.body, &mut found);
    }
    fennec_syntax::read::exprs(module, &mut |expr| {
        found.extend(chained_compare(expr, sources));
        found.extend(manual_default(expr, sources));
        found.extend(unreachable_case(expr));
    });
    found
}
