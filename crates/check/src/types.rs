//! Types as the checker sees them. How they combine (a value that can come from several
//! places, or a value going where a type is expected) is in `infer`, since that can settle
//! types still being worked out.

use std::fmt;

/// The type of a value.
///
/// A program that checks without errors has no `Unknown` or `Var` anywhere in its
/// signatures or typed tree: every type is fully known.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Type {
    /// A type the checker couldn't work out because of a mistake it has already reported.
    Unknown,
    /// What a function returns when it has nothing to return.
    Unit,
    /// The type of `None` on its own.
    None,
    Bool,
    /// `int`, which is also `i64`: one type, written either way.
    Int,
    /// `float`, which is also `f64`.
    Float,
    /// A number of another size: `i8` to `i32`, `u8` to `u64`, or `f32`.
    Sized(Num),
    Str,
    /// `LiteralStr`: a `str` written in the source as a literal, or literals joined with `+`,
    /// never one made while the program runs. It goes anywhere a `str` does, but a `str` never
    /// goes where it's asked for. Only the checker has it: what's given to lowering writes
    /// it as `str`.
    LiteralStr,
    /// Binary data: a run of bytes, each an int from 0 to 255.
    Bytes,
    List(Box<Type>),
    /// `array[T, N]`: exactly `N` items, held where the array is, with no block of their own.
    Array(Box<Type>, u64),
    Set(Box<Type>),
    Dict(Box<Type>, Box<Type>),
    /// A generator: items one at a time, as they're asked for, once. The second is what asking
    /// for an item can fail with: the error a generator function says it fails with, kept with
    /// the generator so whatever loops over it knows what its failure is. `None` for one that
    /// can't fail, which is every `Iterator[T]` written in a program, since a failing one has no
    /// written form.
    Iterator(Box<Type>, Option<Box<Type>>),
    Tuple(Vec<Type>),
    /// `T?`: a `T`, or `None`.
    Optional(Box<Type>),
    /// What something that can fail gives back: a value, or an error of the second type.
    Result(Box<Type>, Box<Type>),
    /// A struct, enum or error, or a capability like `Stdout`.
    Named(String),
    /// A struct with type parameters, and the type given for each: `Deque[int]`.
    Generic(String, Vec<Type>),
    /// An `Id` from a `Table` of the given type.
    Id(Box<Type>),
    Table(Box<Type>),
    /// A function, by its name in the signature table.
    Function(String),
    /// An arrow function: the types of its parameters, and what it gives back.
    Arrow(Vec<Type>, Box<Type>),
    /// A type parameter of a generic function or type: `T` in `def first[T](items: list[T]) -> T`
    /// or `struct Deque[T]:`. Each use fills in one type for it.
    Param(String),
    /// One of several error types, in name order: what something gives back when it can
    /// fail in more than one way.
    Errors(Vec<String>),
    /// `Circle | Square`: a value that's exactly one of these types, in the order they're
    /// shown, with none of them a union, `None` or a type parameter, and none twice.
    Union(Vec<Type>),
    /// A type still being worked out inside one function, like the items of `[]` before
    /// anything is added. It's settled, or reported, before the function's check ends.
    Var(u32),
}

/// The sizes of number besides `int` and `float`, which are `i64` and `f64`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Num {
    I8,
    I16,
    I32,
    U8,
    U16,
    U32,
    U64,
    F32,
}

impl Num {
    /// Every size, in the order they're listed.
    pub const ALL: [Num; 8] = [Num::I8, Num::I16, Num::I32, Num::U8, Num::U16, Num::U32, Num::U64, Num::F32];

