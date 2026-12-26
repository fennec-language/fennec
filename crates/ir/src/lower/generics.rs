//! Generics. A generic function or type is copied for each set of types a program uses it
//! with, so the IR only ever holds concrete types. A copy of `Deque[T]` for ints is the
//! struct `Deque[int]`, and its `append` is the function `Deque.append[int]`. The typed tree
//! keeps saying `T`, so types read from it go through what `T` stands for in this copy.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};

use crate::Terminator;
use fennec_check::copies::{Copies, Refusal};
use fennec_check::{Signature, Type};

use super::{Context, Lowered, Lowering};
use fennec_syntax::{Expr, ExprKind, Stmt};

/// What each type parameter stands for.
pub(super) type Subst = BTreeMap<String, Type>;

/// A copy of a generic type.
#[derive(Clone)]
pub(super) struct TypeInstance {
    pub(super) base: String,
    pub(super) subst: Subst,
}

/// A function to lower: its key in the typed tree, what it's called in the IR, and what its
/// type parameters stand for. The two names only differ for a copy of something generic.
#[derive(Clone)]
pub(super) struct FunctionInstance {
    pub(super) base: String,
    pub(super) name: String,
    pub(super) subst: Subst,
}

impl FunctionInstance {
    pub(super) fn plain(key: &str) -> Self {
        FunctionInstance { base: key.to_owned(), name: key.to_owned(), subst: Subst::new() }
    }
}

/// The copies wanted so far.
#[derive(Default)]
pub(super) struct Instances {
    pub(super) types: RefCell<BTreeMap<String, TypeInstance>>,
    pub(super) waiting: RefCell<Vec<FunctionInstance>>,
    seen: RefCell<HashSet<String>>,
    /// Why the last copy asked for was refused, for the call that asked to say.
    refused: RefCell<Option<String>>,
    /// The copies made, as the rules every walk over them shares count them.
    copies: RefCell<Copies>,
}

impl Instances {
    /// Why the last copy asked for was refused, if it was, and forgets it.
    pub(super) fn take_refusal(&self) -> Option<String> {
        self.refused.borrow_mut().take()
    }
}

/// What a value of this type is held as: `None` for what gives nothing.
fn nothing_as_none(ty: Type) -> Type {
    if ty == Type::Unit { Type::None } else { ty }
}

/// Whether a type still has a type parameter in it, or a generic type not made its copy yet.
pub(super) fn mentions_param(ty: &Type) -> bool {
    mentions(ty, |_, _| true)
}

/// Whether a type has a type parameter in it, or a generic type, but for a `shared Account`, which
/// is a generic type only as the compiler holds it.
fn is_open(ty: &Type) -> bool {
    mentions(ty, |name, args| name != fennec_syntax::SHARED_DECLARATION || args.iter().any(is_open))
}

/// Whether a type has a type parameter in it, or a generic type whose arguments `open` picks.
fn mentions(ty: &Type, open: fn(&str, &[Type]) -> bool) -> bool {
    match ty {
        Type::Param(_) => true,
        Type::Generic(name, args) => open(name, args),
        Type::List(item)
        | Type::Array(item, _)
        | Type::Iterator(item, _)
        | Type::Set(item)
        | Type::Optional(item)
        | Type::Table(item)
        | Type::Id(item) => mentions(item, open),
        Type::Dict(first, second) | Type::Result(first, second) => {
            mentions(first, open) || mentions(second, open)
        }
        Type::Tuple(items) | Type::Union(items) => items.iter().any(|item| mentions(item, open)),
        Type::Arrow(params, returns) => {
            params.iter().any(|param| mentions(param, open)) || mentions(returns, open)
        }
        _ => false,
    }
}

/// Whether a signature only makes sense once its type parameters are known. One that takes a
/// `shared Account` makes sense as it is.
pub(super) fn is_generic(signature: &Signature) -> bool {
    let params = signature.params.iter().map(|param| &param.ty);
    !signature.generics.is_empty() || params.chain([&signature.returns]).any(is_open)
}

