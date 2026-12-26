//! Assignment, and places: a name, or a path into one, like `world.player.health` or
//! `scores[2]`. Changing a place needs its name to be `mut`.

use fennec_syntax::{BinOp, Diagnostic, Expr, ExprKind, Span, TypeExpr};

use crate::Signature;
use crate::checker::Checker;
use crate::function::{Binding, FnCx, Origin};
use crate::types::{Type, a};

/// The name a place starts at: `world` in `world.player.health`.
pub(crate) fn root(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name),
        ExprKind::Attr { object, optional: false, .. } | ExprKind::Index { object, .. } => root(object),
        _ => None,
    }
}

/// The name a changed place starts at: as `root`, and `groups` in `groups.setdefault(key, [])`,
/// which stands for the dict's value for that key where it's changed.
pub(crate) fn changed_root(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name),
        ExprKind::Attr { object, optional: false, .. } | ExprKind::Index { object, .. } => {
            changed_root(object)
        }
        _ => crate::put_first::put_in(expr).and_then(changed_root),
    }
}

impl FnCx<'_> {
    /// `ref unit = units[at]`: a name for a field or item of something that can change, for
    /// the rest of the block. Its type is the place's.
    pub(crate) fn local_ref(&mut self, name: &str, place: &Expr, at: Span) {
        let stepped = matches!(place.kind, ExprKind::Attr { optional: false, .. } | ExprKind::Index { .. });
        let what = "a `ref` names a field or an item, like `ref unit = units[at]`";
        if root(place) == Some(name) {
            let message = format!("`{name}` is already the name this `ref` reaches through");
            self.error(Diagnostic::new(message, at).with_help("give the `ref` a name of its own"));
        } else if stepped && root(place).is_some() {
            self.mut_place(place, what);
        } else {
            let help = match &place.kind {
                ExprKind::Name(held) => format!("`{held}` is a name already: use it as it is"),
                _ => "name what's held in a mut name, like `ref unit = units[at]`".to_owned(),
            };
            self.error(Diagnostic::new(what, place.span).with_help(help));
        }
        let ty = self.expr(place);
        // The name written is typed too, as the place's, for the typed tree.
        self.record(at, &ty);
        // A `ref` to text written in the source is given only such text (`literal.rs`).
        let ty = if self.holds_literal(place) { Type::LiteralStr } else { ty };
        // Worked out before the name is there, which could be that of one it's from.
        let path = crate::stmt::path(place);
        let also = path.as_ref().map(|path| self.also_at(path)).unwrap_or_default();
        let stands_at = path.into_iter().chain(also).collect();
        self.declare(name, ty, true, at);
        if let Some(binding) = self.binding_mut(name) {
            binding.stands_at = stands_at;
        }
        if let Some(root) = root(place) {
            self.reaches_into(name, root);
        }
        if let Some(stood_for) = crate::loops::place(place) {
            self.names_place(name, &stood_for);
        }
    }

    /// What's left where a `ref` was written in: from here on, `place` is known as the name was. It
    /// holds what reading it here gives, whatever another name for it was known to.
    fn stands_for(&mut self, place: &Expr) {
        let ty = match &place.kind {
            ExprKind::Attr { object, name, optional } => self.read_attr(object, name, *optional, place.span),
            ExprKind::Index { object, index } => self.index(object, index, place.span),
            _ => return,
        };
        self.record(place.span, &ty);
        let ty = if self.holds_literal(place) { Type::LiteralStr } else { ty };
        if let Some(path) = crate::stmt::followed(place) {
            self.declare(&path, ty, true, place.span);
        }
    }

    /// What a statement left for the check alone says of `place`: that it's known from here on as a
    /// name was, or, when it `forgets`, that it holds anything a `written` can be.
    pub(crate) fn known_from_here(&mut self, place: &Expr, written: Option<&TypeExpr>, forgets: bool) {
        if forgets {
            self.anything_from_here(place, written);
        } else {
            self.stands_for(place);
        }
    }

    /// From here on, `place` holds anything a `written` can be, and so does what's in it: a `with`
    /// source's parameter where it's written in, or what it lends, which its call is known to give
    /// less.
    fn anything_from_here(&mut self, place: &Expr, written: Option<&TypeExpr>) {
        let Some(path) = crate::stmt::path(place) else { return };
        if let Some(ty) = written.and_then(|written| self.written_type(written)) {
            self.holds_now(&path, ty, place.span);
        }
        self.forget_under(&path, place.span);
    }

    /// Checks an expression names a place that can change, and forgets what was learned of the
    /// fields in it. `what` explains what's wrong when it isn't a place at all.
    pub(crate) fn mut_place(&mut self, expr: &Expr, what: &str) {
        if let Some(changed) = self.place_to_change(expr, what) {
            self.forget_under(&changed, expr.span);
        }
    }

    /// Checks an expression names a place that can change, and gives the path of what changes.
    fn place_to_change(&mut self, expr: &Expr, what: &str) -> Option<String> {
        if self.template_changed(expr) {
            return None;
        }
        if !matches!(expr.kind, ExprKind::Name(_))
            && let Some(handle) = self.through_shared(expr)
        {
            let message = format!("`{handle}` is `shared`, so change it in one of its methods");
            self.error(Diagnostic::new(message, expr.span).with_help(format!(
                "a `shared` value's methods take its lock: add a `ref self` method that makes the change, or lock it for a block with `lock {handle} as ref locked:`"
            )));
            return None;
        }
        // What `groups.setdefault(key, [])` puts in is changed in the dict.
        match self.put_first(expr) {
            // The call to `setdefault` has said so already where the dict can't change.
            Ok(Some(dict)) if changed_root(dict).is_none() => return None,
            Ok(Some(dict)) => return self.place_to_change(dict, what),
            Ok(None) => {}
            Err(problem) => {
                self.error(problem);
                return None;
            }
        }
        match root(expr) {
            None => {
                self.error(Diagnostic::new(what, expr.span).with_help(
                    "nothing would hold the change: give it a name first, as `mut held = ...`, and change that",
                ));
                None
            }
            Some(name) => {
                let changed = crate::stmt::changed_path(expr).unwrap_or_else(|| name.to_owned());
                if self.changes_constant(name, expr.span) {
                    return Some(changed);
                }
                let shared = self.lookup(name).is_some_and(|(ty, _)| self.checker.program.is_shared(&ty));
                if !shared && self.changed_apart(name, expr.span) {
                    return None;
                }
                if let Some((_, false)) = self.lookup(name) {
                    let mut problem = self.cannot_change(name, expr.span);
                    if let Some(fix) = self.write_it_there(name, expr) {
                        // `mut target` would change a copy, so the change would be lost.
                        problem.hint = None;
                        problem = problem.with_help(fix);
                    }
                    self.error(problem);
                }
                Some(changed)
            }
        }
    }

    /// Reports a place inside a `shared T` reached outside a `lock`, like `scores.best = {}`,
    /// saying whether it was one.
    fn shared_place(&mut self, place: &Expr) -> bool {
        let (ExprKind::Attr { object, .. } | ExprKind::Index { object, .. }) = &place.kind else {
            return false;
        };
        if self.shared_place(object) {
            return true;
        }
        match self.declared_type_of(object) {
            Some(ty) if crate::lock::held(&ty).is_some() => self.outside_lock(object, &ty, place.span),
            _ => false,
        }
    }

    /// The place `value` copies what it gives from, as it's written: `units[at]`, `shop.first`, or
    /// `ages[name]` for `ages.get(name)`.
    fn read_as_copy(&mut self, value: &Expr) -> Option<String> {
        let known = |place: &Expr| root(place).is_some_and(|from| self.lookup(from).is_some());
        match &value.kind {
            ExprKind::Index { .. } | ExprKind::Attr { .. } if known(value) => {
                Some(crate::loops::place_text(value))
            }
            ExprKind::Call { callee, args } => {
                let (ExprKind::Attr { object, name, .. }, [key]) = (&callee.kind, args.as_slice()) else {
                    return None;
                };
                let of_a_dict = name == "get"
                    && known(object)
                    && matches!(self.declared_type_of(object), Some(Type::Dict(..)));
                let key = fennec_syntax::short_index(&key.value).filter(|_| of_a_dict)?;
                Some(format!("{}[{key}]", crate::loops::place_text(object)))
            }
            _ => None,
        }
    }

    /// How to change what `target = units[at]` read from, when `target.health` can't change.
    fn write_it_there(&self, name: &str, expr: &Expr) -> Option<String> {
        if self.origin(name) != Some(Origin::Local) {
            return None;
        }
        let source = self.read_from.get(name)?;
        let rest = crate::loops::place_text(expr);
        let holder = source.split(['[', '.']).next().unwrap_or(source);
        Some(format!(
            "to change `{holder}`: write to `{source}{}`, or name the place with `ref {name} = {source}`",
            rest.strip_prefix(name).unwrap_or_default()
        ))
    }

    /// What `target += value` makes, for either operator. The sum is noted at its target, where it's
    /// lowered, and what's wrong with it is shown over both.
    fn changed_with(
        &mut self,
        op: BinOp,
        (current, target): (&Type, Span),
        (given, value): (&Type, Span),
    ) -> Type {
        let said = self.checker.diagnostics.len();
        let made = self.binary(op, current, given, target, (target, value));
        for wrong in self.checker.diagnostics.iter_mut().skip(said).filter(|wrong| wrong.span == target) {
            wrong.span = target.to(value);
        }
        made
    }

    pub(crate) fn assign(
        &mut self,
        target: &Expr,
        op: Option<BinOp>,
        value: &Expr,
        declare_mut: bool,
        written: Option<&TypeExpr>,
    ) {
        self.note_written(target, value);
        match &target.kind {
            ExprKind::Name(name) => {
                if !declare_mut
                    && self.lookup(name).is_none()
                    && let Some(from) = self.read_as_copy(value)
                {
                    self.read_from.insert(name.clone(), from);
                }
                let ty = match &self.expected_by_name(name, op, value, written) {
                    Some(expected) => self.expr_as(value, expected),
                    None if written.is_some() => self.expr_untyped(value),
                    None => match self.lookup(name).filter(|_| op == Some(BinOp::Add)) {
                        Some((held, _)) => self.added(&held, value),
                        None => self.expr(value),
                    },
                };
                if name.starts_with(&format!("_{}", fennec_syntax::visit::HIDDEN))
                    && matches!(self.checker.settled(&ty), Type::Result(..))
                {
                    self.error(crate::messages::dropped_failure(value.span));
                }
                match written {
                    Some(written) => {
                        self.declare_written(name, written, &ty, (target.span, value.span), declare_mut);
                    }
                    None => {
                        self.assign_name(name, target.span, op.map(|op| (op, value.span)), ty, declare_mut);
                    }
                }
            }
            ExprKind::Tuple(targets) => return self.assign_each(targets, value, declare_mut),
            ExprKind::Index { object, index } if op.is_none() && self.has_set_index(object) => {
                let held = self.set_index(object, index, Given::Value(value));
                self.record(target.span, &held);
            }
            _ if self.shared_place(target) => {
                self.expr(value);
            }
            _ => self.assign_in_place(target, op, value),
        }
        self.lent_kept(target, value);
    }

    /// `a, b = b, a`, for names, fields and items alike: each part is checked against what its
    /// target holds, as it is when it's given alone. The values are worked out before anything
    /// changes, so what's known of a place still holds in them.
    fn assign_each(&mut self, targets: &[Expr], value: &Expr, declare_mut: bool) {
        let written = match &value.kind {
            ExprKind::Tuple(items) if items.len() == targets.len() => Some(items),
            _ => None,
        };
        let parts = if let Some(items) = written {
            self.parts_given(targets, items, value.span)
        } else {
            let ty = self.expr(value);
            self.unpack(&ty, targets.len(), value.span)
        };
        for (at, (target, ty)) in targets.iter().zip(parts).enumerate() {
            let from = written.and_then(|items| items.get(at)).unwrap_or(value);
            self.note_written(target, from);
            match &target.kind {
                ExprKind::Name(name) => {
                    let new = self.lookup(name).is_none();
                    // Only lowering writes these as `mut`: a source's name for what it lends.
                    self.assign_name(name, target.span, None, ty, declare_mut && new);
                    if new {
                        self.unpacked(name);
                    }
                }
                ExprKind::Index { object, index } if self.has_set_index(object) => {
                    let held = self.set_index(object, index, Given::Part(&ty, from.span));
                    self.record(target.span, &held);
                }
                _ if self.shared_place(target) => {}
                _ => {
                    let (held, changed) = self.changed_place(target, false);
                    if !self.checker.fits(&held, &ty) {
                        let held = self.checker.settled(&held);
                        self.mismatched("this", &held, &ty, from.span);
                    }
                    self.given_in_place(target, changed, None, ty);
                }
            }
            self.lent_kept(target, from);
        }
    }

    /// The types of the values written out for several targets, `items`, each worked out as what
    /// goes in its own target: `self.x, self.y = 0, 1` gives two floats where those are.
    fn parts_given(&mut self, targets: &[Expr], items: &[Expr], span: Span) -> Vec<Type> {
        let mut parts = Vec::new();
        for (target, item) in targets.iter().zip(items) {
            let ty = match self.type_taken(target) {
                Some(taken) => self.expr_as(item, &taken),
                None => self.expr(item),
            };
            let nothing = self.needs_a_value("this tuple would hold", item);
            parts.push(if nothing { Type::Unknown } else { self.checker.with_function_types(&ty) });
        }
        self.record(span, &Type::Tuple(parts.clone()));
        parts
    }

    /// The type a target takes, without saying anything about it: `None` for a new name.
    fn type_taken(&mut self, target: &Expr) -> Option<Type> {
        if let ExprKind::Name(name) = &target.kind {
            return self.declared_type(name);
        }
        let report = std::mem::replace(&mut self.report, false);
        let taken = match &target.kind {
            ExprKind::Index { object, .. } if self.has_set_index(object) => {
                let held = self.peek_type(object);
                self.set_index_signature(&held)
                    .and_then(|signature| signature.params.into_iter().nth(2))
                    .map(|param| param.ty)
            }
            _ if self.holds_literal(target) => Some(Type::LiteralStr),
            _ => Some(self.place_type(target)),
        };
        self.report = report;
        taken
    }

    /// Checks a field or an item can change, and gives the type it takes, or for `+=` and so on,
    /// which reads it first, the type it's known to hold. The path of what changes comes with it,
    /// for `given_in_place` once the value's been worked out.
    fn changed_place(&mut self, target: &Expr, read: bool) -> (Type, Option<String>) {
        let changed = self.place_to_change(target, "this can't be assigned to");
        // `order.count += 1` where `order.count` is known not to be None adds to what's there.
        let known =
            self.known_in_place(target).or_else(|| if read { self.checked_field(target) } else { None });
        self.own_indexes_can_write(target);
        self.items_held_fixed(target);
        if known.is_some() {
            // What it's reached through is typed on the way, as `place_type` does below.
            self.expr(target);
        }
        let held = match known {
            Some(known) if read => known,
            Some(_) => self.declared_in_place(target).unwrap_or(Type::Unknown),
            None => self.place_type(target),
        };
        self.record(target.span, &held);
        // An item of a `list[LiteralStr]` takes only text written in the source, as the
        // list does (`literal.rs`), though reading it gives a `str`.
        let held = if self.holds_literal(target) { Type::LiteralStr } else { held };
        (held, changed)
    }

    /// `place = value` and `place += value`, for a field or an item.
    fn assign_in_place(&mut self, target: &Expr, op: Option<BinOp>, value: &Expr) {
        let mark = self.ended.len();
        let (current, changed) = self.changed_place(target, op.is_some());
        let adds_literal = op == Some(BinOp::Add) && matches!(current, Type::LiteralStr);
        // `small += 1`: a number literal takes the size of what it changes.
        let sized = crate::expect::sizes_literals(&current) && crate::expect::number_literal(value);
        // `velocity *= 2.0`: one taken by a type's own operator takes the size it takes.
        let takes = match op {
            Some(op) if crate::expect::number_literal(value) => self.operator_takes_sized(op, &current),
            _ => None,
        };
        let mut ty = if let Some(takes) = takes {
            self.expr_as(value, &takes)
        } else if op.is_none() || adds_literal || sized {
            self.expr_as(value, &current)
        } else if op == Some(BinOp::Add) {
            self.added(&current, value)
        } else {
            self.expr(value)
        };
        if let Some(op) = op {
            ty = self.changed_with(op, (&current, target.span), (&ty, value.span));
        }
        if !self.checker.fits(&current, &ty) {
            let current = self.checker.settled(&current);
            self.mismatched("this", &current, &ty, value.span);
        }
        self.ended_on_the_way(target, op.is_some(), mark);
        self.given_in_place(target, changed, op, ty);
    }

    /// Refuses a place written through what a check showed, as `holder.shape.size` is where
    /// `holder.shape` was checked to be a `Round`, when its index or what's given to it, worked out
    /// since `mark`, may have put something else there: `holder.shape.size += holder.turn()`. The
    /// place itself matters too when it's `read` first.
    fn ended_on_the_way(&mut self, target: &Expr, read: bool, mark: usize) {
        if self.ended.len() == mark {
            return;
        }
        let mut place = if read { Some(target) } else { held_by(target) };
        while let Some(at) = place {
            let changed = crate::stmt::path(at).and_then(|path| Some((self.ended_at(&path, mark)?, path)));
            if let Some((changed, path)) = changed {
                self.error(
                    Diagnostic::new(
                        format!("`{path}` might have changed by the time this is assigned to"),
                        at.span,
                    )
                    .with_help(format!(
                        "what the note points at might have changed it: work that out on a line of its own first, as `given = ...`, and check `{path}` after it"
                    ))
                    .also_at_the(fennec_syntax::Also::Changed, changed),
                );
                return;
            }
            place = held_by(at);
        }
    }

    /// What a field a check has shown isn't None holds there.
    fn checked_field(&mut self, place: &Expr) -> Option<Type> {
        let (held, _) = self.lookup(&crate::stmt::path(place)?)?;
        let ExprKind::Attr { object, .. } = &place.kind else { return None };
        let owner = self.expr(object);
        (!self.checker.settled(&held).maybe_none() && !self.checker.settled(&owner).maybe_none())
            .then_some(held)
    }

    /// What a place a name stood for was declared to hold, when it's followed.
    fn declared_in_place(&mut self, place: &Expr) -> Option<Type> {
        crate::stmt::followed(place).and_then(|path| self.declared_type(&path))
    }

    /// Forgets what was learned of a place now that it's been given a value, and records what one a
    /// name stood for holds, as `give` does a name. What's given was worked out before the place
    /// changed, so it could still read what was learned of it, as
    /// `order.buyer = Buyer(order.buyer.name)` does.
    fn given_in_place(&mut self, target: &Expr, changed: Option<String>, op: Option<BinOp>, ty: Type) {
        match changed {
            Some(changed) if op.is_none() && crate::stmt::path(target).as_deref() == Some(&changed) => {
                self.forget_from(&changed, target.span);
            }
            Some(changed) => self.forget_under(&changed, target.span),
            None => {}
        }
        self.track_place(target);
        if let (Some(path), Some(declared)) = (crate::stmt::path(target), self.declared_in_place(target)) {
            let held = self.checker.held_as(&declared, ty);
            self.holds_now(&path, held, target.span);
        }
    }

    /// The type what's given to a name is checked against: its written type, or what it holds
    /// where that's what decides, as a literal's size does.
    fn expected_by_name(
        &mut self,
        name: &str,
        op: Option<BinOp>,
        value: &Expr,
        written: Option<&TypeExpr>,
    ) -> Option<Type> {
        let expected = match written {
            Some(written) => self.written_type(written),
            None if op.is_none() => self.declared_type(name),
            // `query += " where id = 1"` keeps a `LiteralStr` one when what's added is.
            None if op == Some(BinOp::Add) => self
                .declared_type(name)
                .filter(|ty| matches!(ty, Type::LiteralStr) || crate::expect::sizes_literals(ty)),
            // `small -= 1`: a number literal takes the size of what it changes.
            None => self.declared_type(name).filter(crate::expect::sizes_literals),
        };
        // `velocity *= 2.0`: one taken by a type's own operator takes the size it takes.
        match (op, expected) {
            (Some(op), None) if crate::expect::number_literal(value) => {
                self.lookup(name).and_then(|(current, _)| self.operator_takes_sized(op, &current))
            }
            (_, expected) => expected,
        }
    }

    /// The type a field or item holds, as declared: not narrowed by a check for None.
    fn place_type(&mut self, target: &Expr) -> Type {
        match &target.kind {
            ExprKind::Attr { object, name, optional: false } => {
                let ty = self.expr(object);
                if self.checker.settled(&ty).maybe_none()
                    && let Some(problem) = self.changed_since_checked(object, target.span)
                {
                    self.error(problem);
                    return Type::Unknown;
                }
                if self.checker.settled(&ty).maybe_none() {
                    self.error(crate::messages::missing_place(object, target.span));
                    return Type::Unknown;
                }
                if self.outside_lock(object, &ty, target.span) {
                    return Type::Unknown;
                }
                self.field_of(&ty, name, false, target.span)
            }
            _ => self.expr(target),
        }
    }

    /// `name: type = value`, which declares a name with its type written.
    fn declare_written(
        &mut self,
        name: &str,
        written: &TypeExpr,
        ty: &Type,
        spans: (Span, Span),
        is_mut: bool,
    ) {
        let (at, value) = spans;
        if self.changes_constant(name, at) {
            return;
        }
        if self.lookup(name).is_some() {
            self.error(
                Diagnostic::new(format!("`{name}` already exists"), at)
                    .with_help(format!("to change it, write `{name} = ...` without its type")),
            );
            return;
        }
        let declared = self.resolve(written);
        let fits = self.checker.fits(&declared, ty);
        if !fits {
            self.mismatched(&format!("`{name}`"), &declared, ty, value);
        }
        // A type that was refused says nothing of what the name holds, and nor does its value. Nor
        // does a value that was: what reads the name after this takes it to hold what it says.
        let ty = match declared {
            Type::Unknown => Type::Unknown,
            _ if !fits => declared.clone(),
            _ => self.checker.held_as(&declared, ty.clone()),
        };
        let binding = Binding {
            name: name.to_owned(),
            ty: ty.clone(),
            declared,
            is_mut,
            origin: Origin::Local,
            mut_at: Some(at.start),
            to_every: false,
            param_of: None,
            stands_at: Vec::new(),
            arrow: None,
            alias: None,
            generator: None,
            in_case: false,
        };
        self.declare_with(binding, at);
        self.record(at, &self.checker.settled(&ty));
    }

    /// Gives a name a value of type `ty`, through an operator, as `total += count` does, with where
    /// the value is.
    fn assign_name(
        &mut self,
        name: &str,
        span: Span,
        op: Option<(BinOp, Span)>,
        ty: Type,
        declare_mut: bool,
    ) {
        if self.changes_constant(name, span) {
            return;
        }
        // A lock's own handle, as a lowered `lock` names one, can't name anything else. A name a
        // written `lock ... as ref` gives takes `=` and `+=` as a `ref` parameter does, changing
        // what the lock holds, so a `shared int` can be counted; one locked to read isn't `ref`.
        let handle = self.lookup(name).is_some_and(|(held, _)| {
            let held = self.checker.settled(&held);
            self.checker.program.takes_lock(&held)
        });
        if !declare_mut && handle && self.origin(name) == Some(Origin::Locked) {
            self.error(
                Diagnostic::new(
                    format!("`{name}` names what this `lock` holds, so it can't name anything else"),
                    span,
                )
                .with_help("give the other value a name of its own"),
            );
            return;
        }
        if !declare_mut && self.changed_apart(name, span) {
            return;
        }
        let existing = self.lookup(name);
        match (existing, op) {
            (Some((_, changes)), _) if declare_mut => self.declared_again(name, changes, span),
            (None, Some(_)) => {
                let help = format!("make it on a line above this one, as `mut {name} = ...`");
                self.error(Diagnostic::new(format!("`{name}` doesn't exist yet"), span).with_help(help));
            }
            (None, None) => self.declare_assigned(name, ty.clone(), declare_mut, span),
            (Some((_, false)), _) => self.error(self.cannot_change(name, span)),
            (Some((current, true)), Some((op, value))) => {
                let ty = self.changed_with(op, (&current, span), (&ty, value));
                self.give(name, ty, span);
            }
            (Some(_), None) => self.give(name, ty.clone(), span),
        }
        let held = self.lookup(name).map_or(ty, |(held, _)| held);
        self.record(span, &held);
        self.forget_under(name, span);
    }

    /// Refuses a second `mut {name}`, where the first one `changes` or doesn't: as `mut unit = unit`,
    /// which is how to change your own copy of a parameter where a name can be declared again. The
    /// lines after it that change it as they mean to say nothing more.
    fn declared_again(&mut self, name: &str, changes: bool, span: Span) {
        let help = if changes {
            format!("to change it, write `{name} = ...` without `mut`")
        } else if self.origin(name) == Some(Origin::Local) {
            format!("write `mut` where `{name}` is first given a value, and `{name} = ...` here")
        } else {
            format!("give your own copy another name, as `mut changed = {name}`, and use that from here on")
        };
        self.error(Diagnostic::new(format!("`{name}` already exists"), span).with_help(help));
        if let Some(binding) = self.binding_mut(name) {
            binding.is_mut = true;
        }
    }

    /// Gives an existing name a new value, which has to fit the type it was declared with.
    fn give(&mut self, name: &str, ty: Type, span: Span) {
        let declared = self.declared_type(name).unwrap_or(Type::Unknown);
        if !self.checker.fits(&declared, &ty) {
            if matches!(ty, Type::Result(..)) {
                self.error(crate::messages::unhandled_result(span));
                return;
            }
            if self.holds_refused_items(&ty) {
                return;
            }
            let declared = self.checker.settled(&declared);
            let ty = self.checker.with_function_types(&ty);
            let first = crate::messages::member_said_first(&declared, &ty);
            self.error(
                Diagnostic::new(
                    format!("`{name}` holds {}, so it can't be given {}", a(&declared), a(&ty)),
                    span,
                )
                .with_help(if matches!(declared, Type::LiteralStr) {
                    crate::messages::LITERAL_HELP.to_owned()
                } else if let Some(first) = first {
                    first
                } else if let Some(conversion) = crate::messages::conversion(&declared, &ty) {
                    format!(
                        "a name keeps one type: convert it, as `{conversion}`, or use a new name for {}",
                        a(&ty)
                    )
                } else {
                    format!("a name keeps one type: use a new name for {}", a(&ty))
                }),
            );
            return;
        }
        let ty = self.checker.held_as(&declared, ty);
        self.holds_now(name, ty, span);
    }

    /// Changing a place through a type's own `def []` writes the item back with its `def []=`,
    /// so the type needs one.
    fn own_indexes_can_write(&mut self, place: &Expr) {
        let (ExprKind::Attr { object, .. } | ExprKind::Index { object, .. }) = &place.kind else { return };
        self.own_indexes_can_write(object);
        if !matches!(place.kind, ExprKind::Index { .. }) {
            return;
        }
        let ty = self.peek_type(object);
        if let Some(name) = ty.type_name().filter(|name| self.checker.program.method(name, "[]").is_some())
            && self.checker.program.method(name, "[]=").is_none()
            && self.checker.program.method(name, "[]mut").is_none()
        {
            let message = format!("`{name}` has a `def []` but no `def []=`, so its items can't be changed");
            let help = format!(
                "define the `ref` form, `def [](ref self, i: int)`, or `def []=(ref self, index: ..., value: ...)` for `{name}`"
            );
            self.error(Diagnostic::new(message, place.span).with_help(help));
        }
    }

    /// A `str` and `bytes` are values whose items can't be changed in place, as `text[0] = "x"`:
    /// what's said shows the new value to give the name instead. A tuple's item changes at a
    /// position written as a number, and what an item holds can change, as `pair[0].x = 5`.
    fn items_held_fixed(&mut self, place: &Expr) {
        let ExprKind::Index { object, index } = &place.kind else { return };
        let ty = self.peek_type(object);
        let holder = crate::loops::place_text(object);
        let (message, help) = match self.checker.settled(&ty) {
            Type::Str | Type::LiteralStr => (
                "a `str` can't be changed in place".to_owned(),
                format!("make a new one and give it to `{holder}`, as `{holder} = \"x\" + {holder}[1:]`"),
            ),
            Type::Bytes => (
                "`bytes` can't be changed in place".to_owned(),
                format!(
                    "change a list of its numbers, `numbers = list({holder})`, and make `bytes(numbers)` of it"
                ),
            ),
            // A tuple's item changes in place at a position written as a number, as `pair[1] = 5`,
            // where its type is known: only one worked out as the program runs is refused.
            Type::Tuple(_) if matches!(index.kind, ExprKind::Int(_)) => return,
            Type::Tuple(_) => (
                "a tuple's item is changed only at a position written as a number".to_owned(),
                format!(
                    "write the position out, as `{holder}[1] = ...`, or make a new tuple and give it to `{holder}`"
                ),
            ),
            _ => return,
        };
        self.error(Diagnostic::new(message, place.span).with_help(help));
    }

    /// Whether `object[...] = value` calls the object's own `def []=`.
    fn has_set_index(&mut self, object: &Expr) -> bool {
        let ty = self.peek_type(object);
        ty.type_name().is_some_and(|name| self.checker.program.method(name, "[]=").is_some())
    }

    /// `grid[at] = value` on a type with its own `def []=`. Returns the type of the value it
    /// takes.
    fn set_index(&mut self, object: &Expr, index: &Expr, given: Given<'_>) -> Type {
        let mark = self.ended.len();
        let ty = self.expr(object);
        let Some(signature) = self.set_index_signature(&ty) else { return Type::Unknown };
        if let Some((key, _)) = ty.type_name().and_then(|name| self.checker.program.method(name, "[]=")) {
            self.note_lock_call(&key, "[]=", index.span);
        }
        if signature.params.first().is_some_and(|param| param.is_mut) {
            self.mut_place(object, "`[]=` changes its value, so call it on something held in a mut name");
        }
        let args = [(Given::Value(index), signature.params.get(1)), (given, signature.params.get(2))];
        for (arg, param) in args {
            let (actual, span) = match arg {
                Given::Value(value) => (self.expr_where(value, param.map(|param| &param.ty)), value.span),
                Given::Part(ty, span) => (ty.clone(), span),
            };
            if let Some(param) = param {
                self.check_arg(param, &actual, span);
            }
        }
        self.ended_on_the_way(object, true, mark);
        signature.params.get(2).map_or(Type::Unknown, |param| param.ty.clone())
    }

    /// What the `def []=` of a type takes, when it has one.
    fn set_index_signature(&mut self, ty: &Type) -> Option<Signature> {
        let (key, _) = self.checker.program.method(ty.type_name()?, "[]=")?;
        self.method_signature(ty, &key)
    }
}

