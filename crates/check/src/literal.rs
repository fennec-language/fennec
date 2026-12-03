//! Text written in the source, a `LiteralStr`, stays that wherever it's stored. A
//! `list[LiteralStr]` takes only such text, at every store: an item set or changed with `+=`,
//! `append`, `insert` and `extend`, a `for ref` over it, a local `ref` into it, and passing it by
//! `ref` to a function that takes a `list[str]`. A `Template`'s pieces are fixed once it's made:
//! nothing outside the standard library writes its fields. So the text a query, a page or a
//! command is made of is only ever what the program's author wrote, and what changes as it runs
//! goes in as a value, bound apart.
//!
//! A `LiteralStr` read for anything but going where one is asked for is a `str` (`FnCx::expr`),
//! so a store can't judge what it writes to by what reading it gives. It goes by the place's
//! declared type instead, here.

use fennec_syntax::{Diagnostic, Expr, ExprKind};

use crate::function::FnCx;
use crate::types::Type;

impl FnCx<'_> {
    /// The type a place was declared to hold, with its `LiteralStr`s kept: a name's declared type,
    /// a field's of its type, with the type's arguments put in, and an item's of its collection.
    pub(crate) fn stored_type(&mut self, place: &Expr) -> Option<Type> {
        match &place.kind {
            ExprKind::Name(name) => self.declared_type(name),
            ExprKind::Attr { object, name, optional: false } => {
                let owner = self.stored_type(object)?;
                let owner = self.checker.settled(&owner);
                let given = self.checker.program.type_args(&owner);
                let owner_name = owner.type_name()?.to_owned();
                Some(self.checker.field_type(&owner_name, None, name).substitute(&given))
            }
            ExprKind::Index { object, .. } => {
                let held = self.stored_type(object)?;
                match self.checker.settled(&held) {
                    Type::List(item) | Type::Buffer(item) | Type::Array(item, _) => Some(*item),
                    Type::Dict(_, value) => Some(*value),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Whether a place was declared to hold text written in the source.
    pub(crate) fn holds_literal(&mut self, place: &Expr) -> bool {
        let stored = self.stored_type(place).map(|ty| self.checker.settled(&ty));
        matches!(stored, Some(Type::LiteralStr))
    }

    /// Whether the items of what a `for ref` goes over were declared to be text written in the
    /// source, as a `list[LiteralStr]`'s are.
    pub(crate) fn items_literal(&mut self, items: &Expr) -> bool {
        let stored = self.stored_type(items).map(|ty| self.checker.settled(&ty));
        matches!(
            stored,
            Some(Type::List(item) | Type::Buffer(item) | Type::Array(item, _)) if *item == Type::LiteralStr
        )
    }

    /// Reports a change to a place reached through a field of a `Template`, made outside the
    /// standard library, saying whether it was one.
    pub(crate) fn template_changed(&mut self, place: &Expr) -> bool {
        if place.span.in_prelude() {
            return false;
        }
        let Some(field) = self.template_field(place) else { return false };
        let message =
            format!("a `Template`'s pieces are fixed when it's made, so its `{field}` can't change");
        let help = "make another with a t-string, as `t\"select name from players where id = {id}\"`: its text is what's written in the source, and each value in `{}` is bound apart";
        self.error(Diagnostic::new(message, place.span).with_help(help));
        true
    }

    /// The field of a standard library `Template` a place goes through, if it goes through one.
    fn template_field(&mut self, place: &Expr) -> Option<String> {
        match &place.kind {
            ExprKind::Attr { object, name, optional: false } => {
                let owner = self.stored_type(object).map(|ty| self.checker.settled(&ty));
                let template = owner.as_ref().and_then(Type::type_name) == Some("Template")
                    && self.checker.program.type_info("Template").is_some_and(|info| info.prelude);
                if template { Some(name.clone()) } else { self.template_field(object) }
            }
            ExprKind::Index { object, .. } => self.template_field(object),
            _ => None,
        }
    }
}
