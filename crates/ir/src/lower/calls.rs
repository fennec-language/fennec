//! Calls: to the program's functions and methods, to the standard library's written in
//! Fennec, and to the builtins. An argument to a `mut` parameter that's a field
//! is read into a temporary and written back after the call.

use std::collections::{BTreeSet, HashSet};

use fennec_check::Type;
use fennec_syntax::{Arg, BinOp, Expr, ExprKind, Span};

use super::places::{Place, Step};
use super::{Lowered, Lowering};
use crate::validate::fits;
use crate::{
    BlockId, ChangedPlace, Inst, InstKind, LocalId, Operand, PlaceStep, Program, Terminator, type_in,
};

/// The local holding what `?.` calls a method on, which no name in a program can be.
const OPTIONAL_OBJECT: &str = "?.";

/// The local holding a union a method is called on when it's neither a name nor a field, as
/// `shapes[1].area()`, which no name in a program can be.
const UNION_HELD: &str = "|.";

/// The builtin a list's `append` is.
const APPEND: &str = "list.append";

/// A place a call changes, the local holding it, and how it was read, if it was all at once.
pub(super) type WriteBack = (Place, LocalId, Option<WayIn>);

/// How a place was read: a local for each step, the last holding the place itself.
pub(super) struct WayIn {
    locals: Vec<LocalId>,
    block: BlockId,
    /// Where the next instruction went in the block, how many blocks there were, and how many
    /// changes had been noted.
    next: usize,
    blocks: usize,
    changes: usize,
}

/// A `shared` handle whose lock a call takes, and whether it takes it to write.
type Lock = (Operand, bool);

/// A field changed in place that's read after a call's arguments: the local it's reached from,
/// and the block, the instruction and the count of changes noted where it would have been read.
type ReadLater = (LocalId, (BlockId, usize, usize));

/// The sorts taking `reverse=`, by the names their named arguments give them, which
/// `sorted_either_way` lowers to sorts the backend has.
const SORTS_EITHER_WAY: [&str; 4] =
    ["sorted.reverse", "sorted.key.reverse", "list.sort.reverse", "list.sort.key.reverse"];

/// The standard library's functions a program's calls reach, which aren't lowered yet.
pub(super) fn external(program: &Program) -> Vec<String> {
    let mut unlowered = Unlowered::default();
    unlowered.read(program);
    unlowered.called.into_iter().collect()
}

/// What the program's functions call that isn't lowered, found as functions are added: each
/// read looks only at what was added since the last.
#[derive(Default)]
pub(super) struct Unlowered {
    /// How many of the program's functions, constants and functions it couldn't lower were read.
    functions: usize,
    constants: usize,
    skipped: usize,
    /// The functions lowered, or that couldn't be.
    known: HashSet<String>,
    /// What's called and isn't lowered, in order.
    called: BTreeSet<String>,
}

impl Unlowered {
    /// Reads what's been added to the program since the last read.
    pub(super) fn read(&mut self, program: &Program) {
        let functions = program.functions.get(self.functions..).unwrap_or_default();
        let constants = program.constants.get(self.constants..).unwrap_or_default();
        let skipped = program.not_lowered.get(self.skipped..).unwrap_or_default();
        let known = functions
            .iter()
            .map(|function| &function.name)
            .chain(skipped.iter().map(|skipped| &skipped.function));
        for name in known {
            self.called.remove(name);
            self.known.insert(name.clone());
        }
        let insts = functions
            .iter()
            .chain(constants)
            .flat_map(|function| &function.blocks)
            .flat_map(|block| &block.insts);
        for inst in insts {
            let named = match &inst.kind {
                InstKind::Call { function, .. } | InstKind::MakeClosure { function, .. } => Some(function),
                InstKind::CrashCleanup { said, .. } => said.as_ref(),
                _ => None,
            };
            if let Some(function) = named
                && !self.known.contains(function)
            {
                self.called.insert(function.clone());
            }
        }
        (self.functions, self.constants, self.skipped) =
            (program.functions.len(), program.constants.len(), program.not_lowered.len());
    }

    /// The first of what's called and isn't lowered, in order, that `pick` picks.
    pub(super) fn first(&self, pick: impl Fn(&str) -> bool) -> Option<String> {
        self.called.iter().find(|name| pick(name)).cloned()
    }
}

/// The name methods of a built-in type are keyed under.
pub(super) fn owner_name(ty: &Type) -> Option<&str> {
    match ty {
        Type::List(_) => Some("list"),
        Type::Array(..) => Some("array"),
        Type::Set(_) => Some("set"),
        Type::Dict(..) => Some("dict"),
        Type::Tuple(_) => Some("tuple"),
        Type::Bytes => Some("bytes"),
        Type::Table(_) => Some("Table"),
        Type::Id(_) => Some("Id"),
        Type::Str => Some("str"),
        Type::Int => Some("int"),
        Type::Float => Some("float"),
        Type::Sized(num) => Some(num.name()),
        Type::Bool => Some("bool"),
        Type::Optional(_) => Some("Optional"),
        Type::Named(name) => Some(name),
        _ => None,
    }
}

