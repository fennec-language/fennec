//! Places a program can change: a local, or what's reached from it by fields, items, and the
//! value inside an optional the checker knows isn't `None`. Values are copies, so changing an
//! item's insides reads the item, changes that, and writes it back, and so does changing what's
//! inside an optional. A backend or the optimizer can do that in place.

use fennec_check::Type;
use fennec_syntax::{BinOp, Expr, ExprKind, Span, UnaryOp, WithName};

use super::order::Reads;
use super::where_it_is::PUT_BACK;
use super::{Lowered, Lowering};
use crate::{BlockId, FormatPart, InstKind, LocalId, Operand, Terminator};

/// The help under a broken `where` rule at a write, `copy`'s included.
pub(super) const WRITTEN: &str = "`where` rules are checked on every write: check the value first";

/// What stops the program where `owner.field`'s `where` rule is broken, with `help`, which the
/// runtime shows under it, after the marker.
pub(super) fn broken_rule(owner: &str, field: &str, help: &str) -> String {
    format!("this breaks the `where` rule on `{owner}.{field}`{}{help}", fennec_syntax::HELP_MARK)
}

/// One step from a local towards what's changed. An index is worked out once, ahead of time.
#[derive(Clone, PartialEq)]
pub(super) enum Step {
    Field(String),
    Index(Operand),
    /// Into an optional the checker narrowed, as `slot` is in `slot.health += 1` under
    /// `if slot is not None:`.
    Inside,
    /// Into the member at that place of a union the checker narrowed to it, as `shape` is in
    /// `shape.radius += 1.0` under `if shape is Circle:`.
    Member(usize),
}

#[derive(Clone)]
pub(super) struct Place {
    pub(super) local: LocalId,
    pub(super) steps: Vec<Step>,
    /// Where each of its indexes that's in a local was read, in order.
    read: Vec<IndexRead>,
}

/// An index of a place, by which of its steps it is, and the block, the instruction and the count
/// of changes noted where it was read.
#[derive(Clone)]
struct IndexRead {
    step: usize,
    from: (BlockId, usize, usize),
}

/// A copy of an index put in at an instruction of a block: what it's a copy of, and the copy.
pub(super) struct IndexCopied {
    pub(super) block: BlockId,
    pub(super) at: usize,
    pub(super) was: Operand,
    pub(super) held: Operand,
}

impl Place {
    /// A place whose indexes nothing can change by the time they're used.
    pub(super) fn new(local: LocalId, steps: Vec<Step>) -> Place {
        Place { local, steps, read: Vec::new() }
    }

    /// The first `steps` of the way to it.
    pub(super) fn up_to(&self, steps: usize) -> Place {
        let read = self.read.iter().filter(|read| read.step < steps).cloned().collect();
        Place { local: self.local, steps: self.steps.iter().take(steps).cloned().collect(), read }
    }
}

/// What has to happen on leaving part of a function, however that happens.
#[derive(Clone)]
pub(super) enum Leaving {
    /// A `for ref` loop writes its item back to where it came from.
    Item { place: Place, item: LocalId, index: Operand },
    /// One over a list made its place's own puts its item straight back in it.
    OwnItem { list: LocalId, item: LocalId, at: LocalId },
    /// A `for mut` loop over positions writes its item back to the place the position is.
    Place { place: Place, item: LocalId },
    /// A `for ref` loop whose items are changed where they are runs the `where` rules of the fields on
    /// the way to one, `item`, which waited for the end of its turn.
    Rules { item: Place },
    /// A `with` block gives back the locks of the `shared` handles it holds.
    Unlock { handles: Vec<LocalId> },
    /// A loop lets go of the generator made for it, closing what that holds. A failure of its own
    /// that passes up from the loop is wrapped in `wrap`, the loop's `? from Wrap(...)`.
    Generator { generator: Operand, known: Option<String>, wrap: Option<Box<Expr>> },
}

