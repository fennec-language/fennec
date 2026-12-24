//! `parallel(xs)` in a loop or comprehension: each iteration changes only its own item. It can read anything
//! around it, but a write to a name from outside the loop could race with another iteration.

use fennec_syntax::{Diagnostic, Expr, ExprKind, Span, Stmt, StmtKind};

use crate::function::FnCx;

/// What a scope's rounds, which run at once on other tasks, are written as.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Rounds {
    Loop,
    Comprehension,
}

/// What a loop goes over when it's `parallel(xs)`: `xs`. A `with` source's `parallel`, written
/// into its caller as its own (`sight::outer`), is one too.
pub(crate) fn parallel_items(iter: &Expr) -> Option<&Expr> {
    let ExprKind::Call { callee, args } = &iter.kind else { return None };
    let ExprKind::Name(name) = &callee.kind else { return None };
    let first = args.first().filter(|arg| arg.name.is_none() && !arg.is_mut)?;
    (fennec_syntax::sight::outer(name).unwrap_or(name) == "parallel").then_some(&first.value)
}

/// Whether a call names what it calls as a `with` source's own, written into its caller where
/// something there names it too (`sight::outer`), which nothing in sight takes.
pub(crate) fn called_as_outer(call: &Expr) -> bool {
    matches!(&call.kind, ExprKind::Call { callee, .. }
        if matches!(&callee.kind, ExprKind::Name(name) if fennec_syntax::sight::outer(name).is_some()))
}

impl FnCx<'_> {
    /// Reports what a `parallel` loop's body can't do with its rounds running at once: leave the
    /// function, with `return` or `yield`, or read what a `for ref` over it changes.
    pub(crate) fn rounds_at_once(&mut self, (names, is_mut): (&[String], bool), items: &Expr, body: &[Stmt]) {
        let mut leaving = Vec::new();
        leaves_in(body, &mut leaving);
        for (word, span) in leaving {
            self.error(crate::messages::leaves_a_round(word, span));
        }
        if let ([item], true, Some(looped)) = (names, is_mut, crate::loops::place(items))
            && crate::ref_lowering::body_reads(body, &self.place_itself(&looped), item, &|read| {
                self.place_itself(read)
            })
        {
            let text = crate::loops::place_text(items);
            self.error(crate::messages::round_reads_its_items(&text, items.span));
        }
    }

    /// Whether changing `name` here changes something from outside the `parallel` loop or
    /// comprehension this is in, whose rounds run at once: reported if so. A `shared` value is made
    /// to be changed from anywhere, each change under its lock, though its name is no more a
    /// round's own than another's.
    pub(crate) fn changed_apart(&mut self, name: &str, span: Span) -> bool {
        let Some(rounds) = self.rounds_between(name) else { return false };
        let (what, help) = match rounds {
            Rounds::Loop => (
                "loop",
                "each iteration changes only its own item: gather results with `sum(...)` or a list comprehension instead",
            ),
            Rounds::Comprehension => (
                "comprehension",
                "its rounds run at once, so each makes only its own item: put what changes in the item, or write a plain comprehension without `parallel`",
            ),
        };
        let message = format!("a `parallel` {what} can't change `{name}`, which is outside it");
        self.error(Diagnostic::new(message, span).with_help(help));
        true
    }
}

/// The `return`s and `yield`s in a body that leave the function it's in: those written as a
/// statement, in nested blocks, and in a `match`'s cases, which an `except why:` is written in as.
/// A function or arrow function written inside has its own, which leave only it.
fn leaves_in(body: &[Stmt], found: &mut Vec<(&'static str, Span)>) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::Def(_) => continue,
            StmtKind::Return(_) => found.push(("return", stmt.span)),
            StmtKind::Yield(_) => found.push(("yield", stmt.span)),
            StmtKind::OnFailure { cleanup, .. } => leaves_in(cleanup, found),
            _ => {}
        }
        for block in crate::loops::blocks(stmt) {
            leaves_in(block, found);
        }
        for value in crate::loops::exprs(stmt) {
            leaves_in_expr(value, found);
        }
    }
}

fn leaves_in_expr(value: &Expr, found: &mut Vec<(&'static str, Span)>) {
    match &value.kind {
        ExprKind::Lambda { .. } => return,
        ExprKind::Match { arms, .. } => {
            for arm in arms {
                leaves_in(&arm.body, found);
            }
        }
        _ => {}
    }
    for child in crate::effects::children(value) {
        leaves_in_expr(child, found);
    }
}