impl Lowering<'_> {
    /// What a builtin that fails shows, through the `def str` of what that holds: `expect` what a
    /// call failed with, and a dict's `pop` the key it doesn't have.
    fn shown_by_failing(&mut self, name: &str, object: Option<&Expr>) -> Lowered<()> {
        let Some(object) = object.filter(|_| matches!(name, "result.expect" | "dict.pop")) else {
            return Ok(());
        };
        match self.object_type(object) {
            Some(Type::Result(_, held) | Type::Dict(held, _)) => {
                self.own_texts_within(&held, &mut Vec::new(), object.span)
            }
            _ => Ok(()),
        }
    }

    /// What a builtin is given, in order, with the receiver first and named arguments last. The
    /// call's name gets the names of those, since it says which they are.
    fn builtin_args(
        &mut self,
        (name, object, changes): (&mut String, Option<&Expr>, bool),
        args: &[Arg],
        write_backs: &mut Vec<WriteBack>,
        span: Span,
    ) -> Lowered<Vec<Operand>> {
        let mut reads = super::order::Reads::default();
        // A field changed in place, like `self.out.append(x)`, is read after the arguments when
        // that's the same: reading it then leaves it taken out, changed and put back with nothing
        // between, so it has one owner while it changes. Read first, an argument with a branch
        // in it, like `1 if x else 0`, would leave it with two, and the change would copy it.
        let after = match object {
            Some(object) if changes => self.read_after_arguments(object, None),
            _ => None,
        };
        let before = (self.current, self.next_inst(), self.changed.len());
        if let Some(object) = object
            && after.is_none()
        {
            if changes {
                let place = self.place(object, None, write_backs)?;
                reads.add_place(place);
            } else {
                let value = self.expr(object)?;
                reads.add(self, value);
            }
        }
        // What a method takes where its parameter is a union, like a key of a `dict[int | str, V]`:
        // a member given there is made a value of the union.
        let unions: Vec<Option<Type>> = object
            .and_then(|object| self.object_type(object))
            .and_then(|ty| fennec_check::builtin_method_params(&ty, name.rsplit('.').next().unwrap_or("")))
            .unwrap_or_default()
            .into_iter()
            .map(|param| matches!(param, Type::Union(_)).then_some(param))
            .collect();
        let mut written = Vec::with_capacity(args.len());
        let given = self.given_args.take();
        for value in given.iter().flatten() {
            reads.add(self, value.clone());
            written.push(None);
        }
        let args = if given.is_some() { &[] } else { args };
        for (position, arg) in args.iter().enumerate() {
            if arg.is_mut {
                return Err(format!("its call to `{name}` has a `ref` argument"));
            }
            let value = match &arg.value.kind {
                ExprKind::Lambda { params, body } if name == "Table.modify" => {
                    self.arrow(&arg.value, params, body, true)?
                }
                // What's printed, or made text, through a type's own `def str`.
                _ if matches!(name.as_str(), "Stdout.print" | "Stdout.write" | "str") => {
                    self.shown(&arg.value)?
                }
                // The value as it shows inside another: what it holds through its own `def str`
                // too, and a failure as it is rather than its words.
                _ if name == "repr" => {
                    if let Some(held) = self.type_at(arg.value.span) {
                        self.own_texts_within(&held, &mut Vec::new(), arg.value.span)?;
                    }
                    self.expr(&arg.value)?
                }
                _ => self.expr(&arg.value)?,
            };
            let value = match unions.get(position) {
                Some(Some(union)) if arg.name.is_none() => self.coerce(value, union, arg.value.span)?,
                _ => value,
            };
            reads.add(self, value);
            written.push(arg.name.clone());
        }
        let mut read = reads.finish(self, span).into_iter();
        let mut values: Vec<Operand> = match (object, after) {
            (Some(object), Some(root)) => {
                vec![self.read_place_after((object, None), root, before, write_backs)?]
            }
            _ => object.iter().filter_map(|_| read.next()).collect(),
        };
        let mut named = Vec::new();
        for (argument, value) in written.into_iter().zip(read) {
            match argument {
                Some(argument) => named.push((argument, value)),
                None => values.push(value),
            }
        }
        named.sort_by(|first, second| first.0.cmp(&second.0));
        for (argument, value) in named {
            *name = format!("{name}.{argument}");
            values.push(value);
        }
        self.read_places_last(name, &mut values, write_backs, span)?;
        Ok(values)
    }

    /// The local a field changed in place is reached from, when reading the field after the
    /// arguments can't be told apart from reading it first: it's fields of a local all the way,
    /// none of them a `shared` value's, so reading it can't fail and nothing else holds it. A union
    /// or a tuple remade as the narrower one a `ref` parameter takes isn't: that's more than a read.
    fn read_after_arguments(&self, object: &Expr, given_to: Option<&Type>) -> Option<LocalId> {
        let (root, path) = super::lists::field_path_of(object)?;
        if path.is_empty() {
            return None;
        }
        let local = self.lookup(root)?;
        let mut ty = self.local_type(local);
        for field in path {
            if self.context.is_handle(&ty) {
                return None;
            }
            let Type::Named(owner) = &ty else { return None };
            let fields = self.struct_fields(owner).ok()?;
            ty = fields.into_iter().find(|(name, _)| name == field)?.1;
        }
        let remade = given_to.is_some_and(|taken| match (&ty, taken) {
            (Type::Union(_), Type::Union(_)) | (Type::Tuple(_), Type::Tuple(_)) => ty != *taken,
            _ => false,
        });
        (!remade && !matches!(ty, Type::Optional(_))).then_some(local)
    }

    /// Reads a field changed in place once the arguments are worked out. If working them out
    /// changed what it's reached from, it's read where it's written instead, before them, as
    /// left to right says.
    fn read_place_after(
        &mut self,
        (object, given_to): (&Expr, Option<&Type>),
        root: LocalId,
        (block, at, changes): (BlockId, usize, usize),
        write_backs: &mut Vec<WriteBack>,
    ) -> Lowered<Operand> {
        let root_changed = self.changed.get(changes..).is_some_and(|since| since.contains(&root));
        let first = self.next_inst();
        let place = self.place(object, given_to, write_backs)?;
        if root_changed {
            let current = self.current;
            let moved: Vec<Inst> = self
                .blocks
                .get_mut(current.0)
                .map(|block| block.insts.drain(first..).collect())
                .unwrap_or_default();
            if let Some(earlier) = self.blocks.get_mut(block.0) {
                let at = at.min(earlier.insts.len());
                earlier.insts.splice(at..at, moved);
            }
            // Read apart from the call, it can't be taken out for it.
            if let Some(last) = write_backs.last_mut() {
                last.2 = None;
            }
        }
        Ok(place)
    }

    /// The types a call writes in brackets, like `Part` in `named[Part](text)`.
    fn written_in(&self, callee: &Expr) -> Vec<Type> {
        let ExprKind::Index { index, .. } = &callee.kind else { return Vec::new() };
        match self.type_at(index.span) {
            Some(Type::Tuple(types)) => types,
            _ => Vec::new(),
        }
    }

    /// What a method call is made on, with the types in its union, when it's a union. A union's
    /// `serialize` isn't its member's: it saves the member tagged (see `tuple_saving`).
    fn union_receiver<'e>(&self, callee: &'e Expr) -> Option<(&'e Expr, Vec<Type>)> {
        let ExprKind::Attr { object, optional: false, .. } = &callee.kind else { return None };
        if self.tuple_saving(callee).is_some() {
            return None;
        }
        match self.type_at(object.span) {
            Some(Type::Union(members)) if self.type_named(object).is_none() => Some((object, members)),
            _ => None,
        }
    }

    /// Whether a method changes the value it's called on, where `object` holds a `member`.
    fn member_changes(&mut self, callee: &Expr, object: &Expr, member: &Type) -> bool {
        let ExprKind::Attr { name, .. } = &callee.kind else { return false };
        self.retyped.push((object.span, member.clone()));
        let builtin = self.builtin(callee).map(|(_, _, changes)| changes);
        self.retyped.pop();
        builtin.unwrap_or_else(|| {
            let key = owner_name(member).map(|owner| self.context.base_key(&format!("{owner}.{name}")));
            let signature = key.and_then(|key| self.context.signatures.get(&key));
            signature.and_then(|signature| signature.params.first()).is_some_and(|param| param.is_mut)
        })
    }

    /// A method every member of a union has, called on whichever member it holds: a test for
    /// each member but the last, then that member's method, with what it is read as that member.
    /// It's read again in each branch, so it has to be a name or a path of fields from one.
    fn union_method(
        &mut self,
        callee: &Expr,
        (object, members): (&Expr, &[Type]),
        args: &[Arg],
        keep: Option<&Type>,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        if fennec_syntax::dotted(object).is_none() {
            // Anything else, as `shapes[1]` or `pick()`, is worked out once into a local of its
            // own, which each member's branch reads.
            let ty = self.type_at(object.span).ok_or("what a method is called on has no type")?;
            let ExprKind::Attr { name, .. } = &callee.kind else {
                return Err("it calls a method on a union that isn't a method call".to_owned());
            };
            // One the method changes goes back where it's held: a list's item, or a dict's value.
            let mut write_backs = Vec::new();
            let changed = members.iter().any(|member| self.member_changes(callee, object, member));
            let value =
                if changed { self.place(object, None, &mut write_backs)? } else { self.expr(object)? };
            self.scopes.push(std::collections::HashMap::new());
            match (value, self.scopes.last_mut()) {
                (Operand::Local(place), Some(scope)) if changed => {
                    scope.insert(UNION_HELD.to_owned(), place);
                }
                (value, _) => {
                    let held = self.declare(UNION_HELD, ty);
                    self.emit(InstKind::Copy { dest: held, value }, span);
                }
            }
            let named = Expr { kind: ExprKind::Name(UNION_HELD.to_owned()), span: object.span };
            let kind =
                ExprKind::Attr { object: Box::new(named.clone()), name: name.clone(), optional: false };
            let ran =
                self.union_method(&Expr { kind, span: callee.span }, (&named, members), args, keep, span);
            self.scopes.pop();
            self.write_back(write_backs, span)?;
            return ran;
        }
        let union = self.expr(object)?;
        // What's left of a union after an `is` is held as the union it was, so each member is
        // tested by where it is in that one.
        let Some(Type::Union(held)) = type_in(&self.locals, &union) else {
            return Err("it calls a method on a union that isn't held as one".to_owned());
        };
        let dest = keep.map(|ty| self.temporary(ty.clone()));
        let join = self.new_block();
        for (at, ty) in members.iter().enumerate() {
            let next = (at + 1 < members.len()).then(|| self.new_block());
            if let Some(next) = next {
                let member = held.iter().position(|each| each == ty);
                let member =
                    member.ok_or_else(|| format!("`{ty}` isn't one of {}", Type::Union(held.clone())))?;
                let test = self.temporary(Type::Bool);
                self.emit(InstKind::IsMember { dest: test, value: union.clone(), member }, span);
                self.branch_or(Operand::Local(test), next);
            }
            self.retyped.push((object.span, ty.clone()));
            let member_result = self.call(callee, args, keep.cloned(), span);
            self.retyped.pop();
            if let (Some(dest), Some(result)) = (dest, member_result?) {
                self.emit(InstKind::Copy { dest, value: Operand::Local(result) }, span);
            }
            self.finish(Terminator::Jump(join));
            self.current = next.unwrap_or(join);
        }
        Ok(dest)
    }

    /// A call that isn't made by name: through a closure, with `?.`, `pop()` on a list that may be
    /// empty, or a method of whichever member a union holds.
    fn special_call(
        &mut self,
        callee: &Expr,
        args: &[Arg],
        keep: Option<&Type>,
        span: Span,
    ) -> Option<Lowered<Option<LocalId>>> {
        if let Some(ty) = self.closure_callee(callee) {
            return Some(self.call_closure(callee, &ty, args, keep.cloned(), span));
        }
        if let Some(lowered) = self.errors_own_call(callee, args, keep, span) {
            return Some(lowered);
        }
        if let Some(lowered) = self.repr_call(callee, args, keep, span) {
            return Some(lowered);
        }
        if let ExprKind::Attr { object, name, optional: true } = &callee.kind {
            return Some(self.optional_method((object, name), args, keep.cloned(), span));
        }
        if let Some((hash, chunks, item)) = self.hashing_failing_chunks(callee, args) {
            return Some(self.hashed_in_place(&hash, chunks, item, keep, span));
        }
        if !self.popping
            && let Some(object) = popped_place(callee, args)
            && matches!(self.type_at(object.span), Some(Type::List(_)))
            && !self.has_own_index(object)
        {
            return Some(self.pop_or_none(callee, object, keep, span));
        }
        if !self.popping
            && let Some((object, at)) = popped_at_place(callee, args)
            && matches!(self.type_at(object.span), Some(Type::List(_) | Type::Dict(..)))
            && !self.has_own_index(object)
        {
            return Some(self.pop_at_or_none(callee, (object, at), keep, span));
        }
        let (object, members) = self.union_receiver(callee)?;
        Some(self.union_method(callee, (object, &members), args, keep, span))
    }

    /// Whether a place goes through a type's own `[]`, which may do anything, so it's called once.
    fn has_own_index(&self, place: &Expr) -> bool {
        match &place.kind {
            ExprKind::Attr { object, .. } => self.has_own_index(object),
            ExprKind::Index { object, .. } => {
                matches!(self.type_at(object.span), Some(Type::Named(_))) || self.has_own_index(object)
            }
            _ => false,
        }
    }

    /// Lowers a call. When it's given the type of what the call gives back, that's kept in a
    /// new temporary.
    pub(super) fn call(
        &mut self,
        callee: &Expr,
        args: &[Arg],
        keep: Option<Type>,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        if let Some(nested) = self.nested_called(callee) {
            return self.call_nested(&nested, args, keep, span);
        }
        if let Some(lowered) = self.special_call(callee, args, keep.as_ref(), span) {
            return lowered;
        }
        if let Some(value) = self.type_called(callee) {
            let dest = keep.map(|ty| self.temporary(ty));
            if let Some(dest) = dest {
                self.emit(InstKind::Copy { dest, value }, span);
            }
            return Ok(dest);
        }
        // `json.loads[T](text)`: the type it's given is the type of what it gives back.
        self.written_types = self.written_in(callee);
        let callee = match &callee.kind {
            ExprKind::Index { object, .. } => object,
            _ => callee,
        };
        let mut write_backs = Vec::new();
        let mut fitted = None;
        let dest;
        if let Some((mut name, object, changes)) = self.builtin(callee) {
            self.shown_by_failing(&name, object)?;
            let mut values = self.builtin_args((&mut name, object, changes), args, &mut write_backs, span)?;
            if let Some(size) = self.array_len(&name, &values) {
                dest = keep.map(|ty| self.temporary(ty));
                if let Some(dest) = dest {
                    self.emit(InstKind::Copy { dest, value: Operand::Int(size) }, span);
                }
                return Ok(dest);
            }
            if let Some(folded) = self.folded_in_place(&name, &values, keep.as_ref(), span)? {
                return Ok(Some(folded));
            }
            self.arrays_as_lists(&name, &mut values, span)?;
            self.walked_as_lists(&name, &mut values, span);
            // A new array is given its size, which a backend keeping it as a list needs.
            if name == "array.new"
                && let Some(Type::Array(_, size)) = &keep
            {
                values.push(Operand::Int(i64::try_from(*size).map_err(|_| "an array too long to count")?));
            }
            self.fit_list_item(&name, &mut values, span)?;
            if matches!(name.as_str(), "list.pop" | "dict.pop") && !self.popping {
                dest = self.popped_or_none(&name, values, keep.as_ref(), span)?;
            } else {
                // A value nothing keeps from a builtin that changes nothing, like `sorted(scores)`
                // on a line of its own, is still made and let go of, so a backend that writes it
                // somewhere has somewhere to write it. One that changes what it's given, like
                // `items.pop(i)`, is made for that, and lets go of what it gives itself.
                let keep = keep.or_else(|| self.type_at(span).filter(|ty| !changes && gives_a_value(ty)));
                dest = keep.map(|ty| self.temporary(ty));
                if SORTS_EITHER_WAY.contains(&name.as_str()) {
                    self.sorted_either_way((dest, &name, values, changes), span)?;
                } else {
                    self.builtin_or_own_order((dest, name, values, changes), span)?;
                }
            }
        } else {
            let (function, values, lock, gives) =
                self.direct((callee, args), keep.as_ref(), &mut write_backs, span)?;
            // A generic function given one that gives nothing gives back `None` for it.
            fitted = keep.clone().filter(|keep| *keep != gives && none_for_nothing(keep) == gives);
            dest = if fitted.is_some() { Some(gives) } else { keep }.map(|ty| self.temporary(ty));
            // A generic intrinsic's copy, like `intrinsics.id_slot[Unit]`, is still the intrinsic.
            let intrinsic = function.split_once('[').map_or(function.as_str(), |(base, _)| base);
            if self.context.intrinsics.contains(intrinsic) {
                if LOWERED.contains(&intrinsic) {
                    // A `with launch`'s task is the program's own arrow, written into the standard
                    // library's source for it: the task's launched where the arrow is, which its crash
                    // names (#3001).
                    let site = args.first().map_or(span, |task| task.value.span);
                    return self.lowered_intrinsic(intrinsic, dest, values, (write_backs, site), span);
                }
                // One given something by `ref`, like `append_text(ref out, text)`, changes it, and
                // it's put back after, as for any call.
                let name = intrinsic.to_owned();
                let changes = !write_backs.is_empty();
                self.emit(InstKind::Builtin { dest, name, args: values, changes }, span);
                self.write_back(write_backs, span)?;
                return Ok(dest);
            }
            if let Some((handle, write)) = &lock {
                self.emit(InstKind::Lock { handle: handle.clone(), write: *write }, span);
            }
            self.emit(InstKind::Call { dest, function, args: values }, span);
            if let Some((handle, _)) = lock {
                self.emit(InstKind::Unlock { handle }, span);
            }
        }
        self.write_back(write_backs, span)?;
        self.given_as(dest, fitted, span)
    }

    /// What a call gave, made the type its caller has of it, when that's another.
    fn given_as(&mut self, given: Option<LocalId>, to: Option<Type>, span: Span) -> Lowered<Option<LocalId>> {
        let (Some(to), Some(local)) = (to, given) else { return Ok(given) };
        let value = self.coerce(Operand::Local(local), &to, span)?;
        Ok(Some(self.in_local(value, &to, span)))
    }

    /// `sorted(items, reverse=r)` and `items.sort(reverse=r)`, with or without `key=`, as Python
    /// does them, so items that tie stay in the order they were in: with `r` true, the items are
    /// reversed, sorted and reversed again, and with it false, only sorted. The backend sees only
    /// `list`, `reversed`, `sorted` and `list.sort`, as for those written out.
    fn sorted_either_way(
        &mut self,
        (dest, name, mut values, changes): (Option<LocalId>, &str, Vec<Operand>, bool),
        span: Span,
    ) -> Lowered<()> {
        let reverse = values.pop().ok_or("`reverse=` without its value")?;
        let sorting = name.strip_suffix(".reverse").ok_or("a sort that isn't either way")?.to_owned();
        let in_place = sorting.starts_with("list.");
        let target = if in_place {
            let Some(Operand::Local(list)) = values.first() else {
                return Err("a list sorted where it isn't held".to_owned());
            };
            *list
        } else if let Some(dest) = dest {
            dest
        } else {
            let ty = self.type_at(span).ok_or("a sort whose list has no type")?;
            self.temporary(ty)
        };
        // Given as written, only one way is lowered. Known only as it runs, both are, and it
        // branches between them.
        if let Operand::Bool(high_to_low) = reverse {
            if high_to_low {
                return self.sorted_high_to_low(target, (sorting, values, in_place), span);
            }
            let dest = (!in_place).then_some(target);
            return self.builtin_or_own_order((dest, sorting, values, changes), span);
        }
        let (high, low, join) = (self.new_block(), self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: reverse, then: high, otherwise: low });
        self.current = low;
        let dest = (!in_place).then_some(target);
        self.builtin_or_own_order((dest, sorting.clone(), values.clone(), changes), span)?;
        self.finish(Terminator::Jump(join));
        self.current = high;
        self.sorted_high_to_low(target, (sorting, values, in_place), span)?;
        self.finish(Terminator::Jump(join));
        self.current = join;
        Ok(())
    }

    /// `sorted_either_way`'s sort high to low into `target`: the items, as a list, reversed, sorted
    /// as `sorting` says, in place or as a copy, and reversed again.
    fn sorted_high_to_low(
        &mut self,
        target: LocalId,
        (sorting, mut values, in_place): (String, Vec<Operand>, bool),
        span: Span,
    ) -> Lowered<()> {
        let list_ty = self.local_type(target);
        let items = values.first().cloned().ok_or("a sort of nothing")?;
        // A set's items, a dict's keys or a str's characters are made a list to be turned around.
        let listed = match &items {
            Operand::Local(local) if matches!(self.local_type(*local), Type::List(_)) => items,
            _ => Operand::Local(self.made_by("list", vec![items], &list_ty, span)),
        };
        let turned = self.made_by("reversed", vec![listed], &list_ty, span);
        if let Some(first) = values.first_mut() {
            *first = Operand::Local(turned);
        }
        let sorted = if in_place {
            self.builtin_or_own_order((None, sorting, values, true), span)?;
            turned
        } else {
            let sorted = self.temporary(list_ty.clone());
            self.builtin_or_own_order((Some(sorted), sorting, values, false), span)?;
            sorted
        };
        let back = self.made_by("reversed", vec![Operand::Local(sorted)], &list_ty, span);
        self.emit(InstKind::Copy { dest: target, value: Operand::Local(back) }, span);
        Ok(())
    }

    /// A new temporary of type `ty`, which the builtin `name` given `args` makes.
    pub(super) fn made_by(&mut self, name: &str, args: Vec<Operand>, ty: &Type, span: Span) -> LocalId {
        let made = self.temporary(ty.clone());
        let name = name.to_owned();
        self.emit(InstKind::Builtin { dest: Some(made), name, args, changes: false }, span);
        made
    }

    /// The function a closure in `local` was made of, where it captures nothing, through the copies
    /// it was passed on in: what says a crash cleanup's failure, which the backend calls by name.
    fn closure_function(&self, local: LocalId) -> Lowered<String> {
        let mut held = local;
        for _ in 0..self.blocks.iter().map(|block| block.insts.len()).sum::<usize>() {
            let made =
                self.blocks.iter().flat_map(|block| &block.insts).find(|inst| inst.kind.dest() == Some(held));
            match made.map(|inst| &inst.kind) {
                Some(InstKind::MakeClosure { function, captures, .. }) if captures.is_empty() => {
                    return Ok(function.clone());
                }
                Some(InstKind::Copy { value: Operand::Local(from), .. }) => held = *from,
                _ => break,
            }
        }
        Err("what says a crash cleanup's failure is a function capturing nothing".to_owned())
    }

    /// The intrinsics the IR lowers itself, rather than leave to the backend as they are.
    fn lowered_intrinsic(
        &mut self,
        intrinsic: &str,
        dest: Option<LocalId>,
        values: Vec<Operand>,
        (write_backs, site): (Vec<WriteBack>, Span),
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        match intrinsic {
            "intrinsics.channel_receive" => {
                let raw = ("intrinsics.channel_take", 2, 0);
                self.taken_or_none(dest, values, write_backs, raw, span)
            }
            "intrinsics.launch_end" => {
                let raw = ("intrinsics.launch_take", 3, 2);
                self.taken_or_none(dest, values, write_backs, raw, span)
            }
            "intrinsics.crash_cleanup_done" | "intrinsics.crash_cleanup_failing_done" => {
                let [cleanup] = values.as_slice() else {
                    return Err("a crash's cleanup is one closure".to_owned());
                };
                self.emit(InstKind::CrashCleanupDone { cleanup: cleanup.clone() }, span);
                Ok(None)
            }
            // A cleanup, and in a function that fails, what says its failure: a function capturing
            // nothing, named for the backend to call.
            "intrinsics.crash_cleanup" | "intrinsics.crash_cleanup_failing" => {
                let (cleanup, said) = match values.as_slice() {
                    [cleanup] => (cleanup.clone(), None),
                    [cleanup, Operand::Local(said)] => (cleanup.clone(), Some(self.closure_function(*said)?)),
                    _ => return Err("a crash's cleanup is a closure, and what says its failure".to_owned()),
                };
                self.emit(InstKind::CrashCleanup { cleanup, said }, span);
                Ok(None)
            }
            // A failure noted as raised at the place given, where lend lowering wrote a `fail`
            // in a held block (#2720).
            "intrinsics.raised" => {
                let [error, Operand::Int(start), Operand::Int(end)] = values.as_slice() else {
                    return Err("a raised failure and its place".to_owned());
                };
                let place = |at: &i64| u32::try_from(*at).map_err(|_| "a place past the source".to_owned());
                let at = Span { start: place(start)?, end: place(end)? };
                let error = self.traced(error.clone(), "error.raised", at)?;
                let dest = dest.ok_or("a raised failure is kept")?;
                self.emit(InstKind::Copy { dest, value: error }, span);
                Ok(Some(dest))
            }
            "intrinsics.abandoning" => {
                let dest = dest.ok_or("whether it's let go is kept")?;
                self.abandoning(dest, span)?;
                Ok(Some(dest))
            }
            _ => self.launch_task(dest, &values, (span, site)).map(Some),
        }
    }

    /// `channel_receive[T](channel, timeout_ns, ref why)`, the message, or
    /// `launch_end[E](task, stop_after_ns, failed, ref why)`, the task's failure: taken into a `T`
    /// by the backend's `raw` builtin, with `why` (the argument at `why_at`) set to how it went,
    /// then `Some` of it when `why` is `some_when`, else `None`.
    fn taken_or_none(
        &mut self,
        dest: Option<LocalId>,
        values: Vec<Operand>,
        write_backs: Vec<WriteBack>,
        (raw, why_at, some_when): (&str, usize, i64),
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        let why = values.get(why_at).cloned().ok_or_else(|| format!("`{raw}` without its `why`"))?;
        let wanted = dest.map(|dest| self.local_type(dest));
        let Some(Type::Optional(item)) = wanted else {
            return Err(format!("`{raw}` gives back something not kept as an optional"));
        };
        let taken = self.temporary(*item);
        let take = InstKind::Builtin { dest: Some(taken), name: raw.to_owned(), args: values, changes: true };
        self.emit(take, span);
        let got = self.temporary(Type::Bool);
        let rhs = Operand::Int(some_when);
        self.emit(InstKind::Binary { dest: got, op: BinOp::Eq, lhs: why, rhs }, span);
        self.write_back(write_backs, span)?;
        let dest = dest.ok_or("what's taken, kept by no one")?;
        let (some, none, join) = (self.new_block(), self.new_block(), self.new_block());
        self.finish(Terminator::Branch { cond: Operand::Local(got), then: some, otherwise: none });
        self.current = some;
        self.emit(InstKind::MakeSome { dest, value: Operand::Local(taken) }, span);
        self.finish(Terminator::Jump(join));
        self.current = none;
        self.emit(InstKind::Copy { dest, value: Operand::None }, span);
        self.finish(Terminator::Jump(join));
        self.current = join;
        Ok(Some(dest))
    }

    /// Writes back what a call changed, saying which of those places can be taken out for it.
    pub(super) fn write_back(&mut self, mut write_backs: Vec<WriteBack>, span: Span) -> Lowered<()> {
        self.places_as_read(&mut write_backs, span);
        for (place, held, read) in write_backs {
            self.put_back(&place, held, read, span)?;
            self.check_rules(place.local, &place.steps, span)?;
        }
        Ok(())
    }

    /// Changes what a narrowed optional or union holds, as `slot.health += 1` does under `if slot is
    /// not None:`: what's in it is read out as far as the change, changed, and put back, as for a
    /// call, so a backend can change it where it is. Says whether the place was one like that.
    pub(super) fn store_inside(
        &mut self,
        local: LocalId,
        steps: &[Step],
        value: &Operand,
        span: Span,
    ) -> Lowered<bool> {
        let narrowed = steps.iter().any(|step| matches!(step, Step::Inside | Step::Member(_)));
        let through = steps.split_last().and_then(|(_, before)| {
            before.iter().rposition(|step| !matches!(step, Step::Field(_))).map(|at| at + 1)
        });
        let (true, Some(through)) = (narrowed, through) else { return Ok(false) };
        let (reached, rest) = steps.split_at(through);
        let mut write_backs = Vec::new();
        let place = Place::new(local, reached.to_vec());
        let Operand::Local(holder) = self.changeable(place, &mut write_backs, span)? else {
            return Ok(false);
        };
        self.write_place(holder, rest, value.clone(), span)?;
        for (place, held, read) in write_backs {
            self.put_back(&place, held, read, span)?;
        }
        Ok(true)
    }

    /// Writes a place back from the local that held it while it changed, saying whether it can be
    /// taken out for that: all of it, or the last stretch of the way, from a dict's value or
    /// anything else that a place can't be taken out through.
    fn put_back(&mut self, place: &Place, held: LocalId, read: Option<WayIn>, span: Span) -> Lowered<()> {
        let ty = self.steps_type(place)?;
        let value = self.coerce(Operand::Local(held), &ty, span)?;
        let plain = value == Operand::Local(held);
        let whole = self.plain_steps(place);
        let reuses = whole.is_none()
            && !(self.just_appended_to(held) && through_an_item(place))
            && read.as_ref().is_some_and(|way| self.still_holds(place, way));
        let way = read.as_ref().map(|way| way.locals.as_slice()).unwrap_or_default();
        // Where the stretch starts, how many steps along, and what it's made of.
        let stretch = match whole {
            Some(steps) => Some((0, steps)),
            None if reuses => (1..place.steps.len()).find_map(|at| {
                let local = *way.get(at - 1)?;
                let rest = Place::new(local, place.steps.get(at..)?.to_vec());
                Some((at, self.plain_steps(&rest)?))
            }),
            None => None,
        };
        let before = stretch.as_ref().map_or(way.len(), |(at, _)| *at);
        let first = self.next_inst();
        let back = reuses.then(|| way.get(..before).unwrap_or_default());
        self.write_place_by(place.local, &place.steps, back, value, span)?;
        let Some(way) = read.filter(|way| way.block == self.current) else { return Ok(()) };
        // The wraps of what's narrowed before the stretch come last on the way back.
        let narrowed = |step: &Step| matches!(step, Step::Inside | Step::Member(_));
        let wraps = place.steps.iter().take(before).filter(|step| narrowed(step)).count();
        let held_after = |at: usize| at.checked_sub(1).and_then(|at| way.locals.get(at)).copied();
        let root = held_after(before).unwrap_or(place.local);
        let Some(mut back) = self.read_since(place.local, first) else { return Ok(()) };
        let wrapped = back.split_off(back.len().saturating_sub(wraps));
        if let (true, Some((at, steps))) = (plain, stretch) {
            let read = way.locals.get(at..).unwrap_or_default().to_vec();
            self.places.push(ChangedPlace { root, steps, value: held, read, back });
        }
        if reuses && wraps > 0 {
            self.narrowed_on_the_way(place, &way, before, wrapped);
        }
        Ok(())
    }

    /// Whether what's just been written is an append to the list a local holds.
    fn just_appended_to(&self, held: LocalId) -> bool {
        let last = self.blocks.get(self.current.0).and_then(|block| block.insts.last());
        matches!(last.map(|inst| &inst.kind), Some(InstKind::Builtin { name, args, .. })
            if name == APPEND && args.first() == Some(&Operand::Local(held)))
    }

    /// Records what's narrowed on the way to a place inside it, as `case.maybe` is on the way to
    /// `case.maybe["key"]`: it can be taken out too while what it holds is changed. `wrapped` has
    /// the local each narrowed step of the first `before` is wrapped in on the way back, last first.
    fn narrowed_on_the_way(&mut self, place: &Place, way: &WayIn, before: usize, mut wrapped: Vec<LocalId>) {
        let mut start = 0;
        while start < before {
            let local =
                start.checked_sub(1).and_then(|at| way.locals.get(at)).copied().unwrap_or(place.local);
            let steps_to = |end: usize| {
                let steps = place.steps.get(start..end)?.to_vec();
                self.plain_steps(&Place::new(local, steps))
            };
            let last = (start + 1..=before).rev().find_map(|end| Some((end, steps_to(end)?)));
            let Some((end, steps)) = last else {
                start += 1;
                continue;
            };
            let narrowed =
                steps.iter().filter(|step| matches!(step, PlaceStep::Inside | PlaceStep::Member(_))).count();
            let back = wrapped.split_off(wrapped.len().saturating_sub(narrowed));
            if let (true, true, Some(value)) =
                (narrowed > 0, end < place.steps.len(), way.locals.get(end - 1).copied())
            {
                let read = way.locals.get(start..end - 1).unwrap_or_default().to_vec();
                self.places.push(ChangedPlace { root: local, steps, value, read, back });
            }
            start = end + 1;
        }
    }

    /// Makes what goes in a list fit, like an int in a `list[int?]`, by how the list is held.
    fn fit_list_item(&mut self, name: &str, values: &mut [Operand], span: Span) -> Lowered<()> {
        if let (Some(place), Some(Type::List(held))) =
            (item_argument(name), values.first().and_then(|list| type_in(&self.locals, list)))
            && let Some(given) = values.get(place).cloned()
        {
            let fitted = self.coerce(given, &held, span)?;
            if let Some(slot) = values.get_mut(place) {
                *slot = fitted;
            }
        }
        Ok(())
    }

    /// The standard library's `type_name[T]()`, the name of the type this copy has for `T`, and
    /// `shape_hash[T]()`, a number for its shape that a format saving no names writes and checks,
    /// and `layout[T]()`, what its values save as, with every field's name.
    fn type_called(&self, callee: &Expr) -> Option<Operand> {
        // `pack_lock()`: the kit's `pack.lock`, the same for every copy.
        if let ExprKind::Name(name) = &callee.kind
            && name == "intrinsics.pack_lock"
        {
            return Some(Operand::Str(self.context.pack_lock()));
        }
        let ExprKind::Index { object, index } = &callee.kind else { return None };
        let (ExprKind::Name(name), ExprKind::Name(param)) = (&object.kind, &index.kind) else { return None };
        let ty = self.subst.get(param)?;
        // A program's own type checked under another name, as one named like a library type is,
        // is named and shaped as it's written: what a program saves never depends on what the
        // library happens to name its own types.
        // A kit's type is `one.Note`, so two kits' types of one name stay apart in what's saved.
        let named =
            || Some(fennec_syntax::rename::shown_key(&ty.source()?).replace(fennec_syntax::KIT_MARK, "."));
        let written = self.context.as_written(ty);
        let shape =
            || shape_hash(&fennec_syntax::rename::shown_key(&self.context.signatures.shape(&written)));
        match name.as_str() {
            "intrinsics.type_name" => named().map(Operand::Str),
            "intrinsics.shape_hash" => Some(Operand::Int(shape())),
            "intrinsics.layout" => {
                let layout = fennec_syntax::rename::shown_key(&self.context.layout(ty));
                let shape = shape();
                let name = named().unwrap_or_default().replace(' ', "");
                let known = self.context.layouts.borrow().iter().any(|saved| saved.shape == shape);
                if !known {
                    self.context.check_against_lock(ty, &name, shape);
                    let saved = crate::SavedLayout { shape, name, layout: layout.clone() };
                    self.context.layouts.borrow_mut().push(saved);
                }
                Some(Operand::Str(layout))
            }
            "intrinsics.saves_by_hand" => {
                Some(Operand::Bool(self.context.signatures.saves_by_hand(&written)))
            }
            // Whether the kit's `pack.lock` has this type's layout as it is now, so `dumps` can
            // leave it out of what it writes.
            "intrinsics.shape_locked" => {
                let shape = shape();
                let wanted = format!("{:016x} ", shape.cast_unsigned());
                Some(Operand::Bool(self.context.pack_lock().lines().any(|line| line.starts_with(&wanted))))
            }
            _ => None,
        }
    }

    /// Which side an `if` on an intrinsic that answers for a type always takes, as
    /// `saves_by_hand[T]()` does: only that side is lowered, so what the other calls isn't built.
    pub(super) fn side_taken(&self, cond: &Expr) -> Option<bool> {
        let ExprKind::Call { callee, args } = &cond.kind else { return None };
        match self.type_called(callee)? {
            Operand::Bool(taken) if args.is_empty() => Some(taken),
            _ => None,
        }
    }

    /// The name of the type an expression names, as in `Point.origin()` or `Deque[int].of(xs)`.
    fn type_named<'e>(&'e self, object: &'e Expr) -> Option<&'e str> {
        let named = match &object.kind {
            ExprKind::Index { object, .. } => object,
            _ => object,
        };
        // `T.make()`: the type this copy of a generic has for `T`.
        if let ExprKind::Name(param) = &named.kind
            && self.lookup(param).is_none()
            && let Some(ty) = self.subst.get(param)
        {
            return owner_name(ty);
        }
        match &named.kind {
            ExprKind::Name(owner) if self.names_a_type(owner) => Some(owner),
            // `pack.Unpacker.of(data)`: a type named through its module's name. `Kind.Empty` is
            // an enum's case instead, and `CONFIG.name` a constant's field.
            ExprKind::Attr { object, name: owner, optional: false }
                if matches!(&object.kind, ExprKind::Name(module) if self.names_a_type(module) && !self.context.enums.contains_key(module.as_str()))
                    && self.names_a_type(owner) =>
            {
                Some(owner)
            }
            _ => None,
        }
    }

    /// The type of what a method is called on.
    pub(super) fn object_type(&self, object: &Expr) -> Option<Type> {
        if let ExprKind::Name(name) = &object.kind
            && name == OPTIONAL_OBJECT
        {
            return self.lookup(name).map(|local| self.local_type(local));
        }
        self.type_at(object.span)
    }

    /// `object?.method(args)`: the call if the object isn't `None`, and `None` if it is.
    fn optional_method(
        &mut self,
        (object, name): (&Expr, &str),
        args: &[Arg],
        keep: Option<Type>,
        span: Span,
    ) -> Lowered<Option<LocalId>> {
        let value = self.expr(object)?;
        let Some(Type::Optional(inner)) = type_in(&self.locals, &value) else {
            return Err(format!("it uses `?.{name}` on something other than an optional"));
        };
        let dest = keep.filter(|ty| *ty != Type::Unit).map(|ty| self.temporary(ty));
        let missing = self.temporary(Type::Bool);
        self.emit(InstKind::IsNone { dest: missing, value: value.clone() }, span);
        let (absent, present, join) = (self.new_block(), self.new_block(), self.new_block());
        let cond = Operand::Local(missing);
        self.finish(Terminator::Branch { cond, then: absent, otherwise: present });
        self.current = absent;
        if let Some(dest) = dest {
            self.emit(InstKind::Copy { dest, value: Operand::None }, span);
        }
        self.finish(Terminator::Jump(join));
        self.current = present;
        self.scopes.push(std::collections::HashMap::new());
        let held = self.declare(OPTIONAL_OBJECT, *inner.clone());
        self.emit(InstKind::GetSome { dest: held, value }, span);
        // It covers no source, so the typed tree says nothing about reading it.
        let at = Expr { kind: ExprKind::Name(OPTIONAL_OBJECT.to_owned()), span: Span::default() };
        let callee = Expr {
            kind: ExprKind::Attr { object: Box::new(at), name: name.to_owned(), optional: false },
            span,
        };
        let key = owner_name(&inner).map(|owner| format!("{owner}.{name}"));
        let written =
            key.and_then(|key| self.context.signatures.get(&key)).map(|found| found.returns.clone());
        // A builtin that itself gives an optional, like `dict.get`, gives that: the
        // chain's `None` and its own are one.
        let written = written.or_else(|| {
            fennec_check::builtin_method_returns(&inner, name).filter(|ty| matches!(ty, Type::Optional(_)))
        });
        let gives = match (&written, dest.map(|dest| self.local_type(dest))) {
            (Some(returns), Some(_)) => Some(returns.clone()),
            (None, Some(Type::Optional(item))) => Some(*item),
            (_, other) => other,
        };
        let result = self.call(&callee, args, gives, span);
        self.scopes.pop();
        if let (Some(dest), Some(read)) = (dest, result?) {
            let ty = self.local_type(dest);
            let read = self.coerce(Operand::Local(read), &ty, span)?;
            self.emit(InstKind::Copy { dest, value: read }, span);
        }
        self.finish(Terminator::Jump(join));
        self.current = join;
        Ok(dest)
    }

    /// Whether a name is a type's rather than a value's, as in `Point.origin()`.
    fn names_a_type(&self, name: &str) -> bool {
        self.lookup(name).is_none() && !self.context.constants.contains_key(name)
    }

    /// The builtin a callee names: its name, its object for a method, and
    /// whether it changes that object.
    fn builtin<'e>(&self, callee: &'e Expr) -> Option<(String, Option<&'e Expr>, bool)> {
        // A tuple's or a union's `serialize` and `deserialize` are functions the checker wrote.
        if self.tuple_saving(callee).is_some() {
            return None;
        }
        let signatures = &self.context.signatures;
        if let Some(member) = self.std_member(callee) {
            return signatures.get(&member).is_none().then_some((member, None, false));
        }
        match &callee.kind {
            ExprKind::Name(name) => {
                // What the checker accepted and nothing here defines, like an import of
                // `sqrt`, is the builtin. A program's function of the same name as a builtin is
                // its own: std's code and a dependency's still mean the builtin.
                let written = signatures.get(name).is_some();
                let own = self.own_function(name);
                let plain = self.lookup(name).is_none()
                    && !own
                    && (fennec_check::provided_everywhere(name) || !written);
                plain.then(|| (name.clone(), None, false))
            }
            ExprKind::Attr { object, name, optional: false } => {
                if let Some(owner) = self.type_named(object) {
                    // A function on a built-in type, like `str.from_code`.
                    let key = format!("{owner}.{name}");
                    let written = signatures.get(&self.context.base_key(&key)).is_some();
                    return (!written).then_some((key, None, false));
                }
                let held = self.object_type(object)?;
                let ty = &held;
                if matches!(ty, Type::Result(..)) && name == "expect" {
                    return Some(("result.expect".to_owned(), Some(object.as_ref()), false));
                }
                // An error's notes, one pair of builtins for every `error` type that doesn't
                // write its own: `error.add_note` changes the error it's called on.
                let an_error = matches!(ty, Type::Errors(_))
                    || owner_name(ty).is_some_and(|owner| {
                        signatures.error_type(owner).is_some()
                            && signatures.get(&format!("{owner}.{name}")).is_none()
                    });
                if matches!(name.as_str(), "notes" | "add_note") && an_error {
                    return Some((format!("error.{name}"), Some(object.as_ref()), name == "add_note"));
                }
                let changes = fennec_check::builtin_method_changes(ty, name)?;
                let owner = owner_name(ty)?;
                let written = signatures.get(&format!("{owner}.{name}")).is_some();
                (!written).then(|| (format!("{owner}.{name}"), Some(object.as_ref()), changes))
            }
            _ => None,
        }
    }

    /// The key and arguments of a direct call, with one value given for each parameter. A
    /// method's object comes first. A method of a `shared` type also gives the handle whose
    /// lock the call needs, and whether it writes, unless the lock is held already.
    fn direct(
        &mut self,
        (callee, args): (&Expr, &[Arg]),
        keep: Option<&Type>,
        write_backs: &mut Vec<WriteBack>,
        span: Span,
    ) -> Lowered<(String, Vec<Operand>, Option<Lock>, Type)> {
        let (key, object) = match &callee.kind {
            _ if let Some(found) = self.tuple_saved(callee) => found?,
            _ if self.std_member(callee).is_some() => (self.std_member(callee).unwrap_or_default(), None),
            ExprKind::Name(name) if self.lookup(name).is_none() => (name.clone(), None),
            ExprKind::Attr { object, name, optional: false } => {
                if let Some(owner) = self.type_named(object) {
                    // `Point.origin()`: a function on the type, with no object.
                    (format!("{owner}.{name}"), None)
                } else {
                    let ty = self.object_type(object).filter(|ty| self.context.holds(ty));
                    let owner = ty.as_ref().and_then(owner_name);
                    let owner = owner.ok_or_else(|| format!("it calls `.{name}` on something else"))?;
                    (format!("{owner}.{name}"), Some(object.as_ref()))
                }
            }
            _ => return Err("it calls something other than a function by name".to_owned()),
        };
        let own = self.context.functions.contains(self.context.base_key(&key).as_str());
        let raw = self.context.base_key(&key);
        let raw = self.context.signatures.get(&raw).ok_or_else(|| format!("it calls `{key}`"))?;
        let first = usize::from(object.is_some());
        let mut types: Vec<Option<Type>> = vec![None; raw.params.len()];
        if let (Some(object), Some(slot)) = (object, types.first_mut()) {
            *slot = self.object_type(object);
        }
        for (position, arg) in args.iter().enumerate() {
            let at = match &arg.name {
                Some(name) => raw.params.iter().position(|param| param.name == *name),
                None => Some(position + first),
            };
            if let Some(slot) = at.and_then(|at| types.get_mut(at)) {
                *slot = self.type_at(arg.value.span);
            }
        }
        let written = std::mem::take(&mut self.written_types);
        let (function, signature) =
            self.resolve_written(&key, &written, &types, keep).ok_or_else(|| self.unresolved(&key))?;
        // The checker writes what a call leaves out into the program's own code; the standard
        // library's runs as it's written, so its calls take their defaults here.
        let defaulted = with_defaults(args, &signature.params, first);
        let args = defaulted.as_slice();
        let given = args.len() + usize::from(object.is_some());
        if given != signature.params.len() {
            return Err(format!("its call to `{key}` isn't a plain call"));
        }
        if own && !signature.params.iter().all(|param| self.context.holds(&param.ty)) {
            return Err(format!("`{key}` takes something the IR doesn't hold yet"));
        }
        let mut values: Vec<Option<Operand>> = vec![None; given];
        let mut lock = None;
        let mut later = None;
        // What it's called on is read first, then its arguments, left to right: if one of them
        // changes the local it was read from, it's read as it was.
        let mut reads = super::order::Reads::default();
        // The local a `ref self` method changes, when it's called on one by its name.
        let mut changed_local = None;
        if let Some(object) = object {
            let changed = signature.params.first().is_some_and(|param| param.is_mut);
            if let (true, ExprKind::Name(name)) = (changed, &object.kind) {
                changed_local = self.lookup(name).map(|_| name.as_str());
            }
            let held = (&mut reads, &mut *write_backs);
            let (after, locks) = self.read_receiver(object, changed, held)?;
            later = after.map(|(root, before)| (object, root, before));
            lock = locks;
        }
        let receiver = (key.as_str(), own, first, reads, changed_local);
        self.direct_args(receiver, &signature.params, args, (&mut values, write_backs), span)?;
        if let Some((object, root, before)) = later {
            let value = self.read_place_after((object, None), root, before, write_backs)?;
            if let Some(slot) = values.first_mut() {
                *slot = Some(value);
            }
        }
        let values: Option<Vec<Operand>> = values.into_iter().collect();
        let mut values = values.ok_or("a parameter has no argument")?;
        self.read_places_last(&function, &mut values, write_backs, span)?;
        Ok((function, values, lock, signature.returns))
    }

    /// What a method is called on, read before its arguments into `reads`, which copies it back
    /// where it was read if an argument changes its local. A field changed in place is read after
    /// them instead when that's the same, and what it's reached from is given back, with where it
    /// would have been read. So is the handle a `shared` value's method locks, and whether it writes.
    fn read_receiver(
        &mut self,
        object: &Expr,
        changed: bool,
        (reads, write_backs): (&mut super::order::Reads, &mut Vec<WriteBack>),
    ) -> Lowered<(Option<ReadLater>, Option<Lock>)> {
        let handle = self.object_type(object).is_some_and(|ty| self.context.is_handle(&ty));
        // A field changed in place is read after the arguments when that's the same, as for a
        // builtin's: so nothing worked out for them holds it meanwhile.
        let after = if changed && !handle { self.read_after_arguments(object, None) } else { None };
        if let Some(root) = after {
            return Ok((Some((root, (self.current, self.next_inst(), self.changed.len()))), None));
        }
        if changed && !handle {
            let place = self.place(object, None, write_backs)?;
            reads.add_place(place);
            return Ok((None, None));
        }
        let value = self.expr(object)?;
        let lock = (handle && !self.locked_already(&value)).then(|| (value.clone(), changed));
        // A handle names the same value whenever it's read, and it's the one locked.
        if handle {
            reads.add_place(value);
        } else {
            reads.add(self, value);
        }
        Ok((None, lock))
    }

    /// A plain call's arguments, in the order they're written, each put where its parameter is,
    /// after what the call is made on when `reads` holds that.
    pub(super) fn direct_args(
        &mut self,
        (key, own, first, mut reads, changed_local): (&str, bool, usize, super::order::Reads, Option<&str>),
        params: &[fennec_check::ParamType],
        args: &[Arg],
        (values, write_backs): (&mut [Option<Operand>], &mut Vec<WriteBack>),
        span: Span,
    ) -> Lowered<()> {
        // Arguments run in the order they're written, and each lands in its parameter.
        let mut slots: Vec<Option<usize>> = (0..reads.len()).map(Some).collect();
        // Fields changed in place, read once the rest are worked out, with where each was written.
        let mut later = Vec::new();
        for (position, arg) in args.iter().enumerate() {
            let at = match &arg.name {
                Some(name) => params.iter().position(|param| param.name == *name),
                None => Some(position + first),
            };
            let param = at.and_then(|at| params.get(at));
            let param = param.ok_or_else(|| format!("an argument to `{key}` matches no parameter"))?;
            let after = (param.is_mut && !self.context.is_handle(&param.ty))
                .then(|| self.read_after_arguments(&arg.value, Some(&param.ty)))
                .flatten();
            if let Some(root) = after {
                later.push((
                    slots.len(),
                    (&arg.value, Some(&param.ty)),
                    root,
                    (self.current, self.next_inst(), self.changed.len()),
                ));
                reads.add_place(Operand::None);
            } else if param.is_mut && !self.context.is_handle(&param.ty) {
                let place = self.place(&arg.value, Some(&param.ty), write_backs)?;
                reads.add_place(place);
            } else if is_what_changes(&arg.value, changed_local) {
                // `numbers.extend(numbers)`: what's given is the local the method changes, so it's
                // given a copy, an owner of its own. Lent as it is, the method's first change that
                // grows the local would free what it's still reading from it.
                let value = self.expr(&arg.value)?;
                let ty = type_in(&self.locals, &value).ok_or("an argument has no type")?;
                let copy = self.temporary(ty);
                self.emit(InstKind::Copy { dest: copy, value }, arg.value.span);
                let lowered = Operand::Local(copy);
                let value = if own { self.coerce(lowered, &param.ty, arg.value.span)? } else { lowered };
                reads.add(self, value);
            } else {
                let lowered =
                    if own { self.expr_where(&arg.value, &param.ty)? } else { self.expr(&arg.value)? };
                let value = if own { self.coerce(lowered, &param.ty, arg.value.span)? } else { lowered };
                reads.add(self, value);
            }
            slots.push(at);
        }
        let mut read = reads.finish(self, span);
        for (written_at, value, root, before) in later {
            let place = self.read_place_after(value, root, before, write_backs)?;
            if let Some(slot) = read.get_mut(written_at) {
                *slot = place;
            }
        }
        for (at, value) in slots.into_iter().zip(read) {
            if let Some(slot) = at.and_then(|at| values.get_mut(at)) {
                *slot = Some(value);
            }
        }
        Ok(())
    }

    /// Something a call changes: a local itself, or a temporary holding a field or item
    /// that's written back after the call. So is a name known not to be `None`, which goes
    /// back as an optional, and a union known to hold one member, which goes back as the union,
    /// unless the `ref` parameter it's `given_to` takes it as it's held, an optional or a union,
    /// and can change what it holds.
    fn place(
        &mut self,
        expr: &Expr,
        given_to: Option<&Type>,
        write_backs: &mut Vec<WriteBack>,
    ) -> Lowered<Operand> {
        let mut place = self.place_of(expr)?;
        self.note_changed_place(place.local);
        let held = self.steps_type(&place)?;
        let read = self.type_at(expr.span).filter(|read| *read != held);
        let takes_held = match (given_to, &held) {
            (Some(taken), held) if fits(taken, held) => true,
            // An `(int | str)?` known not to be `None`, where an `int | str` goes: that's the place
            // one step further in.
            (Some(taken), Type::Optional(inside)) if fits(taken, inside) => {
                place.steps.push(Step::Inside);
                true
            }
            // Held as something wider than what the parameter takes, as an `int | str | Dot` known
            // not to be a `Dot` is, or a tuple with one in it: it's remade as that, and as what it was
            // after the call.
            (Some(taken), held)
                if read.as_ref().is_some_and(|read| {
                    matches!(read, Type::Union(_)) || matches!(held, Type::Tuple(_)) || read != taken
                }) =>
            {
                let read = self.read_steps(place.local, &place.steps, expr.span)?;
                let known = self.narrowed(read, expr)?;
                let Operand::Local(remade) = self.coerce(known, taken, expr.span)? else {
                    return Err("it changes something other than a field or item".to_owned());
                };
                write_backs.push((place, remade, None));
                return Ok(Operand::Local(remade));
            }
            _ => false,
        };
        let narrowed = !takes_held
            && match &held {
                Type::Optional(_) => read.is_some(),
                // A union left with some of its members is held as the union it was.
                Type::Union(_) => read.is_some_and(|read| !matches!(read, Type::Union(_))),
                _ => false,
            };
        // An index that isn't there is the place's to show, not the whole call's.
        if !narrowed {
            return self.changeable(place, write_backs, expr.span);
        }
        // Where what it holds is one step further in, that's the place, so it can be changed there.
        let mut inside = place.clone();
        self.step_inside_if_narrowed(&mut inside, expr)?;
        if self.type_at(expr.span) == Some(self.steps_type(&inside)?) {
            return self.changeable(inside, write_backs, expr.span);
        }
        let read = self.read_steps(place.local, &place.steps, expr.span)?;
        let Operand::Local(held) = self.narrowed(read, expr)? else {
            return Err("it changes something other than a field or item".to_owned());
        };
        write_backs.push((place, held, None));
        Ok(Operand::Local(held))
    }

    /// What a place holds, for a call to change: a local itself, or a temporary holding a field or
    /// item that's written back after the call.
    pub(super) fn changeable(
        &mut self,
        place: Place,
        write_backs: &mut Vec<WriteBack>,
        span: Span,
    ) -> Lowered<Operand> {
        if place.steps.is_empty() {
            return Ok(Operand::Local(place.local));
        }
        let from = self.current;
        let locals = self.read_way(place.local, &place.steps, span)?;
        let held = locals.last().copied().ok_or("a place with no steps")?;
        let (block, next, blocks) = (self.current, self.next_inst(), self.blocks.len());
        let changes = self.changed.len();
        let way = (from == block).then_some(WayIn { locals, block, next, blocks, changes });
        write_backs.push((place, held, way));
        Ok(Operand::Local(held))
    }

    /// Has each place a call changes be the one its indexes named where they were read, whatever has
    /// changed them since. A place that was read by one reads by the copy of it too, so a backend
    /// sees the same place on the way in and on the way back.
    pub(super) fn places_as_read(&mut self, write_backs: &mut [WriteBack], span: Span) {
        let mut every = Vec::new();
        for (place, _, way) in write_backs.iter_mut().rev() {
            let copied = self.indexes_as_read(place, span);
            let read = way.as_ref().map(|way| way.locals.as_slice()).unwrap_or_default();
            for copy in &copied {
                let insts =
                    self.blocks.get_mut(copy.block.0).and_then(|block| block.insts.get_mut(copy.at..));
                for inst in insts.into_iter().flatten() {
                    if let InstKind::GetIndex { dest, index, .. } = &mut inst.kind
                        && read.contains(dest)
                        && *index == copy.was
                    {
                        *index = copy.held.clone();
                    }
                }
            }
            every.extend(copied);
        }
        // Each copy moved what came after it along by one.
        for way in write_backs.iter_mut().filter_map(|(_, _, way)| way.as_mut()) {
            let before = every.iter().filter(|copy| copy.block == way.block && copy.at <= way.next);
            way.next += before.count();
        }
    }

    /// Where the next instruction goes in the block being lowered.
    pub(super) fn next_inst(&self) -> usize {
        self.blocks.get(self.current.0).map_or(0, |block| block.insts.len())
    }

    /// Reads what a call changes again where working out its other arguments read what holds it, or
    /// ended the block, as `groups[key].append(len(groups[key]))` does. Read just before the call,
    /// changed and put back with nothing between, it has one owner while it changes. The first
    /// read still says what isn't there before an argument is worked out.
    fn read_places_last(
        &mut self,
        name: &str,
        values: &mut [Operand],
        write_backs: &mut [WriteBack],
        span: Span,
    ) -> Lowered<()> {
        self.places_as_read(write_backs, span);
        let ways: HashSet<LocalId> = write_backs
            .iter()
            .filter_map(|(_, _, read)| read.as_ref())
            .flat_map(|way| way.locals.iter().copied())
            .collect();
        for (place, held, read) in write_backs {
            let Some(way) = read else { continue };
            // A backend takes one it can walk to, and a list appended to in an item's field, out
            // only when it's changed, whatever is read before that. Not past a call that changes
            // what holds it, though: `self.rows[at].append(self.next())` reads it again.
            let waits = way.block == self.current && self.plain_steps(place).is_some()
                || name == APPEND && through_an_item(place);
            if waits && self.still_holds(place, way)
                || self.calls_an_index(place)?
                || !self.read_meanwhile(place, *held, (way, &ways))
            {
                continue;
            }
            let locals = self.read_way(place.local, &place.steps, span)?;
            let again = locals.last().copied().ok_or("a place with no steps")?;
            for value in values.iter_mut().filter(|value| **value == Operand::Local(*held)) {
                *value = Operand::Local(again);
            }
            *held = again;
            *way = WayIn {
                locals,
                block: self.current,
                next: self.next_inst(),
                blocks: self.blocks.len(),
                changes: self.changed.len(),
            };
        }
        Ok(())
    }

    /// Whether the way to a place calls a type's own `[]`, which may do anything.
    fn calls_an_index(&self, place: &Place) -> Lowered<bool> {
        let mut ty = self.local_type(place.local);
        for step in &place.steps {
            if matches!((step, &ty), (Step::Index(_), Type::Named(_))) {
                return Ok(true);
            }
            ty = self.step_type(&ty, step)?;
        }
        Ok(false)
    }

    /// Whether anything since a place was read reads what holds it, or is in another block, with
    /// nothing reading the place's own local. `ways` has the locals on the way to every place the
    /// same call changes, whose reads don't count.
    fn read_meanwhile(&self, place: &Place, held: LocalId, (way, ways): (&WayIn, &HashSet<LocalId>)) -> bool {
        let read_in = self.blocks.get(way.block.0).and_then(|block| block.insts.get(way.next..));
        let since = self.blocks.get(way.blocks..).unwrap_or_default().iter().flat_map(|block| &block.insts);
        // In a lock's body the way starts at its handle, and a backend takes what's changed out
        // only right where it's read: a failure between would have to put it back.
        let locked = self.locked_already(&Operand::Local(place.local));
        let mut meanwhile =
            way.block != self.current || (locked && read_in.is_some_and(|read| !read.is_empty()));
        for inst in read_in.unwrap_or_default().iter().chain(since) {
            let reads = crate::costs::inst_reads(&inst.kind);
            if reads.contains(&held) {
                return false;
            }
            meanwhile |=
                reads.contains(&place.local) && !inst.kind.dest().is_some_and(|dest| ways.contains(&dest));
        }
        meanwhile
    }

    /// Whether each of these places is still as it was read.
    pub(super) fn all_still_hold(&self, write_backs: &[WriteBack]) -> bool {
        write_backs
            .iter()
            .all(|(place, _, read)| read.as_ref().is_some_and(|way| self.still_holds(place, way)))
    }

    /// Whether every step on the way to a place still holds what was read there, so the way back
    /// can go through the same locals: nothing since has changed what it's reached from. Its indexes
    /// are what they were, as `places_as_read` has them. No other task can change it: a place is only
    /// changed through a `shared` value while its lock is held here, and reaching it another way then
    /// ends the program.
    fn still_holds(&self, place: &Place, way: &WayIn) -> bool {
        self.changed.get(way.changes..).is_some_and(|since| !since.contains(&place.local))
    }

    /// The locals written since an instruction in the block being lowered, if it's only reads of
    /// what's in the place's `root` and writes of it.
    fn read_since(&self, root: LocalId, first: usize) -> Option<Vec<LocalId>> {
        let insts = self.blocks.get(self.current.0)?.insts.get(first..)?;
        let mut read = Vec::new();
        for inst in insts {
            match &inst.kind {
                InstKind::GetField { dest, .. }
                | InstKind::GetIndex { dest, .. }
                | InstKind::GetSome { dest, .. }
                | InstKind::GetMember { dest, .. }
                | InstKind::MakeSome { dest, .. }
                | InstKind::MakeMember { dest, .. } => read.push(*dest),
                InstKind::SetField { .. } | InstKind::SetIndex { .. } => {}
                InstKind::Copy { dest, .. } if *dest == root => {}
                _ => return None,
            }
        }
        Some(read)
    }

    /// A place's steps, if each goes through a list or a plain struct. An optional isn't held
    /// the same way in a place as in a local, so one can't be taken out as it is. A `shared` value
    /// goes too if it's the root and its lock is held here: nothing else can read it meanwhile, as
    /// anything reaching it another way ends the program.
    fn plain_steps(&self, place: &Place) -> Option<Vec<PlaceStep>> {
        let mut ty = self.local_type(place.local);
        let mut steps = Vec::with_capacity(place.steps.len());
        let locked = self.locked_already(&Operand::Local(place.local));
        for (at, step) in place.steps.iter().enumerate() {
            steps.push(match (step, &ty) {
                (Step::Field(field), Type::Named(_))
                    if !self.context.is_handle(&ty) || (at == 0 && locked) =>
                {
                    PlaceStep::Field(field.clone())
                }
                (Step::Index(index), Type::List(_)) => PlaceStep::Item(index.clone()),
                (Step::Inside, Type::Optional(_)) => PlaceStep::Inside,
                (Step::Member(member), Type::Union(members)) => {
                    PlaceStep::Member(members.get(*member)?.to_string())
                }
                _ => return None,
            });
            ty = self.step_type(&ty, step).ok()?;
        }
        (!matches!(ty, Type::Optional(_))).then_some(steps)
    }
}

