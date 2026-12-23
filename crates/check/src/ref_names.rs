//! The places a function's `ref` names stand for, written where the names are, for the checks of
//! what a call can reach. In
//!
//! ```fennec
//! for ref unit in units:
//!     unit.attack(units[0])
//! ```
//!
//! `unit` is an item of `units`, so the call can reach what it changes another way, just as
//! `units[at].attack(units[0])` can. Each use of the name keeps its own span, so its type is found
//! as it was, and [`RefNames`] says the name there, for what's said of it.

use std::borrow::Cow;
use std::collections::HashMap;

use fennec_syntax::{Expr, ExprKind, Span, Stmt, StmtKind};

use crate::loops::{looped_over, place, place_text, statements};

/// The `ref` name at each span one was written at, before its place was, with what it stands for
/// as it's said: "is in `units`" of a loop's, or "is `units[0]`".
#[derive(Default)]
pub(crate) struct RefNames(HashMap<(u32, u32), (String, String)>);

impl RefNames {
    /// The text of a place as the program has it, with its `ref` name.
    pub(crate) fn place_text(&self, expr: &Expr) -> String {
        if let Some((name, _)) = self.0.get(&(expr.span.start, expr.span.end)) {
            return name.clone();
        }
        match &expr.kind {
            ExprKind::Attr { object, name, .. } => format!("{}.{name}", self.place_text(object)),
            ExprKind::Index { object, .. } => {
                let (whole, rest) = (place_text(expr), place_text(object));
                format!("{}{}", self.place_text(object), whole.strip_prefix(&rest).unwrap_or_default())
            }
            _ => place_text(expr),
        }
    }

    /// `message` about two places, with what the `ref` name either starts with stands for.
    pub(crate) fn told(&self, message: String, places: [&Expr; 2]) -> String {
        let mut told: Vec<String> = Vec::new();
        for expr in places {
            let mut at = expr;
            loop {
                if let Some((name, stands_for)) = self.0.get(&(at.span.start, at.span.end)) {
                    let said = format!("`{name}` {stands_for}");
                    if !told.contains(&said) {
                        told.push(said);
                    }
                    break;
                }
                let (ExprKind::Attr { object, .. } | ExprKind::Index { object, .. }) = &at.kind else {
                    break;
                };
                at = object;
            }
        }
        if told.is_empty() { message } else { format!("{message}: {}", told.join(", and ")) }
    }
}

/// `body` with each use of a `ref` name as the place it stands for, and which name was where: the
/// names `ref name = place` and `for ref name in items:` give, not those a case, a `lock` or a
/// `with` does.
pub(crate) fn as_places(body: &[Stmt]) -> (Cow<'_, [Stmt]>, RefNames) {
    let mut names = RefNames::default();
    if !has_ref_names(body) {
        return (Cow::Borrowed(body), names);
    }
    let mut placed = body.to_vec();
    in_block(&mut placed, &mut names);
    (Cow::Owned(placed), names)
}

fn has_ref_names(body: &[Stmt]) -> bool {
    let mut all = Vec::new();
    statements(body, &mut all);
    all.into_iter().any(|stmt| match &stmt.kind {
        StmtKind::For { is_mut, .. } if *is_mut => true,
        StmtKind::Def(def) => has_ref_names(&def.body),
        _ => crate::ref_lowering::named_ref(stmt).is_some(),
    })
}

fn in_block(body: &mut [Stmt], names: &mut RefNames) {
    let mut rest = body;
    while let Some((each, after)) = rest.split_first_mut() {
        if let Some((name, held)) = crate::ref_lowering::named_ref(each) {
            let said = format!("is `{}`", names.place_text(held));
            stands_for((name, &said), &known_indexes(held), after, names);
        }
        // The item, or the value, is the last name a `for ref` has.
        if let StmtKind::For { names: given, is_mut: true, iter, body } = &mut each.kind
            && let Some(name) = given.last()
            && let [(_, held)] = looped_over(iter).as_slice()
        {
            let said = format!("is in `{}`", names.place_text(held));
            let index = Box::new(any_index(held.span));
            let kind = ExprKind::Index { object: Box::new(known_indexes(held)), index };
            stands_for((name, &said), &Expr { kind, span: held.span }, body, names);
        }
        match &mut each.kind {
            StmtKind::If { branches, otherwise } => {
                for body in branches.iter_mut().map(|(_, body)| body).chain(otherwise) {
                    in_block(body, names);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. }
            | StmtKind::Lend { otherwise: body, .. } => in_block(body, names),
            StmtKind::OnFailure { cleanup, body, .. } => {
                in_block(cleanup, names);
                in_block(body, names);
            }
            StmtKind::Def(def) => in_block(&mut def.body, names),
            _ => {}
        }
        for value in fennec_syntax::visit::stmt_exprs(each) {
            fennec_syntax::visit::all_outer_cases(value, &mut |body| in_block(body, names));
        }
        rest = after;
    }
}

/// Writes each use of `name` in `body` that means the `ref` as its place, `held`, which is `said`
/// so.
fn stands_for((name, said): (&str, &str), held: &Expr, body: &mut [Stmt], names: &mut RefNames) {
    if place(held).is_none() {
        return;
    }
    fennec_syntax::sight::uses_in_sight(body, &[name.to_owned()], &mut |expr| {
        names.0.insert((expr.span.start, expr.span.end), (name.to_owned(), said.to_owned()));
        expr.kind = held.kind.clone();
    });
}

/// `held` with each index in it that isn't written as a number or text as one that could be any:
/// it was worked out where the `ref` was, so what's changed since says nothing of it.
fn known_indexes(held: &Expr) -> Expr {
    let kind = match &held.kind {
        ExprKind::Attr { object, name, optional } => ExprKind::Attr {
            object: Box::new(known_indexes(object)),
            name: name.clone(),
            optional: *optional,
        },
        ExprKind::Index { object, index } => {
            let known = matches!(index.kind, ExprKind::Int(_) | ExprKind::Str(_));
            let index = if known { index.clone() } else { Box::new(any_index(index.span)) };
            ExprKind::Index { object: Box::new(known_indexes(object)), index }
        }
        other => other.clone(),
    };
    Expr { kind, span: held.span }
}

/// An index no program can write, so it's never known to be one or another.
fn any_index(span: Span) -> Expr {
    Expr { kind: ExprKind::Name(format!("at{}", fennec_syntax::visit::HIDDEN)), span }
}
