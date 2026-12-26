//! A `for ref` whose body reads what it loops over sees its item as it is now. Native code runs
//! a `for ref` by taking the item out and putting it back when the round ends, so a read of the
//! list in between would see it as it was. Such a loop is written in to go by position, or by
//! `Id` for a `Table`, with each use of its name the item where it is:
//!
//! ```fennec
//! for ref unit in world.units:
//!     unit.target = nearest(world.units, unit.at)
//! ```
//!
//! is checked, then written in as
//!
//! ```fennec
//! for unit__live7_at in range(len(world.units)):
//!     world.units[unit__live7_at].target = nearest(world.units, world.units[unit__live7_at].at)
//! ```
//!
//! The loop can't add to or take from what it goes over, as `loops` sees to, so its length is
//! read once. An index in the place, like `r` in `for ref cell in grid[r]`, is worked out once
//! ahead of the loop, as it was. A loop that never reads what it goes over is left alone, since
//! nothing can tell the two apart.
//!
//! `ref unit = world.units[actor]` is written in the same way, always: its indexes are held in
//! names where it's declared, and each use of `unit` after it in its block is the place itself,
//! `world.units[unit__place9_0]`. Nothing else changes what it's in while it's in use, as `loops`
//! sees to, so it costs nothing a program writing the place out wouldn't.
//!
//! What a check of `spot`, or a value given to it, shows it holds is known of the place from there
//! on, as it was of the name. `ref . = held.at` is left where `ref spot = held.at` was, from where
//! the next check knows `held.at`, wherever it was `spot`, as it did the name (`stmt::path`,
//! `FnCx::known_from_here`). It's for the check alone: nothing runs for it (`stands_in`).

use std::collections::BTreeMap;

use fennec_syntax::{Arg, Expr, ExprKind, Module, Pattern, REF, Span, Stmt, StmtKind, TypeExpr};

use crate::checker::Checker;
use crate::lend_lowering::{assign, here, name};
use crate::loops::{Place, place};
use crate::types::Type;

/// How a `for ref` written in goes through what it loops over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Through {
    /// `range(len(items))`, with each item `items[at]`.
    Positions,
    /// `items.ids()`, with each item `items[id]`.
    Ids,
}

/// The `for ref` loops in a function whose bodies read what they loop over, by the loop's span.
pub(crate) fn live_loops(checker: &Checker, key: &str, stmts: &[Stmt]) -> Vec<((u32, u32), Through)> {
    let mut found = Vec::new();
    let body = checker.typed.get(key);
    loops_in(stmts, &mut |each| {
        let StmtKind::For { names, is_mut: true, iter, body: block } = &each.kind else { return };
        let ([item], Some(looped)) = (names.as_slice(), place(iter)) else { return };
        let through = match body.and_then(|body| body.expr(iter.span)) {
            Some(Type::List(_) | Type::Array(..)) => Through::Positions,
            Some(Type::Table(_)) => Through::Ids,
            _ => return,
        };
        if body_reads(block, &looped, item, &Place::clone) {
            found.push(((each.span.start, each.span.end), through));
        }
    });
    found
}

/// Whether a `for ref`'s body reads what it loops over, other than through its item's name.
/// `itself` gives the place a `ref` name written there stands for.
pub(crate) fn body_reads(
    block: &[Stmt],
    looped: &Place,
    item: &str,
    itself: &dyn Fn(&Place) -> Place,
) -> bool {
    let mut read = Vec::new();
    reads_in(block, &mut read);
    read.iter().any(|read| itself(read).overlaps(looped)) && !binds(block, item)
}

/// Calls `each` on every statement in a body, those in nested blocks and functions included.
fn loops_in(body: &[Stmt], each: &mut dyn FnMut(&Stmt)) {
    let mut all = Vec::new();
    crate::loops::statements(body, &mut all);
    for stmt in all {
        each(stmt);
        if let StmtKind::Def(def) = &stmt.kind {
            loops_in(&def.body, each);
        }
    }
}