/// Whether a place is a field of one item, or a field of that, as `shelf.named[key].items` is. A
/// backend takes a list out of one only when it's appended to, whatever's read before that, and
/// knows it by the item being read again after.
fn through_an_item(place: &Place) -> bool {
    let mut others = place.steps.iter().filter(|step| !matches!(step, Step::Field(_)));
    matches!((others.next(), others.next()), (Some(Step::Index(_)), None))
        && matches!(place.steps.last(), Some(Step::Field(_)))
}

/// Where a list's method is given an item to hold, counting the list itself.
pub(super) fn item_argument(name: &str) -> Option<usize> {
    match name {
        "list.append" => Some(1),
        "list.insert" => Some(2),
        _ => None,
    }
}

/// 64-bit FNV-1a of a shape's text: the same on every machine and in every build.
fn shape_hash(shape: &str) -> i64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in shape.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash.cast_signed()
}

/// What `list.pop()` is called on, when it's a place that can be read twice, with nothing but
/// names, fields and plain indexes on the way: `self.items` or `rows[i].tags`.
fn popped_place<'e>(callee: &'e Expr, args: &[Arg]) -> Option<&'e Expr> {
    let ExprKind::Attr { object, name, optional: false } = &callee.kind else { return None };
    (name == "pop" && args.is_empty() && read_twice(object)).then_some(&**object)
}