/// What a field or an item is read from.
fn held_by(place: &Expr) -> Option<&Expr> {
    match &place.kind {
        ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } => Some(object),
        _ => None,
    }
}

/// What goes in a place: a value on its own, or the part of one that several places share, by its
/// type and where it's written.
enum Given<'g> {
    Value(&'g Expr),
    Part(&'g Type, Span),
}

impl Checker {
    /// What a name declared as `declared` holds once it's given a value of type `ty`: that type,
    /// which can be narrower, as `int` for an `int?` given `5`, except for a function. One whose
    /// type differs from a function type it's given where, as one giving back `str` where
    /// `(int) -> str?` goes, is made to give back what that says, so the name holds that type:
    /// what it holds can't be read back as the narrower function. An optional of an optional,
    /// `int??`, given an `int?` that might be `None` holds an `int??` (#2465): read as the `int?`
    /// it was given, the `None` inside would be the `None` of the name itself. So does one given
    /// a `None`, which may be an `int?` a check has shown holds nothing: the `None` inside, not
    /// the word `None` (#2830). A collection holds
    /// the items its declared type says, as `list[list[int]?]` given a comprehension making
    /// `list[list[int]]`: narrower items would refuse the `None` it can still be given. A tuple
    /// holds what a name for each of its items would.
    ///
    /// A name whose own type was refused is still of it, whatever it's given.
    pub(crate) fn held_as(&mut self, declared: &Type, ty: Type) -> Type {
        if self.settled(declared) == Type::Unknown {
            return declared.clone();
        }
        if let Type::Optional(inner) = self.settled(declared)
            && self.settled(&inner).maybe_none()
            && matches!(self.settled(&ty), Type::Optional(_) | Type::None)
        {
            return declared.clone();
        }
        // An `(int | str)?` given an `int?` might hold nothing still, so nothing's known of it. Nor is
        // it of a `list[int?]?` given a `list[int]?`, or an `(int, str?)?` given an `(int, str)?`.
        if let Type::Optional(inner) = self.settled(declared)
            && let Type::Optional(given) = self.settled(&ty)
            && !matches!(*given, Type::LiteralStr)
            && self.settled(&inner) != self.settled(&given)
        {
            return declared.clone();
        }
        let wanted = self.settled(declared);
        let given = self.settled(&ty);
        if let (Type::Tuple(wanted), Type::Tuple(given)) = (wanted.without_none(), &given)
            && wanted.len() == given.len()
        {
            let items = wanted.iter().zip(given).map(|(wanted, given)| self.held_as(wanted, given.clone()));
            return Type::Tuple(items.collect());
        }
        if holds_items(&wanted.without_none()) && holds_items(&given) && wanted.without_none() != given {
            return if matches!(wanted, Type::Optional(_)) {
                wanted.without_none()
            } else {
                declared.clone()
            };
        }
        let Type::Arrow(..) = self.settled(declared) else { return ty };
        let given = match self.settled(&ty) {
            Type::Function(key) => match self.signature(&key) {
                Some(signature) => {
                    let params = signature.params.iter().map(|param| param.ty.clone()).collect();
                    Type::Arrow(params, Box::new(signature.returns))
                }
                None => return ty,
            },
            other => other,
        };
        if self.settled(&given) == self.settled(declared) { ty } else { declared.clone() }
    }
}

/// A type whose items can be changed in place: a list, buffer, array, set or dict, or a generic
/// type of the program's own.
fn holds_items(ty: &Type) -> bool {
    matches!(ty, Type::List(_) | Type::Array(..) | Type::Set(_) | Type::Dict(..) | Type::Generic(..))
}