/// The places some statements read, nested functions' included. A method call reads what it's
/// called on whole, and a name or place passed anywhere is read whole.
fn reads_in(body: &[Stmt], found: &mut Vec<Place>) {
    for stmt in body {
        for value in crate::loops::exprs(stmt) {
            reads(value, found);
        }
        for block in fennec_syntax::read::blocks_under(stmt) {
            reads_in(block, found);
        }
        if let StmtKind::Def(def) = &stmt.kind {
            reads_in(&def.body, found);
        }
    }
}

fn reads(value: &Expr, found: &mut Vec<Place>) {
    if let ExprKind::Call { callee, args } = &value.kind
        && let ExprKind::Attr { object, .. } = &callee.kind
    {
        reads(object, found);
        for arg in args {
            reads(&arg.value, found);
        }
        return;
    }
    if let Some(read) = place(value) {
        found.push(read);
        indexes_read(value, found);
        return;
    }
    match &value.kind {
        ExprKind::Match { arms, .. } => {
            for arm in arms {
                reads_in(&arm.body, found);
            }
        }
        ExprKind::Lambda { body, .. } => reads(body, found),
        _ => {}
    }
    for inner in crate::effects::children(value) {
        reads(inner, found);
    }
}

/// What the indexes along a place read.
fn indexes_read(value: &Expr, found: &mut Vec<Place>) {
    match &value.kind {
        ExprKind::Attr { object, .. } => indexes_read(object, found),
        ExprKind::Index { object, index } => {
            reads(index, found);
            indexes_read(object, found);
        }
        _ => {}
    }
}

/// Whether a body gives `held` a meaning of its own anywhere: declares it again, loops with it,
/// or binds it in a function, arrow function, comprehension or case. Writing to it, `held = x`,
/// writes to the item.
fn binds(body: &[Stmt], held: &str) -> bool {
    let mut bound = false;
    loops_in(body, &mut |stmt| match &stmt.kind {
        StmtKind::Assign { target, declare_mut, ty, .. } => {
            bound |= (*declare_mut || ty.is_some()) && names_in(target).iter().any(|name| name == held);
        }
        StmtKind::For { names, .. } => bound |= names.iter().any(|name| name == held),
        StmtKind::With { names, .. } => bound |= names.iter().any(|name| name.name == held),
        StmtKind::OnFailure { name, .. } => bound |= name == held,
        StmtKind::Def(def) => {
            bound |= def.name == held || def.params.iter().any(|param| param.name == held);
        }
        _ => {}
    });
    fennec_syntax::read::in_stmts(body, &mut |expr| match &expr.kind {
        ExprKind::Lambda { params, .. } => bound |= params.iter().any(|param| param == held),
        ExprKind::Comprehension { names, .. } => bound |= names.iter().any(|name| name == held),
        ExprKind::Match { arms, .. } => {
            bound |= arms.iter().any(|arm| pattern_binds(&arm.pattern, held));
        }
        _ => {}
    });
    bound
}

fn names_in(target: &Expr) -> Vec<String> {
    match &target.kind {
        ExprKind::Name(name) => vec![name.clone()],
        ExprKind::Tuple(items) => items.iter().flat_map(names_in).collect(),
        _ => Vec::new(),
    }
}

fn pattern_binds(pattern: &Pattern, held: &str) -> bool {
    match pattern {
        Pattern::Bind(name) | Pattern::RefBind(name) | Pattern::MutBind(name) => name == held,
        Pattern::Variant { args: patterns, .. }
        | Pattern::Tuple(patterns)
        | Pattern::List { items: patterns, .. }
        | Pattern::Or(patterns) => patterns.iter().any(|pattern| pattern_binds(pattern, held)),
        Pattern::Wildcard | Pattern::Literal(_) => false,
    }
}

/// Writes in each `ref name = place`, and each `for ref` loop the check found reading what it
/// loops over, and says whether there was one.
pub(crate) fn lower(module: &mut Module, live: &BTreeMap<(u32, u32), Through>) -> bool {
    let mut written = false;
    fennec_syntax::visit::blocks_mut(module, &mut |body| stmts(body, live, &mut written));
    written
}

