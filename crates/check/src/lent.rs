//! What a `with` lends stays in its block. The block's end finishes it: a file is closed and put in
//! its place, a transaction commits, a connection goes back to its pool. So a value that can hold
//! it can't be given back, yielded or failed with, kept in a place made outside the block, sent on
//! a channel or put in a `shared` value, and neither can an arrow function that reads it. A second
//! name for it inside the block is fine, and so are reading it and handing it to a function.
//!
//! It's what has something to finish that's held, a struct or an enum or a value holding one. A
//! number, text or bytes a source lends, or a collection of them, is a copy with nothing to
//! finish, and leaves as any value does: `with saved()? as count: return count`. So does a
//! channel's end, a `Channel`, `Sender` or `Inbox`: it's made to be handed to other tasks, as a
//! task's mailbox `with launch(...) as mailbox` is handed to a hub, and one used after its block
//! fails with `Closed`, which the program deals with.
//!
//! A name in the block given a value that can hold it, as `kept = file` or `kept.append(file)`,
//! may hold it from then on, and is held to the same. The program is held to this as it's
//! written: lowering writes each `with` over a source in as the source's own body, and the program
//! checked again (`Checker::again`) has no `with` names left.

use fennec_syntax::{CompKind, Diagnostic, Expr, ExprKind};

use crate::function::{FnCx, Origin};
use crate::types::Type;

/// What to do instead, on every refusal here.
const HELP: &str = "use it inside the block, and keep what you read from it or make with it instead: the block's end finishes it";

/// A name a value reads that may hold what a `with` lent.
struct LentRead {
    name: String,
    lent: Type,
    /// The scope of the `with` block that lent it, counting out from the function's own.
    block: usize,
    /// Whether what reads it isn't of a type that holds it, but a function or a generator that uses
    /// it when it runs, or a value holding one.
    later: bool,
}

/// How a type can hold what a `with` lent.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// As a value of its own type.
    Itself,
    /// Or in a function or an iterator, which are given what they use, but not one in a field.
    GivenBack,
    /// Or in a function or an iterator anywhere in it.
    Later,
}

