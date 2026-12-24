//! `groups.setdefault(key, []).append(item)` changes the value in the dict, as in Python: the call
//! stands for a place, the dict's value for that key, put there first when there's none. Anywhere
//! else `setdefault` gives a copy, as any call does. A line that changes one is written in as two:
//!
//! ```fennec
//! groups.setdefault(word[0], []).append(word)
//! ```
//!
//! is checked, then written in as
//!
//! ```fennec
//! groups__put7_0 = word[0]
//! if groups__put7_0 not in groups: groups[groups__put7_0] = []
//! groups[groups__put7_0].append(word)
//! ```
//!
//! rather than with a `_ = groups.setdefault(...)`, whose value would be a second owner of the list
//! as it's changed, so that every change copied it.
//!
//! The call comes first in its line, before anything else in it runs, so running it ahead of the line
//! changes nothing (`first_in`). One that comes later is refused.

use std::collections::BTreeMap;

use fennec_syntax::{Arg, BinOp, Diagnostic, Expr, ExprKind, Module, Stmt, StmtKind, TypeExpr};

use crate::function::FnCx;
use crate::lend_lowering::{assign, below_written, here, name, stmt};
use crate::ref_lowering::{indexes_held, respanned};
use crate::types::Type;

/// The method.
const PUTS: &str = "setdefault";

/// What each call changed as a place is written in with, by the call's span: the types of its key and
/// its value, where they can be written.
pub(crate) type Found = BTreeMap<(u32, u32), Vec<Option<TypeExpr>>>;

/// The dict in `groups.setdefault(key, [])`, and what the call is given.
fn put(expr: &Expr) -> Option<(&Expr, &[Arg])> {
    let ExprKind::Call { callee, args } = &expr.kind else { return None };
    match &callee.kind {
        ExprKind::Attr { object, name, optional: false } if name == PUTS => Some((object, args)),
        _ => None,
    }
}

/// The dict in `groups.setdefault(key, [])`, whose value for the key the call is as a place.
pub(crate) fn put_in(expr: &Expr) -> Option<&Expr> {
    put(expr).map(|(object, _)| object)
}

/// The key a call is given, when it's written first, as it has to be to be worked out first.
fn key(args: &[Arg]) -> Option<&Expr> {
    args.first().filter(|arg| arg.name.as_deref().is_none_or(|name| name == "key")).map(|arg| &arg.value)
}

/// What a statement works out before anything else it does, if that can change a place.
fn first_in(stmt: &Stmt) -> Option<&Expr> {
    match &stmt.kind {
        StmtKind::Expr(value) | StmtKind::Return(Some(value)) => Some(value),
        StmtKind::Assign { target, value, ty: None, .. } => match &target.kind {
            ExprKind::Name(_) => Some(value),
            _ => Some(target),
        },
        _ => None,
    }
}

/// The part of an expression that runs first, if it's one a place can be reached through.
fn first_of(expr: &Expr) -> Option<&Expr> {
    match &expr.kind {
        ExprKind::Attr { object: first, .. }
        | ExprKind::Index { object: first, .. }
        | ExprKind::Slice { object: first, .. }
        | ExprKind::Try { value: first, .. }
        | ExprKind::Else { value: first, .. }
        | ExprKind::Binary { lhs: first, .. } => Some(first),
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Attr { object, .. } => Some(object),
            _ => None,
        },
        _ => None,
    }
}

/// The calls to `setdefault` a statement runs before anything else it does, by their spans.
pub(crate) fn come_first(stmt: &Stmt) -> Vec<(u32, u32)> {
    let mut found = Vec::new();
    let mut next = first_in(stmt);
    while let Some(expr) = next {
        if put(expr).is_some_and(|(_, args)| key(args).is_some()) {
            found.push((expr.span.start, expr.span.end));
        }
        next = first_of(expr);
    }
    found
}

impl FnCx<'_> {
    /// `groups.setdefault(key, [])` somewhere along a place that's changed: the dict it's in, noted
    /// to be written in, or `None` when there's no such call, or it's a method of another type.
    /// `Err` says why the change can't be made there.
    pub(crate) fn put_first<'e>(&mut self, place: &'e Expr) -> Result<Option<&'e Expr>, Diagnostic> {
        let mut along = place;
        let (dict, args) = loop {
            if let Some(found) = put(along) {
                break found;
            }
            along = match &along.kind {
                ExprKind::Attr { object, optional: false, .. } | ExprKind::Index { object, .. } => object,
                _ => return Ok(None),
            };
        };
        let Type::Dict(key_ty, value_ty) = self.peek_type(dict) else { return Ok(None) };
        let at = (along.span.start, along.span.end);
        if !self.puts_first.contains(&at) {
            if key(args).is_none() {
                let message = "`setdefault`'s key is written first where the value it puts in is changed";
                return Err(Diagnostic::new(message, along.span)
                    .with_help("write it as `groups.setdefault(key, []).append(item)`"));
            }
            let message = "a value `setdefault` puts in can be changed only by a line that starts with it";
            return Err(Diagnostic::new(message, along.span).with_help(
                "change it on a line of its own, as `groups.setdefault(key, []).append(item)`, or put it in first, as `if key not in groups: groups[key] = []`, and change `groups[key]`",
            ));
        }
        let written = args
            .iter()
            .zip([key_ty, value_ty])
            .map(|(arg, ty)| self.checker.settled(&ty).written(arg.value.span));
        let written = written.collect();
        self.checker.put_first.insert(at, written);
        Ok(Some(dict))
    }
}