impl Lowering<'_> {
    /// The place an expression names. Its indexes run, in the order they're written.
    pub(super) fn place_of(&mut self, target: &Expr) -> Lowered<Place> {
        let other = "it changes something other than a name, field or item";
        match &target.kind {
            ExprKind::Name(name) => {
                let local = self.lookup(name).ok_or(other)?;
                Ok(Place::new(local, Vec::new()))
            }
            ExprKind::Attr { object, name, optional: false } => {
                let mut place = self.place_of(object)?;
                self.step_inside_if_narrowed(&mut place, object)?;
                place.steps.push(Step::Field(name.clone()));
                Ok(place)
            }
            ExprKind::Index { object, index } => {
                let mut place = self.place_of(object)?;
                self.step_inside_if_narrowed(&mut place, object)?;
                let ty = self.steps_type(&place)?;
                if let Type::Named(owner) = &ty
                    && self.has_mut_form(owner)
                    && self.is_position(index)
                {
                    let at = self.expr(index)?;
                    self.indexes_as_read(&mut place, target.span);
                    return self.position_place(place, owner, at, target.span);
                }
                // A tuple's part, by the number the checker has shown is inside it, is a place as a
                // field is: it's laid out as one (#2755).
                if let (Type::Tuple(parts), ExprKind::Int(at)) = (&ty, &index.kind)
                    && usize::try_from(*at).is_ok_and(|at| at < parts.len())
                {
                    place.steps.push(Step::Field(format!("_{at}")));
                    return Ok(place);
                }
                let key = self.key_type(&ty).ok_or("it changes an item of something that has none")?;
                // A key that isn't there is shown in the failure, as printing shows it.
                if matches!(ty, Type::Dict(..)) {
                    self.own_texts_within(&key, &mut Vec::new(), index.span)?;
                }
                let lowered = self.expr(index)?;
                let from = (self.current, self.next_inst(), self.changed.len());
                let index = self.coerce(lowered, &key, index.span)?;
                // An index before it, in `grid[at][next(ref at)]`, is what it was when it was read.
                self.indexes_as_read(&mut place, target.span);
                if matches!(index, Operand::Local(_)) {
                    place.read.push(IndexRead { step: place.steps.len(), from });
                }
                place.steps.push(Step::Index(index));
                Ok(place)
            }
            _ => Err(other.to_owned()),
        }
    }

    /// Whether an index is a whole number. One a `with` source's place was given with has no type
    /// of the checker's own where the source's code is put in its caller's: it's a number, or a
    /// name for what the place was worked out from.
    fn is_position(&self, index: &Expr) -> bool {
        match (self.type_at(index.span), &index.kind) {
            (Some(ty), _) => ty == Type::Int,
            (None, ExprKind::Int(_)) => true,
            (None, ExprKind::Name(name)) => {
                self.lookup(name).is_some_and(|local| self.local_type(local) == Type::Int)
            }
            (None, _) => false,
        }
    }

    /// Steps into the optional or the union `place` holds when the checker narrowed `object`, the
    /// expression naming it, to what's inside or to one member: a field or an item is changed
    /// there. An optional union narrowed to a member is stepped into twice.
    pub(super) fn step_inside_if_narrowed(&self, place: &mut Place, object: &Expr) -> Lowered<()> {
        let Some(narrowed) = self.type_at(object.span) else { return Ok(()) };
        let mut held = self.steps_type(place)?;
        if let Type::Optional(inside) = held {
            if *inside == narrowed {
                place.steps.push(Step::Inside);
                return Ok(());
            }
            if !matches!(&*inside, Type::Union(members) if members.contains(&narrowed)) {
                return Ok(());
            }
            place.steps.push(Step::Inside);
            held = *inside;
        }
        if let Type::Union(members) = &held
            && let Some(member) = members.iter().position(|each| *each == narrowed)
        {
            place.steps.push(Step::Member(member));
        }
        Ok(())
    }

    /// What a `for ref` loop goes over, to put each item back into: inside the optional it's in,
    /// where the checker narrowed it to what's there.
    pub(super) fn looped_place(&mut self, iter: &Expr, span: Span) -> Lowered<Place> {
        let mut place = self.held_place(iter, span)?;
        self.step_inside_if_narrowed(&mut place, iter)?;
        Ok(place)
    }

    /// Makes each index of a place that something has changed since it was read a copy of what it
    /// was, put in where it was read, as `Reads` does for an operand: `rows[at].append(next(ref at))`
    /// changes the row that `at` named first. Gives back each copy put in, last first.
    pub(super) fn indexes_as_read(&mut self, place: &mut Place, span: Span) -> Vec<IndexCopied> {
        let mut copied = Vec::new();
        for read in place.read.iter().rev() {
            let Some(Step::Index(index @ Operand::Local(_))) = place.steps.get_mut(read.step) else {
                continue;
            };
            let (block, at, _) = read.from;
            let held = self.kept_as_read(index, read.from, span);
            if held != *index {
                let was = std::mem::replace(index, held.clone());
                copied.push(IndexCopied { block, at, was, held });
            }
        }
        copied
    }

    /// A place for a loop to come back to after its body runs, so its indexes are held apart from
    /// the names they came from.
    pub(super) fn held_place(&mut self, target: &Expr, span: Span) -> Lowered<Place> {
        let mut place = self.place_of(target)?;
        for step in &mut place.steps {
            if let Step::Index(index @ Operand::Local(_)) = step {
                let ty = crate::type_in(&self.locals, index).ok_or("an index has no type")?;
                let dest = self.temporary(ty);
                self.emit(InstKind::Copy { dest, value: index.clone() }, span);
                *index = Operand::Local(dest);
            }
        }
        Ok(place)
    }

    /// What indexes a value of this type.
    fn key_type(&self, ty: &Type) -> Option<Type> {
        match ty {
            Type::List(_) | Type::Array(..) => Some(Type::Int),
            Type::Dict(key, _) => Some(*key.clone()),
            Type::Table(item) => Some(Type::Id(item.clone())),
            Type::Named(owner) => {
                let given = [Some(ty.clone())];
                let found = self
                    .resolve(&format!("{owner}.[]="), &given, None)
                    .or_else(|| self.resolve(&format!("{owner}.[]"), &given, None));
                found?.1.params.get(1).map(|param| param.ty.clone())
            }
            _ => None,
        }
    }

    /// What indexing a value of this type gives.
    fn item_type(&self, ty: &Type) -> Option<Type> {
        match ty {
            Type::List(item) | Type::Array(item, _) | Type::Dict(_, item) | Type::Table(item) => {
                Some(*item.clone())
            }
            Type::Named(owner) => {
                let given = [Some(ty.clone())];
                if let Some((_, read)) = self.resolve(&format!("{owner}.[]"), &given, None) {
                    return Some(read.returns);
                }
                self.set_index_takes(ty)
            }
            _ => None,
        }
    }

    pub(super) fn step_type(&self, ty: &Type, step: &Step) -> Lowered<Type> {
        match step {
            Step::Field(field) => {
                if let Type::Tuple(parts) = ty {
                    let part = field.strip_prefix('_').and_then(|at| at.parse::<usize>().ok());
                    return part
                        .and_then(|at| parts.get(at))
                        .cloned()
                        .ok_or_else(|| format!("a tuple has no part `{field}`"));
                }
                let Type::Named(owner) = ty else {
                    return Err(format!("it changes `.{field}` of something else"));
                };
                let fields = self.struct_fields(owner)?;
                let found = fields.iter().find(|(name, _)| name == field);
                found.map(|(_, ty)| ty.clone()).ok_or_else(|| format!("`{owner}` has no `{field}`"))
            }
            Step::Index(_) => {
                self.item_type(ty).ok_or_else(|| "it changes an item of something that has none".to_owned())
            }
            Step::Inside => match ty {
                Type::Optional(inside) => Ok((**inside).clone()),
                _ => Err(format!("it changes inside {ty} as if it were optional")),
            },
            Step::Member(member) => match ty {
                Type::Union(members) => {
                    members.get(*member).cloned().ok_or_else(|| format!("{ty} has no member {member}"))
                }
                _ => Err(format!("it changes a member of {ty} as if it were a union")),
            },
        }
    }

    /// The type of what a place holds, as it's declared.
    pub(super) fn steps_type(&self, place: &Place) -> Lowered<Type> {
        let mut ty = self.local_type(place.local);
        for step in &place.steps {
            ty = self.step_type(&ty, step)?;
        }
        Ok(ty)
    }

    /// The type of what's put in a place: what it holds, or what a type's own `[]=` takes, which its
    /// `[]` may give more or less than, as `Row?` where it takes a `Row`.
    pub(super) fn written_type(&self, place: &Place) -> Lowered<Type> {
        if let Some((Step::Index(_), _)) = place.steps.split_last() {
            let holder = self.steps_type(&place.up_to(place.steps.len() - 1))?;
            if let Some(taken) = self.set_index_takes(&holder) {
                return Ok(taken);
            }
        }
        self.steps_type(place)
    }

    /// What the `def []=` of a type takes as its new item, if it has one.
    fn set_index_takes(&self, ty: &Type) -> Option<Type> {
        let Type::Named(owner) = ty else { return None };
        let set = self.resolve(&format!("{owner}.[]="), &[Some(ty.clone())], None)?.1;
        set.params.get(2).map(|param| param.ty.clone())
    }

    /// Reads a place, one temporary for each step.
    pub(super) fn read_steps(&mut self, local: LocalId, steps: &[Step], span: Span) -> Lowered<Operand> {
        let way = self.read_way(local, steps, span)?;
        Ok(Operand::Local(way.last().copied().unwrap_or(local)))
    }

    /// Reads a place, giving the temporary each step was read into.
    pub(super) fn read_way(&mut self, local: LocalId, steps: &[Step], span: Span) -> Lowered<Vec<LocalId>> {
        let mut ty = self.local_type(local);
        let mut way = Vec::with_capacity(steps.len());
        for step in steps {
            let read = Operand::Local(way.last().copied().unwrap_or(local));
            let held = self.step_type(&ty, step)?;
            if !self.context.holds(&held) {
                return Err(format!("it reads a value of type {held}"));
            }
            way.push(match step {
                Step::Field(field) => {
                    let dest = self.temporary(held.clone());
                    self.emit(InstKind::GetField { dest, object: read, field: field.clone() }, span);
                    dest
                }
                Step::Index(index) => self.read_item(&ty, read, index.clone(), &held, span),
                Step::Inside => {
                    let dest = self.temporary(held.clone());
                    self.emit(InstKind::GetSome { dest, value: read }, span);
                    dest
                }
                Step::Member(member) => {
                    let dest = self.temporary(held.clone());
                    self.emit(InstKind::GetMember { dest, value: read, member: *member }, span);
                    dest
                }
            });
            ty = held;
        }
        Ok(way)
    }

    /// An item of a value of type `ty`: built in, or the type's own `[]`.
    pub(super) fn read_item(
        &mut self,
        ty: &Type,
        object: Operand,
        index: Operand,
        item: &Type,
        span: Span,
    ) -> LocalId {
        let dest = self.temporary(item.clone());
        if let Type::Named(owner) = ty {
            let found = self.resolve(&format!("{owner}.[]"), &[Some(ty.clone())], Some(item));
            let function = found.map_or_else(|| format!("{owner}.[]"), |(name, _)| name);
            let args = vec![object, index];
            self.emit(InstKind::Call { dest: Some(dest), function, args }, span);
        } else {
            self.emit(InstKind::GetIndex { dest, object, index }, span);
        }
        dest
    }

    /// Changes a place to a value of the type it holds, then runs the `where` rule of every
    /// field the write went through. A broken one stops the program.
    pub(super) fn store(
        &mut self,
        local: LocalId,
        steps: &[Step],
        value: Operand,
        span: Span,
    ) -> Lowered<()> {
        self.store_unruled(local, steps, value, span)?;
        self.check_rules(local, steps, span)
    }

    /// Changes a place as `store` does, and runs no `where` rule.
    fn store_unruled(&mut self, local: LocalId, steps: &[Step], value: Operand, span: Span) -> Lowered<()> {
        if !self.store_inside(local, steps, &value, span)? {
            self.write_place(local, steps, value, span)?;
        }
        Ok(())
    }

    /// Starts a turn of a loop that changes `item` where it is: what it's in is whole again only
    /// as the turn ends, so the `where` rules on the way there run then.
    pub(super) fn start_turn(&mut self, item: &Expr) -> Lowered<()> {
        let item = self.place_of(item)?;
        if self.has_rule_along(item.local, &item.steps)? {
            self.leaving.push(Leaving::Rules { item });
        }
        Ok(())
    }

    /// Runs the `where` rule of every field a write to a place went through, but those that wait for
    /// the end of a loop's turn.
    pub(super) fn check_rules(&mut self, local: LocalId, steps: &[Step], span: Span) -> Lowered<()> {
        let waiting = self.rules_waiting(local, steps);
        let mut ty = self.local_type(local);
        for (at, step) in steps.iter().enumerate() {
            let held = self.step_type(&ty, step)?;
            if at >= waiting
                && let (Step::Field(field), Type::Named(owner)) = (step, &ty)
            {
                let reached = steps.get(..=at).unwrap_or_default();
                self.check_rule(owner, field, (local, reached), span)?;
            }
            ty = held;
        }
        Ok(())
    }

    /// How many steps of the way to a place lead to an item whose turn it is, where it's in one.
    fn rules_waiting(&self, local: LocalId, steps: &[Step]) -> usize {
        let items = self.leaving.iter().filter_map(|entered| match entered {
            Leaving::Rules { item } if item.local == local => {
                steps.starts_with(&item.steps).then_some(item.steps.len())
            }
            _ => None,
        });
        items.max().unwrap_or(0)
    }

    /// Whether a field on the way to a place has a `where` rule.
    fn has_rule_along(&self, local: LocalId, steps: &[Step]) -> Lowered<bool> {
        let mut ty = self.local_type(local);
        for step in steps {
            let held = self.step_type(&ty, step)?;
            if let (Step::Field(field), Type::Named(owner)) = (step, &ty) {
                let copy = self.context.type_instance(owner);
                let base = copy.as_ref().map_or(owner.as_str(), |copy| copy.base.as_str());
                let rules = self.context.rules.get(base);
                if rules.is_some_and(|rules| rules.iter().any(|(name, _)| name == field)) {
                    return Ok(true);
                }
            }
            ty = held;
        }
        Ok(false)
    }

    /// Runs the `where` rule on a field, if it has one. The rule sees only that field.
    fn check_rule(
        &mut self,
        owner: &str,
        field: &str,
        (local, steps): (LocalId, &[Step]),
        span: Span,
    ) -> Lowered<()> {
        let context = self.context;
        let copy = context.type_instance(owner);
        let base = copy.as_ref().map_or(owner, |copy| copy.base.as_str());
        let Some(rules) = context.rules.get(base) else { return Ok(()) };
        let Some((_, rule)) = rules.iter().find(|(name, _)| *name == field) else { return Ok(()) };
        let value = self.read_steps(local, steps, span)?;
        let ty = crate::type_in(&self.locals, &value).ok_or("a value has no type")?;
        let body = context.signatures.types().body(&format!("fields of {base}"));
        let body = body.ok_or_else(|| format!("the fields of `{owner}` have no types"))?;
        let subst = copy.map(|copy| copy.subst).unwrap_or_default();
        let outer_body = std::mem::replace(&mut self.body, body);
        let outer_scopes = std::mem::replace(&mut self.scopes, vec![std::collections::HashMap::new()]);
        let outer_subst = std::mem::replace(&mut self.subst, subst);
        let held = self.declare(field, ty);
        self.emit(InstKind::Copy { dest: held, value }, span);
        let cond = self.expr(rule);
        self.body = outer_body;
        self.scopes = outer_scopes;
        self.subst = outer_subst;
        let (then, broken) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: cond?, then, otherwise: broken });
        self.current = broken;
        self.finish(Terminator::Stop {
            message: broken_rule(owner, field, WRITTEN),
            span,
            through: Box::default(),
        });
        self.current = then;
        Ok(())
    }

    /// What goes in a place of `local`. Stored inside itself, as `one.kids[0] = one` is, it has
    /// another owner before it changes, so what changes is a copy: the value as it was goes
    /// inside, not the one holding it.
    fn as_it_was(&mut self, local: LocalId, value: Operand, span: Span) -> Operand {
        if value != Operand::Local(local) {
            return value;
        }
        let copy = self.temporary(self.local_type(local));
        self.emit(InstKind::Copy { dest: copy, value }, span);
        Operand::Local(copy)
    }

    /// Changes a place, however deeply it's nested.
    pub(super) fn write_place(
        &mut self,
        local: LocalId,
        steps: &[Step],
        value: Operand,
        span: Span,
    ) -> Lowered<()> {
        self.write_place_by(local, steps, None, value, span)
    }

    /// Changes a place, going back through what each step on the `way` to it was read into, when
    /// those still hold what's there. Without them, each step that has to be is read again.
    pub(super) fn write_place_by(
        &mut self,
        local: LocalId,
        steps: &[Step],
        way: Option<&[LocalId]>,
        value: Operand,
        span: Span,
    ) -> Lowered<()> {
        let value = if steps.is_empty() { value } else { self.as_it_was(local, value, span) };
        let first_index =
            steps.iter().position(|step| matches!(step, Step::Index(_) | Step::Inside | Step::Member(_)));
        let Some(at) = first_index else {
            if steps.is_empty() {
                self.emit(InstKind::Copy { dest: local, value }, span);
            } else {
                let path = field_path(steps);
                self.emit(InstKind::SetField { object: local, path, value }, span);
            }
            return Ok(());
        };
        let (prefix, rest) = steps.split_at(at);
        let mut ty = self.local_type(local);
        for step in prefix {
            ty = self.step_type(&ty, step)?;
        }
        let index = match rest.split_first() {
            Some((Step::Index(index), _)) => index,
            Some((inside @ (Step::Inside | Step::Member(_)), rest)) => {
                return self.write_inside(local, (prefix, inside, rest), held_at(way, at), value, span);
            }
            _ => return Err("a place lost its index".to_owned()),
        };
        let rest = rest.get(1..).unwrap_or_default();
        let value = if rest.is_empty() {
            value
        } else if let Some((held, way)) = held_at(way, at) {
            self.write_place_by(held, rest, Some(way), value, span)?;
            Operand::Local(held)
        } else {
            let item = self.item_type(&ty).ok_or("it changes an item of something that has none")?;
            let container = self.read_steps(local, prefix, span)?;
            let held = self.read_item(&ty, container, index.clone(), &item, span);
            self.write_place(held, rest, value, span)?;
            Operand::Local(held)
        };
        if let Type::Named(owner) = &ty {
            let Operand::Local(holder) = self.read_steps(local, prefix, span)? else {
                return Err("a value isn't in a local".to_owned());
            };
            let found = self.resolve(&format!("{owner}.[]="), &[Some(ty.clone())], None);
            let function = found.map_or_else(|| format!("{owner}.[]="), |(name, _)| name);
            // An item changed where it is goes back as `[]=` takes it, which may be one of a union.
            let value = match self.set_index_takes(&ty) {
                Some(taken) => self.coerce(value, &taken, span)?,
                None => value,
            };
            let args = vec![Operand::Local(holder), index.clone(), value];
            self.emit(InstKind::Call { dest: None, function, args }, span);
            if !prefix.is_empty() {
                self.write_place(local, prefix, Operand::Local(holder), span)?;
            }
            return Ok(());
        }
        let path = field_path(prefix);
        self.emit(InstKind::SetIndex { object: local, path, index: index.clone(), value }, span);
        Ok(())
    }

    /// Writes a place inside a narrowed optional or union at `prefix`: what it holds is read out,
    /// or was on the way in, then changed and put back in, a union's tagged as the member it is.
    fn write_inside(
        &mut self,
        local: LocalId,
        (prefix, inside, rest): (&[Step], &Step, &[Step]),
        read: Option<(LocalId, &[LocalId])>,
        value: Operand,
        span: Span,
    ) -> Lowered<()> {
        let mut ty = self.local_type(local);
        for step in prefix {
            ty = self.step_type(&ty, step)?;
        }
        let value = if rest.is_empty() {
            value
        } else if let Some((held, way)) = read {
            self.write_place_by(held, rest, Some(way), value, span)?;
            Operand::Local(held)
        } else {
            let whole = self.read_steps(local, prefix, span)?;
            let held = self.temporary(self.step_type(&ty, inside)?);
            self.emit(
                match inside {
                    Step::Member(member) => InstKind::GetMember { dest: held, value: whole, member: *member },
                    _ => InstKind::GetSome { dest: held, value: whole },
                },
                span,
            );
            self.write_place(held, rest, value, span)?;
            Operand::Local(held)
        };
        let wrapped = self.temporary(ty);
        self.emit(
            match inside {
                Step::Member(member) => InstKind::MakeMember { dest: wrapped, value, member: *member },
                _ => InstKind::MakeSome { dest: wrapped, value },
            },
            span,
        );
        self.write_place(local, prefix, Operand::Local(wrapped), span)
    }

    /// `object.field = value`, `items[index] = value`, and `+=` and so on.
    pub(super) fn assign_place(
        &mut self,
        target: &Expr,
        op: Option<BinOp>,
        value: &Expr,
        span: Span,
    ) -> Lowered<()> {
        let (calls, passes_ref) = calls_in(value);
        // What fails reaching the place, or writing it, is the place's: `hp["vex"]` in
        // `hp["vex"] += 5`, as a read of it would be.
        let at = target.span;
        let mut place = self.place_of(target)?;
        let held = self.steps_type(&place)?;
        // What a call could change is read before it, so `+=` adds to what was there. One that
        // can't is read after, so the place is its only owner as it's added to: a text grows
        // where it is rather than being copied every time.
        let could_change =
            op.is_some() && calls && self.calls_could_change(target, &place, value, passes_ref)?;
        if let (Some(op), Some(through)) = (op, self.through_own_index(&place)?) {
            return self.change_through(place, through, (op, target, value, could_change), span);
        }
        let read_first =
            if could_change { Some(self.read_steps(place.local, &place.steps, at)?) } else { None };
        if let (Some(BinOp::Add), Some((Step::Index(item), prefix))) = (op, place.steps.split_last())
            && read_first.is_none()
            && let Some(add) = self.counters_add(&place, prefix)?
        {
            let (item, value) = self.both(item.clone(), |lowering| lowering.expr(value), at)?;
            self.indexes_as_read(&mut place, at);
            return self.add_to_counter(&place, add, vec![item, value], at);
        }
        if op == Some(BinOp::Add)
            && read_first.is_none()
            && matches!(held, Type::Str | Type::List(_))
            && self.type_at(target.span).as_ref() == Some(&held)
        {
            return self.grow_place((place, held), target, value, span);
        }
        let mut value = self.expr(value)?;
        // The target comes first, left to right: an index the value changes isn't the place that's
        // written.
        self.indexes_as_read(&mut place, at);
        if let Some(op) = op {
            let read = match read_first {
                Some(read) => read,
                None => self.read_steps(place.local, &place.steps, at)?,
            };
            // An item a `ref` name stands for, checked to hold something, is added to as that.
            let read = self.narrowed(read, target)?;
            let ty = crate::type_in(&self.locals, &read).ok_or("a value has no type")?;
            value = self.operate(op, (read, value), &ty, span)?;
        }
        let value = self.coerce(value, &self.written_type(&place)?, span)?;
        self.store(place.local, &place.steps, value, at)
    }

    /// `shelf[at].size += value` through a type's own `[]`, which may do anything: what it gives, the
    /// first `through` steps of the place, is read once, changed, and put back. Where the value is
    /// read first and then changes what that came from, it's the place as it is by then that's
    /// written, so it's read again.
    fn change_through(
        &mut self,
        mut place: Place,
        through: usize,
        (op, target, value, read_first): (BinOp, &Expr, &Expr, bool),
        span: Span,
    ) -> Lowered<()> {
        let at = target.span;
        let held = self.written_type(&place)?;
        let before = if read_first { None } else { Some(self.expr(value)?) };
        self.indexes_as_read(&mut place, at);
        let mut write_backs = Vec::new();
        let Operand::Local(holder) = self.changeable(place.up_to(through), &mut write_backs, at)? else {
            return Err("an item isn't in a local".to_owned());
        };
        let read = self.read_steps(holder, place.steps.get(through..).unwrap_or_default(), at)?;
        let value = match before {
            Some(value) => value,
            None => self.expr(value)?,
        };
        // The rest of the way is settled with the part of it that's put back, which it moves along.
        write_backs.push((place, holder, None));
        self.places_as_read(&mut write_backs, at);
        let (place, ..) = write_backs.pop().ok_or("a place went missing")?;
        let read = self.narrowed(read, target)?;
        let ty = crate::type_in(&self.locals, &read).ok_or("a value has no type")?;
        let value = self.operate(op, (read, value), &ty, span)?;
        let value = self.coerce(value, &held, span)?;
        if !self.all_still_hold(&write_backs) {
            return self.store(place.local, &place.steps, value, at);
        }
        self.store(holder, place.steps.get(through..).unwrap_or_default(), value, at)?;
        self.write_back(write_backs, at)
    }

    /// How many steps along a place its last item from a type's own `[]` is, if it goes on from one.
    fn through_own_index(&self, place: &Place) -> Lowered<Option<usize>> {
        let mut ty = self.local_type(place.local);
        let mut through = None;
        for (at, step) in place.steps.iter().enumerate() {
            if matches!((step, &ty), (Step::Index(_), Type::Named(_))) && at + 1 < place.steps.len() {
                through = Some(at + 1);
            }
            ty = self.step_type(&ty, step)?;
        }
        Ok(through)
    }

    /// `box.text += value` and `rows[at] += value`, for a text or a list, once the place is found: the
    /// value is worked out, then the place is read, added to and put back with nothing in between, so
    /// a backend can grow it where it is. It's found, read and written once, whatever's added.
    fn grow_place(
        &mut self,
        (mut place, held): (Place, Type),
        target: &Expr,
        value: &Expr,
        span: Span,
    ) -> Lowered<()> {
        let at = target.span;
        if held != Type::Str {
            let value = self.expr(value)?;
            let value = self.coerce(value, &held, span)?;
            self.indexes_as_read(&mut place, at);
            return self.grow_held(place, value, at, span);
        }
        // `box.text += a + b + c` puts on what `f"{a}{b}{c}"` holds, which makes one text, not two.
        let pieces = self.pieces_added(target, value);
        let mut reads = Reads::default();
        for piece in pieces.as_deref().unwrap_or(std::slice::from_ref(value)) {
            let worked_out = self.expr(piece)?;
            reads.add(self, worked_out);
        }
        let mut values = reads.finish(self, span);
        self.indexes_as_read(&mut place, at);
        // A field's text is read before what's put on it is joined, so a backend can put each part
        // on right where the text grows, with no text made to join them.
        if let ([Step::Field(_)], 2..) = (place.steps.as_slice(), values.len()) {
            let read = self.read_steps(place.local, &place.steps, at)?;
            let Operand::Local(dest) = read else { return Err("a field's text isn't in a local".to_owned()) };
            let rhs = self.joined(values, span);
            self.emit(InstKind::Binary { dest, op: BinOp::Add, lhs: read, rhs }, span);
            return self.store(place.local, &place.steps, Operand::Local(dest), at);
        }
        let only = if values.len() == 1 { values.pop() } else { None };
        let added = only.unwrap_or_else(|| self.joined(values, span));
        self.grow_held(place, added, at, span)
    }

    /// One text made of several, in order.
    fn joined(&mut self, texts: Vec<Operand>, span: Span) -> Operand {
        let dest = self.temporary(Type::Str);
        let parts = texts.into_iter().map(|text| match text {
            Operand::Str(text) => FormatPart::Text(text),
            value => FormatPart::Value { value, spec: None },
        });
        self.emit(InstKind::Format { dest, parts: parts.collect() }, span);
        Operand::Local(dest)
    }

    /// Reads a place, adds to it and puts it back.
    fn grow_held(&mut self, place: Place, added: Operand, at: Span, span: Span) -> Lowered<()> {
        let mut write_backs = Vec::new();
        let grown = self.changeable(place, &mut write_backs, at)?;
        let Operand::Local(dest) = grown else { return Err("what grows isn't in a local".to_owned()) };
        self.emit(InstKind::Binary { dest, op: BinOp::Add, lhs: grown, rhs: added }, span);
        self.write_back(write_backs, at)
    }

    /// The `add` of std's `Counter`, when that's what `prefix` of a place holds.
    fn counters_add(&self, place: &Place, prefix: &[Step]) -> Lowered<Option<String>> {
        let mut ty = self.local_type(place.local);
        for step in prefix {
            ty = self.step_type(&ty, step)?;
        }
        let Type::Named(owner) = &ty else { return Ok(None) };
        let key = format!("{owner}.add");
        // A program's own type of the name is marked apart, with a `'`.
        if self.context.base_key(&key) != "Counter.add" {
            return Ok(None);
        }
        Ok(self.resolve(&key, &[Some(ty.clone())], None).map(|(name, _)| name))
    }

    /// `counter[item] += count` on std's `Counter`, through its `add`, which looks the item up
    /// once where reading the count and writing it back would twice.
    fn add_to_counter(&mut self, place: &Place, add: String, given: Vec<Operand>, span: Span) -> Lowered<()> {
        let counter = place.up_to(place.steps.len().saturating_sub(1));
        let mut write_backs = Vec::new();
        let holder = self.changeable(counter, &mut write_backs, span)?;
        let args = std::iter::once(holder).chain(given).collect();
        self.emit(InstKind::Call { dest: None, function: add, args }, span);
        self.write_back(write_backs, span)
    }

    /// Whether the calls in `value` could change what `place` holds. Only a call given something
    /// by `ref` can change a value, or one on what the place is reached from, as a method taking
    /// `ref self` is, which names it. A `shared` handle on the way to the place is the exception:
    /// any call given it, or given what holds it, can lock it and change it.
    fn calls_could_change(
        &self,
        target: &Expr,
        place: &Place,
        value: &Expr,
        passes_ref: bool,
    ) -> Lowered<bool> {
        if passes_ref || super::root_name(target).is_none_or(|root| super::mentions(value, root)) {
            return Ok(true);
        }
        let mut ty = self.local_type(place.local);
        for step in &place.steps {
            if self.context.is_handle(&ty) {
                return Ok(true);
            }
            ty = self.step_type(&ty, step)?;
        }
        Ok(self.context.is_handle(&ty))
    }

    /// The `for ref` loops around this whose items go back where they came from while a generator
    /// waits at a `yield`, outermost first. Kept beside the list for the wait, an item would have two
    /// owners from then on, and the first change after it would copy the item, and the list too.
    pub(super) fn put_back_to_wait(&mut self, span: Span) -> Lowered<Vec<Leaving>> {
        let waiting: Vec<Leaving> = self
            .leaving
            .iter()
            .filter(|entered| {
                !matches!(entered, Leaving::Unlock { .. } | Leaving::Generator { .. } | Leaving::Rules { .. })
            })
            .cloned()
            .collect();
        for entered in waiting.iter().rev() {
            // A `where` rule waits for the end of the turn, as in any loop.
            match entered {
                Leaving::Item { place, item, index } => {
                    let steps = [place.steps.clone(), vec![Step::Index(index.clone())]].concat();
                    self.store_unruled(place.local, &steps, Operand::Local(*item), span)?;
                }
                Leaving::Place { place, item } => {
                    self.store_unruled(place.local, &place.steps, Operand::Local(*item), span)?;
                }
                _ => self.undo(entered, span)?,
            }
        }
        Ok(waiting)
    }

    /// Reads each item that `put_back_to_wait` put back again.
    pub(super) fn read_after_waiting(&mut self, waiting: &[Leaving], span: Span) -> Lowered<()> {
        for entered in waiting {
            let (root, steps, item) = match entered {
                Leaving::Item { place, item, index } => {
                    (place.local, [place.steps.clone(), vec![Step::Index(index.clone())]].concat(), item)
                }
                Leaving::OwnItem { list, item, at } => (*list, vec![Step::Index(Operand::Local(*at))], item),
                Leaving::Place { place, item } => (place.local, place.steps.clone(), item),
                Leaving::Unlock { .. } | Leaving::Generator { .. } | Leaving::Rules { .. } => continue,
            };
            let (last, before) = steps.split_last().ok_or("a loop's item came from nowhere")?;
            let object = self.read_steps(root, before, span)?;
            match last {
                // Straight into the item, as its loop reads it.
                Step::Index(index)
                    if matches!(
                        crate::type_in(&self.locals, &object),
                        Some(Type::List(_) | Type::Array(..))
                    ) =>
                {
                    self.emit(InstKind::GetIndex { dest: *item, object, index: index.clone() }, span);
                }
                _ => {
                    let value = self.read_steps(root, &steps, span)?;
                    self.emit(InstKind::Copy { dest: *item, value }, span);
                }
            }
        }
        Ok(())
    }

    /// Does what leaving a `for mut` loop or `with` block has to.
    pub(super) fn undo(&mut self, leaving: &Leaving, span: Span) -> Lowered<()> {
        match leaving {
            Leaving::Item { place, item, index } => {
                let mut steps = place.steps.clone();
                steps.push(Step::Index(index.clone()));
                self.store(place.local, &steps, Operand::Local(*item), span)
            }
            Leaving::OwnItem { list, item, at } => {
                self.put(PUT_BACK, (*list, *at), Operand::Local(*item), span);
                Ok(())
            }
            Leaving::Place { place, item } => {
                self.store(place.local, &place.steps, Operand::Local(*item), span)
            }
            Leaving::Rules { item } => {
                let (_, way) = item.steps.split_last().ok_or("a loop's item came from nowhere")?;
                self.check_rules(item.local, way, span)
            }
            Leaving::Unlock { handles } => {
                // A failure leaving a lock to write puts back what the block changed, as a crash
                // does: the last taken first.
                if self.failing_out {
                    for handle in handles.iter().rev() {
                        let args = vec![Operand::Local(*handle)];
                        let name = "lock.roll_back".to_owned();
                        self.emit(InstKind::Builtin { dest: None, name, args, changes: true }, span);
                    }
                }
                let kind = match handles.as_slice() {
                    [handle] => InstKind::Unlock { handle: Operand::Local(*handle) },
                    _ => {
                        InstKind::UnlockAll { handles: handles.iter().copied().map(Operand::Local).collect() }
                    }
                };
                self.emit(kind, span);
                Ok(())
            }
            Leaving::Generator { generator, known, wrap } => {
                // A cleanup's failure leaves from here, through what was entered before the
                // loop, and not through this again.
                let at = self.leaving.iter().position(|entered| {
                    matches!(entered, Leaving::Generator { generator: held, .. } if held == generator)
                });
                let all = self.leaving.clone();
                if let Some(at) = at {
                    self.leaving.truncate(at);
                }
                let let_go = match self.failing_with {
                    Some(failure) => {
                        self.let_go_noting(generator, known.clone(), failure, span);
                        Ok(())
                    }
                    None => self.let_go_now(generator, (known.clone(), wrap.as_deref()), span),
                };
                self.leaving = all;
                let_go
            }
        }
    }

    /// Does what leaving has to for everything entered since there were `depth` of them.
    pub(super) fn undo_since(&mut self, depth: usize, span: Span) -> Lowered<()> {
        let leaving = self.leaving.get(depth..).unwrap_or_default().to_vec();
        for entered in leaving.iter().rev() {
            self.undo(entered, span)?;
        }
        Ok(())
    }

    /// `with value as name:`, or `with a, b as mut x, mut y:`. What it holds is cleaned up when
    /// the block is left, the last one first. The `shared` handles it holds are locked for the
    /// whole block, to write through a `mut` name and otherwise to read.
    pub(super) fn with_block(
        &mut self,
        value: &Expr,
        names: &[WithName],
        body: &[fennec_syntax::Stmt],
        tail: super::Tail,
        span: Span,
    ) -> Lowered<()> {
        let items: Vec<&Expr> = match &value.kind {
            ExprKind::Tuple(items) if names.len() > 1 => items.iter().collect(),
            _ => vec![value],
        };
        let held = items.into_iter().map(|item| self.expr(item)).collect::<Lowered<Vec<_>>>()?;
        self.scopes.push(std::collections::HashMap::new());
        let mut entries = Vec::new();
        let mut locks = Vec::new();
        for (at, held) in held.into_iter().enumerate() {
            let ty = crate::type_in(&self.locals, &held).ok_or("a value has no type")?;
            let resource = match names.get(at) {
                Some(name) => self.declare(&name.name, ty.clone()),
                None => self.temporary(ty.clone()),
            };
            self.emit(InstKind::Copy { dest: resource, value: held }, span);
            if self.context.is_handle(&ty) {
                locks.push((resource, names.get(at).is_some_and(|name| name.is_mut)));
            }
        }
        let kind = match locks.as_slice() {
            [] => None,
            [(handle, write)] => Some(InstKind::Lock { handle: Operand::Local(*handle), write: *write }),
            _ => Some(InstKind::LockAll {
                handles: locks.iter().map(|(handle, write)| (Operand::Local(*handle), *write)).collect(),
            }),
        };
        if let Some(kind) = kind {
            // A `with` can end the program here, and it says so at what it takes.
            self.emit(kind, value.span);
            entries.push(Leaving::Unlock { handles: locks.iter().map(|(handle, _)| *handle).collect() });
        }
        let locked = self.locked.len();
        self.locked.extend(locks.iter().map(|(handle, _)| *handle));
        let depth = self.leaving.len();
        self.leaving.extend(entries);
        let lowered = self.stmts(body, tail);
        let entries = self.leaving.split_off(depth);
        self.locked.truncate(locked);
        self.scopes.pop();
        lowered?;
        if self.is_open() {
            for entry in entries.iter().rev() {
                self.undo(entry, span)?;
            }
        }
        Ok(())
    }

    /// `assert cond`. One that compares two values says what they were when it fails, and one of two
    /// joined with `and` which it was that didn't hold.
    pub(super) fn assert(&mut self, cond: &Expr) -> Lowered<()> {
        if let Some((first, second)) = cond.both_asserted() {
            self.assert(first)?;
            return self.assert(second);
        }
        let span = cond.span;
        if let Some((value, pattern)) = cond.asserted_failure() {
            return self.assert_fails(value, pattern, span);
        }
        let (test, sides) = self.asserted(cond)?;
        let (then, failed) = (self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: test, then, otherwise: failed });
        self.current = failed;
        if let Some((left, right)) = sides {
            let name = if type_asked(cond).is_some() { "assert.is" } else { "assert.sides" }.to_owned();
            self.emit(InstKind::Builtin { dest: None, name, args: vec![left, right], changes: false }, span);
        }
        self.finish(Terminator::Stop {
            message: "this assertion failed".to_owned(),
            span,
            through: Box::default(),
        });
        self.current = then;
        Ok(())
    }

    /// `assert load(text) fails Oops(line=3)`: it fails, with what the pattern matches. If not,
    /// the assertion fails saying what happened instead: what it gave, or what it failed with.
    fn assert_fails(&mut self, value: &Expr, pattern: &fennec_syntax::Pattern, span: Span) -> Lowered<()> {
        let held = self.expr(value)?;
        let Some(Type::Result(ok, error)) = crate::type_in(&self.locals, &held) else {
            return Err("it asserts a failure of something that can't fail".to_owned());
        };
        let failed = self.temporary(Type::Bool);
        self.emit(InstKind::IsErr { dest: failed, value: held.clone() }, span);
        let (failing, gave, mismatched, done) =
            (self.new_block(), self.new_block(), self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(failed), then: failing, otherwise: gave });
        self.current = gave;
        let shown = if *ok == Type::Unit {
            Operand::Str("it gave nothing, and didn't fail".to_owned())
        } else {
            let got = self.temporary(*ok.clone());
            self.emit(InstKind::GetOk { dest: got, value: held.clone() }, span);
            self.said("it gave ", Operand::Local(got), span)
        };
        self.emit(
            InstKind::Builtin {
                dest: None,
                name: "assert.said".to_owned(),
                args: vec![shown],
                changes: false,
            },
            span,
        );
        self.finish(Terminator::Stop {
            message: "this assertion failed".to_owned(),
            span,
            through: Box::default(),
        });
        self.current = failing;
        let why = self.temporary(*error.clone());
        self.emit(InstKind::GetErr { dest: why, value: held }, span);
        self.scopes.push(std::collections::HashMap::new());
        let matched = self.pattern(pattern, &Operand::Local(why), &error, mismatched, span);
        self.scopes.pop();
        matched?;
        self.finish(Terminator::Jump(done));
        self.current = mismatched;
        let shown = self.said("it failed with ", Operand::Local(why), span);
        self.emit(
            InstKind::Builtin {
                dest: None,
                name: "assert.said".to_owned(),
                args: vec![shown],
                changes: false,
            },
            span,
        );
        self.finish(Terminator::Stop {
            message: "this assertion failed".to_owned(),
            span,
            through: Box::default(),
        });
        self.current = done;
        Ok(())
    }

    /// `said` and then a value, as an f-string writes it.
    fn said(&mut self, said: &str, value: Operand, span: Span) -> Operand {
        let dest = self.temporary(Type::Str);
        let parts = vec![FormatPart::Text(said.to_owned()), FormatPart::Value { value, spec: None }];
        self.emit(InstKind::Format { dest, parts }, span);
        Operand::Local(dest)
    }

    /// What an `assert` tests, and the two sides of a comparison.
    fn asserted(&mut self, cond: &Expr) -> Lowered<(Operand, Option<(Operand, Operand)>)> {
        let span = cond.span;
        // A failed assert says what each side was, as printing shows it: a type with its own
        // `def str` writes its text wherever it is in a side, as a `Duration` shows `300ms`, a
        // `Secret` stays hidden, and a `shared` value shows what it holds, not the cell it's in.
        if let ExprKind::Binary { lhs, rhs, .. } = &cond.kind {
            for side in [lhs, rhs] {
                if let Some(held) = self.type_at(side.span) {
                    self.own_texts_within(&held, &mut Vec::new(), side.span)?;
                }
            }
        }
        // `assert not (count > limit)` compares them as much as `assert count > limit` does.
        if let ExprKind::Unary { op: UnaryOp::Not, expr } = &cond.kind
            && let ExprKind::Binary { .. } = &expr.kind
        {
            let (test, sides) = self.asserted(expr)?;
            let flipped = self.temporary(Type::Bool);
            self.emit(InstKind::Unary { dest: flipped, op: UnaryOp::Not, value: test }, span);
            return Ok((Operand::Local(flipped), sides));
        }
        let ExprKind::Binary { op, lhs, rhs } = &cond.kind else { return Ok((self.expr(cond)?, None)) };
        match op {
            BinOp::Is | BinOp::IsNot => {
                let (test, value) = self.is_none_of(*op, lhs, rhs, span)?;
                let right = type_asked(cond).map_or(Operand::None, Operand::Str);
                Ok((test, Some((value, right))))
            }
            BinOp::In | BinOp::NotIn => {
                let (test, item, items) = self.contains_of(*op, lhs, rhs, span)?;
                Ok((test, Some((item, items))))
            }
            BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
                let ty = self.ty(cond)?;
                let left = self.expr(lhs)?;
                let (left, right) = self.both(left, |lowering| lowering.expr(rhs), span)?;
                let test = self.operate(*op, (left.clone(), right.clone()), &ty, span)?;
                Ok((test, Some((left, right))))
            }
            _ => Ok((self.expr(cond)?, None)),
        }
    }

    /// Returns from the function. Every `for mut` loop being left writes its item back
    /// first, and the value given back is what it was before they do.
    pub(super) fn leave(&mut self, value: Option<Operand>, span: Span) -> Lowered<()> {
        let leaving = self.leaving.clone();
        let mut value = value;
        if !leaving.is_empty()
            && let Some(held @ Operand::Local(_)) = &value
        {
            let ty = crate::type_in(&self.locals, held).ok_or("a value has no type")?;
            let dest = self.temporary(ty);
            self.emit(InstKind::Copy { dest, value: held.clone() }, span);
            value = Some(Operand::Local(dest));
        }
        self.undo_since(0, span)?;
        self.finish(Terminator::Return(value));
        Ok(())
    }
}

