//! Types still being worked out, and the two ways types combine. `fits` is for a value going
//! where a type is expected, and `join` for a value that can come from several places. Both
//! settle type variables as they go: `[]` is a list of a variable until something is added.
//!
//! Variables live only while a function is checked. One that's still open when the
//! function's check ends means the program doesn't say enough, and is reported where it was
//! made, with the annotation that would settle it.

use std::collections::BTreeMap;

use fennec_syntax::{Diagnostic, Span};

use crate::checker::Checker;
use crate::types::Type;

/// Why a type variable was made, for explaining what to write when nothing settles it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Hole {
    /// The items of `[]`.
    EmptyList,
    /// The items of `set()`.
    EmptySet,
    /// The keys of `{}`.
    EmptyDictKeys,
    /// The values of `{}`.
    EmptyDict,
    /// What a name first given `None` holds otherwise.
    None,
    /// The error `Ok(...)` could have held.
    OkError,
    /// The value `Err(...)` could have held.
    ErrValue,
    /// A type parameter of a generic function, in one call to it.
    TypeParam(String),
    /// A part of something unpacked before its type is known, by its place in it.
    Unpacked(usize),
}

pub(crate) struct Slot {
    pub(crate) value: Option<Type>,
    pub(crate) span: Span,
    pub(crate) hole: Hole,
    /// The name it was first given to, for suggesting where to write its type.
    pub(crate) name: Option<Named>,
}

/// The name something still being worked out was given to.
#[derive(Clone)]
pub(crate) struct Named {
    name: String,
    /// Whether it's a `shared` name, whose type goes in its value.
    shared: bool,
    /// The generic type of what it was given, as `Pile[int]` with how many types it takes, where
    /// what's unknown is inside it: `Pile(items=[])`.
    within: Option<String>,
}

/// What's read before anything says its type, as `items` is by the `print` in
///
/// ```text
/// mut items = []
/// for _ in range(2):
///     stdout.print(items)
///     items.append(job)
/// ```
///
/// What a line needs of a type, as text to print or an order to sort by, is asked as the line is
/// checked, when it can't be told of this one. So a function that reads one is checked twice, the
/// second time with each type the first worked out there from the start, as if it were written.
#[derive(Default)]
pub(crate) struct Early {
    /// Whether what's checked now has read one.
    pub(crate) read: bool,
    /// What the first check worked out, by where its variable was made and why, while the second
    /// one runs. `None` for one the first check made twice, and settled two ways.
    found: BTreeMap<((u32, u32), Hole), Option<Type>>,
}

impl Checker {
    /// Runs `check`, which checks one function or test, and runs it again when it read something
    /// before its type was known, which `check` is told. One inside another is checked again with it.
    /// `written` is where it's written.
    pub(crate) fn known_from_the_start<T>(
        &mut self,
        nested: bool,
        written: Span,
        mut check: impl FnMut(&mut Self, bool) -> T,
    ) -> T {
        if nested || self.again || !self.early.found.is_empty() {
            return check(self, false);
        }
        let around = std::mem::take(&mut self.early.read);
        let (first, reported) = (self.vars.len(), self.diagnostics.len());
        let mut checked = check(self, false);
        // What's wrong already is said first, and a type worked out from it may be wrong too.
        if std::mem::replace(&mut self.early.read, around) && self.diagnostics.len() == reported {
            let mut found = BTreeMap::new();
            for slot in self.vars.iter().skip(first) {
                let Some(ty) = slot.value.as_ref().map(|value| self.settled(value)) else { continue };
                if ty.is_known() {
                    let at = ((slot.span.start, slot.span.end), slot.hole.clone());
                    found
                        .entry(at)
                        .and_modify(|had: &mut Option<Type>| {
                            if had.as_ref() != Some(&ty) {
                                *had = None;
                            }
                        })
                        .or_insert(Some(ty));
                }
            }
            if !found.is_empty() {
                self.early.found = found;
                self.forget_tables_in(written);
                checked = check(self, true);
                self.early.found.clear();
                self.early.read = around;
            }
        }
        checked
    }