/// Whether its parameters or what it gives back still mention a type parameter.
fn leaves_open(signature: &Signature) -> bool {
    signature.params.iter().any(|param| mentions_param(&param.ty)) || mentions_param(&signature.returns)
}

impl Context<'_> {
    /// A type with its parameters filled in, and each generic type as its copy. A function named
    /// inside it, as in `(add, 4)`'s, is the closure it's held as there. One that's the whole
    /// type stays what's named.
    pub(super) fn concrete(&self, ty: &Type, subst: &Subst) -> Type {
        let held = |item: &Type| match item {
            Type::Function(key) => self.arrow_of(key).unwrap_or_else(|| item.clone()),
            item => self.concrete(item, subst),
        };
        let whole = |item: &Type| Box::new(held(item));
        let inner = |item: &Type| Box::new(nothing_as_none(held(item)));
        match ty {
            Type::Param(name) => subst.get(name).cloned().unwrap_or_else(|| ty.clone()),
            Type::List(item) => Type::List(inner(item)),
            Type::Array(item, size) => Type::Array(inner(item), *size),
            Type::Iterator(item, failure) => {
                Type::Iterator(inner(item), failure.as_ref().map(|failure| inner(failure)))
            }
            Type::Set(item) => Type::Set(inner(item)),
            // As the checker has it, an optional of an optional stays one: `V?` with `V` a `str?`
            // is a `str??`, which tells "nothing there" from "a `None` there".
            Type::Optional(item) => match *inner(item) {
                held @ (Type::None | Type::Unknown) => held,
                held => Type::Optional(Box::new(held)),
            },
            Type::Table(item) => Type::Table(inner(item)),
            Type::Id(item) => Type::Id(inner(item)),
            Type::Dict(key, value) => Type::Dict(inner(key), inner(value)),
            // What fails with nothing, as a `T fails E` whose `E` a function that can't fail filled
            // in, is the `T`, as the checker has it.
            Type::Result(ok, error) => match self.concrete(error, subst) {
                error if error.fails_with_nothing() => self.concrete(ok, subst),
                error => Type::Result(whole(ok), Box::new(error)),
            },
            Type::Tuple(items) => Type::Tuple(items.iter().map(|item| *inner(item)).collect()),
            // A generic type among a union's members, like `Secret[str]` in `str | Secret[str]`, is
            // its copy, as anywhere else.
            Type::Union(members) => Type::Union(members.iter().map(held).collect()),
            Type::Arrow(params, returns) => {
                Type::Arrow(params.iter().map(|param| *inner(param)).collect(), whole(returns))
            }
            Type::Generic(name, args) => {
                let args: Vec<Type> = args.iter().map(|arg| *inner(arg)).collect();
                self.type_copy(name, args)
            }
            other => other.clone(),
        }
    }

    /// The copy of a generic type for these arguments, when they're all known.
    fn type_copy(&self, name: &str, args: Vec<Type>) -> Type {
        let def = self.generic_types.get(name);
        let known = !args.iter().any(mentions_param);
        let written = Type::Generic(name.to_owned(), args.clone());
        let (Some(def), true) = (def, known) else { return written };
        let copy = written.to_string();
        let params = def.generics.iter().map(|generic| generic.name.clone());
        let subst: Subst = params.zip(args).collect();
        let instance = TypeInstance { base: name.to_owned(), subst };
        self.instances.types.borrow_mut().entry(copy.clone()).or_insert(instance);
        Type::Named(copy)
    }

    /// Whether `key` is a yield function lowered under its own name. One that makes or takes a
    /// generic type is lowered as a copy, whose name isn't its own.
    pub(super) fn names_a_generator(&self, key: &str) -> bool {
        self.generators.contains_key(key)
            && self.signatures.get(key).is_some_and(|signature| !is_generic(signature))
    }

    pub(super) fn type_instance(&self, name: &str) -> Option<TypeInstance> {
        self.instances.types.borrow().get(name).cloned()
    }

    /// A type with each copy of a generic type in it written as that type given its arguments, as
    /// the copy named `Pair[int]` is the generic `Pair` given `int`: what the checker's signatures
    /// know, so a copy's shape is its fields' with the arguments filled in.
    pub(super) fn as_written(&self, ty: &Type) -> Type {
        ty.replaced(&mut |part| {
            let Type::Named(name) = part else { return None };
            let instance = self.type_instance(name)?;
            let def = self.generic_types.get(instance.base.as_str())?;
            let args: Option<Vec<Type>> = def
                .generics
                .iter()
                .map(|generic| instance.subst.get(&generic.name).map(|arg| self.as_written(arg)))
                .collect();
            Some(Type::Generic(instance.base.clone(), args?))
        })
    }

    /// The key of a method in the typed tree: `Deque.len` for `Deque[int].len`.
    pub(super) fn base_key(&self, key: &str) -> String {
        match key.rsplit_once('.').and_then(|(owner, method)| Some((self.type_instance(owner)?, method))) {
            Some((instance, method)) => format!("{}.{method}", instance.base),
            None => key.to_owned(),
        }
    }

    /// A signature with its type parameters filled in.
    pub(super) fn instantiate(&self, signature: &Signature, subst: &Subst) -> Signature {
        let mut filled = signature.clone();
        for param in &mut filled.params {
            param.ty = self.concrete(&param.ty, subst);
        }
        filled.returns = self.concrete(&signature.returns, subst);
        filled
    }

    /// Asks for a copy of a generic function, and gives its name. `None` for one that would
    /// never finish, a generic that calls itself with a bigger type each time, with why kept for
    /// the call to say.
    fn request(&self, base: &str, subst: Subst) -> Option<String> {
        let refused = |refusal: Refusal| {
            *self.instances.refused.borrow_mut() = Some(refusal.said(base));
            None
        };
        if let Some(refusal) = self.instances.copies.borrow_mut().too_deep(base, &subst) {
            return refused(refusal);
        }
        let args: Vec<String> = subst.values().map(ToString::to_string).collect();
        let name = format!("{base}[{}]", args.join(", "));
        let mut seen = self.instances.seen.borrow_mut();
        if !seen.contains(&name) {
            if let Err(refusal) = self.instances.copies.borrow_mut().make(base, self.functions.len()) {
                return refused(refusal);
            }
            seen.insert(name.clone());
            let instance = FunctionInstance { base: base.to_owned(), name: name.clone(), subst };
            self.instances.waiting.borrow_mut().push(instance);
        }
        Some(name)
    }

    /// What a function's type gives back says of its type parameters, given a function's: a
    /// function that can't fail, given where one that `fails E` goes, says `E` is nothing, as
    /// the checker has it.
    fn unify_returns(&self, pattern: &Type, actual: &Type, subst: &mut Subst, nothing: Nothing) {
        match (pattern, actual) {
            (Type::Result(ok, error), plain)
                if !matches!(plain, Type::Result(..) | Type::Unknown | Type::Var(_)) =>
            {
                self.unify_as(ok, plain, subst, nothing);
                if let Type::Param(name) = &**error {
                    subst.entry(name.clone()).or_insert_with(Type::nothing_failed);
                }
            }
            _ => self.unify_as(pattern, actual, subst, nothing),
        }
    }

    /// Works out what the type parameters in `pattern` stand for, given a value's type.
    fn unify(&self, pattern: &Type, actual: &Type, subst: &mut Subst) {
        self.unify_as(pattern, actual, subst, Nothing::SaysNothing);
    }

    /// `unify`, where a `None` given for a type parameter itself says it's nothing, as the
    /// checker has `T` for `same(None)`: one nothing else settled, once what's given has been
    /// gone through.
    fn unify_nothing(&self, pattern: &Type, actual: &Type, subst: &mut Subst) {
        self.unify_as(pattern, actual, subst, Nothing::Settles);
    }

    fn unify_as(&self, pattern: &Type, actual: &Type, subst: &mut Subst, nothing: Nothing) {
        match (pattern, actual) {
            (Type::Param(name), Type::None) if nothing == Nothing::Settles => {
                subst.entry(name.clone()).or_insert(Type::None);
            }
            // A function by name, as `job` given for a `T`, is held as a closure.
            (Type::Param(name), Type::Function(key)) if let Some(arrow) = self.arrow_of(key) => {
                subst.entry(name.clone()).or_insert(arrow);
            }
            (Type::Param(name), actual) => {
                if !matches!(actual, Type::None | Type::Unknown | Type::Var(_)) && !subst.contains_key(name) {
                    subst.insert(name.clone(), actual.clone());
                }
            }
            (Type::List(first), Type::List(second))
            | (Type::Set(first), Type::Set(second))
            | (Type::Iterator(first, _), Type::Iterator(second, _))
            | (Type::Array(first, _), Type::Array(second, _))
            | (Type::Table(first), Type::Table(second))
            | (Type::Id(first), Type::Id(second)) => self.unify_as(first, second, subst, nothing),
            // A `None` given where a `T?` goes says nothing of `T`: it fits any optional.
            (Type::Optional(first), Type::Optional(second)) => self.unify(first, second, subst),
            (Type::Optional(first), other) => self.unify(first, other, subst),
            (Type::Dict(key, value), Type::Dict(other_key, other_value))
            | (Type::Result(key, value), Type::Result(other_key, other_value)) => {
                self.unify_as(key, other_key, subst, nothing);
                self.unify_as(value, other_value, subst, nothing);
            }
            (Type::Tuple(items), Type::Tuple(others)) => {
                for (item, other) in items.iter().zip(others) {
                    self.unify_as(item, other, subst, nothing);
                }
            }
            (Type::Arrow(params, returns), Type::Arrow(others, other_returns)) => {
                for (param, other) in params.iter().zip(others) {
                    self.unify_as(param, other, subst, nothing);
                }
                self.unify_returns(returns, other_returns, subst, nothing);
            }
            // A function passed by name, like `one` for `make: () -> T fails E`: its signature
            // says what `T` and `E` are, each generic type in it as its copy.
            (Type::Arrow(params, returns), Type::Function(key)) => {
                let Some(signature) = self.signatures.get(key) else { return };
                let none = Subst::new();
                for (param, other) in params.iter().zip(&signature.params) {
                    self.unify_as(param, &self.concrete(&other.ty, &none), subst, nothing);
                }
                self.unify_returns(returns, &self.concrete(&signature.returns, &none), subst, nothing);
            }
            (Type::Generic(name, args), Type::Named(copy)) => {
                let Some(instance) = self.type_instance(copy).filter(|instance| instance.base == *name)
                else {
                    return;
                };
                let Some(def) = self.generic_types.get(name.as_str()) else { return };
                for (arg, generic) in args.iter().zip(&def.generics) {
                    if let Some(other) = instance.subst.get(&generic.name) {
                        self.unify_as(arg, other, subst, nothing);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Whether a `None` given for a type parameter settles it, in `unify_as`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Nothing {
    SaysNothing,
    Settles,
}

impl Lowering<'_> {
    /// A type read from the typed tree, as it is in this copy.
    pub(super) fn concrete(&self, ty: &Type) -> Type {
        self.context.concrete(ty, &self.subst)
    }

    /// The type of the expression at a span, as it is in this copy.
    pub(super) fn type_at(&self, span: fennec_syntax::Span) -> Option<Type> {
        if let Some((_, ty)) = self.retyped.iter().rev().find(|(at, _)| *at == span) {
            return Some(ty.clone());
        }
        if let Some(ty) = self.body.expr(span) {
            return Some(self.concrete(ty));
        }
        self.copied.iter().rev().find_map(|(_, body, subst)| {
            let ty = body.expr(span)?;
            Some(match subst {
                Some(subst) => self.context.concrete(ty, subst),
                None => self.concrete(ty),
            })
        })
    }

    /// The type, as the IR holds it, of the name declared at a span in a yield function copied in.
    pub(super) fn copied_name_at(&self, span: fennec_syntax::Span) -> Option<Type> {
        let ty = self.copied.iter().rev().find_map(|(_, body, subst)| {
            let ty = body.declared_at(span)?;
            Some(match subst {
                Some(subst) => self.context.concrete(ty, subst),
                None => self.concrete(ty),
            })
        })?;
        self.held(&ty)
    }

    /// What a call to `key` is to, given the types of its arguments and of what's kept: the
    /// function's name in the IR, and its signature with everything filled in.
    pub(super) fn resolve(
        &self,
        key: &str,
        given: &[Option<Type>],
        returns: Option<&Type>,
    ) -> Option<(String, Signature)> {
        self.resolve_written(key, (&[], Subst::new()), given, returns)
    }

    /// What a call to `key` says when its copy can't be made: why it was refused, or that the
    /// call doesn't say what its types stand for.
    pub(super) fn unresolved(&self, key: &str) -> String {
        match self.context.instances.take_refusal() {
            Some(why) => format!("its call to `{key}` {why}"),
            None => format!("its call to `{key}` doesn't say what its types stand for"),
        }
    }

    /// What the checker worked out that the call at `span` to `callee` gives its type parameters, as
    /// they are in this copy. It has nothing for a call lowering writes itself, nor for one through
    /// an interface, whose function only a copy knows.
    pub(super) fn told_at(&self, span: fennec_syntax::Span, callee: &str) -> Subst {
        let own = self.body.call(span, callee).map(|given| (given, None));
        let copied = || {
            self.copied
                .iter()
                .rev()
                .find_map(|(_, body, subst)| Some((body.call(span, callee)?, subst.as_ref())))
        };
        let Some((given, subst)) = own.or_else(copied) else { return Subst::new() };
        given
            .iter()
            .map(|(name, ty)| (name.clone(), self.context.concrete(ty, subst.unwrap_or(&self.subst))))
            .filter(|(_, ty)| !mentions_param(ty))
            .collect()
    }

    /// The same, with the types written in brackets at the call, which come first, and then what the
    /// checker worked out.
    pub(super) fn resolve_written(
        &self,
        key: &str,
        (written, told): (&[Type], Subst),
        given: &[Option<Type>],
        returns: Option<&Type>,
    ) -> Option<(String, Signature)> {
        let context = self.context;
        context.instances.refused.borrow_mut().take();
        let base = context.base_key(key);
        let raw = context.signatures.get(&base)?;
        let mut subst = key
            .rsplit_once('.')
            .and_then(|(owner, _)| context.type_instance(owner))
            .map(|instance| instance.subst)
            .unwrap_or_default();
        subst.extend(raw.generics.iter().cloned().zip(written.iter().cloned()));
        for (name, ty) in told {
            subst.entry(name).or_insert(ty);
        }
        // What's passed with `ref` is all its type parameter is, so it's read first: a value beside
        // it may be only one member of that, as the `str` in `put_in("words", ref shape)` is.
        let (lent, plain): (Vec<_>, Vec<_>) =
            raw.params.iter().zip(given).partition(|(param, _)| param.is_mut);
        for (param, given) in lent.into_iter().chain(plain) {
            if let Some(given) = given {
                context.unify(&param.ty, given, &mut subst);
            }
        }
        if let Some(returns) = returns {
            context.unify(&raw.returns, returns, &mut subst);
        }
        for (param, given) in raw.params.iter().zip(given) {
            if let Some(given) = given {
                context.unify_nothing(&param.ty, given, &mut subst);
            }
        }
        if let Some(returns) = returns {
            context.unify_nothing(&raw.returns, returns, &mut subst);
        }
        // Generic code can keep what a function it's given gives back, as `result = work()` does. One
        // that gives nothing gives `None` there. The compiler's own functions keep nothing.
        if !context.intrinsics.contains(base.as_str()) {
            for ty in subst.values_mut() {
                *ty = nothing_as_none(std::mem::replace(ty, Type::None));
            }
        }
        let filled = context.instantiate(raw, &subst);
        if !is_generic(raw) {
            return Some((base, filled));
        }
        if leaves_open(&filled) || raw.generics.iter().any(|generic| !subst.contains_key(generic)) {
            return None;
        }
        Some((context.request(&base, subst)?, filled))
    }
}

impl Lowering<'_> {
    /// `for f in fields(T):`, written out once for each of `T`'s public fields in this copy:
    /// `f.name` as the field's name and `f.get(x)` as `x`'s field, of the field's own type. A type
    /// with no fields, like `int`, gives none. A `_` field is private to its type's file, so a
    /// loop written anywhere, as generic code reaching any type, passes it over.
    pub(super) fn each_field(&mut self, names: &[String], iter: &Expr, body: &[Stmt]) -> Lowered<()> {
        let (Some(of), [name]) = (fennec_check::fields_of(iter), names) else {
            return Err("it loops over `fields` in a way that isn't lowered yet".to_owned());
        };
        let ty = match self.subst.get(of) {
            Some(ty) => ty.clone(),
            None => Type::Named(of.to_owned()),
        };
        let fields = match &ty {
            // A copy of a generic struct, like `Pair[int]`, has the generic's fields, with its
            // arguments filled in: the checker's signatures know only `Pair`.
            Type::Named(owner) => {
                let copy = self.context.type_instance(owner);
                let base = copy.as_ref().map_or(owner.as_str(), |copy| copy.base.as_str());
                let subst = copy.as_ref().map(|copy| copy.subst.clone()).unwrap_or_default();
                let found = self.context.signatures.structure(base);
                let fields = found.map(|found| found.fields.iter()).into_iter().flatten();
                fields.map(|(field, ty)| (field.clone(), self.context.concrete(ty, &subst))).collect()
            }
            Type::Generic(..) => return Err("it loops over the fields of a generic struct".to_owned()),
            _ => Vec::new(),
        };
        let each = fennec_check::each_field_type(iter.span.start);
        let exit = self.new_block();
        for (field, field_ty) in fields.into_iter().filter(|(field, _)| !field.starts_with('_')) {
            let mut written = body.to_vec();
            fennec_syntax::visit::in_stmts(&mut written, &mut |expr| field_written(expr, name, &field));
            let outer = self.subst.insert(each.clone(), field_ty);
            // `continue` goes on to the next field, and `break` past them all.
            let next = self.new_block();
            self.loops.push(super::Loop { next, exit, depth: self.leaving.len() });
            let lowered = self.block(&written, super::Tail::Drop);
            self.loops.pop();
            self.finish(Terminator::Jump(next));
            self.current = next;
            match outer {
                Some(outer) => self.subst.insert(each.clone(), outer),
                None => self.subst.remove(&each),
            };
            lowered?;
        }
        self.finish(Terminator::Jump(exit));
        self.current = exit;
        Ok(())
    }
}

/// `f.name` as the field's name, and `f.get(x)` as `x.field`, where `f` is the loop's name for it.
fn field_written(expr: &mut Expr, held: &str, field: &str) {
    let named = |object: &Expr| matches!(&object.kind, ExprKind::Name(found) if found == held);
    match &mut expr.kind {
        ExprKind::Attr { object, name, .. } if named(object) && name == "name" => {
            expr.kind = ExprKind::Str(field.to_owned());
        }
        ExprKind::Call { callee, args } => {
            if let ExprKind::Attr { object, name, .. } = &callee.kind
                && named(object)
                && name == "get"
                && let [given] = args.as_mut_slice()
            {
                let at = given.value.span;
                let read = std::mem::replace(&mut given.value, Expr { kind: ExprKind::None, span: at });
                expr.kind =
                    ExprKind::Attr { object: Box::new(read), name: field.to_owned(), optional: false };
            }
        }
        _ => {}
    }
}