/// Writes in each line that changes what a `setdefault` in it puts in a dict, saying whether there
/// were any.
pub(crate) fn lower(module: &mut Module, found: &Found) -> bool {
    if found.is_empty() {
        return false;
    }
    let found = crate::lend_lowering::found_in_copies(found);
    below_written(module);
    let mut wrote = false;
    fennec_syntax::visit::blocks_mut(module, &mut |body| wrote |= stmts(body, &found));
    wrote
}

fn stmts(body: &mut Vec<Stmt>, found: &Found) -> bool {
    let mut wrote = false;
    let mut at = 0;
    while let Some(each) = body.get_mut(at) {
        wrote |= inner(each, found);
        let ahead = puts(each, found);
        if !ahead.is_empty() {
            wrote = true;
            let count = ahead.len();
            body.splice(at..at, ahead);
            at += count;
        }
        at += 1;
    }
    wrote
}

/// Writes in those inside a statement's blocks, those written in its own line among them.
fn inner(each: &mut Stmt, found: &Found) -> bool {
    let mut wrote = false;
    match &mut each.kind {
        StmtKind::If { branches, otherwise } => {
            for body in branches.iter_mut().map(|(_, body)| body).chain(otherwise) {
                wrote |= stmts(body, found);
            }
        }
        StmtKind::While { body, .. } | StmtKind::For { body, .. } | StmtKind::With { body, .. } => {
            wrote |= stmts(body, found);
        }
        StmtKind::OnFailure { cleanup, body, .. } => wrote |= stmts(cleanup, found) | stmts(body, found),
        StmtKind::Lend { otherwise, .. } => wrote |= stmts(otherwise, found),
        StmtKind::Def(def) => wrote |= stmts(&mut def.body, found),
        _ => {}
    }
    for value in fennec_syntax::visit::stmt_exprs(each) {
        fennec_syntax::visit::all_outer_cases(value, &mut |body| wrote |= stmts(body, found));
    }
    wrote
}

/// The lines to run ahead of a statement, which put in what it changes, each call in it left as the
/// item it put there.
fn puts(each: &mut Stmt, found: &Found) -> Vec<Stmt> {
    let mut ahead = Vec::new();
    // The last found is the one the others are reached through.
    for at in come_first(each).into_iter().rev() {
        let Some(types) = found.get(&at) else { continue };
        let start = each.span.start;
        for value in fennec_syntax::visit::stmt_exprs(each) {
            fennec_syntax::visit::in_expr(value, &mut |expr| {
                if (expr.span.start, expr.span.end) == at {
                    put_ahead(expr, types, start, &mut ahead);
                }
            });
        }
    }
    ahead
}

/// Puts what a call to `setdefault` does ahead of its line, leaving the dict's item for the key there.
fn put_ahead(expr: &mut Expr, types: &[Option<TypeExpr>], start: u32, ahead: &mut Vec<Stmt>) {
    let ExprKind::Call { callee, args } = &expr.kind else { return };
    let ExprKind::Attr { object, .. } = &callee.kind else { return };
    let [key, default] = args.as_slice() else { return };
    let root = crate::place::changed_root(object).unwrap_or("dict");
    let holder = |count: usize| format!("{root}__put{start}_{count}");
    // The dict's own indexes, the key and the default are worked out once, in the order they're
    // written.
    let dict = indexes_held(object, &holder, ahead);
    let mut held = |value: &Expr, at: usize, is_written_out: bool| {
        if is_written_out {
            return value.clone();
        }
        let held = holder(ahead.len());
        ahead.push(assign(&held, value.clone(), false, types.get(at).cloned().flatten()));
        name(&held, value.span)
    };
    let is_written_out = matches!(key.value.kind, ExprKind::Int(_) | ExprKind::Str(_));
    let key = held(&key.value, 0, is_written_out);
    let default = held(&default.value, 1, makes_nothing_else(&default.value));
    let item = || ExprKind::Index { object: Box::new(respanned(&dict)), index: Box::new(respanned(&key)) };
    let span = expr.span;
    let target = Expr { kind: item(), span: here(span) };
    let put = StmtKind::Assign { target, op: None, value: default, declare_mut: false, ty: None };
    let (lhs, rhs) = (Box::new(respanned(&key)), Box::new(respanned(&dict)));
    let missing = Expr { kind: ExprKind::Binary { op: BinOp::NotIn, lhs, rhs }, span: here(span) };
    let kind = StmtKind::If { branches: vec![(missing, vec![stmt(put, span)])], otherwise: None };
    ahead.push(stmt(kind, span));
    expr.kind = item();
}

/// Whether a default is written out, as `[]`, `0` or `set()` is, so nothing shows whether it was
/// worked out for a key that's there already.
fn makes_nothing_else(value: &Expr) -> bool {
    match &value.kind {
        ExprKind::Call { callee, args } => {
            args.is_empty() && matches!(&callee.kind, ExprKind::Name(name) if name == "set")
        }
        _ => value.is_plain_value(),
    }
}