/// The type `value is int` asks about, as a message shows it, with a `not` before it or without.
fn type_asked(cond: &Expr) -> Option<String> {
    match &cond.kind {
        ExprKind::Unary { op: UnaryOp::Not, expr } => type_asked(expr),
        ExprKind::Binary { op: BinOp::Is | BinOp::IsNot, rhs, .. } => match &rhs.kind {
            ExprKind::Name(name) => {
                Some(fennec_syntax::rename::shown_key(name).replace(fennec_syntax::KIT_MARK, "."))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The names a place's indexes are, as `at` in `rows[at].tags`.
pub(super) fn index_names(place: &Expr) -> Vec<&str> {
    match &place.kind {
        ExprKind::Attr { object, .. } => index_names(object),
        ExprKind::Index { object, index } => {
            let mut names = index_names(object);
            if let ExprKind::Name(name) = &index.kind {
                names.push(name);
            }
            names
        }
        _ => Vec::new(),
    }
}

/// Whether an expression makes a call, and whether one passes something by `ref`.
fn calls_in(value: &Expr) -> (bool, bool) {
    let (mut calls, mut passes_ref) = (false, false);
    fennec_syntax::visit::in_expr(&mut value.clone(), &mut |seen: &mut Expr| {
        if let ExprKind::Call { args, .. } = &seen.kind {
            calls = true;
            passes_ref |= args.iter().any(|arg| arg.is_mut);
        }
    });
    (calls, passes_ref)
}

/// What the step at `at` on the way to a place was read into, and the way on from there.
fn held_at(way: Option<&[LocalId]>, at: usize) -> Option<(LocalId, &[LocalId])> {
    way?.get(at..)?.split_first().map(|(held, way)| (*held, way))
}

fn field_path(steps: &[Step]) -> Vec<String> {
    steps
        .iter()
        .filter_map(|step| match step {
            Step::Field(field) => Some(field.clone()),
            Step::Index(_) | Step::Inside | Step::Member(_) => None,
        })
        .collect()
}