    /// Notes that something of type `ty`, already settled, was read: too early to tell what it is,
    /// when it's still being worked out. What a `Result` could have held otherwise doesn't count,
    /// as `Ok(5)`'s error, which what gives it back says.
    pub(crate) fn note_read(&mut self, ty: &Type) {
        if self.early.read || ty.is_known() {
            return;
        }
        let mut early = false;
        ty.map(&mut |part| {
            if let Type::Var(id) = part {
                early |=
                    self.slot(*id).is_some_and(|slot| !matches!(slot.hole, Hole::OkError | Hole::ErrValue));
            }
            None
        });
        self.early.read = early;
    }

    /// Whether what's checked now is checked again if it read something too early: what can't be
    /// told yet is then told there.
    pub(crate) fn told_later(&self, ty: &Type) -> bool {
        self.early.read && self.early.found.is_empty() && !self.settled(ty).is_known()
    }

    /// A new type variable, or the type it had in the first of two checks.
    pub(crate) fn fresh(&mut self, span: Span, hole: Hole) -> Type {
        if !self.early.found.is_empty()
            && let Some(Some(found)) = self.early.found.get(&((span.start, span.end), hole.clone()))
        {
            return found.clone();
        }
        let id = u32::try_from(self.vars.len()).unwrap_or(u32::MAX);
        self.vars.push(Slot { value: None, span, hole, name: None });
        Type::Var(id)
    }

    /// A type with every settled variable replaced by what it was settled to. What fails with
    /// nothing, as a `T fails E` whose `E` was settled by a function that can't fail, is the `T`.
    pub(crate) fn settled(&self, ty: &Type) -> Type {
        ty.map(&mut |part| match part {
            Type::Var(id) => {
                self.slot(*id).and_then(|slot| slot.value.as_ref()).map(|value| self.settled(value))
            }
            Type::Result(value, error) if error.fails_with_nothing() => Some((**value).clone()),
            _ => None,
        })
    }

    fn slot(&self, id: u32) -> Option<&Slot> {
        self.vars.get(usize::try_from(id).ok()?)
    }

    /// Gives a type to be worked out what it turned out to be, and says whether it could.
    ///
    /// A function by name is bound as its function type, so what's worked out from one, as a `T`
    /// given `job`, holds any function that takes and gives back the same, and is built as such.
    fn bind(&mut self, id: u32, ty: &Type) -> bool {
        if *ty == Type::Var(id) {
            return true;
        }
        let ty = &self.with_function_types(ty);
        if ty.mentions(id) {
            return false;
        }
        if let Some(slot) = usize::try_from(id).ok().and_then(|at| self.vars.get_mut(at)) {
            slot.value = Some(ty.clone());
        }
        true
    }

    /// Settles a type to be worked out as `value`, whatever it was settled as before, which is given
    /// back.
    pub(crate) fn settle_again(&mut self, id: u32, value: Option<Type>) -> Option<Type> {
        let slot = usize::try_from(id).ok().and_then(|at| self.vars.get_mut(at))?;
        std::mem::replace(&mut slot.value, value)
    }

    /// Whether two generators fail the same way: neither can fail, or both fail with the same
    /// error. An error already reported as unknown is the same as any.
    pub(crate) fn same_failure(&self, failure: Option<&Type>, other: Option<&Type>) -> bool {
        match (failure, other) {
            (None, None) => true,
            (Some(failure), Some(other)) => {
                let (failure, other) = (self.settled(failure), self.settled(other));
                failure == other || matches!(failure, Type::Unknown) || matches!(other, Type::Unknown)
            }
            _ => false,
        }
    }

