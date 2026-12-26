//! What a `sum` goes over, worked out ahead of its `start`, which is written after it. The loop a
//! `sum` becomes begins with its total, so a `start` that calls something would run first.

use fennec_syntax::read::{children, in_expr};
use fennec_syntax::{Arg, Expr, ExprKind};

use super::order::Reads;
use super::{Lowered, Lowering};
use crate::{InstKind, LocalId, Operand};

/// The builtins that give the items of what they're given, which a loop goes through with no list
/// made.
const GOING_OVER: [&str; 5] = ["range", "enumerate", "zip", "reversed", "parallel"];

/// The methods of a dict or a `Table` that a loop goes through where it is.
const VIEWS: [&str; 3] = ["keys", "values", "items"];

impl Lowering<'_> {
    /// What to go over in place of `iter`, worked out already, and the start after it, when `start`
    /// can tell which of the two is worked out first. None when it can't, as beside a number written
    /// out.
    ///
    /// `reads` is what the loop works out for each item, with the loop's own names in `names`: what
    /// else it reads is as it was before `start`, by a name of the innermost scope for each `start`
    /// changes.
    pub(super) fn held_before(
        &mut self,
        iter: &Expr,
        start: &Expr,
        (reads, names): (&[&Expr], &[String]),
    ) -> Lowered<Option<(Expr, Expr)>> {
        if start.is_steady() {
            let unseen = !reads_a_name(start) || self.changes_nothing(iter);
            return if unseen { Ok(None) } else { Ok(Some((self.held_first(iter)?, start.clone()))) };
        }
        let iter = self.held_first(iter)?;
        let mut found = Vec::new();
        for part in reads {
            in_expr(part, &mut |inner| {
                if let ExprKind::Name(name) = &inner.kind
                    && !names.contains(name)
                {
                    found.push(name);
                }
            });
        }
        found.sort_unstable();
        found.dedup();
        let locals: Vec<(&String, LocalId)> =
            found.into_iter().filter_map(|name| Some((name, self.lookup(name)?))).collect();
        let mut before = Reads::default();
        for (_, local) in &locals {
            before.add(self, Operand::Local(*local));
        }
        let start = self.held_as_name(start)?;
        for ((name, local), was) in locals.into_iter().zip(before.finish(self, start.span)) {
            if let Operand::Local(was) = was
                && was != local
                && let Some(scope) = self.scopes.last_mut()
            {
                scope.insert(name.clone(), was);
            }
        }
        Ok(Some((iter, start)))
    }

    /// Whether working this out changes nothing a name holds: no call in it but one of
    /// `GOING_OVER`, or a dict's view.
    fn changes_nothing(&self, value: &Expr) -> bool {
        let quiet = match &value.kind {
            ExprKind::Call { callee, args } => {
                (self.going_over(callee) || self.view_of(value).is_some())
                    && args.iter().all(|arg| self.changes_nothing(&arg.value))
            }
            ExprKind::Lambda { .. } | ExprKind::Match { .. } => false,
            _ => true,
        };
        quiet && children(value).into_iter().all(|part| self.changes_nothing(part))
    }

    fn going_over(&self, callee: &Expr) -> bool {
        matches!(&callee.kind, ExprKind::Name(name) if GOING_OVER.contains(&name.as_str())
            && self.lookup(name).is_none()
            && !self.own_function(name))
    }

    /// The dict or `Table` whose `keys()`, `values()` or `items()` this is.
    fn view_of<'e>(&self, value: &'e Expr) -> Option<&'e Expr> {
        let ExprKind::Call { callee, args } = &value.kind else { return None };
        let ExprKind::Attr { object, name, optional: false } = &callee.kind else { return None };
        let held = self.type_at(object.span);
        let of_items = matches!(held, Some(fennec_check::Type::Dict(..) | fennec_check::Type::Table(_)));
        (args.is_empty() && VIEWS.contains(&name.as_str()) && of_items).then_some(object)
    }

    /// `value` with each part of it that runs something held in a name of its own, written so that
    /// a loop goes through it as it would have: `range(count())` is still a `range`.
    fn held_first(&mut self, value: &Expr) -> Lowered<Expr> {
        let kind = match &value.kind {
            ExprKind::Int(_) => return Ok(value.clone()),
            ExprKind::Call { callee, args } if self.going_over(callee) => {
                let mut held = Vec::with_capacity(args.len());
                for arg in args {
                    held.push(Arg { value: self.held_first(&arg.value)?, ..arg.clone() });
                }
                ExprKind::Call { callee: callee.clone(), args: held }
            }
            ExprKind::Call { callee, args } if let Some(object) = self.view_of(value) => {
                let ExprKind::Attr { name, optional, .. } = &callee.kind else { return Ok(value.clone()) };
                let object = Box::new(self.held_first(object)?);
                let read = ExprKind::Attr { object, name: name.clone(), optional: *optional };
                let callee = Box::new(Expr { kind: read, span: callee.span });
                ExprKind::Call { callee, args: args.clone() }
            }
            // The `?` of `made()?` is for a failure on the way through, not in the call.
            ExprKind::Try { value: made, context }
                if matches!(self.type_at(made.span), Some(fennec_check::Type::Iterator(..))) =>
            {
                ExprKind::Try { value: Box::new(self.held_first(made)?), context: context.clone() }
            }
            _ => return self.held_as_name(value),
        };
        Ok(Expr { kind, span: value.span })
    }

    /// A name of its own holding a value, worked out here.
    fn held_as_name(&mut self, value: &Expr) -> Lowered<Expr> {
        let ty = self.type_at(value.span).ok_or("what a `sum` takes has no type")?;
        let made = self.expr(value)?;
        let name = format!("\0held{}", value.span.start);
        let dest = self.declare(&name, ty);
        self.emit(InstKind::Copy { dest, value: made }, value.span);
        Ok(Expr { kind: ExprKind::Name(name), span: value.span })
    }
}

/// Whether a value that runs nothing reads a name, which something else could change.
fn reads_a_name(value: &Expr) -> bool {
    matches!(value.kind, ExprKind::Name(_)) || children(value).into_iter().any(reads_a_name)
}