fn stmts(body: &mut Vec<Stmt>, live: &BTreeMap<(u32, u32), Through>, written: &mut bool) {
    let mut at = 0;
    while at < body.len() {
        // A loop is written in before what's in it: a `ref` there may reach through its item.
        let through = body.get(at).and_then(|each| live.get(&(each.span.start, each.span.end))).copied();
        let looped = body.get(at).zip(through).and_then(|(each, through)| by_place(each, through));
        if let Some(lowered) = looped {
            *written = true;
            let count = lowered.len();
            body.splice(at..=at, lowered);
            at += count - 1;
        }
        let Some(each) = body.get_mut(at) else { return };
        inner(each, live, written);
        if stands_in(each) {
            at += 1;
            continue;
        }
        if let Some((held, rest)) = named_place(body, at) {
            *written = true;
            let count = held.len();
            body.splice(at..=at, held);
            at += count;
            body.truncate(at);
            body.extend(rest);
            continue;
        }
        at += 1;
    }
}

/// The blocks inside a statement, written in first.
fn inner(each: &mut Stmt, live: &BTreeMap<(u32, u32), Through>, written: &mut bool) {
    for body in fennec_syntax::visit::blocks_under(each) {
        stmts(body, live, written);
    }
    if let StmtKind::Def(def) = &mut each.kind {
        stmts(&mut def.body, live, written);
    }
    for value in fennec_syntax::visit::stmt_exprs(each) {
        fennec_syntax::visit::all_outer_cases(value, &mut |body| stmts(body, live, written));
    }
}

/// `ref unit = units[at]` at `at` in a block, written in as what holds its indexes, and the
/// rest of the block with each use of `unit` the place itself.
fn named_place(body: &[Stmt], at: usize) -> Option<(Vec<Stmt>, Vec<Stmt>)> {
    let each = body.get(at)?;
    let (name, place) = each.kind.local_ref()?;
    let tag = format!("{name}{PLACE}{}", each.span.start);
    let mut held = Vec::new();
    let named = indexes_held(place, &|count| format!("{tag}_{count}"), &mut held);
    let mut rest = body.get(at + 1..).unwrap_or_default().to_vec();
    roots_kept(&mut rest, &roots_in(&named), &tag);
    // Each use of the name that means the `ref`, not one under something that names it again.
    fennec_syntax::sight::uses_in_sight(&mut rest, &[name.to_owned()], &mut |expr| {
        *expr = standing_for(&named);
    });
    held.push(known_from_here(&named, each.span));
    Some((held, rest))
}

/// What a name `named_place` makes has after the `ref`'s own, before where that is.
const PLACE: &str = "__place";

/// What one `by_place` makes has after the loop's own.
const LIVE: &str = "__live";

/// The name in what a `ref` written in leaves behind, which no program can write.
const STANDS: &str = ".";

/// The name in `..: T = place`, which no program can write either: from there, `place` holds
/// anything a `T` can be, whatever is known of what it was given.
const FORGETS: &str = "..";

/// The name in what says which item a loop's turn is for, which no program can write.
const TURN: &str = "...";

/// `ref ... = items[at]`, at the start of a turn of a loop that changes its items where they are. The
/// next check takes it as it does `known_from_here`'s.
pub(crate) fn turn_for(item: Expr, span: Span) -> Stmt {
    let written = TypeExpr { name: REF.to_owned(), args: Vec::new(), optional: false, span: here(span) };
    assign(TURN, item, true, Some(written))
}

/// The item in what `turn_for` writes.
pub(crate) fn item_of_turn(each: &Stmt) -> Option<&Expr> {
    each.kind.local_ref().filter(|(name, _)| *name == TURN).map(|(_, item)| item)
}