    /// Whether a value of type `actual` can go where `expected` is wanted, settling any
    /// variables that make it fit. Something already reported as unknown fits anything.
    pub(crate) fn fits(&mut self, expected: &Type, actual: &Type) -> bool {
        let (expected, actual) = (self.settled(expected), self.settled(actual));
        match (&expected, &actual) {
            (Type::Unknown, other) | (other, Type::Unknown) => {
                self.nothing_to_tell(other);
                true
            }
            (Type::Var(id), other) | (other, Type::Var(id)) => self.bind(*id, other),
            _ if expected == actual => true,
            // A `LiteralStr` goes anywhere a `str` does; a `str` never goes where one is asked for.
            (Type::Str, Type::LiteralStr) | (Type::Optional(_), Type::None) => true,
            (Type::Optional(inner), Type::Optional(other)) => self.fits(inner, other),
            (Type::Optional(inner), other) => self.fits(inner, other),
            (Type::Errors(names), Type::Named(name)) => names.contains(name),
            (Type::Errors(names), Type::Errors(others)) => others.iter().all(|name| names.contains(name)),
            (Type::List(a), Type::List(b))
            | (Type::Set(a), Type::Set(b))
            | (Type::Id(a), Type::Id(b))
            | (Type::Table(a), Type::Table(b)) => self.fits(a, b),
            // What a generator fails with is where its failure is read from, so it has to be the
            // same error, not one of several that holds it: the layouts differ.
            (Type::Iterator(a, failure), Type::Iterator(b, other)) => {
                self.same_failure(failure.as_deref(), other.as_deref()) && self.fits(a, b)
            }
            (Type::Dict(k1, v1), Type::Dict(k2, v2)) | (Type::Result(k1, v1), Type::Result(k2, v2)) => {
                self.fits(k1, k2) && self.fits(v1, v2)
            }
            (Type::Array(a, n), Type::Array(b, m)) if n == m => self.fits(a, b),
            (Type::Tuple(a), Type::Tuple(b)) if a.len() == b.len() => {
                a.iter().zip(b).all(|(a, b)| self.fits(a, b))
            }
            // A generic type's arguments are exactly what's wanted, not only something that fits:
            // a `shared` value or a `Sender` made with one is written and read through the other,
            // so a `Sender[int]` given where a `Sender[int?]` goes could be sent a `None`.
            (Type::Generic(n1, a), Type::Generic(n2, b)) if n1 == n2 && a.len() == b.len() => {
                a.iter().zip(b).all(|(a, b)| self.fits(a, b) && self.holds_the_same(a, b))
            }
            // A function named as a value, like `handle` in `server.serve(handle)`, fits a function
            // type that takes and gives back what its signature does.
            (Type::Arrow(params, returns), Type::Function(key)) => self.function_fits(params, returns, key),
            (Type::Arrow(p1, r1), Type::Arrow(p2, r2)) if p1.len() == p2.len() => {
                p1.iter().zip(p2).all(|(a, b)| self.fits(b, a)) && self.gives_back_fits(r1, r2)
            }
            // A member goes where its union is wanted, and so does a union of some of its members.
            (Type::Union(members), Type::Union(others)) => {
                others.iter().all(|other| self.member_fits(members, other))
            }
            // A function goes where a union's one function member is wanted, if it fits that, as a
            // named one does where `Router | (Request) -> Response` goes. With two, which one an
            // arrow is can't be told.
            (Type::Union(members), other @ (Type::Function(_) | Type::Arrow(..)))
                if !members.contains(other) =>
            {
                match Type::Union(members.clone()).arrow_member() {
                    Some(arrow) => self.fits(&arrow, other),
                    None => false,
                }
            }
            // Which member one that holds what was refused is can't be told: any it could be will do.
            (Type::Union(members), other) if other.has_refused() => {
                members.iter().any(|member| self.fits(member, other))
            }
            (Type::Union(members), other) => self.member_fits(members, other),
            _ => false,
        }
    }

