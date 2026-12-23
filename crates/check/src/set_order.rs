//! `a, b = b, a` works its values out first, then gives each target its own, left to right, as
//! Python does. So a target that's found by what one before it has just been given isn't where a
//! reader takes it to be: `at, items[at] = 3, "x"` changes `items[3]`, whatever `at` was. That's a
//! compile error, and so is giving one place two values. Both are found from how the line is
//! written, before anything's typed.

use fennec_syntax::read::same_place;
use fennec_syntax::{Diagnostic, Expr, ExprKind, Module, StmtKind, short_text};

use crate::loops::{Place, place, place_text, statements};
use crate::old_forms::{bodies_of, by_hand};

/// Each target in `module` that one before it on its line decides the place of.
pub(crate) fn refused(module: &Module) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for body in bodies_of(module) {
        let mut stmts = Vec::new();
        statements(body, &mut stmts);
        for stmt in stmts {
            if let StmtKind::Assign { target, .. } = &stmt.kind
                && let ExprKind::Tuple(targets) = &target.kind
                && by_hand(target.span)
            {
                found.extend(in_line(targets));
            }
        }
    }
    found
}

fn in_line(targets: &[Expr]) -> Option<Diagnostic> {
    targets.iter().enumerate().find_map(|(at, target)| {
        let before = targets.get(..at).unwrap_or_default();
        before.iter().find_map(|set| clash(set, target))
    })
}

/// What's wrong with `target` after `set` on one line.
fn clash(set: &Expr, target: &Expr) -> Option<Diagnostic> {
    // Two of one name are refused with the names (`named_twice`).
    if matches!((&set.kind, &target.kind), (ExprKind::Name(_), ExprKind::Name(_))) {
        return None;
    }
    let changed = shown(set);
    if same_place(set, target) {
        let message = format!("this line sets `{changed}` twice");
        return Some(Diagnostic::new(message, target.span).with_help("keep one of them"));
    }
    if !(inside(target, set) || place(set).is_some_and(|set| found_by(target, &set))) {
        return None;
    }
    let found = shown(target);
    let message = format!("`{found}` is found after this line sets `{changed}`");
    Some(Diagnostic::new(message, target.span).with_help(format!(
        "the value would go where the new `{changed}` says: give each its own line, in the order you mean"
    )))
}

/// A place as it's written, with `...` for an index that's more than a short one.
fn shown(place: &Expr) -> String {
    short_text(place).unwrap_or_else(|| place_text(place))
}

/// Whether `target` is a place in `set`, as `node.next` is in `node`.
fn inside(target: &Expr, set: &Expr) -> bool {
    match &target.kind {
        ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } => {
            same_place(object, set) || inside(object, set)
        }
        _ => false,
    }
}

/// Whether an index along `target` reads what `set` is, or something in it or around it.
fn found_by(target: &Expr, set: &Place) -> bool {
    match &target.kind {
        ExprKind::Attr { object, .. } => found_by(object, set),
        ExprKind::Index { object, index } => reads(index, set) || found_by(object, set),
        _ => false,
    }
}

fn reads(value: &Expr, set: &Place) -> bool {
    // `scores[0], scores[len(scores) - 1] = ...`: giving an item another value leaves the length.
    if let ExprKind::Call { callee, args } = &value.kind
        && matches!(&callee.kind, ExprKind::Name(name) if name == "len")
        && let [arg] = args.as_slice()
        && let Some(counted) = place(&arg.value)
        && set.is_in(&counted)
    {
        return found_by(&arg.value, set);
    }
    if let Some(read) = place(value) {
        return read.overlaps(set) || found_by(value, set);
    }
    // A method is read off the value it's called on.
    if let ExprKind::Call { callee, args } = &value.kind
        && let ExprKind::Attr { object, .. } = &callee.kind
    {
        return reads(object, set) || args.iter().any(|arg| reads(&arg.value, set));
    }
    crate::effects::children(value).into_iter().any(|inner| reads(inner, set))
}
