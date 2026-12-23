//! `sorted`, `sort`, `max` and `min` of values ordered by a type's own `<`: a type that writes one,
//! or a tuple or list holding such a type. The backend orders numbers, text and what's made of them
//! itself. These go through functions of the standard library written in Fennec, so each `<` is a
//! call like any other: one that crashes says where, and a thread that runs one is known to.

use fennec_check::Type;
use fennec_syntax::{BinOp, Span};

use super::calls::owner_name;
use super::{Lowered, Lowering};
use crate::{InstKind, LocalId, Operand, Terminator, type_in};

/// A builtin about to be called: where what it gives goes, its name, what it's given, and whether
/// it changes that.
pub(super) type Given = (Option<LocalId>, String, Vec<Operand>, bool);

impl Lowering<'_> {
    /// Calls a builtin, or, when it orders values by a type's own `<`, what does that instead.
    pub(super) fn builtin_or_own_order(
        &mut self,
        (dest, name, args, changes): Given,
        span: Span,
    ) -> Lowered<()> {
        let (called, keyed) = name.strip_suffix(".key").map_or((name.as_str(), false), |name| (name, true));
        let ordering = matches!(called, "sorted" | "list.sort" | "max" | "min");
        if !ordering || !self.ordered_type(&args, keyed).is_some_and(|ty| self.orders_by_own(&ty)) {
            self.emit(InstKind::Builtin { dest, name, args, changes }, span);
            return Ok(());
        }
        // `max(a, b, c)` is the most of a list of them.
        let several = matches!(called, "max" | "min") && args.len() > 1 && !keyed;
        let items = match args.first() {
            _ if several => self.listed(&args, span)?,
            Some(Operand::Local(local)) if matches!(self.local_type(*local), Type::List(_)) => *local,
            Some(first) => {
                let item = type_in(&self.locals, first).and_then(|ty| gone_through(&ty));
                let list = Type::List(Box::new(item.ok_or("it orders something with no items")?));
                self.made_by("list", vec![first.clone()], &list, span)
            }
            None => return Err("it orders nothing".to_owned()),
        };
        if matches!(called, "max" | "min") && !several {
            self.stop_if_empty(items, called, span)?;
        }
        let scores = match args.get(1) {
            Some(key) if keyed => {
                self.std_call("list._keys", vec![Operand::Local(items), key.clone()], span)?
            }
            _ => items,
        };
        if matches!(called, "max" | "min") {
            let most = Operand::Bool(called == "max");
            let place = self.std_call("list._best", vec![Operand::Local(scores), most], span)?;
            if let Some(dest) = dest {
                let (object, index) = (Operand::Local(items), Operand::Local(place));
                self.emit(InstKind::GetIndex { dest, object, index }, span);
            }
            return Ok(());
        }
        let places = self.std_call("list._order", vec![Operand::Local(scores)], span)?;
        let sorted = self.std_call("list._at", vec![Operand::Local(items), Operand::Local(places)], span)?;
        let into = if called == "list.sort" { Some(items) } else { dest };
        if let Some(dest) = into {
            self.emit(InstKind::Copy { dest, value: Operand::Local(sorted) }, span);
        }
        Ok(())
    }

    /// The type of what's compared: what the key gives, or an item, or each of several values.
    fn ordered_type(&self, args: &[Operand], keyed: bool) -> Option<Type> {
        let of = |at: usize| args.get(at).and_then(|arg| type_in(&self.locals, arg));
        match (keyed, args) {
            (true, _) => match of(1)? {
                Type::Arrow(_, gives) => Some(*gives),
                _ => None,
            },
            (false, [_]) => gone_through(&of(0)?),
            (false, _) => of(0),
        }
    }

    /// Whether values of a type are ordered by a type's own `<`: theirs, or that of something a
    /// tuple or a list holds.
    fn orders_by_own(&self, ty: &Type) -> bool {
        match ty {
            Type::List(item) => self.orders_by_own(item),
            Type::Tuple(items) => items.iter().any(|item| self.orders_by_own(item)),
            Type::Named(_) | Type::Generic(..) => owner_name(ty).is_some_and(|owner| {
                let key = self.context.base_key(&format!("{owner}.<"));
                self.context.signatures.get(&key).is_some()
            }),
            _ => false,
        }
    }

    /// Several values as a list of them.
    fn listed(&mut self, values: &[Operand], span: Span) -> Lowered<LocalId> {
        let first = values.first().and_then(|value| type_in(&self.locals, value));
        let list = self.temporary(Type::List(Box::new(first.ok_or("a value has no type")?)));
        self.emit(InstKind::MakeList { dest: list, items: values.to_vec() }, span);
        Ok(list)
    }

    /// The stop `max` and `min` make of an empty list.
    fn stop_if_empty(&mut self, items: LocalId, name: &str, span: Span) -> Lowered<()> {
        let length = self.made_by("list.len", vec![Operand::Local(items)], &Type::Int, span);
        let none = (Operand::Local(length), Operand::Int(0));
        let cond = self.operate(BinOp::Eq, none, &Type::Bool, span)?;
        let (empty, some) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond, then: empty, otherwise: some });
        self.current = empty;
        let message = format!("`{name}` of an empty list");
        self.finish(Terminator::Stop { message, span, through: Box::default() });
        self.current = some;
        Ok(())
    }

    /// What a function of the standard library gives for these.
    fn std_call(&mut self, key: &str, args: Vec<Operand>, span: Span) -> Lowered<LocalId> {
        let types: Vec<Option<Type>> = args.iter().map(|arg| type_in(&self.locals, arg)).collect();
        let (function, signature) = self.resolve(key, &types, None).ok_or_else(|| self.unresolved(key))?;
        let dest = self.temporary(signature.returns);
        self.emit(InstKind::Call { dest: Some(dest), function, args }, span);
        Ok(dest)
    }
}

/// What going through a value of this type gives, one at a time.
fn gone_through(ty: &Type) -> Option<Type> {
    match ty {
        Type::List(item) | Type::Set(item) | Type::Dict(item, _) => Some(item.as_ref().clone()),
        _ => None,
    }
}