    /// Settles what's still to be worked out of a type that goes where one that's already reported
    /// is wanted, as an empty `{}` does for a field whose type is refused: nothing will say what it
    /// holds, and that's the mistake already told.
    fn nothing_to_tell(&mut self, ty: &Type) {
        let mut open = Vec::new();
        ty.map(&mut |part| {
            if let Type::Var(id) = part {
                open.push(*id);
            }
            None
        });
        for id in open {
            self.bind(id, &Type::Unknown);
        }
    }

    /// Whether a type is one of a union's members, settling what a call is still to work out from
    /// it: a `list[int]` given where a `list[T] | str` goes says that `T` is an `int`. Which member
    /// it is has to be plain, so only one of its kind may have something to work out.
    fn member_fits(&mut self, members: &[Type], other: &Type) -> bool {
        if members.contains(other) {
            return true;
        }
        let alike = |member: &&Type| match (member, other) {
            (Type::Generic(name, _), Type::Generic(given, _)) => name == given,
            (member, other) => std::mem::discriminant(*member) == std::mem::discriminant(other),
        };
        let mut open = members.iter().filter(|member| !member.is_known()).filter(alike);
        match (open.next(), open.next()) {
            (Some(member), None) => self.fits(member, other) && self.holds_the_same(member, other),
            _ => false,
        }
    }

    /// Whether `actual`, which fits `expected`, is also all that `expected` can hold, as what's
    /// written through has to be: a `list[int]` passed with `ref` where a `list[int?]` goes could
    /// be given a `None` it can't hold. Something already reported as unknown is the same as any,
    /// and a function named as a value is the same as the function type it fits.
    pub(crate) fn holds_the_same(&mut self, expected: &Type, actual: &Type) -> bool {
        let (expected, actual) = (self.settled(expected), self.settled(actual));
        match (&expected, &actual) {
            (Type::Unknown | Type::Var(_), _) | (_, Type::Unknown | Type::Var(_)) => true,
            _ if expected == actual => true,
            // A named function is one value, so it's the same as each function type it fits.
            (Type::Arrow(..), Type::Function(_)) => self.fits(&expected, &actual),
            (Type::Function(_), Type::Arrow(..)) => {
                self.fits(&expected, &actual) && self.fits(&actual, &expected)
            }
            (Type::List(a), Type::List(b))
            | (Type::Set(a), Type::Set(b))
            | (Type::Id(a), Type::Id(b))
            | (Type::Table(a), Type::Table(b))
            | (Type::Optional(a), Type::Optional(b)) => self.holds_the_same(a, b),
            (Type::Array(a, n), Type::Array(b, m)) => n == m && self.holds_the_same(a, b),
            (Type::Dict(k1, v1), Type::Dict(k2, v2)) | (Type::Result(k1, v1), Type::Result(k2, v2)) => {
                self.holds_the_same(k1, k2) && self.holds_the_same(v1, v2)
            }
            (Type::Tuple(a), Type::Tuple(b)) if a.len() == b.len() => {
                a.iter().zip(b).all(|(a, b)| self.holds_the_same(a, b))
            }
            (Type::Generic(n1, a), Type::Generic(n2, b)) if n1 == n2 && a.len() == b.len() => {
                a.iter().zip(b).all(|(a, b)| self.holds_the_same(a, b))
            }
            _ => false,
        }
    }

    /// Whether `expected` holds, somewhere `actual` holds a function that can't fail, a function
    /// that can: what's changed with `ref` could then be given one that fails.
    pub(crate) fn takes_a_failing_function(&mut self, expected: &Type, actual: &Type) -> bool {
        let (expected, actual) = (self.settled(expected), self.settled(actual));
        match (&expected, &actual) {
            (Type::Arrow(_, wanted), Type::Arrow(_, given)) => {
                let (wanted, given) = (self.settled(wanted), self.settled(given));
                matches!(wanted, Type::Result(..)) && !matches!(given, Type::Result(..))
            }
            (Type::List(a), Type::List(b))
            | (Type::Set(a), Type::Set(b))
            | (Type::Optional(a), Type::Optional(b))
            | (Type::Array(a, _), Type::Array(b, _)) => self.takes_a_failing_function(a, b),
            (Type::Dict(k1, v1), Type::Dict(k2, v2)) => {
                self.takes_a_failing_function(k1, k2) || self.takes_a_failing_function(v1, v2)
            }
            (Type::Tuple(a), Type::Tuple(b)) | (Type::Generic(_, a), Type::Generic(_, b)) => {
                a.iter().zip(b).any(|(a, b)| self.takes_a_failing_function(a, b))
            }
            _ => false,
        }
    }