    /// The name it's written with.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Num::I8 => "i8",
            Num::I16 => "i16",
            Num::I32 => "i32",
            Num::U8 => "u8",
            Num::U16 => "u16",
            Num::U32 => "u32",
            Num::U64 => "u64",
            Num::F32 => "f32",
        }
    }

    /// How many bits it has.
    #[must_use]
    pub fn bits(self) -> u32 {
        match self {
            Num::I8 | Num::U8 => 8,
            Num::I16 | Num::U16 => 16,
            Num::I32 | Num::U32 | Num::F32 => 32,
            Num::U64 => 64,
        }
    }

    /// Whether it's a float.
    #[must_use]
    pub fn is_float(self) -> bool {
        self == Num::F32
    }

    /// Whether it's an integer that can't be negative.
    #[must_use]
    pub fn is_unsigned(self) -> bool {
        matches!(self, Num::U8 | Num::U16 | Num::U32 | Num::U64)
    }

    /// The least and greatest integer it holds, for an integer size.
    #[must_use]
    pub fn range(self) -> Option<(i128, i128)> {
        let bits = self.bits();
        match self {
            Num::F32 => None,
            _ if self.is_unsigned() => Some((0, (1_i128 << bits) - 1)),
            _ => Some((-(1_i128 << (bits - 1)), (1_i128 << (bits - 1)) - 1)),
        }
    }

    /// The size written with this name.
    #[must_use]
    pub fn named(name: &str) -> Option<Num> {
        Num::ALL.into_iter().find(|num| num.name() == name)
    }
}

/// Whether a float is finite but rounds to an infinite `f32`, past an `f32`'s largest: one that
/// doesn't fit. Rounding to the nearest `f32` is silent, so one a little past the largest that
/// rounds back to it fits, and NaN and infinity convert as themselves.
#[must_use]
#[expect(clippy::cast_possible_truncation, reason = "rounding to the nearest f32 is what's asked")]
pub fn past_f32(x: f64) -> bool {
    x.is_finite() && (x as f32).is_infinite()
}

/// Whether a `float` holds this whole number exactly, or an `f32` does when `small` says.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "what's lost is what's asked"
)]
pub(crate) fn exact_float(whole: i64, small: bool) -> bool {
    let held = if small { f64::from(whole as f32) } else { whole as f64 };
    held as i128 == i128::from(whole)
}

/// What a program says as it stops when `f32(x)` is given a finite float past an `f32`'s largest,
/// before the float: in the words a sized integer's conversion uses, with the range an `f32`
/// prints as.
pub const F32_DOESNT_FIT: &str = "it doesn't fit in f32, which holds -3.4028235e+38 to 3.4028235e+38: ";

impl Type {
    pub(crate) fn list(item: Type) -> Type {
        Type::List(Box::new(item))
    }

    /// A generator of `item` that can't fail: what `Iterator[T]` written in a program is.
    #[must_use]
    pub fn iterator(item: Type) -> Type {
        Type::Iterator(Box::new(item), None)
    }

    /// A generator of `item` whose items can fail with `error`, as a generator function's call
    /// gives, or one that can't when `error` is `None`.
    #[must_use]
    pub fn generating(item: Type, error: Option<Type>) -> Type {
        Type::Iterator(Box::new(item), error.map(Box::new))
    }

    /// What asking a generator for an item can fail with, for a generator that can fail.
    #[must_use]
    pub fn generator_failure(&self) -> Option<&Type> {
        match self {
            Type::Iterator(_, failure) => failure.as_deref(),
            _ => None,
        }
    }

    /// What each generator that can fail in a value of this type fails with, at any depth: the
    /// value's own, and one in a list, a tuple, a dict, an optional, a generic type's copy, a
    /// union's member, or what a generator gives.
    #[must_use]
    pub fn held_generator_failures(&self) -> Vec<&Type> {
        let mut failures = Vec::new();
        self.gather_generator_failures(&mut failures);
        failures
    }

