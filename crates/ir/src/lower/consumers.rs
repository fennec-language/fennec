//! What uses a generator written right inside it, as a loop with nothing collected: `sum`,
//! `any` and `all`. Over a stage, the loop fuses like any other.

use std::collections::HashMap;

use fennec_check::Type;
use fennec_syntax::{Arg, BinOp, CompKind, Expr, ExprKind, Span, Stmt, StmtKind};

use super::lists::HeldZip;
use super::{Lowered, Lowering, Tail};
use crate::{InstKind, LocalId, Operand};

/// A generator written in place, in its parts.
struct Written<'e> {
    elem: &'e Expr,
    names: &'e [String],
    iter: &'e Expr,
    cond: Option<&'e Expr>,
}

fn written(value: &Expr) -> Option<Written<'_>> {
    let ExprKind::Comprehension { kind: CompKind::Generator, elem, names, iter, cond, .. } = &value.kind
    else {
        return None;
    };
    Some(Written { elem, names, iter, cond: cond.as_deref() })
}

fn stmt(kind: StmtKind, span: Span) -> Stmt {
    Stmt { kind, span }
}

fn name_at(name: &str, span: Span) -> Expr {
    Expr { kind: ExprKind::Name(name.to_owned()), span }
}

/// `name = value`, for a name made here, whose span says so by matching its value's.
fn binding(name: &str, value: Expr, span: Span) -> Stmt {
    let target = name_at(name, value.span);
    stmt(StmtKind::Assign { target, op: None, value, declare_mut: true, ty: None }, span)
}

fn setting(name: &str, to: bool, span: Span) -> Stmt {
    let value = Expr { kind: ExprKind::Bool(to), span };
    let target = name_at(name, span);
    let kind = StmtKind::Assign { target, op: None, value, declare_mut: false, ty: None };
    stmt(kind, span)
}

/// The items a generator, or a type with an `iter` of its own, gives, collected in a list.
pub(super) fn collected(items: &Expr) -> Expr {
    let span = items.span;
    let kind = if let ExprKind::Comprehension { kind: CompKind::Generator, elem, names, iter, cond, .. } =
        &items.kind
    {
        ExprKind::Comprehension {
            kind: CompKind::List,
            elem: elem.clone(),
            value: None,
            names: names.clone(),
            iter: iter.clone(),
            cond: cond.clone(),
        }
    } else {
        let item = format!("\0item{}", span.start);
        let read = name_at(&item, Span { start: span.start, end: span.start });
        ExprKind::Comprehension {
            kind: CompKind::List,
            elem: Box::new(read),
            value: None,
            names: vec![item],
            iter: Box::new(items.clone()),
            cond: None,
        }
    };
    Expr { kind, span }
}