    /// Whether the function `key` can go where a `(params) -> returns` is wanted. A generic
    /// one, or one with a `mut` parameter, can't: a call through the type can't say which types
    /// it stands for or pass anything `mut`.
    fn function_fits(&mut self, params: &[Type], returns: &Type, key: &str) -> bool {
        let Some(signature) = self.signature(key) else { return false };
        signature.generics.is_empty()
            && signature.params.len() == params.len()
            && signature
                .params
                .iter()
                .zip(params)
                .all(|(param, ty)| !param.is_mut && self.fits(&param.ty, ty))
            && self.gives_back_fits(returns, &signature.returns)
    }

    /// Whether a function giving back `actual` goes where one giving back `expected` is wanted:
    /// what it gives fits, or it can't fail where one that `fails E` goes, giving what fits the
    /// `T`. An `E` still to be worked out is then nothing, so a call through it can't fail.
    fn gives_back_fits(&mut self, expected: &Type, actual: &Type) -> bool {
        let (expected, actual) = (self.settled(expected), self.settled(actual));
        match (&expected, &actual) {
            (Type::Result(value, error), plain)
                if !matches!(plain, Type::Result(..) | Type::Var(_) | Type::Unknown) =>
            {
                if let Type::Var(id) = self.settled(error) {
                    self.bind(id, &Type::nothing_failed());
                }
                self.fits(value, plain)
            }
            _ => self.fits(&expected, &actual),
        }
    }

    /// The type of a value that comes from either `a` or `b`, or `None` when they don't fit
    /// together. `None` and a `T` make a `T?`, and different errors make one of them.
    pub(crate) fn join(&mut self, a: &Type, b: &Type) -> Option<Type> {
        let (a, b) = (self.settled(a), self.settled(b));
        Some(match (&a, &b) {
            _ if a == b => a,
            (Type::Unknown, other) | (other, Type::Unknown) => other.clone(),
            (Type::Var(_), Type::None) | (Type::None, Type::Var(_)) => {
                Type::Optional(Box::new(if a == Type::None { b } else { a }))
            }
            (Type::Var(id), other) | (other, Type::Var(id)) => {
                let other = other.clone();
                return self.bind(*id, &other).then_some(other);
            }
            (Type::None, other) | (other, Type::None) => Type::or_none(other.clone()),
            (Type::Optional(inner), other) | (other, Type::Optional(inner)) => {
                let other = other.without_none();
                Type::optional(self.join(inner, &other)?)
            }
            (Type::List(a), Type::List(b)) => Type::list(self.join(a, b)?),
            (Type::Array(a, n), Type::Array(b, m)) if n == m => Type::Array(Box::new(self.join(a, b)?), *n),
            (Type::Set(a), Type::Set(b)) => Type::Set(Box::new(self.join(a, b)?)),
            (Type::Iterator(a, failure), Type::Iterator(b, other))
                if self.same_failure(failure.as_deref(), other.as_deref()) =>
            {
                Type::Iterator(Box::new(self.join(a, b)?), failure.clone().or_else(|| other.clone()))
            }
            (Type::Id(a), Type::Id(b)) => Type::Id(Box::new(self.join(a, b)?)),
            (Type::Table(a), Type::Table(b)) => Type::Table(Box::new(self.join(a, b)?)),
            (Type::Dict(k1, v1), Type::Dict(k2, v2)) => {
                Type::Dict(Box::new(self.join(k1, k2)?), Box::new(self.join(v1, v2)?))
            }
            (Type::Result(v1, e1), Type::Result(v2, e2)) => {
                Type::result(self.join(v1, v2)?, self.join(e1, e2)?)
            }
            (Type::Tuple(a), Type::Tuple(b)) if a.len() == b.len() => Type::Tuple(self.join_each(a, b)?),
            // Two functions that take and give back the same are one function type.
            (Type::Function(first), Type::Function(second)) => self.functions_joined(first, second)?,
            (Type::Arrow(params, returns), Type::Function(key))
            | (Type::Function(key), Type::Arrow(params, returns))
                if self.function_fits(params, returns, key) =>
            {
                Type::Arrow(params.clone(), returns.clone())
            }
            (Type::Generic(n1, a), Type::Generic(n2, b)) if n1 == n2 && a.len() == b.len() => {
                // Neither is made into the other, so a `Box[int]` and a `Box[None]` aren't a
                // `Box[int?]`: each is built as one where that's what's expected.
                let both = Type::Generic(n1.clone(), self.join_each(a, b)?);
                let is_both = |checker: &mut Self, types: &[Type]| {
                    checker.fits(&both, &Type::Generic(n1.clone(), types.to_vec()))
                };
                if !is_both(self, a) || !is_both(self, b) {
                    return None;
                }
                both
            }
            _ => return self.error_union(&a, &b),
        })
    }