/// `..: T = place`, for the next check alone, as `known_from_here` is. With no type, `place` is as it
/// was, and what's known of its fields is forgotten.
pub(crate) fn anything_from_here(place: &Expr, ty: Option<TypeExpr>) -> Stmt {
    assign(FORGETS, Expr { kind: place.kind.clone(), span: here(place.span) }, true, ty)
}

/// Whether a statement is what `anything_from_here` writes.
pub(crate) fn forgets(each: &Stmt) -> bool {
    matches!(&each.kind, StmtKind::Assign { target, .. }
        if matches!(&target.kind, ExprKind::Name(name) if name == FORGETS))
}

/// `ref . = held.at`, left where a name first stood for `place`, so the next check knows the place
/// from there as it did the name.
fn known_from_here(place: &Expr, span: Span) -> Stmt {
    let written = TypeExpr { name: REF.to_owned(), args: Vec::new(), optional: false, span: here(span) };
    assign(STANDS, standing_for(place), true, Some(written))
}

/// `ref name = place`, as a program writes one: the name, and the place it stands for.
pub(crate) fn named_ref(each: &Stmt) -> Option<(&str, &Expr)> {
    each.kind.local_ref().filter(|_| !stands_in(each))
}

/// Whether a statement is what a `ref` written in left behind, or says to forget what's known of a
/// place: nothing runs for either.
pub(crate) fn stands_in(each: &Stmt) -> bool {
    forgets(each) || each.kind.local_ref().is_some_and(|(name, _)| name == STANDS || name == TURN)
}

/// `for ref item in items:` written in as a loop by position or `Id`, the indexes `items` is
/// reached by held ahead of it.
fn by_place(each: &Stmt, through: Through) -> Option<Vec<Stmt>> {
    let StmtKind::For { names, is_mut: true, iter, body } = &each.kind else { return None };
    let [item] = names.as_slice() else { return None };
    let tag = format!("{item}{LIVE}{}", each.span.start);
    let mut held = Vec::new();
    let items = indexes_held(iter, &|count| format!("{tag}_{count}"), &mut held);
    let count = format!("{tag}_at");
    let span = each.span;
    let looped = match through {
        Through::Positions => call(name("range", span), vec![method(&items, "len")]),
        Through::Ids => method(&items, "ids"),
    };
    let mut body = body.clone();
    roots_kept(&mut body, &roots_in(&items), &tag);
    // Each use of the loop's name that means it, not one under something that names it again.
    fennec_syntax::sight::uses_in_sight(&mut body, std::slice::from_ref(item), &mut |expr| {
        let index = Box::new(name(&count, expr.span));
        *expr = Expr {
            kind: ExprKind::Index { object: Box::new(respanned(&items)), index },
            span: here(expr.span),
        };
    });
    let index = Box::new(name(&count, span));
    let item = Expr { kind: ExprKind::Index { object: Box::new(respanned(&items)), index }, span };
    body.insert(0, turn_for(standing_for(&item), span));
    let kind = StmtKind::For { names: vec![count], is_mut: false, iter: looped, body };
    // A `where` rule broken as a turn ends is shown at the loop.
    held.push(Stmt { kind, span });
    Some(held)
}

/// `items` with each index along it that isn't a number, text or a name made here already held in a
/// name ahead of the loop, named by `holder` from how many are held before it.
pub(crate) fn indexes_held(items: &Expr, holder: &dyn Fn(usize) -> String, held: &mut Vec<Stmt>) -> Expr {
    let kind = match &items.kind {
        ExprKind::Attr { object, name: field, optional } => ExprKind::Attr {
            object: Box::new(indexes_held(object, holder, held)),
            name: field.clone(),
            optional: *optional,
        },
        ExprKind::Index { object, index } => {
            let object = Box::new(indexes_held(object, holder, held));
            // Text with a `.` in it would read as two steps of a path (`stmt::path`).
            let steady = match &index.kind {
                ExprKind::Int(_) => true,
                ExprKind::Str(text) => !text.contains('.'),
                // One another `ref` name's place is reached by already, as `near`'s in
                // `ref deep = near[1]`: by a name of its own, the place would be another than the
                // one `near` stands for, and nothing known of that would be known here.
                ExprKind::Name(held) => holds_an_index(held),
                _ => false,
            };
            let index = if steady {
                index.clone()
            } else {
                let named = holder(held.len());
                held.push(assign(&named, index.as_ref().clone(), false, None));
                Box::new(name(&named, index.span))
            };
            ExprKind::Index { object, index }
        }
        other => other.clone(),
    };
    Expr { kind, span: items.span }
}

