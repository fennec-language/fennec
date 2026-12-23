//! `repeated-place`: statements one after another that each write to the same item's fields, like
//! `units[at].x = 1` and `units[at].y = 2`. `ref unit = units[at]` finds the item once and names
//! it. It's a hint, since what the values read may not be reachable while a `ref` holds the item.

use fennec_syntax::{Diagnostic, Expr, ExprKind, Module, Sources, Span, Stmt, StmtKind};

use crate::Lint;
use crate::rewrites::written;
use crate::sizes::own_blocks;

/// The item whose field a statement writes to: `units[at]` in `units[at].pos.x += 1`.
fn written_to(stmt: &Stmt) -> Option<&Expr> {
    let StmtKind::Assign { target, .. } = &stmt.kind else { return None };
    let mut at = target;
    while let ExprKind::Attr { object, .. } = &at.kind {
        at = object;
    }
    let field = matches!(target.kind, ExprKind::Attr { .. });
    (field && matches!(at.kind, ExprKind::Index { .. })).then_some(at)
}

/// The text of what a statement writes to, unless reading it calls something.
fn place(stmt: &Stmt, sources: &Sources) -> Option<(Span, String)> {
    let span = written_to(stmt)?.span;
    written(sources, span).filter(|text| !text.contains('(')).map(|text| (span, text))
}

pub(crate) fn of(module: &Module, sources: &Sources) -> Vec<Lint> {
    let mut found = Vec::new();
    own_blocks(module, &mut |stmts| {
        let places: Vec<_> = stmts.iter().map(|stmt| place(stmt, sources)).collect();
        for run in places.chunk_by(|one, other| match (one, other) {
            (Some((_, one)), Some((_, other))) => one == other,
            _ => false,
        }) {
            if let [Some((span, item)), _, ..] = run {
                let message = format!("`{item}` is written out for each of these {} lines", run.len());
                let help = format!("`ref item = {item}` names it once, with a name that says what it is");
                found.push(Lint::hint("repeated-place", Diagnostic::new(message, *span).with_help(help)));
            }
        }
    });
    found
}