    /// The function type two functions both are, as `(int) -> int` for two `def f(x: int) -> int`:
    /// `None` when they take or give back something else, or when one has type parameters or a
    /// `ref` parameter, which no function type says.
    fn functions_joined(&mut self, first: &str, second: &str) -> Option<Type> {
        let Type::Arrow(params, returns) = self.function_type(first)? else { return None };
        self.function_fits(&params, &returns, second).then_some(Type::Arrow(params, returns))
    }

    /// The function type a function is, as `(int) -> int` for `def f(x: int) -> int`: `None` for one
    /// with type parameters or a `ref` parameter, which no function type says.
    fn function_type(&mut self, key: &str) -> Option<Type> {
        let signature = self.signature(key)?;
        if !signature.generics.is_empty() || signature.params.iter().any(|param| param.is_mut) {
            return None;
        }
        let params: Vec<Type> = signature.params.iter().map(|param| self.settled(&param.ty)).collect();
        let returns = self.settled(&signature.returns);
        Some(Type::Arrow(params, Box::new(returns)))
    }

    /// A type with each function in it, as `[one]`'s are the function `one`, as its function type,
    /// which says what any other put there takes and gives back.
    pub(crate) fn with_function_types(&mut self, ty: &Type) -> Type {
        let settled = self.settled(ty);
        settled.map(&mut |part| match part {
            Type::Function(key) => self.function_type(key),
            _ => None,
        })
    }

    fn join_each(&mut self, a: &[Type], b: &[Type]) -> Option<Vec<Type>> {
        a.iter().zip(b).map(|(a, b)| self.join(a, b)).collect()
    }