/// Whether a name is one `named_place` or `by_place` holds an index in, as `near__place9_0` and
/// `row__live9_at`, which nothing gives another value while the name it's for is in sight. A name of
/// the program's hidden for one, as `row__near__place9`, can be given one.
fn holds_an_index(name: &str) -> bool {
    [PLACE, LIVE].iter().any(|made| {
        name.rsplit_once(made).is_some_and(|(_, rest)| {
            let count = rest.trim_start_matches(|digit: char| digit.is_ascii_digit());
            count.starts_with('_') && !count.starts_with("__")
        })
    })
}

/// The names a place reads, other than the hidden ones holding its indexes, which no program can
/// write.
fn roots_in(place: &Expr) -> Vec<String> {
    let mut roots = Vec::new();
    fennec_syntax::visit::in_expr(&mut place.clone(), &mut |inner| {
        if let ExprKind::Name(read) = &inner.kind
            && !read.contains("__")
            && !read.contains(fennec_syntax::visit::HIDDEN)
            && !roots.contains(read)
        {
            roots.push(read.clone());
        }
    });
    roots
}

/// Each name a place reads, given a hidden name in `body` where something there names it again,
/// so the place written in at each use reads what it reads where it's written.
fn roots_kept(body: &mut [Stmt], roots: &[String], tag: &str) {
    let outside: Vec<(String, Option<String>)> = roots.iter().map(|root| (root.clone(), None)).collect();
    fennec_syntax::sight::hide_bound(body, &outside, &|_, bound| {
        roots.iter().any(|root| root == bound).then(|| format!("{bound}__{tag}"))
    });
}

/// A copy of an expression with spans of its own, so the types it's checked again with are its. A
/// field in it that stood for a name still does.
pub(crate) fn respanned(value: &Expr) -> Expr {
    let mut copy = value.clone();
    fennec_syntax::visit::in_expr(&mut copy, &mut |inner| {
        inner.span = if stood_for(inner.span) { here_for_a_name(inner.span) } else { here(inner.span) };
    });
    copy
}

/// A copy of a place written in where a name stood for it. An item is one by its hidden index
/// (`stmt::path`), and a field by its span.
fn standing_for(place: &Expr) -> Expr {
    let mut copy = respanned(place);
    if matches!(copy.kind, ExprKind::Attr { .. }) {
        copy.span = here_for_a_name(place.span);
    }
    copy
}

/// Where a field is written in for a name that stood for it: a span of its own like any other,
/// but one long. No field is written in one letter, so nothing else has one. Neither end is where
/// anything else is: a call of what the field holds is given spans from both (`fields_called`).
fn here_for_a_name(near: Span) -> Span {
    let end = here(near).start;
    Span { start: here(near).start, end }
}

/// Whether the field at `span` was written in for a name that stood for it.
pub(crate) fn stood_for(span: Span) -> bool {
    span.end == span.start + 1 && crate::compiler_written(span)
}

/// `items.method_name()`.
fn method(items: &Expr, method_name: &str) -> Expr {
    let object = Box::new(respanned(items));
    let callee = ExprKind::Attr { object, name: method_name.to_owned(), optional: false };
    call(Expr { kind: callee, span: here(items.span) }, Vec::new())
}

fn call(callee: Expr, args: Vec<Expr>) -> Expr {
    let span = here(callee.span);
    let args = args.into_iter().map(|value| Arg { name: None, is_mut: false, value }).collect();
    Expr { kind: ExprKind::Call { callee: Box::new(callee), args }, span }
}