    fn gather_generator_failures<'t>(&'t self, failures: &mut Vec<&'t Type>) {
        let held: Vec<&Type> = match self {
            Type::Iterator(item, failure) => {
                failures.extend(failure.as_deref());
                vec![item]
            }
            Type::List(inner)
            | Type::Array(inner, _)
            | Type::Set(inner)
            | Type::Optional(inner)
            | Type::Table(inner)
            | Type::Result(inner, _) => vec![inner],
            Type::Dict(key, value) => vec![key, value],
            Type::Tuple(items) | Type::Generic(_, items) | Type::Union(items) => items.iter().collect(),
            _ => Vec::new(),
        };
        for inner in held {
            inner.gather_generator_failures(failures);
        }
    }

    /// `T?`, an optional of `inner`. An optional of an optional stays one, `T??`, so a generic's
    /// `T?` of an optional `T` still tells "nothing there" from "a `None` there".
    pub(crate) fn optional(inner: Type) -> Type {
        match inner {
            Type::None | Type::Unknown => inner,
            other => Type::Optional(Box::new(other)),
        }
    }

    /// `inner` or `None`: `inner` itself when it can already be `None`, else `inner?`. A chain that
    /// stops at the first missing step, and a value joined with `None`, are missing one way only.
    pub(crate) fn or_none(inner: Type) -> Type {
        match inner {
            Type::Optional(_) => inner,
            other => Type::optional(other),
        }
    }

    pub(crate) fn result(value: Type, error: Type) -> Type {
        Type::Result(Box::new(value), Box::new(error))
    }

    /// What a function that can't fail fails with, where one that `fails E` was wanted: no error.
    #[must_use]
    pub fn nothing_failed() -> Type {
        Type::Errors(Vec::new())
    }

    /// Whether this is [`Type::nothing_failed`].
    #[must_use]
    pub fn fails_with_nothing(&self) -> bool {
        matches!(self, Type::Errors(names) if names.is_empty())
    }

    pub(crate) fn named(name: &str) -> Type {
        Type::Named(name.to_owned())
    }

    /// Whether this might be `None`, so it can't be used as a value yet.
    pub(crate) fn maybe_none(&self) -> bool {
        matches!(self, Type::None | Type::Optional(_))
    }

    /// The value inside an optional, once it's known not to be `None`.
    pub(crate) fn without_none(&self) -> Type {
        match self {
            Type::Optional(inner) => inner.as_ref().clone(),
            Type::None => Type::Unknown,
            other => other.clone(),
        }
    }

    /// The function type an arrow written where this goes takes its parameters' types from: this,
    /// or a union's one function member, as `(Request) -> Response` in `Router | (Request) -> Response`.
    pub(crate) fn arrow_member(&self) -> Option<Type> {
        match self {
            Type::Arrow(..) => Some(self.clone()),
            Type::Union(members) => {
                let mut arrows = members.iter().filter(|member| matches!(member, Type::Arrow(..)));
                match (arrows.next(), arrows.next()) {
                    (Some(arrow), None) => Some(arrow.clone()),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The short name messages use for a value of this type, as in "this is a list".
    pub(crate) fn kind(&self) -> String {
        match self {
            Type::Unknown | Type::Var(_) => "value".to_owned(),
            Type::Unit => "nothing".to_owned(),
            Type::None => "None".to_owned(),
            Type::Bool => "bool".to_owned(),
            Type::Int => "int".to_owned(),
            Type::Float => "float".to_owned(),
            Type::Sized(num) => num.name().to_owned(),
            Type::Str => "str".to_owned(),
            Type::LiteralStr => "LiteralStr".to_owned(),
            Type::Bytes => "bytes".to_owned(),
            Type::List(_) => "list".to_owned(),
            Type::Array(..) => "array".to_owned(),
            Type::Set(_) => "set".to_owned(),
            Type::Iterator(..) => "Iterator".to_owned(),
            Type::Dict(..) => "dict".to_owned(),
            Type::Tuple(_) => "tuple".to_owned(),
            Type::Optional(inner) => format!("{}?", inner.kind()),
            Type::Result(..) => "result".to_owned(),
            Type::Named(name) | Type::Param(name) | Type::Generic(name, _) => name.clone(),
            Type::Id(_) => "Id".to_owned(),
            Type::Table(_) => "Table".to_owned(),
            Type::Function(_) | Type::Arrow(..) => "function".to_owned(),
            Type::Errors(_) => "error".to_owned(),
            Type::Union(members) => {
                last_arrows(members).iter().map(ToString::to_string).collect::<Vec<_>>().join(" | ")
            }
        }
    }

    /// The same type with each `LiteralStr` in it a `str`: what a value is once it's used for
    /// anything but going where a `LiteralStr` is asked for, and what lowering is given.
    #[must_use]
    pub fn without_literal(&self) -> Type {
        self.map(&mut |part| matches!(part, Type::LiteralStr).then_some(Type::Str))
    }

    /// Whether a `LiteralStr` is anywhere in this type.
    pub(crate) fn has_literal(&self) -> bool {
        matches!(self, Type::LiteralStr) || self.children().iter().any(|child| child.has_literal())
    }

    /// Whether this is a list, str, bytes, dict or set: something with a length.
    pub(crate) fn is_collection(&self) -> bool {
        matches!(
            self,
            Type::List(_)
                | Type::Array(..)
                | Type::Str
                | Type::LiteralStr
                | Type::Bytes
                | Type::Dict(..)
                | Type::Set(_)
        )
    }

    /// Whether every part of this type is known: no `Unknown` and no `Var` inside.
    pub fn is_known(&self) -> bool {
        match self {
            Type::Unknown | Type::Var(_) => false,
            other => other.children().iter().all(|child| child.is_known()),
        }
    }

    /// Whether part of this type was refused, which is told already.
    pub(crate) fn has_refused(&self) -> bool {
        *self == Type::Unknown || self.children().iter().any(|child| child.has_refused())
    }

    /// Whether a type parameter is part of this type, as `T` is of `list[T]`.
    pub(crate) fn has_params(&self) -> bool {
        match self {
            Type::Param(_) => true,
            other => other.children().iter().any(|child| child.has_params()),
        }
    }

    /// How many types are written in it, itself included: 3 for `dict[str, int]`.
    pub(crate) fn size(&self) -> usize {
        1 + self.children().into_iter().map(Self::size).sum::<usize>()
    }

    /// How deep the types in it nest: 1 for an `int`, 3 for a `list[list[int]]`.
    pub(crate) fn depth(&self) -> usize {
        1 + self.children().into_iter().map(Type::depth).max().unwrap_or(0)
    }

    /// The types directly inside this one.
    pub(crate) fn children(&self) -> Vec<&Type> {
        match self {
            Type::List(inner)
            | Type::Array(inner, _)
            | Type::Set(inner)
            | Type::Iterator(inner, None)
            | Type::Optional(inner)
            | Type::Id(inner)
            | Type::Table(inner) => {
                vec![inner]
            }
            Type::Iterator(item, Some(failure)) => vec![item, failure],
            Type::Dict(a, b) | Type::Result(a, b) => vec![a, b],
            Type::Tuple(items) | Type::Generic(_, items) | Type::Union(items) => items.iter().collect(),
            Type::Arrow(params, ret) => params.iter().chain(std::iter::once(ret.as_ref())).collect(),
            _ => Vec::new(),
        }
    }

    /// The same type with each part that `change` gives another for replaced by it, innermost
    /// first: how code outside the checker rewrites a type, as lowering writes a copy of a generic
    /// type as the type given its arguments.
    #[must_use]
    pub fn replaced(&self, change: &mut dyn FnMut(&Type) -> Option<Type>) -> Type {
        self.map(change)
    }

    /// The same type with every part rewritten by `change`, innermost parts first. Parts
    /// `change` gives `None` for stay as they are.
    pub(crate) fn map(&self, change: &mut dyn FnMut(&Type) -> Option<Type>) -> Type {
        let mut inner = |ty: &Type| Box::new(ty.map(change));
        let mapped = match self {
            Type::List(item) => Type::List(inner(item)),
            Type::Array(item, size) => Type::Array(inner(item), *size),
            Type::Set(item) => Type::Set(inner(item)),
            Type::Iterator(item, failure) => {
                let failure = failure.as_ref().map(|failure| inner(failure));
                Type::Iterator(inner(item), failure)
            }
            Type::Optional(item) => Type::optional(*inner(item)),
            Type::Id(item) => Type::Id(inner(item)),
            Type::Table(item) => Type::Table(inner(item)),
            Type::Dict(a, b) => Type::Dict(inner(a), inner(b)),
            Type::Result(a, b) => Type::Result(inner(a), inner(b)),
            Type::Tuple(items) => Type::Tuple(items.iter().map(|item| *inner(item)).collect()),
            Type::Union(members) => Type::Union(members.iter().map(|member| *inner(member)).collect()),
            Type::Generic(name, items) => {
                Type::Generic(name.clone(), items.iter().map(|item| *inner(item)).collect())
            }
            Type::Arrow(params, ret) => {
                Type::Arrow(params.iter().map(|param| *inner(param)).collect(), inner(ret))
            }
            other => other.clone(),
        };
        change(&mapped).unwrap_or(mapped)
    }

    /// The name of the struct, enum, error or capability this is a value of.
    /// The name a type's methods are kept under: a struct's or enum's own name, or a built-in
    /// type's, as `float` for the methods the standard library and the runtime give it.
    #[must_use]
    pub fn method_owner(&self) -> Option<&str> {
        match self {
            Type::Int => Some("int"),
            Type::Float => Some("float"),
            Type::Sized(num) => Some(num.name()),
            Type::Bool => Some("bool"),
            Type::Bytes => Some("bytes"),
            Type::Str | Type::LiteralStr => Some("str"),
            Type::List(_) => Some("list"),
            Type::Array(..) => Some("array"),
            Type::Dict(..) => Some("dict"),
            Type::Set(_) => Some("set"),
            Type::Optional(_) => Some("Optional"),
            Type::Id(_) => Some("Id"),
            Type::Table(_) => Some("Table"),
            other => other.type_name(),
        }
    }

    /// A generic built-in type with its arguments, like `list[T]`, for the methods the
    /// standard library gives it.
    pub(crate) fn built_in_generic(name: &str, args: &[Type]) -> Option<Type> {
        match (name, args) {
            ("list", [item]) => Some(Type::list(item.clone())),
            ("dict", [key, value]) => Some(Type::Dict(Box::new(key.clone()), Box::new(value.clone()))),
            ("set", [item]) => Some(Type::Set(Box::new(item.clone()))),
            ("Optional", [item]) => Some(Type::optional(item.clone())),
            ("Id", [item]) => Some(Type::Id(Box::new(item.clone()))),
            ("Table", [item]) => Some(Type::Table(Box::new(item.clone()))),
            _ => None,
        }
    }

    /// The arguments of a generic type: `int` in `list[int]` or in `Deque[int]`.
    pub(crate) fn type_args(&self) -> Vec<Type> {
        match self {
            Type::Generic(_, args) => args.clone(),
            Type::List(item)
            | Type::Set(item)
            | Type::Optional(item)
            | Type::Id(item)
            | Type::Table(item) => vec![item.as_ref().clone()],
            Type::Dict(key, value) => vec![key.as_ref().clone(), value.as_ref().clone()],
            _ => Vec::new(),
        }
    }

    /// A type written as a plain name, with nothing in brackets: `int`, `float`, `bool`, `str`,
    /// `LiteralStr` or `bytes`.
    pub(crate) fn plain(name: &str) -> Option<Type> {
        match name {
            "LiteralStr" => Some(Type::LiteralStr),
            name => Type::built_in(name),
        }
    }

    /// The built-in type `self` is in a method the standard library gives it, like `str`.
    pub(crate) fn built_in(name: &str) -> Option<Type> {
        match name {
            "int" | "i64" => Some(Type::Int),
            "float" | "f64" => Some(Type::Float),
            name if Num::named(name).is_some() => Num::named(name).map(Type::Sized),
            "bool" => Some(Type::Bool),
            "bytes" => Some(Type::Bytes),
            "str" => Some(Type::Str),
            _ => None,
        }
    }

    pub(crate) fn type_name(&self) -> Option<&str> {
        match self {
            Type::Named(name) | Type::Generic(name, _) => Some(name),
            _ => None,
        }
    }

    /// Replaces type parameters by name: `T` with `int` in `Deque[T]`.
    pub(crate) fn substitute(&self, given: &[(String, Type)]) -> Type {
        self.map(&mut |part| match part {
            Type::Param(name) => given.iter().find(|(param, _)| param == name).map(|(_, ty)| ty.clone()),
            _ => None,
        })
    }

    /// The type as a written type, built straight from it, for code the checker writes in: no
    /// text, so a name the checker holds that couldn't be read back, as a program's own
    /// `Delivery` beside the library's, or a dependency's, comes through as it is. Several errors
    /// are written joined by `|`, as after `fails`, and nothing as `nothing`. `None` for a type
    /// with no written form.
    pub fn written(&self, span: fennec_syntax::Span) -> Option<fennec_syntax::TypeExpr> {
        use fennec_syntax::TypeExpr;
        let plain =
            |name: &str, args: Vec<TypeExpr>| TypeExpr { name: name.to_owned(), args, optional: false, span };
        let all = |items: &[Type]| items.iter().map(|item| item.written(span)).collect::<Option<Vec<_>>>();
        Some(match self {
            Type::Int
            | Type::Float
            | Type::Sized(_)
            | Type::Bool
            | Type::Str
            | Type::LiteralStr
            | Type::Bytes => plain(&self.kind(), Vec::new()),
            Type::Unit => plain("nothing", Vec::new()),
            Type::None => plain("None", Vec::new()),
            Type::List(item) => plain("list", vec![item.written(span)?]),
            Type::Array(item, size) => {
                plain("array", vec![item.written(span)?, plain(&size.to_string(), Vec::new())])
            }
            Type::Set(item) => plain("set", vec![item.written(span)?]),
            Type::Iterator(item, None) => plain("Iterator", vec![item.written(span)?]),
            Type::Dict(key, value) => plain("dict", vec![key.written(span)?, value.written(span)?]),
            Type::Tuple(items) => plain("tuple", all(items)?),
            Type::Optional(inner) => match inner.written(span)? {
                // An optional of an optional is written around it: `int??`.
                held if held.optional || held.name == fennec_syntax::OPTIONAL => TypeExpr {
                    name: fennec_syntax::OPTIONAL.to_owned(),
                    args: vec![held],
                    optional: false,
                    span,
                },
                held => TypeExpr { optional: true, ..held },
            },
            Type::Union(members) => plain("|", all(members)?),
            Type::Errors(errors) => match errors.as_slice() {
                [one] => plain(one, Vec::new()),
                _ => plain("|", errors.iter().map(|name| plain(name, Vec::new())).collect()),
            },
            Type::Result(value, error) => plain("Result", vec![value.written(span)?, error.written(span)?]),
            Type::Named(name) | Type::Param(name) => plain(name, Vec::new()),
            Type::Generic(name, args) => plain(name, all(args)?),
            Type::Id(item) => plain("Id", vec![item.written(span)?]),
            Type::Table(item) => plain("Table", vec![item.written(span)?]),
            Type::Arrow(params, ret) => {
                let mut args = all(params)?;
                args.push(ret.written(span)?);
                plain("->", args)
            }
            // A generator that can fail has no written form in a program, where only its function's
            // `fails` says so. A generic `with` source's copy for one names its type all the same.
            Type::Iterator(item, Some(failure)) if !crate::gone::written_by_hand(span) => {
                plain("Iterator", vec![item.written(span)?, failure.written(span)?])
            }
            Type::Unknown | Type::Function(_) | Type::Var(_) | Type::Iterator(_, Some(_)) => return None,
        })
    }

    /// What each member of a union is saved as: its type as the program writes it, a kit's without
    /// the kit, as inside its own kit. Two kits' types of one name are told apart by their kits.
    /// `None` when a member has no written form.
    #[must_use]
    pub fn member_labels(members: &[Type]) -> Option<Vec<String>> {
        let written = members
            .iter()
            .map(|member| Some(fennec_syntax::rename::shown_key(&member.source()?)))
            .collect::<Option<Vec<_>>>()?;
        let bare: Vec<String> = written.iter().map(|label| fennec_syntax::without_kits(label)).collect();
        let shared = |label: &String| bare.iter().filter(|other| *other == label).count() > 1;
        let labels = written.iter().zip(&bare).map(|(written, label)| {
            if shared(label) { written.replace(fennec_syntax::KIT_MARK, ".") } else { label.clone() }
        });
        Some(labels.collect())
    }

    /// The type as it's written in source, like `list[int]` or `Enemy?`. `None` for a type
    /// that has no written form, like one of several errors, or nothing at all.
    pub fn source(&self) -> Option<String> {
        let all = |items: &[Type]| {
            items.iter().map(Type::source).collect::<Option<Vec<_>>>().map(|items| items.join(", "))
        };
        Some(match self {
            Type::Int
            | Type::Float
            | Type::Sized(_)
            | Type::Bool
            | Type::Str
            | Type::LiteralStr
            | Type::Bytes => self.kind(),
            Type::None => "None".to_owned(),
            Type::List(item) => format!("list[{}]", item.source()?),
            Type::Array(item, size) => format!("array[{}, {size}]", item.source()?),
            Type::Set(item) => format!("set[{}]", item.source()?),
            Type::Iterator(item, None) => format!("Iterator[{}]", item.source()?),
            Type::Dict(key, value) => format!("dict[{}, {}]", key.source()?, value.source()?),
            // One of a single item keeps its comma, or it would read back as the item.
            Type::Tuple(items) if items.len() == 1 => format!("({},)", all(items)?),
            Type::Tuple(items) => format!("({})", all(items)?),
            Type::Optional(inner) if matches!(**inner, Type::Union(_) | Type::Arrow(..)) => {
                format!("({})?", inner.source()?)
            }
            Type::Optional(inner) => format!("{}?", inner.source()?),
            // A function type's return runs on to the end, so one function member is written last,
            // and a union of two has no written form.
            Type::Union(members)
                if members.iter().filter(|member| matches!(member, Type::Arrow(..))).count() > 1 =>
            {
                return None;
            }
            Type::Union(members) => last_arrows(members)
                .iter()
                .map(|member| member.source())
                .collect::<Option<Vec<_>>>()
                .map(|members| members.join(" | "))?,
            Type::Result(value, error) => format!("Result[{}, {}]", value.source()?, error.source()?),
            Type::Named(name) | Type::Param(name) => name.clone(),
            Type::Generic(name, args) if name == crate::lock::SHARED => format!("shared {}", all(args)?),
            Type::Generic(name, args) if name == crate::lend::WITH => format!("with {}", all(args)?),
            Type::Generic(name, args) => format!("{name}[{}]", all(args)?),
            Type::Id(item) => format!("Id[{}]", item.source()?),
            Type::Table(item) => format!("Table[{}]", item.source()?),
            Type::Arrow(params, ret) => format!("({}) -> {}", all(params)?, ret.source()?),
            // A generator that can fail has no written form either.
            Type::Unknown
            | Type::Unit
            | Type::Function(_)
            | Type::Errors(_)
            | Type::Var(_)
            | Type::Iterator(_, Some(_)) => return None,
        })
    }

    /// Whether a type variable still open is anywhere in this type.
    pub(crate) fn has_var(&self) -> bool {
        matches!(self, Type::Var(_)) || self.children().iter().any(|child| child.has_var())
    }

    /// Whether `var` appears anywhere in this type.
    pub(crate) fn mentions(&self, var: u32) -> bool {
        *self == Type::Var(var) || self.children().iter().any(|child| child.mentions(var))
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Sized(num) => f.write_str(num.name()),
            Type::List(item) => write!(f, "list[{item}]"),
            Type::Array(item, size) => write!(f, "array[{item}, {size}]"),
            Type::Set(item) => write!(f, "set[{item}]"),
            Type::Iterator(item, None) => write!(f, "Iterator[{item}]"),
            Type::Iterator(item, Some(failure)) => write!(f, "Iterator[{item}] that fails with {failure}"),
            Type::Dict(key, value) => write!(f, "dict[{key}, {value}]"),
            Type::Tuple(items) => {
                let items: Vec<String> = items.iter().map(ToString::to_string).collect();
                let comma = if items.len() == 1 { "," } else { "" };
                write!(f, "({}{comma})", items.join(", "))
            }
            Type::Optional(inner) if matches!(**inner, Type::Union(_) | Type::Arrow(..)) => {
                write!(f, "({inner})?")
            }
            Type::Optional(inner) => write!(f, "{inner}?"),
            Type::Result(value, _) => write!(f, "result of {value}"),
            // What a function that can't fail fails with, where one that `fails E` was wanted.
            Type::Errors(names) if names.is_empty() => f.write_str("nothing"),
            Type::Errors(names) => f.write_str(&names.join(" | ")),
            Type::Arrow(params, ret) => {
                let params: Vec<String> = params.iter().map(ToString::to_string).collect();
                match ret.as_ref() {
                    // A function type that can fail reads as it's written, `() -> int fails Broken`,
                    // and so does a generator's, whose items fail with the same.
                    Type::Result(value, error) => match value.as_ref() {
                        Type::Iterator(item, Some(failure)) if failure == error => {
                            write!(f, "({}) -> Iterator[{item}] fails {error}", params.join(", "))
                        }
                        value => write!(f, "({}) -> {value} fails {error}", params.join(", ")),
                    },
                    _ => write!(f, "({}) -> {ret}", params.join(", ")),
                }
            }
            Type::Id(item) => write!(f, "Id[{item}]"),
            Type::Generic(name, items) if name == crate::lend::WITH && items.len() == 1 => {
                let lent: Vec<String> = items.iter().map(ToString::to_string).collect();
                write!(f, "with {}", lent.join(""))
            }
            // `shared str?` is a `shared` value that may be missing, so one whose text may be missing
            // shows its brackets.
            Type::Generic(name, items) if name == crate::lock::SHARED && items.len() == 1 => {
                let held = items.iter().map(|held| match held {
                    Type::Optional(_) | Type::Union(_) | Type::Arrow(..) => format!("({held})"),
                    _ => held.to_string(),
                });
                write!(f, "shared {}", held.collect::<String>())
            }
            Type::Generic(name, items) => {
                let items: Vec<String> = items.iter().map(ToString::to_string).collect();
                write!(f, "{name}[{}]", items.join(", "))
            }
            Type::Table(item) => write!(f, "Table[{item}]"),
            // A type parameter the program didn't write shows as the interface it stands for.
            Type::Param(name) => f.write_str(name.split(fennec_syntax::visit::HIDDEN).next().unwrap_or(name)),
            other => f.write_str(&other.kind()),
        }
    }
}

/// A union's members in the order they're shown, a function type after the rest: what a function
/// type gives back runs on to the end, so `(Request) -> Response | Router` would read back as a
/// function giving back `Response | Router`.
fn last_arrows(members: &[Type]) -> Vec<&Type> {
    let (arrows, rest): (Vec<&Type>, Vec<&Type>) =
        members.iter().partition(|member| matches!(member, Type::Arrow(..)));
    rest.into_iter().chain(arrows).collect()
}

/// "a list" or "an int": the type's short name with the right article.
pub(crate) fn a(ty: &Type) -> String {
    match ty {
        Type::Unit => "nothing".to_owned(),
        Type::None => "None".to_owned(),
        other => article(&other.to_string()),
    }
}

pub(crate) fn article(name: &str) -> String {
    // A plural type name reads best on its own: "this is bytes". What a function gives back
    // when it gives back nothing has no type name to show.
    if name == "bytes" || name == "nothing" {
        return name.to_owned();
    }
    // Sizes are read letter by letter: "a u8", "an f32", "a u16?".
    if let Some(num) = Num::named(name.trim_end_matches('?')) {
        return if num == Num::F32 {
            format!("an {name}")
        } else if num.is_unsigned() {
            format!("a {name}")
        } else {
            format!("an {name}")
        };
    }
    if starts_with_a_vowel_sound(name) { format!("an {name}") } else { format!("a {name}") }
}

/// "a `Box`" or "an `Enemy`": a type's name as the program writes it, with the right article.
pub(crate) fn a_named(name: &str) -> String {
    let article = if article(name).starts_with("an ") { "an" } else { "a" };
    format!("{article} `{name}`")
}

/// Whether a name is said starting with a vowel, which takes "an": by its first letter, but for
/// the cheap common cases where the sound differs. `Unit`, `Union`, `User`, `Url` and `UdpSocket`
/// start with "you", and `One` with "w", so they take "a"; `Hour` starts with a vowel, so it takes
/// "an".
#[must_use]
pub fn starts_with_a_vowel_sound(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    // "uni" says "you" before most letters, as `Unit`, `Union` and `Unique`, but not in `un-`
    // words that begin "unin" and "unim".
    let you = lower.starts_with("uni") && !lower.starts_with("unin") && !lower.starts_with("unim");
    let says_you = you
        || ["use", "usa", "usu", "uti", "uri", "url", "utf", "udp", "uuid", "eu"]
            .iter()
            .any(|start| lower.starts_with(start));
    if says_you || lower.starts_with("one") || lower.starts_with("once") {
        return false;
    }
    if ["hour", "honest", "honor", "honour", "heir"].iter().any(|start| lower.starts_with(start)) {
        return true;
    }
    lower.starts_with(['a', 'e', 'i', 'o', 'u'])
}

#[cfg(test)]
mod said_with {
    use super::article;

    /// The article goes by how a name is said, where that's cheap to tell: "you" and "w" sounds
    /// take "a", and a silent h takes "an".
    #[test]
    fn a_name_takes_the_article_it_is_said_with() {
        let cases = [
            ("Unit", "a Unit"),
            ("Union", "a Union"),
            ("User", "a User"),
            ("Url", "a Url"),
            ("Uuid", "a Uuid"),
            ("UdpSocket", "a UdpSocket"),
            ("OneShot", "a OneShot"),
            ("Euro", "a Euro"),
            ("Hour", "an Hour"),
            ("Unknown", "an Unknown"),
            ("Uninitialized", "an Uninitialized"),
            ("Owl", "an Owl"),
            ("int", "an int"),
            ("list[int]", "a list[int]"),
            ("u8", "a u8"),
            ("i32", "an i32"),
        ];
        for (name, said) in cases {
            assert_eq!(article(name), said);
        }
    }
}