impl FnCx<'_> {
    /// Notes a name a `with` block declares for what its source lends, of type `lent`, in the
    /// block's own scope, the innermost.
    pub(crate) fn note_with_lent(&mut self, name: &str, lent: &Type) {
        if self.checker.again {
            return;
        }
        let lent = self.checker.settled(lent);
        if !has_own_type(&lent) || self.channel_end(&lent) {
            return;
        }
        let block = self.innermost_scope();
        self.hold_lent(block, name, (lent, block));
    }

    /// `shared name = value`: what a `shared` value holds every task can reach, and it outlives
    /// any block, so it can't hold what a `with` lent.
    pub(crate) fn lent_not_shared(&mut self, value: &Expr, ty: &Type) {
        if let Some(read) = self.lent_reads(value, ty).into_iter().next() {
            let message = format!(
                "this puts `{}` in a `shared` value, which its `with` lends only for its block",
                read.name
            );
            self.error(Diagnostic::new(message, value.span).with_help(HELP));
        }
    }

    /// `return value`, `yield value`, `fail value` or `call()?`, by `gives` ("gives back", "yields", "fails
    /// with" or "can fail with"): what a `with` lent can't leave its block that way.
    pub(crate) fn lent_not_given(&mut self, value: &Expr, ty: &Type, gives: &str) {
        if let Some(read) = self.lent_reads(value, ty).into_iter().next() {
            let message = format!("this {gives} `{}`, which its `with` lends only for its block", read.name);
            self.error(Diagnostic::new(message, value.span).with_help(HELP));
        }
    }

    /// The names just declared in the innermost scope for parts of `from`, of type `ty`: a loop's
    /// for its items, a `case`'s for what it matched, or `except why:`'s for the failure. A part of
    /// what holds what a `with` lent may hold it too, and is held to its block as that is.
    pub(crate) fn lent_bound(&mut self, from: &Expr, ty: &Type) {
        if self.checker.again || !self.any_lent() {
            return;
        }
        let names = self.innermost_names();
        let at = self.innermost_scope();
        for read in self.lent_reads(from, ty) {
            let reach = if read.later { Reach::Later } else { Reach::Itself };
            for name in &names {
                let item = self.lookup(name).map(|(item, _)| self.checker.settled(&item));
                if item.is_some_and(|item| self.can_hold(&item, &read.lent, reach)) {
                    self.hold_lent(at, name, (read.lent.clone(), read.block));
                }
            }
        }
    }

    /// `for names in iter`, or `for ref` where `is_mut`, its names just declared: an item of what
    /// holds what a `with` lent may hold it too, and what's put in a `for ref`'s name goes into
    /// what's looped over.
    pub(crate) fn lent_loop(&mut self, is_mut: bool, iter: &Expr) {
        let ty = self.recorded(iter.span).unwrap_or(Type::Unknown);
        self.lent_bound(iter, &ty);
        if is_mut
            && let Some((_, looped)) = crate::loops::looped_over(iter).first()
            && let Some(root) = crate::place::root(looped)
        {
            for name in self.innermost_names() {
                self.reaches_into(&name, root);
            }
        }
    }

    /// `target = value`: what a `with` lent can't be kept in a place made outside its block. A name
    /// inside the block given it may hold it from then on.
    pub(crate) fn lent_kept(&mut self, target: &Expr, value: &Expr) {
        if self.checker.again || !self.any_lent() {
            return;
        }
        let ty = self.recorded(value.span).unwrap_or(Type::Unknown);
        self.lent_into(target, value, &ty, "keeps");
    }

    /// A call that puts `values` into `place`, as `outer.append(file)`, `channel.send(file)` or a
    /// `ref` argument given to a function along with them: what a `with` lent can't go into a place
    /// made outside its block.
    pub(crate) fn lent_put(&mut self, place: &Expr, values: &[&Expr]) {
        if self.checker.again || !self.any_lent() {
            return;
        }
        for value in values {
            let ty = self.recorded(value.span).unwrap_or(Type::Unknown);
            if self.lent_into(place, value, &ty, "puts") {
                return;
            }
        }
    }

    /// What `value` holds that a `with` lent, going into `place` as `does` says: refused when the
    /// place is made outside the block, and noted on it when it's made inside. Whether it was
    /// refused.
    fn lent_into(&mut self, place: &Expr, value: &Expr, ty: &Type, does: &str) -> bool {
        let reads = self.lent_reads(value, ty);
        let reached = crate::place::changed_root(place).and_then(|root| self.reached(root));
        let Some((root, at)) = reached else { return false };
        let place_ty = self.recorded(place.span).map(|held| self.checker.settled(&held));
        for read in reads {
            // A place that can't hold it, as an `int` given with `ref` beside it, isn't given it.
            let reach = if read.later { Reach::Later } else { Reach::Itself };
            if place_ty.as_ref().is_some_and(|held| !self.can_hold(held, &read.lent, reach)) {
                continue;
            }
            // What a lock gives is a `shared` value's, made wherever that was and reached by every
            // task, so it never holds what a `with` lent, whatever block the lock is in.
            let locked = self.origin(&root) == Some(Origin::Locked);
            if locked || at < read.block {
                let message = if locked {
                    format!(
                        "this {does} `{}` in `{root}`, a `shared` value's, which its `with` lends only for its block",
                        read.name
                    )
                } else {
                    format!(
                        "this {does} `{}` in `{root}`, which is made outside the block of the `with` that lends it",
                        read.name
                    )
                };
                self.error(Diagnostic::new(message, value.span).with_help(HELP));
                return true;
            }
            self.hold_lent(at, &root, (read.lent, read.block));
        }
        false
    }

    /// The names `value`, of type `ty`, reads that may hold what a `with` lent, where what they give
    /// it can hold that too (see `lent_parts`).
    fn lent_reads(&mut self, value: &Expr, ty: &Type) -> Vec<LentRead> {
        if self.checker.again || !self.any_lent() {
            return Vec::new();
        }
        self.lent_parts(value, Some(ty))
    }

    /// The names `value` reads that may hold what a `with` lent and that it can hold, worked out
    /// part by part, each by its own type: `Tx(log=tx.log)` holds no `tx`, and neither does
    /// `pick(tx.id)`, which is given only a number. `ty` is `value`'s type, where it isn't the one
    /// recorded for it.
    fn lent_parts(&mut self, value: &Expr, ty: Option<&Type>) -> Vec<LentRead> {
        let mut found = Vec::new();
        match &value.kind {
            ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
                self.lent_in_each(items, &mut found);
                return found;
            }
            ExprKind::Dict(pairs) => {
                self.lent_in_each(pairs.iter().flat_map(|(key, item)| [key, item]), &mut found);
                return found;
            }
            ExprKind::Cond { then, otherwise, .. } => {
                self.lent_in_each([then.as_ref(), otherwise.as_ref()], &mut found);
                return found;
            }
            ExprKind::Call { callee, args } if self.builds_value(callee) => {
                self.lent_in_each(args.iter().map(|arg| &arg.value), &mut found);
                return found;
            }
            // A call can give back what it's given, and what its method is called on.
            ExprKind::Call { callee, args } => {
                let called = match &callee.kind {
                    ExprKind::Attr { object, .. } => object,
                    _ => callee,
                };
                let given = std::iter::once(called.as_ref()).chain(args.iter().map(|arg| &arg.value));
                self.lent_in_each(given, &mut found);
            }
            ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } => {
                found = self.lent_parts(object, None);
                // What's read out of what was lent is a copy, though it's a function, but a
                // function read out of a value that isn't what was lent may be what holds it.
                let ty = self.type_of(value, ty);
                found.retain(|read| read.later || self.can_hold(&ty, &read.lent, Reach::Itself));
            }
            ExprKind::Comprehension { kind, elem, value: item, iter, .. } if *kind != CompKind::Generator => {
                let parts = [Some(elem.as_ref()), item.as_deref(), Some(iter.as_ref())];
                self.lent_in_each(parts.into_iter().flatten(), &mut found);
            }
            // Its body runs later, with every name it reads.
            ExprKind::Lambda { .. } | ExprKind::Comprehension { .. } => {
                found = self.lent_to_later(&names_read(value));
            }
            ExprKind::Else { value: tried, default, .. } => {
                found = self.lent_parts(tried, None);
                if !default.leaves() {
                    let ty = self.type_of(value, ty);
                    found.extend(self.lent_parts(default, Some(&ty)));
                }
            }
            // A `match`'s arms are statements, so it's taken to hold whatever's read in it.
            ExprKind::Name(_) | ExprKind::Match { .. } => {
                for name in names_read(value) {
                    let held = self.lookup(&name).map(|(held, _)| self.checker.settled(&held));
                    self.add_lent(&name, &held.unwrap_or(Type::Unknown), &mut found);
                }
            }
            _ => self.lent_in_each(fennec_syntax::read::children(value), &mut found),
        }
        let ty = self.type_of(value, ty);
        found.retain_mut(|read| {
            let itself = self.can_hold(&ty, &read.lent, Reach::Itself);
            // What's given the value itself can keep it in a function or an iterator it gives
            // back. One deep in a struct it gives back is taken not to hold it, as most don't.
            let held = itself
                || self.can_hold(&ty, &read.lent, if read.later { Reach::Later } else { Reach::GivenBack });
            read.later = !itself;
            held
        });
        found
    }

    /// Adds what each of `parts` holds that a `with` lent.
    fn lent_in_each<'e>(&mut self, parts: impl IntoIterator<Item = &'e Expr>, found: &mut Vec<LentRead>) {
        for part in parts {
            for read in self.lent_parts(part, None) {
                if !found.iter().any(|had| had.name == read.name && had.block == read.block) {
                    found.push(read);
                }
            }
        }
    }

    /// Adds to `found` what `name`, of type `held`, may hold that a `with` lent.
    fn add_lent(&mut self, name: &str, held: &Type, found: &mut Vec<LentRead>) {
        let Some(scope) = self.scope_of(name) else { return };
        for (lent, block) in self.lent_in(scope, name) {
            let later = !self.can_hold(held, &lent, Reach::Itself);
            if !found.iter().any(|had| had.name == name && had.block == block) {
                found.push(LentRead { name: name.to_owned(), lent, block, later });
            }
        }
    }

    /// What a function or a generator that reads `names` when it runs holds that a `with` lent.
    fn lent_to_later(&mut self, names: &[String]) -> Vec<LentRead> {
        let mut found = Vec::new();
        for name in names {
            self.add_lent(name, &Type::Unknown, &mut found);
        }
        found
    }

    /// `def name` in a function, just declared, which reads `names` from around it: it holds what a
    /// `with` lent that they do, as an arrow function does.
    pub(crate) fn lent_to_nested(&mut self, name: &str, names: &[String]) {
        if self.checker.again || !self.any_lent() {
            return;
        }
        let Some(at) = self.scope_of(name) else { return };
        for read in self.lent_to_later(names) {
            self.hold_lent(at, name, (read.lent, read.block));
        }
    }

    /// The type of `value`: `ty` if it's known already, or what was recorded for it.
    fn type_of(&mut self, value: &Expr, ty: Option<&Type>) -> Type {
        let ty = ty.cloned().or_else(|| self.recorded(value.span));
        ty.map_or(Type::Unknown, |ty| self.checker.settled(&ty))
    }

    /// Whether a call to `callee` makes a value of what it's given: a struct, an error or an enum's
    /// case, written by its name or as `.Case(...)`.
    fn builds_value(&self, callee: &Expr) -> bool {
        match &callee.kind {
            ExprKind::Variant(_) => true,
            ExprKind::Name(name) => self.checker.program.type_info(name).is_some(),
            ExprKind::Attr { object, .. } => {
                matches!(&object.kind, ExprKind::Name(name) if self.checker.program.type_info(name).is_some())
            }
            _ => false,
        }
    }

    /// Whether `ty` is a channel's end, by the table of handles (`values.rs`).
    fn channel_end(&self, ty: &Type) -> bool {
        self.checker.handle_of(ty) == Some(crate::values::Handle::ChannelEnd)
    }

    /// Whether a value of type `ty` can hold one of type `lent`: it is one, or one is among its
    /// items, members or fields, however deep. `reach` says whether a function or an iterator counts, whose type doesn't say what it uses.
    fn can_hold(&mut self, ty: &Type, lent: &Type, reach: Reach) -> bool {
        self.can_hold_past(ty, lent, reach, &mut Vec::new())
    }

    /// `can_hold`, past the types in `seen`, which stops one that holds itself.
    fn can_hold_past(&mut self, ty: &Type, lent: &Type, reach: Reach, seen: &mut Vec<String>) -> bool {
        if ty == lent {
            return true;
        }
        match ty {
            Type::Function(_) | Type::Arrow(..) | Type::Iterator(..) if reach != Reach::Itself => true,
            Type::List(item)
            | Type::Array(item, _)
            | Type::Set(item)
            | Type::Optional(item)
            | Type::Iterator(item, _)
            | Type::Table(item) => self.can_hold_past(item, lent, reach, seen),
            Type::Dict(key, value) | Type::Result(key, value) => {
                self.can_hold_past(key, lent, reach, seen) || self.can_hold_past(value, lent, reach, seen)
            }
            Type::Tuple(items) | Type::Union(items) => {
                items.iter().any(|item| self.can_hold_past(item, lent, reach, seen))
            }
            // A generic type is taken to hold what its type's arguments are, as a channel's
            // messages, held where its fields can't show them.
            Type::Generic(_, args) if args.iter().any(|arg| self.can_hold_past(arg, lent, reach, seen)) => {
                true
            }
            Type::Named(owner) | Type::Generic(owner, _) => {
                if seen.contains(owner) {
                    return false;
                }
                seen.push(owner.clone());
                let reach = if reach == Reach::GivenBack { Reach::Itself } else { reach };
                let Some(info) = self.checker.program.type_info(owner) else { return false };
                let mut fields: Vec<(Option<String>, String)> =
                    info.def.fields.iter().map(|field| (None, field.name.clone())).collect();
                for case in &info.def.cases {
                    fields.extend(
                        case.fields.iter().map(|field| (Some(case.name.clone()), field.name.clone())),
                    );
                }
                let args = self.checker.program.type_args(ty);
                fields.into_iter().any(|(case, field)| {
                    let held = self.checker.field_type(owner, case.as_deref(), &field).substitute(&args);
                    let held = self.checker.settled(&held);
                    self.can_hold_past(&held, lent, reach, seen)
                })
            }
            _ => false,
        }
    }
}

/// Whether a type is, or holds, a struct or an enum: something a source can finish at its block's
/// end, as a file or a transaction is. Numbers, text, bytes and collections of them are copies.
fn has_own_type(ty: &Type) -> bool {
    match ty {
        Type::Named(_) | Type::Generic(..) => true,
        Type::List(item)
        | Type::Array(item, _)
        | Type::Set(item)
        | Type::Optional(item)
        | Type::Iterator(item, _)
        | Type::Table(item) => has_own_type(item),
        Type::Dict(key, value) | Type::Result(key, value) => has_own_type(key) || has_own_type(value),
        Type::Tuple(items) | Type::Union(items) => items.iter().any(has_own_type),
        _ => false,
    }
}

/// The names `value` reads, those in its arrow functions' bodies too.
fn names_read(value: &Expr) -> Vec<String> {
    let mut names = Vec::new();
    fennec_syntax::read::in_expr(value, &mut |expr| {
        if let ExprKind::Name(name) = &expr.kind {
            names.push(name.clone());
        }
    });
    names
}