impl Lowering<'_> {
    /// `sum`, `any` or `all` of a generator written in place, if this is one.
    pub(super) fn consumer(&mut self, expr: &Expr, callee: &Expr, args: &[Arg]) -> Lowered<Option<Operand>> {
        let ExprKind::Name(name) = &callee.kind else { return Ok(None) };
        if self.lookup(name).is_some() || self.own_function(name) {
            return Ok(None);
        }
        let Some(Arg { name: None, is_mut: false, value }) = args.first() else { return Ok(None) };
        match (name.as_str(), args) {
            // Of a type with an `iter` of its own, as a `Deque`, each gives a list: `collected_args`.
            ("enumerate" | "zip", _) if !matches!(self.type_at(expr.span), Some(Type::Iterator(..))) => {
                return Ok(None);
            }
            ("enumerate", [_]) if self.gives_items(value) => {
                return self.enumerated_generator(expr, value).map(Some);
            }
            ("zip", [_, second]) if self.gives_items(value) || self.gives_items(&second.value) => {
                return self.zipped_generator(expr, value, &second.value).map(Some);
            }
            _ => {}
        }
        // A generator kept somewhere is gone through like one written here.
        let item = format!("\0item{}", value.span.start);
        let names = [item.clone()];
        // Read where no name of the program starts: empty, at the end of what's gone through,
        // which a `)` or `,` follows. A lowered `lock` reads its handle empty at its name's start,
        // so `sum(entries.values())` under `lock scores as entries:` read its item as that handle
        // when this was at the start (#2988).
        let read = name_at(&item, Span { start: value.span.end, end: value.span.end });
        let parts = match written(value) {
            Some(parts) => parts,
            None if self.gives_items(value)
                || self.is_a_table(value)
                || (name == "sum" && (self.adds_its_own_way(value) || self.is_a_view(value))) =>
            {
                Written { elem: &read, names: &names, iter: value, cond: None }
            }
            None => return Ok(None),
        };
        // A sum, its start written or the `0.0` the checker writes in for floats.
        let summed = name == "sum"
            && matches!(args, [_] | [_, Arg { is_mut: false, .. }])
            && args.get(1).is_none_or(|start| start.name.as_deref().is_none_or(|named| named == "start"));
        if summed {
            self.scopes.push(HashMap::new());
            let added = self.adding_up(expr, &parts, args.get(1).map(|start| &start.value));
            self.scopes.pop();
            return added;
        }
        match (name.as_str(), args) {
            ("any" | "all", [_]) => self.deciding(name == "any", &parts, expr.span).map(Some),
            _ => Ok(None),
        }
    }

    /// Whether this is a dict's or a `Table`'s `values()` or `keys()`, which a loop goes through
    /// where they are, so a `sum` of one is that loop rather than a list made to add up.
    fn is_a_view(&self, value: &Expr) -> bool {
        let ExprKind::Call { callee, args } = &value.kind else { return false };
        let ExprKind::Attr { object, name, optional: false } = &callee.kind else { return false };
        args.is_empty()
            && matches!(name.as_str(), "values" | "keys")
            && matches!(self.type_at(object.span), Some(Type::Dict(..) | Type::Table(_)))
    }

    /// Whether this holds what `+` on isn't an int's or a float's, as a list, a set or a tuple of
    /// texts does, and a text.
    fn adds_its_own_way(&self, value: &Expr) -> bool {
        let item = match self.type_at(value.span) {
            Some(Type::List(item) | Type::Set(item) | Type::Dict(item, _) | Type::Array(item, _)) => *item,
            Some(Type::Tuple(items)) => match items.into_iter().next() {
                Some(first) => first,
                None => return false,
            },
            Some(Type::Str) => return true,
            _ => return false,
        };
        !matches!(item, Type::Int | Type::Float)
    }

    /// Whether what's written gives a generator, or is a type with an `iter` of its own, which a
    /// `for` loop goes through the same way: `list(queue)` is the list of what `queue.iter()` gives.
    fn gives_items(&self, value: &Expr) -> bool {
        match self.type_at(value.span) {
            Some(Type::Iterator(..)) => true,
            Some(ty) => self.own_iter_items(&ty).is_some(),
            None => false,
        }
    }

    fn is_a_table(&self, value: &Expr) -> bool {
        matches!(self.type_at(value.span), Some(Type::Table(_)))
    }

    /// What a type's own `iter` gives, when it has one that's a generator.
    pub(super) fn own_iter_items(&self, ty: &Type) -> Option<Type> {
        let Type::Named(name) = ty else { return None };
        let (_, Type::Iterator(item, _)) = self.own_iter(name)? else { return None };
        Some(*item)
    }

    /// A type's own `iter`, when it has one, by the name to call it by, and what it gives.
    pub(super) fn own_iter(&self, name: &str) -> Option<(String, Type)> {
        let given = [Some(Type::Named(name.to_owned()))];
        let (function, found) = self.resolve(&format!("{name}.iter"), &given, None)?;
        Some((function, found.returns))
    }

    /// The arguments for what uses every item of a generator and works on a list: the
    /// generator's items, collected right here.
    pub(super) fn collected_args(&self, callee: &Expr, args: &[Arg]) -> Option<Vec<Arg>> {
        let takes_all = match &callee.kind {
            ExprKind::Name(name) => {
                self.lookup(name).is_none()
                    && !self.own_function(name)
                    && matches!(
                        name.as_str(),
                        "min"
                            | "max"
                            | "sorted"
                            | "list"
                            | "set"
                            | "dict"
                            | "reversed"
                            | "enumerate"
                            | "zip"
                            | "parallel"
                    )
            }
            ExprKind::Attr { name, .. } => name == "join",
            _ => false,
        };
        if !takes_all {
            return None;
        }
        let named =
            |wanted: &[&str]| matches!(&callee.kind, ExprKind::Name(name) if wanted.contains(&name.as_str()));
        let through = match args.iter().filter(|arg| arg.name.is_none()).count() {
            _ if named(&["zip"]) => 2,
            // `max(one, two)` compares the two, whatever a loop over one of them would go through.
            2.. if named(&["max", "min"]) => return None,
            _ => 1,
        };
        let mut rewritten = args.to_vec();
        let mut any = false;
        for slot in rewritten.iter_mut().take(through) {
            // A `Table` gives its items in slots, which nothing but a loop goes through.
            let in_slots = self.is_a_table(&slot.value)
                && !matches!(&callee.kind, ExprKind::Name(name) if name == "parallel");
            if !slot.is_mut && (in_slots || self.gives_items(&slot.value)) {
                slot.value = collected(&slot.value);
                any = true;
            }
        }
        any.then_some(rewritten)
    }

    /// `sum` of what `parts` goes over, from `start`, in a scope of its own.
    fn adding_up(
        &mut self,
        expr: &Expr,
        parts: &Written<'_>,
        start: Option<&Expr>,
    ) -> Lowered<Option<Operand>> {
        let reads: Vec<&Expr> = [Some(parts.elem), parts.cond].into_iter().flatten().collect();
        let held = match start {
            Some(start) => self.held_before(parts.iter, start, (&reads, parts.names))?,
            None => None,
        };
        let (iter, start) = match &held {
            Some((iter, start)) => (iter, Some(start)),
            None => (parts.iter, start),
        };
        let parts = Written { iter, ..*parts };
        // Over `parallel(xs)`, when the backend runs it on threads.
        let made = super::collections::Parts { elem: parts.elem, value: None, cond: parts.cond };
        let gives = super::parallel::Gives::Sum(start);
        if let Some(outlined) = self.parallel_value(expr, (made, parts.names, iter), gives) {
            return outlined.map(Some);
        }
        self.summing(expr, &parts, start)
    }

    fn summing(
        &mut self,
        expr: &Expr,
        parts: &Written<'_>,
        start: Option<&Expr>,
    ) -> Lowered<Option<Operand>> {
        let ty = self.ty(expr)?;
        // Anything but a number has its start written.
        if !matches!(ty, Type::Int | Type::Float) && start.is_none() {
            return Ok(None);
        }
        let span = Span { start: expr.span.start, end: expr.span.start };
        let total = format!("\0sum{}", expr.span.start);
        let first = start.map_or_else(
            || Expr { kind: if ty == Type::Float { ExprKind::Float(0.0) } else { ExprKind::Int(0) }, span },
            Expr::clone,
        );
        if ty == Type::Float {
            return self.summing_floats(&total, first, parts, expr.span).map(Some);
        }
        let target = name_at(&total, expr.span);
        let add = StmtKind::Assign {
            target,
            op: Some(BinOp::Add),
            value: parts.elem.clone(),
            declare_mut: false,
            ty: None,
        };
        let body = with_condition(parts.cond, vec![stmt(add, expr.span)], expr.span);
        // A sum of sized numbers is held at their size from its start, a number written out.
        if matches!(ty, Type::Sized(_)) {
            let value = self.expr(&first)?;
            let value = self.coerce(value, &ty, span)?;
            let held = self.declare(&total, ty);
            self.emit(InstKind::Copy { dest: held, value }, span);
            let looped =
                StmtKind::For { names: parts.names.to_vec(), is_mut: false, iter: parts.iter.clone(), body };
            self.stmts(&[stmt(looped, expr.span)], Tail::Drop)?;
            return Ok(Some(Operand::Local(held)));
        }
        self.looping_for_value(&total, first, parts, body, expr.span).map(Some)
    }

    /// A list of floats made here, added up as a `sum` of it written out adds them.
    pub(super) fn floats_added_up(
        &mut self,
        list: LocalId,
        start: Option<&Expr>,
        at: Span,
    ) -> Lowered<Operand> {
        // What's written here is typed from places of its own, inside `sum` itself, past those
        // `summing_unrolled` writes at.
        let place = |by: u32| Span { start: at.start + by, end: at.start + by };
        let (listed, item) = (format!("\0summed{}", at.start), format!("\0item{}", at.start));
        let start = start.cloned().unwrap_or(Expr { kind: ExprKind::Float(0.0), span: place(0) });
        let (over, each, names) = (name_at(&listed, place(3)), name_at(&item, place(2)), [item.clone()]);
        let held = Type::List(Box::new(Type::Float));
        let before = self.retyped.len();
        self.retyped.push((over.span, held.clone()));
        self.retyped.push((each.span, Type::Float));
        let dest = self.declare(&listed, held);
        self.emit(InstKind::Copy { dest, value: Operand::Local(list) }, at);
        let parts = Written { elem: &each, names: &names, iter: &over, cond: None };
        let added = self.summing_floats(&format!("\0sum{}", at.start), start, &parts, at);
        self.retyped.truncate(before);
        added
    }

    /// A sum of floats, in the fixed order `fennec_syntax::fixed_sum` writes, so it's the same
    /// whatever the items are and wherever it runs.
    fn summing_floats(
        &mut self,
        total: &str,
        start: Expr,
        parts: &Written<'_>,
        at: Span,
    ) -> Lowered<Operand> {
        // What's written compares only ints, at a place of its own: the end of the call.
        let compared = Span { start: at.end, end: at.end };
        if let Some(unrolled) = self.summing_unrolled(total, &start, parts, at) {
            return unrolled;
        }
        let point = Span { start: at.start, end: at.start };
        let places = fennec_syntax::fixed_sum::Places {
            at: point,
            compared,
            counted: point,
            item: point,
            second: point,
        };
        let written = fennec_syntax::fixed_sum::fixed_sum(total, start, parts.elem, places);
        let body = with_condition(parts.cond, written.each, at);
        let looped =
            StmtKind::For { names: parts.names.to_vec(), is_mut: false, iter: parts.iter.clone(), body };
        let mut all = written.setup;
        all.push(stmt(looped, at));
        all.extend(written.finish);
        self.retyped.push((compared, Type::Bool));
        let done = self.stmts(&all, Tail::Drop);
        self.retyped.pop();
        done?;
        let local = self.lookup(total).ok_or("a sum lost its value")?;
        Ok(Operand::Local(local))
    }

    /// A float sum with no `if`, over a `range` counting up by one, a list or a `zip` of two,
    /// written out eight items a round, so each of the eight totals adds without waiting on the
    /// others.
    fn summing_unrolled(
        &mut self,
        total: &str,
        start: &Expr,
        parts: &Written<'_>,
        at: Span,
    ) -> Option<Lowered<Operand>> {
        use fennec_syntax::fixed_sum::Over;
        if parts.cond.is_some() {
            return None;
        }
        if let [_, _] = parts.names {
            return match self.zip_held(parts.iter, total) {
                Ok(Some(HeldZip { lists, end, items: (first, second) })) => {
                    let over = Over::Zip { lists, end };
                    Some(self.summing_rounds(total, start, parts, (&over, vec![first, second]), at))
                }
                Ok(None) => None,
                Err(why) => Some(Err(why)),
            };
        }
        let [_] = parts.names else { return None };
        let list_item = match self.type_at(parts.iter.span) {
            Some(Type::List(item)) => Some(*item),
            _ => None,
        };
        let over = if self.is_range(parts.iter) {
            match super::lists::range_args(parts.iter)? {
                (bounds, false) => match bounds.as_slice() {
                    [limit] => Over::Range { first: None, limit: (*limit).clone() },
                    [first, limit] => Over::Range { first: Some((*first).clone()), limit: (*limit).clone() },
                    _ => return None,
                },
                (_, true) => return None,
            }
        } else if list_item.is_some() {
            Over::List(parts.iter.clone())
        } else {
            return None;
        };
        let items = list_item.into_iter().collect();
        Some(self.summing_rounds(total, start, parts, (&over, items), at))
    }

    /// The sum [`Self::summing_unrolled`] writes, over what it found, with the type of each list's
    /// items.
    fn summing_rounds(
        &mut self,
        total: &str,
        start: &Expr,
        parts: &Written<'_>,
        (over, items): (&fennec_syntax::fixed_sum::Over, Vec<Type>),
        at: Span,
    ) -> Lowered<Operand> {
        // Each place what's written is typed from has a span of its own, inside `sum` itself.
        let place = |by: u32| Span { start: at.start + by, end: at.start + by };
        let places = fennec_syntax::fixed_sum::Places {
            at: place(0),
            compared: Span { start: at.end, end: at.end },
            counted: place(1),
            item: place(2),
            second: place(3),
        };
        let written =
            fennec_syntax::fixed_sum::unrolled(total, start.clone(), (parts.names, parts.elem), over, places);
        let before = self.retyped.len();
        self.retyped.push((places.compared, Type::Bool));
        self.retyped.push((places.counted, Type::Int));
        self.retyped.extend([places.item, places.second].into_iter().zip(items));
        let done = self.stmts(&written, Tail::Drop);
        self.retyped.truncate(before);
        done?;
        self.lookup(total).map(Operand::Local).ok_or_else(|| "a sum lost its value".to_owned())
    }

    fn deciding(&mut self, any: bool, parts: &Written<'_>, at: Span) -> Lowered<Operand> {
        let span = Span { start: at.start, end: at.start };
        let found = format!("\0decided{}", at.start);
        let first = Expr { kind: ExprKind::Bool(!any), span };
        let leave = vec![setting(&found, any, span), stmt(StmtKind::Break, span)];
        let decide = if any {
            StmtKind::If { branches: vec![(parts.elem.clone(), leave)], otherwise: None }
        } else {
            let pass = vec![stmt(StmtKind::Pass, span)];
            StmtKind::If { branches: vec![(parts.elem.clone(), pass)], otherwise: Some(leave) }
        };
        let body = with_condition(parts.cond, vec![stmt(decide, span)], span);
        self.looping_for_value(&found, first, parts, body, span)
    }

    /// `blake3`, `sha256` or a `_digest` form of one, given chunks from a generator that can fail,
    /// as `blake3(file.chunks(size)?)`: the hash, its name, the chunks and their type. The checker
    /// sends chunks from any other generator, or a list, to `crypto.fen`'s functions instead.
    pub(super) fn hashing_failing_chunks<'e>(
        &self,
        callee: &Expr,
        args: &'e [Arg],
    ) -> Option<(String, &'e Expr, Type)> {
        let hash = match &callee.kind {
            ExprKind::Name(name) => name.clone(),
            _ => self.std_member(callee)?,
        };
        if !matches!(
            hash.as_str(),
            "crypto.blake3" | "crypto.sha256" | "crypto.blake3_digest" | "crypto.sha256_digest"
        ) {
            return None;
        }
        let [Arg { name: None, is_mut: false, value }] = args else { return None };
        let Some(Type::Iterator(item, Some(_))) = self.type_at(value.span) else { return None };
        Some((hash, value, *item))
    }

    /// A hash of chunks from a generator that can fail, written where it's called: the hash
    /// started, given each chunk, then ended, as `crypto.fen`'s functions do. The loop over the
    /// chunks is this function's, so a failure reading one passes up from here, as what it is,
    /// as any loop's does.
    pub(super) fn hashed_in_place(
        &mut self,
        hash: &str,
        chunks: &Expr,
        item: Type,
        keep: Option<&Type>,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        let algorithm = if hash.starts_with("crypto.blake3") { "blake3" } else { "sha256" };
        let (end, hashed) = if hash.ends_with("_digest") {
            ("crypto._end_digest", Type::Bytes)
        } else {
            ("crypto._end", Type::Str)
        };
        let generator = self.expr(chunks)?;
        let handle = self.temporary(Type::Int);
        let start = InstKind::Builtin {
            dest: Some(handle),
            name: "crypto._start".to_owned(),
            args: vec![Operand::Str(algorithm.to_owned())],
            changes: false,
        };
        self.emit(start, span);
        let chunk = format!("\0chunk{}", span.start);
        let named = [chunk.clone()];
        self.through_generator(&named, (generator, item), (None, None), (span, chunks.span), |this| {
            let piece = this.lookup(&chunk).ok_or("a chunk being hashed has no name")?;
            let args = vec![Operand::Local(handle), Operand::Local(piece)];
            let add = InstKind::Builtin { dest: None, name: "crypto._add".to_owned(), args, changes: false };
            this.emit(add, span);
            Ok(())
        })?;
        let dest = self.temporary(keep.cloned().unwrap_or(hashed));
        let ended = InstKind::Builtin {
            dest: Some(dest),
            name: end.to_owned(),
            args: vec![Operand::Local(handle)],
            changes: false,
        };
        self.emit(ended, span);
        Ok(keep.map(|_| dest))
    }

    /// Gives a hidden name its first value, runs the loop, and gives back what it ends up holding.
    fn looping_for_value(
        &mut self,
        name: &str,
        first: Expr,
        parts: &Written<'_>,
        body: Vec<Stmt>,
        span: Span,
    ) -> Lowered<Operand> {
        let start = binding(name, first, span);
        let looped =
            StmtKind::For { names: parts.names.to_vec(), is_mut: false, iter: parts.iter.clone(), body };
        self.stmts(&[start, stmt(looped, span)], Tail::Drop)?;
        let local = self.lookup(name).ok_or("a consumer lost its value")?;
        Ok(Operand::Local(local))
    }
}

fn with_condition(cond: Option<&Expr>, body: Vec<Stmt>, span: Span) -> Vec<Stmt> {
    match cond {
        Some(cond) => {
            let kind = StmtKind::If { branches: vec![(cond.clone(), body)], otherwise: None };
            vec![stmt(kind, span)]
        }
        None => body,
    }
}
