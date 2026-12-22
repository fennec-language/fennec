//! `counted-by-hand`: `counts[word] = (counts.get(word) else 0) + 1` on a dict is what a `Counter`,
//! from `std.collections`, says as `counts[word] += 1`. It's a hint, since the dict may be one that
//! has to stay a dict, as one a function takes or gives back.

use fennec_syntax::{BinOp, Diagnostic, Expr, ExprKind, Module, Sources, Stmt, StmtKind};

use crate::Lint;
use crate::rewrites::written;
use crate::sizes::own_blocks;

/// `dict[key] += more`, for a statement that writes `dict[key] = (dict.get(key) else 0) + more`.
fn counted(stmt: &Stmt, sources: &Sources) -> Option<String> {
    let StmtKind::Assign { target, op: None, value, .. } = &stmt.kind else { return None };
    let ExprKind::Index { object: dict, index: key } = &target.kind else { return None };
    let ExprKind::Binary { op: BinOp::Add, lhs, rhs: more } = &value.kind else { return None };
    let ExprKind::Else { value: got, default, except: false } = &lhs.kind else { return None };
    let ExprKind::Call { callee, args } = &got.kind else { return None };
    let ExprKind::Attr { object, name, optional: false } = &callee.kind else { return None };
    let [asked] = args.as_slice() else { return None };
    if name != "get" || !matches!(default.kind, ExprKind::Int(0)) {
        return None;
    }
    // Read twice, a call could give two things.
    let place = written(sources, target.span).filter(|text| !text.contains('('))?;
    let same = |one: &Expr, other: &Expr| written(sources, one.span) == written(sources, other.span);
    (same(dict, object) && same(key, &asked.value))
        .then(|| Some(format!("{place} += {}", written(sources, more.span)?)))?
}

pub(crate) fn of(module: &Module, sources: &Sources) -> Vec<Lint> {
    let mut found = Vec::new();
    own_blocks(module, &mut |stmts| {
        for stmt in stmts {
            if let Some(short) = counted(stmt, sources) {
                let message = format!("this counts by hand: on a `Counter`, it's `{short}`");
                let help = "a `Counter`, from `std.collections`, gives 0 for what it hasn't counted yet";
                let said = Diagnostic::new(message, stmt.span).with_help(help);
                found.push(Lint::hint("counted-by-hand", said));
            }
        }
    });
    found
}