    /// Joins every type in a list. An empty list joins to `None`, like types that don't fit.
    pub(crate) fn join_all<'t>(&mut self, types: impl IntoIterator<Item = &'t Type>) -> Option<Type> {
        let mut types = types.into_iter();
        let first = types.next()?.clone();
        types.try_fold(first, |joined, ty| self.join(&joined, ty))
    }

    /// Two errors, or sets of them, as one set.
    fn error_union(&self, a: &Type, b: &Type) -> Option<Type> {
        let mut names = Vec::new();
        for ty in [a, b] {
            match ty {
                Type::Named(name) if self.is_error_type(ty) => names.push(name.clone()),
                Type::Errors(several) => names.extend(several.iter().cloned()),
                _ => return None,
            }
        }
        names.sort();
        names.dedup();
        Some(Type::Errors(names))
    }

    /// Notes that the variables in a type were given to a name, for messages about them.
    pub(crate) fn name_vars(&mut self, ty: &Type, name: &str) {
        let settled = self.settled(ty);
        let shared = matches!(&settled, Type::Generic(kind, _) if kind == crate::lock::SHARED);
        let within = match &settled {
            Type::Generic(kind, args) if !shared => {
                Some(format!("{kind}[{}]", vec!["int"; args.len()].join(", ")))
            }
            _ => None,
        };
        settled.map(&mut |part| {
            if let Type::Var(id) = part
                && let Some(slot) = usize::try_from(*id).ok().and_then(|at| self.vars.get_mut(at))
                && slot.name.is_none()
            {
                slot.name = Some(Named { name: name.to_owned(), shared, within: within.clone() });
            }
            None
        });
    }

    /// The variables made since `first` that nothing settled, with where each was made.
    pub(crate) fn open_since(&self, first: usize, types: &[Type]) -> Vec<(u32, Span, Hole, Option<Named>)> {
        let mut open: Vec<(u32, Span, Hole, Option<Named>)> = Vec::new();
        for ty in types {
            let settled = self.settled(ty);
            settled.map(&mut |part| {
                if let Type::Var(id) = part
                    && usize::try_from(*id).is_ok_and(|at| at >= first)
                    && !open.iter().any(|(seen, ..)| seen == id)
                    && let Some(slot) = self.slot(*id)
                {
                    open.push((*id, slot.span, slot.hole.clone(), slot.name.clone()));
                }
                None
            });
        }
        open.sort_by_key(|(_, span, ..)| (span.start, span.end));
        open
    }
}

/// What to say about a variable nothing settled. `name` is the name it was given to.
pub(crate) fn unsettled(hole: &Hole, span: Span, name: Option<&Named>) -> Diagnostic {
    let named = |example: &str, written: &str| match name {
        Some(Named { within: Some(ty), .. }) => {
            format!("write the types it takes in brackets, as `{ty}(...)`")
        }
        Some(Named { name, shared: true, .. }) if *hole != Hole::None => {
            let ty = written.split(" = ").next().unwrap_or(written);
            format!("write its type in the value, like `shared {name} = {ty}()`")
        }
        Some(Named { shared: true, .. }) => {
            "give it a value first, or change it in a `lock` to one that isn't None".to_owned()
        }
        // `_ = None`, by the name of its own each `_` has.
        Some(Named { name, .. }) if name.starts_with(&format!("_{}", fennec_syntax::visit::HIDDEN)) => {
            "take this line out: it throws away a value with nothing in it".to_owned()
        }
        Some(Named { name, .. }) => format!("write the type with the name, like `{name}: {written}`"),
        None => format!("write the type with the name, like `{example}: {written}`"),
    };
    let (message, help) = match hole {
        Hole::EmptyList => ("can't tell what this empty list holds", named("items", "list[int] = []")),
        Hole::EmptySet => ("can't tell what this empty set holds", named("seen", "set[str] = set()")),
        Hole::EmptyDictKeys | Hole::EmptyDict => {
            ("can't tell what this empty dict holds", named("scores", "dict[str, int] = {}"))
        }
        Hole::None => ("can't tell what this holds when it isn't None", named("target", "Enemy? = None")),
        Hole::OkError => (
            "can't tell what error this result could hold",
            "use it where its error type is known, like the value of a function that fails".to_owned(),
        ),
        Hole::ErrValue => (
            "can't tell what value this result could hold",
            "use it where its value type is known, like the value of a function that returns one".to_owned(),
        ),
        Hole::Unpacked(_) => ("can't tell what these names hold", named("pairs", "list[(str, int)] = []")),
        Hole::TypeParam(name) => {
            return Diagnostic::new(format!("can't tell what `{name}` is in this call"), span)
                .with_help("write the type in brackets after the name, as `loaded[int](...)`, or pass values that show it");
        }
    };
    Diagnostic::new(message, span).with_help(help)
}
