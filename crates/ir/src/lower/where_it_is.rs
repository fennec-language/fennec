//! `for ref cell in world.rows["a"]:`, whose items are changed in the list where it is.
//!
//! A loop holds the list it goes through, so putting each item back by the list's place would find
//! the list with two owners and copy it, once a loop, and look the place up again each round. Where
//! the body stays away from the place, nothing can tell when an item goes back, so the list is made
//! its place's own once, before the loop, and each item goes straight back into it.

use fennec_check::Type;
use fennec_syntax::{Expr, ExprKind, Span, Stmt, StmtKind, read, visit};

use super::calls::WriteBack;
use super::lists::Back;
use super::places::{Place, Step};
use super::{Lowered, Lowering, Tail};
use crate::{InstKind, LocalId, Operand};

/// Makes a list its local's own, before items are put back in it with [`PUT_BACK`].
pub(super) const OWN: &str = "list.own";
/// Puts an item back in a list made its place's own, whoever else here reads it.
pub(super) const PUT_BACK: &str = "list.put_back";

impl Lowering<'_> {
    /// Lowers a `for ref` over the list at `place`, written `iter`, with its items put back where
    /// they are, and says whether it did: not for a name or a field of one, which a backend sees
    /// is the list looped over, nor where the body could see the list part of the way along.
    pub(super) fn looped_where_it_is(
        &mut self,
        names: &[String],
        (iter, place): (&Expr, &Place),
        body: &[Stmt],
        span: Span,
    ) -> Lowered<bool> {
        let Type::List(item) = self.steps_type(place)? else { return Ok(false) };
        if self.type_at(iter.span) != Some(Type::List(item.clone()))
            || matches!(place.steps.as_slice(), [] | [Step::Field(_)])
            || !self.reached_plainly(place)?
            || !stays_away(iter, body)
        {
            return Ok(false);
        }
        let mut write_backs = Vec::new();
        let held = self.changeable(place.clone(), &mut write_backs, span)?;
        let Operand::Local(list) = self.made_its_own(held, &mut write_backs, span)? else {
            return Ok(false);
        };
        let back = Some(Back::into_its_own(list));
        self.count_through(names, (list, *item), back, span, |lowering| lowering.stmts(body, Tail::Drop))?;
        self.let_go_of(list, span);
        Ok(true)
    }

    /// Makes a list a call or a loop changes its own, given as `changeable` read it out. One in a
    /// field, or further in, is made its place's own there, so what's read beside it doesn't have
    /// it copied, then read out again: that's the one to change.
    pub(super) fn made_its_own(
        &mut self,
        held: Operand,
        write_backs: &mut Vec<WriteBack>,
        span: Span,
    ) -> Lowered<Operand> {
        let args = vec![held.clone()];
        self.emit(InstKind::Builtin { dest: None, name: OWN.to_owned(), args, changes: true }, span);
        match self.own_where_it_is(write_backs, span)? {
            Some(place) => self.changeable(place, write_backs, span),
            None => Ok(held),
        }
    }

    /// Lets go of a list read out again to be changed, which is its place's as before: a loop round
    /// this one would hold it on to its next round, and copy it.
    pub(super) fn let_go_of(&mut self, list: LocalId, span: Span) {
        let (name, args) = ("value.let_go".to_owned(), vec![Operand::Local(list)]);
        self.emit(InstKind::Builtin { dest: None, name, args, changes: false }, span);
    }

    /// Whether every step on the way to a place only reads: no type's own `[]`, no `shared` value,
    /// whose lock's log has to hear of each change, and no `where` rule, which sees each one.
    fn reached_plainly(&self, place: &Place) -> Lowered<bool> {
        if self.calls_an_index(place)? {
            return Ok(false);
        }
        let mut ty = self.local_type(place.local);
        for step in &place.steps {
            if self.context.is_handle(&ty) || self.has_rules(&ty) {
                return Ok(false);
            }
            ty = self.step_type(&ty, step)?;
        }
        Ok(true)
    }

    /// Whether a type is a struct with a `where` rule on a field.
    fn has_rules(&self, ty: &Type) -> bool {
        let Type::Named(owner) = ty else { return false };
        let copy = self.context.type_instance(owner);
        self.context.rules.contains_key(copy.as_ref().map_or(owner.as_str(), |copy| copy.base.as_str()))
    }
}

/// Whether a loop's body stays away from the list it goes through, `iter`: it reads what the list
/// is reached from only for other fields, calls no method of it, and hands nothing over part of the
/// way along, as a `yield` or a `lend` does.
fn stays_away(iter: &Expr, body: &[Stmt]) -> bool {
    let Some((root, field)) = reached_from(iter) else { return false };
    let is_root = |expr: &Expr| matches!(&expr.kind, ExprKind::Name(name) if name == root);
    let (mut named, mut others, mut called) = (0_u32, 0_u32, false);
    visit::in_stmts(&mut body.to_vec(), &mut |seen: &mut Expr| match &seen.kind {
        ExprKind::Name(name) if name == root => named += 1,
        ExprKind::Attr { object, name, .. } if is_root(object) && Some(name.as_str()) != field => others += 1,
        ExprKind::Call { callee, .. } => {
            called |= matches!(&callee.kind, ExprKind::Attr { object, .. } if is_root(object));
        }
        _ => {}
    });
    !called && named == others && !hands_over(body)
}

/// The name a place is written from, and the first field of it on the way, if that's what's first.
fn reached_from(place: &Expr) -> Option<(&str, Option<&str>)> {
    match &place.kind {
        ExprKind::Name(name) => Some((name, None)),
        ExprKind::Attr { object, name, optional: false } => match &object.kind {
            ExprKind::Name(root) => Some((root, Some(name))),
            _ => reached_from(object),
        },
        ExprKind::Index { object, .. } => reached_from(object),
        _ => None,
    }
}

/// Whether anything in some statements hands a value to a caller and comes back.
fn hands_over(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| {
        matches!(stmt.kind, StmtKind::Yield(_) | StmtKind::Lend { .. })
            || read::blocks_under(stmt).into_iter().any(hands_over)
    })
}
