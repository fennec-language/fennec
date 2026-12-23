//! `needless-else`: `items[0] else default` and `max(items) else default`, whose left side is never
//! `None`. It gives a value or stops the program, so the default is never used, though it reads as
//! if it were there for an empty list.

use fennec_check::Type;
use fennec_syntax::{Diagnostic, Expr, ExprKind, Module, Span};

use crate::Lint;
use crate::typed::Types;

/// What to write in place of an `else` on a value that stops the program when it isn't there.
/// `None` for one that can't look as if it might be missing.
fn stops_instead(value: &Expr) -> Option<String> {
    match &value.kind {
        ExprKind::Index { .. } => Some("an item that isn't there stops the program".to_owned()),
        ExprKind::Call { callee, args } if args.iter().filter(|arg| arg.name.is_none()).count() == 1 => {
            let ExprKind::Name(name) = &callee.kind else { return None };
            matches!(name.as_str(), "max" | "min")
                .then(|| format!("`{name}` of an empty list stops the program"))
        }
        _ => None,
    }
}

pub(crate) fn of(module: &Module, types: &Types<'_>) -> Vec<Lint> {
    let mut candidates: Vec<(Span, String)> = Vec::new();
    fennec_syntax::read::exprs(module, &mut |expr| {
        if let ExprKind::Else { value, except: false, .. } = &expr.kind
            && !expr.span.in_prelude()
            && let Some(stops) = stops_instead(value)
        {
            candidates.push((value.span, stops));
        }
    });
    if candidates.is_empty() {
        return Vec::new();
    }
    let Some(types) = types.by_span() else { return Vec::new() };
    let mut found = Vec::new();
    for (span, stops) in candidates {
        let never_none = types.get(&(span.start, span.end)).is_some_and(|ty| {
            !matches!(
                ty,
                Type::Optional(_)
                    | Type::None
                    | Type::Result(..)
                    | Type::Param(_)
                    | Type::Unknown
                    | Type::Var(_)
            )
        });
        if never_none {
            let help = if stops.starts_with('`') {
                "check it first, as `max(items) if len(items) > 0 else 0`"
            } else {
                "check it first, as `items[0] if len(items) > 0 else 0`, or for a dict write `table.get(key) else 0`"
            };
            let message = format!("this is never None, so its `else` is never used: {stops}");
            found.push(Lint::new("needless-else", Diagnostic::new(message, span).with_help(help)));
        }
    }
    found
}