/// The place a `pop(at)` or `pop(key)` takes from, and what it's given, when the place can be
/// read twice: once to test whether it holds what's asked for, and again to take it out.
fn popped_at_place<'e>(callee: &'e Expr, args: &'e [Arg]) -> Option<(&'e Expr, &'e Expr)> {
    let ExprKind::Attr { object, name, optional: false } = &callee.kind else { return None };
    let [Arg { name: None, value, is_mut: false, .. }] = args else { return None };
    (name == "pop" && read_twice(object)).then_some((&**object, value))
}

fn read_twice(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Name(_) => true,
        ExprKind::Attr { object, optional: false, .. } => read_twice(object),
        ExprKind::Index { object, index } => {
            read_twice(object)
                && matches!(index.kind, ExprKind::Int(_) | ExprKind::Name(_) | ExprKind::Str(_))
        }
        _ => false,
    }
}

/// A call's arguments with the default of each parameter it leaves out, by name, after them.
pub(super) fn with_defaults(args: &[Arg], params: &[fennec_check::ParamType], first: usize) -> Vec<Arg> {
    let mut all = args.to_vec();
    let positional = args.iter().filter(|arg| arg.name.is_none()).count();
    for (at, param) in params.iter().enumerate().skip(first) {
        let named = args.iter().any(|arg| arg.name.as_deref() == Some(param.name.as_str()));
        if at - first < positional || named {
            continue;
        }
        if let Some(default) = &param.default {
            all.push(Arg { name: Some(param.name.clone()), is_mut: false, value: default.clone() });
        }
    }
    all
}

/// Whether a call's type says it gives back something that could be kept.
fn gives_a_value(ty: &Type) -> bool {
    !matches!(ty, Type::Unit | Type::Unknown | Type::None)
}

/// The intrinsics the IR lowers itself, rather than leave to the backend as they are.
const LOWERED: [&str; 9] = [
    "intrinsics.abandoning",
    "intrinsics.raised",
    "intrinsics.channel_receive",
    "intrinsics.launch_end",
    "intrinsics.launch",
    "intrinsics.crash_cleanup",
    "intrinsics.crash_cleanup_done",
    "intrinsics.crash_cleanup_failing",
    "intrinsics.crash_cleanup_failing_done",
];

/// Whether `value` names the local that the method it's given to is called on and changes.
fn is_what_changes(value: &Expr, changed: Option<&str>) -> bool {
    changed.is_some_and(|name| matches!(&value.kind, ExprKind::Name(given) if given == name))
}

/// A type with `None` for each part that gives nothing: what a generic function gives back where
/// `ty` is what its caller has of it.
pub(super) fn none_for_nothing(ty: &Type) -> Type {
    ty.replaced(&mut |part| (*part == Type::Unit).then_some(Type::None))
}
