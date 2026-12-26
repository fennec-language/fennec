//! What `std.json` and `std.toml` share. Reading text needs the type to read it as, written
//! in brackets: `json.loads[Settings](text)`. Every type made of numbers, text, bytes, bools,
//! lists, dicts with text keys, tuples, optionals and structs of those can be read and written.

use std::collections::BTreeSet;

use fennec_syntax::{Arg, Diagnostic, Expr, ExprKind, Span};

use crate::checker::Checker;
use crate::function::FnCx;
use crate::messages::{mismatch, unhandled_result};
use crate::program::TypeKind;
use crate::types::{Type, a, article};

impl FnCx<'_> {
    /// `json.dumps(value)` and `toml.dumps(value)`, and `loads` called without a type.
    /// `spans` are the value's and the call's.
    pub(crate) fn format_result(&mut self, name: &str, first: &Type, spans: (Span, Span)) -> Type {
        let (at, call) = spans;
        let (format, function) = name.split_once('.').unwrap_or_default();
        if function == "loads" {
            self.error(
                Diagnostic::new(format!("`{name}` needs the type to read"), call)
                    .with_help(format!("write it in brackets, like `{name}[Settings](text)`")),
            );
            return Type::Unknown;
        }
        let format = format.to_uppercase();
        if format == "TOML" && !self.is_table(first) {
            self.error(Diagnostic::new(
                format!(
                    "a TOML document is a table, so `toml.dumps` needs a dict or a struct, not {}",
                    a(first)
                ),
                at,
            ));
        } else if let Err(problem) = self.holds(&format, first, (call, None, false), &mut Vec::new()) {
            self.error(problem);
        } else if format == "TOML" && none_outside_a_field(self, first) {
            self.error(toml_none(call));
        } else if self.fits_bound(first, WRITES).is_ok() {
            self.checker
                .native_formats
                .insert((call.start, call.end), format!("{}.native_dumps", format.to_lowercase()));
            // Whether it has a `None` where TOML can't write one is known once each call says what
            // the type parameters in it are.
            if format == "TOML" && self.report && first.has_params() {
                let noted = (self.key.clone(), first.clone(), format, WRITES.to_owned());
                self.checker.format_params.insert(noted);
            }
        }
        Type::Str
    }

    /// `net.post(url, json=value)`: the value is sent as JSON, so it has to be something JSON
    /// holds. Native code writes it through its own `def serialize`, as `json.dumps` does.
    pub(crate) fn json_body(&mut self, ty: &Type, at: Span) {
        if let Err(problem) = self.holds("JSON", ty, (at, None, false), &mut Vec::new()) {
            self.error(problem);
        } else if self.fits_bound(ty, WRITES).is_ok() {
            self.checker.native_json_bodies.insert((at.start, at.end));
        }
    }

    /// Tells `json.loads(Settings, text)`, with the type among the arguments, and gives the rest
    /// of them back.
    pub(crate) fn loads_with_type<'a>(&mut self, callee: &Expr, args: &'a [Arg]) -> Option<&'a [Arg]> {
        let [first, rest @ ..] = args else { return None };
        let name = self.loads(callee)?;
        let named =
            if let ExprKind::Index { object, .. } = &first.value.kind { object } else { &first.value };
        let built_in =
            matches!(&named.kind, ExprKind::Name(name) if matches!(name.as_str(), "list" | "dict" | "set"));
        if !built_in && self.as_type_name(named).is_none() {
            return None;
        }
        let type_name = fennec_syntax::short_text(&first.value)?;
        self.error(type_in_brackets(&name, &type_name, rest, first.value.span));
        Some(rest)
    }

    /// `json.loads[T](text)`: the text read as a `T`, or a `ParseError`.
    pub(crate) fn typed_loads(&mut self, name: &str, index: &Expr, args: &[Arg], span: Span) -> Type {
        let mut plain = Vec::new();
        for arg in args {
            let ty = self.arg_value(arg, &[]);
            match arg.name.as_deref() {
                None if !arg.is_mut => plain.push((ty, arg.value.span)),
                Some(option @ ("names" | "extra")) if name == "json.loads" => {
                    self.json_option(option, &ty, arg.value.span);
                }
                Some(other) => self.error(Diagnostic::new(
                    format!("`{name}` has no parameter called `{other}`"),
                    arg.value.span,
                )),
                None => {
                    let message = format!("`{name}` takes its text as a plain argument, not by `ref`");
                    self.error(
                        Diagnostic::new(message, arg.value.span)
                            .with_help(format!("it's written `{}`", loads_signature(name))),
                    );
                }
            }
        }
        match plain.as_slice() {
            [(text, at)] => {
                if !self.checker.fits(&Type::Str, text) {
                    self.error(mismatch("the text to read", &Type::Str, text, *at));
                }
            }
            _ => self.error(crate::messages::wrong_count(name, &loads_signature(name), (1, 1), &plain, span)),
        }
        let Some(written) = index.as_type() else {
            let message = format!("write the type to read in brackets, like `{name}[Settings]`");
            self.error(Diagnostic::new(message, index.span));
            return Type::Unknown;
        };
        let ty = self.resolve(&written);
        let format = name.split_once('.').map_or(name, |(format, _)| format).to_uppercase();
        if format == "TOML" && !self.is_table(&ty) {
            let message =
                format!("a TOML document is a table, so it's read as a dict or a struct, not {}", a(&ty));
            self.error(Diagnostic::new(message, index.span));
        } else if let Err(problem) = self.holds(&format, &ty, (index.span, None, true), &mut Vec::new()) {
            self.error(problem);
        } else if self.fits_bound(&ty, READS).is_ok() {
            self.checker
                .native_formats
                .insert((span.start, span.end), format!("{}.native_loads", format.to_lowercase()));
        }
        Type::result(ty, Type::named("ParseError"))
    }

    /// A dict or `SortedMap`. Text and int keys make an object, an int written as its digits.
    /// In JSON, any other key makes an array of `[key, value]` pairs; TOML only has tables.
    fn holds_map(
        &mut self,
        format: &str,
        map: &Type,
        (key, value): (&Type, &Type),
        (span, field, loading): (Span, Option<&str>, bool),
        seen: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        let as_object = matches!(key, Type::Str | Type::Int | Type::Unknown);
        if !as_object && format != "JSON" {
            return Err(Diagnostic::new(cant_hold(format, field, &article(&map.kind())), span)
                .with_help(format!("{format} tables have text keys: use `str` or `int` keys")));
        }
        if !as_object {
            self.holds(format, key, (span, field, loading), seen)?;
        }
        self.holds(format, value, (span, field, loading), seen)
    }

    /// Whether `name` is a standard library collection written in its natural shape.
    fn has_shape(&self, name: &str) -> bool {
        matches!(name, "SortedMap" | "SortedSet" | "Deque" | "Packed" | "Grid" | "Counter")
            && self.checker.program.type_info(name).is_some_and(|info| info.prelude)
    }

    /// What a type keeps to itself, in `_` fields, that stops it being saved or loaded: one with no
    /// default for a load to give, or any in a standard library type with no way of its own to
    /// save it, or load it, as a `Heap` or a `Url`.
    fn kept_private(
        &self,
        format: &str,
        name: &str,
        (span, field, loading): (Span, Option<&str>, bool),
    ) -> Result<(), Diagnostic> {
        self.private_without_default(format, name, (span, field))?;
        let method = if loading { "deserialize" } else { "serialize" };
        let kept = self.checker.program.type_info(name).is_some_and(|info| {
            info.prelude && info.def.fields.iter().any(|field| field.name.starts_with('_'))
        });
        if !kept || self.checker.program.method(name, method).is_some() {
            return Ok(());
        }
        let what = format!("{}, not saved by the standard library yet", crate::types::a_named(name));
        Err(Diagnostic::new(cant_hold(format, field, &what), span)
            .with_help("save what it's made from, and make it again from that"))
    }

    /// Whether a TOML document can be a value of this type: a dict, or a struct written by its
    /// fields, not one of the library's written in a shape of its own, as a `Deque` is.
    fn is_table(&self, ty: &Type) -> bool {
        matches!(ty, Type::Dict(..) | Type::Unknown)
            || self.checker.program.kind_of(ty) == Some(TypeKind::Struct)
                && !ty.type_name().is_some_and(|name| self.has_shape(name))
    }

    /// Whether a type parameter is bounded by the interface a value is written or read through.
    /// Each call's own type is checked where the call is, once every function is checked, so
    /// it's noted. One that isn't is refused, with how to say it is.
    fn saved_param(&mut self, name: &str, ty: &Type, (format, loading): (&str, bool)) -> Result<(), String> {
        let interface = if loading { READS } else { WRITES };
        if !self.bounds_of(name).iter().any(|bound| bound == interface) {
            return Err(format!("say what `{name}` can be, as `{name}: {interface}`"));
        }
        if self.report {
            let noted = (self.key.clone(), ty.clone(), format.to_owned(), interface.to_owned());
            self.checker.format_params.insert(noted);
        }
        Ok(())
    }

    /// A type with a `_` field, which isn't saved, and no default for it, which a load would give
    /// it: it can't be loaded, unless it loads itself.
    fn private_without_default(
        &self,
        format: &str,
        name: &str,
        (span, field): (Span, Option<&str>),
    ) -> Result<(), Diagnostic> {
        let private = self.checker.program.type_info(name).and_then(|info| {
            crate::saving::private_without_default(&info.def).map(|field| field.name.clone())
        });
        let Some(private) = private.filter(|_| self.checker.program.method(name, "deserialize").is_none())
        else {
            return Ok(());
        };
        let what = format!("`{name}`, whose `{private}` is {}", crate::saving::PRIVATE_WITHOUT_DEFAULT);
        Err(Diagnostic::new(cant_hold(format, field, &what), span).with_help(format!(
            "give `{private}` a default, which a load gives it, or write `def serialize` and `def deserialize` for `{name}`"
        )))
    }

    /// Why no format holds a value of this type, whatever it holds: what the runtime keeps open for
    /// this run, a `File` or a `Connection`, a `shared` value, reached only inside its lock, or a set.
    fn never_held(&self, format: &str, ty: &Type, (span, field): (Span, Option<&str>)) -> Option<Diagnostic> {
        if let Some(name) = ty.type_name()
            && crate::saving::holds_handle(&self.checker.program, name)
        {
            return Some(
                Diagnostic::new(cant_hold(format, field, &crate::saving::handle_named(name)), span)
                    .with_help(crate::saving::HANDLE_INSTEAD),
            );
        }
        if matches!(ty, Type::Set(_)) {
            let help = "keep a list there, as `sorted(items)`, and make a set of it with `set(items)`";
            return Some(Diagnostic::new(cant_hold(format, field, "a set"), span).with_help(help));
        }
        self.checker.program.is_shared(ty).then(|| {
            let what = crate::types::a_named(&ty.source().unwrap_or_else(|| ty.kind()));
            Diagnostic::new(cant_hold(format, field, &what), span)
                .with_help("a `shared` value is reached inside a `lock`: save what it holds, read there")
        })
    }

    /// Whether a format can hold values of a type. `field` is the struct field the value is
    /// in, if any, as `Type.field`, which a message names. `loading` says it's being read, where
    /// a `Secret` may go though it's never written. `seen` are the structs being looked at, so a
    /// struct that holds itself is looked at once.
    fn holds(
        &mut self,
        format: &str,
        ty: &Type,
        (span, field, loading): (Span, Option<&str>, bool),
        seen: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        let cannot = |what: &Type| cannot_hold(format, field, what, span);
        if let Some(refused) = self.never_held(format, ty, (span, field)) {
            return Err(refused);
        }
        match ty {
            Type::Sized(crate::types::Num::U64) if format == "TOML" => Err(toml_u64(field, span)),
            // `bytes` are written as base64 text, and an `Id` as its slot and generation, whatever
            // it's for.
            Type::Unknown
            | Type::Unit
            | Type::None
            | Type::Bool
            | Type::Int
            | Type::Float
            | Type::Sized(_)
            | Type::Str
            | Type::Bytes
            | Type::Id(_) => Ok(()),
            Type::Var(_) if self.checker.told_later(ty) => Ok(()),
            Type::Param(name) => self.saved_param(name, ty, (format, loading)).map_err(|help| {
                cannot(ty).with_help(help)
            }),
            // A union is saved tagged with its member, which a type's name alone has to say.
            Type::Union(members) if !members.iter().all(crate::saving::tested_by_name) => Err(cannot(ty)),
            Type::Dict(key, _) if crate::saving::holds_union(key) => Err(cannot(ty)),
            // `null` can't tell `None` from an optional holding `None`.
            Type::Optional(item) if matches!(**item, Type::Optional(_)) => Err(Diagnostic::new(
                cant_hold(format, field, "an optional of an optional"),
                span,
            )
            .with_help("`null` can't tell `None` from an optional holding `None`: save a struct or an enum that says which it is")),
            Type::List(item) | Type::Optional(item) | Type::Table(item) => {
                self.holds(format, item, (span, field, loading), seen)
            }
            Type::Dict(key, value) => self.holds_map(format, ty, (key, value), (span, field, loading), seen),
            Type::Tuple(items) if let Some(refused) = tuple_not_saved(format, field, items, span) => Err(refused),
            Type::Tuple(items) | Type::Union(items) => {
                items.iter().try_for_each(|item| self.holds(format, item, (span, field, loading), seen))
            }
            Type::Result(..) => Err(unhandled_result(span)),
            // The standard library's collections are written in their natural shape.
            Type::Generic(name, args) if self.has_shape(name) => match (name.as_str(), args.as_slice()) {
                ("SortedMap", [key, value]) => {
                    self.holds_map(format, ty, (key, value), (span, field, loading), seen)
                }
                ("Counter", [item]) => {
                    self.holds_map(format, ty, (item, &Type::Int), (span, field, loading), seen)
                }
                (_, args) => {
                    args.iter().try_for_each(|item| self.holds(format, item, (span, field, loading), seen))
                }
            },
            // A `Secret` loads as what it holds, though it's never saved.
            Type::Named(name) | Type::Generic(name, _) if loading && crate::saving::loaded_only(name) => ty
                .type_args()
                .iter()
                .try_for_each(|arg| self.holds(format, arg, (span, field, loading), seen)),
            Type::Named(name) | Type::Generic(name, _)
                if let Some((what, instead)) = crate::saving::never_saved(name) =>
            {
                Err(Diagnostic::new(cant_hold(format, field, what), span).with_help(instead))
            }
            Type::Named(name) | Type::Generic(name, _) => {
                let kind = self.checker.program.type_info(name).map(|info| info.kind);
                // A struct is a table, and an enum's case is its name, or a table holding its
                // fields under its name.
                if !matches!(kind, Some(TypeKind::Struct | TypeKind::Enum)) {
                    return Err(cannot(ty));
                }
                // Each set of type arguments is looked at once.
                let key = ty.to_string();
                if seen.contains(&key) {
                    return Ok(());
                }
                seen.push(key);
                self.kept_private(format, name, (span, field, loading))?;
                for (case, own) in crate::saving::saved_fields(&self.checker.program, name) {
                    let given = self.checker.program.type_args(ty);
                    let field_type = self.checker.field_type(name, case.as_deref(), &own).substitute(&given);
                    let named = match &case {
                        Some(case) => format!("{name}.{case}.{own}"),
                        None => format!("{name}.{own}"),
                    };
                    self.holds(format, &field_type, (span, Some(&named), loading), seen)?;
                }
                Ok(())
            }
            other => Err(cannot(other)),
        }
    }
}

/// Checks, at each call of a generic function, what it writes or reads with a format as its type
/// parameter: the format has to hold the type the call gives it, as a value written out there
/// would. A call made with the caller's own type parameter passes the check on to the caller's
/// calls.
pub(crate) fn formats_at_calls(checker: &mut Checker) {
    let mut work: Vec<(String, Type, String, String)> = checker.format_params.iter().cloned().collect();
    let (mut seen, mut refused) = (BTreeSet::new(), BTreeSet::new());
    while let Some(noted) = work.pop() {
        if !seen.insert(noted.clone()) {
            continue;
        }
        let (function, ty, format, interface) = noted;
        let Some(entry) = checker.program.functions.get(&function) else { continue };
        let names: Vec<String> =
            checker.program.generics_of(entry).into_iter().map(|generic| generic.name).collect();
        let calls: Vec<((u32, u32), crate::generic_copies::Call)> = checker
            .generic_calls
            .iter()
            .filter(|(_, call)| call.callee == function)
            .map(|(at, call)| (*at, call.clone()))
            .collect();
        for (at, call) in calls {
            let types = call.types.iter().map(|ty| checker.settled(ty));
            let given: Vec<(String, Type)> = names.iter().cloned().zip(types).collect();
            let wanted = ty.substitute(&given);
            if wanted.has_params() {
                work.push((call.caller.clone(), wanted, format.clone(), interface.clone()));
                continue;
            }
            let span = Span { start: at.0, end: at.1 };
            let mut cx = FnCx::new(checker, &call.caller, "", true);
            let loading = interface == READS;
            let mut saved = cx.holds(&format, &wanted, (span, None, loading), &mut Vec::new());
            if saved.is_ok()
                && format == "TOML"
                && !loading
                && cx.is_table(&wanted)
                && none_outside_a_field(&mut cx, &wanted)
            {
                saved = Err(toml_none(span));
            }
            if let Err(problem) = saved
                && refused.insert(at)
            {
                let shown = fennec_syntax::without_kits(&function);
                let says = format!("`{shown}` writes or reads what it's given as {format}");
                let help = problem.help.clone().map_or(says.clone(), |help| format!("{says}. {help}"));
                cx.error(problem.with_help(help));
            }
        }
    }
}

/// The interface a value is written through, and the one it's read through.
const WRITES: &str = "Serializable";
const READS: &str = "Deserializable";

/// That TOML can't hold a `u64`: its integers stop at the largest `int`, and past it a document
/// isn't TOML.
fn toml_u64(field: Option<&str>, span: Span) -> Diagnostic {
    Diagnostic::new(cant_hold("TOML", field, "a u64"), span).with_help(
        "TOML's integers stop at the largest int, 9223372036854775807: save it as JSON or `std.pack`, or as an `int`",
    )
}

/// A tuple is an array of its items, but one of one item, or one holding a union, has no way to
/// be written natively yet, as `std.pack` says too.
fn tuple_not_saved(format: &str, field: Option<&str>, items: &[Type], span: Span) -> Option<Diagnostic> {
    let (what, help) = if items.len() == 1 {
        ("a tuple of one item", "a tuple of one item can't be saved yet: save the item itself")
    } else if items.iter().any(crate::saving::holds_union) {
        (
            "a tuple holding a union",
            "a tuple holding a union can't be saved yet: save it in a struct's field instead",
        )
    } else {
        return None;
    };
    Some(Diagnostic::new(cant_hold(format, field, what), span).with_help(help))
}

/// How `json.loads` or `toml.loads` is written.
fn loads_signature(name: &str) -> String {
    let options = if name == "json.loads" { ", names=..., extra=..." } else { "" };
    format!("{name}[T](str{options})")
}

/// That a format can't hold `what`, naming the field it's in, if there is one.
fn cant_hold(format: &str, field: Option<&str>, what: &str) -> String {
    match field {
        Some(field) => format!("{format} can't hold `{field}`, which is {what}"),
        None => format!("{format} can't hold {what}"),
    }
}

/// The error that a format can't hold a value of type `what`. A function in a field can be left out.
fn cannot_hold(format: &str, field: Option<&str>, what: &Type, span: Span) -> Diagnostic {
    let said = Diagnostic::new(cant_hold(format, field, &article(&what.kind())), span);
    match (what, field) {
        (Type::Function(_) | Type::Arrow(..), Some(_)) => {
            said.with_help("write `@skip` above the field and give it a default, to leave it out")
        }
        (union, _) if let Some((_, help)) = crate::saving::not_told_apart(union) => said.with_help(help),
        _ => said,
    }
}

/// Whether a TOML document of `ty` would have to write a `None` anywhere but as a field's whole
/// value, whose key is then left out, as `toml.loads` reads a missing key as `None`. TOML has no
/// None to write in a list, a dict's value, a tuple or an optional of an optional.
fn none_outside_a_field(cx: &mut FnCx<'_>, ty: &Type) -> bool {
    let mut seen = Vec::new();
    let mut pending = vec![ty.clone()];
    while let Some(ty) = pending.pop() {
        match &ty {
            Type::None | Type::Optional(_) => return true,
            Type::Id(_) => {}
            // What's given to a type is written where its fields hold it. Each set of type arguments
            // is looked at once: a type that holds a bigger one of itself was refused already.
            Type::Named(name) | Type::Generic(name, _)
                if cx.checker.program.type_info(name).is_some() && !cx.has_shape(name) =>
            {
                if seen.contains(&ty) {
                    continue;
                }
                seen.push(ty.clone());
                let given = cx.checker.program.type_args(&ty);
                for (case, field) in crate::saving::saved_fields(&cx.checker.program, name) {
                    // A field's own `None` is its key left out.
                    let written = cx.checker.field_type(name, case.as_deref(), &field).substitute(&given);
                    pending.push(match written {
                        Type::Optional(item) => *item,
                        other => other,
                    });
                }
            }
            other => pending.extend(other.children().into_iter().cloned()),
        }
    }
    false
}

/// That a TOML document would need a `None` where it has no way to write one.
fn toml_none(at: Span) -> Diagnostic {
    Diagnostic::new("TOML has no None, so it can write one only as a field's value", at).with_help(
        "a field that's `None` is written by leaving its key out; a list, a dict or a tuple can't hold one",
    )
}

/// `json.loads(Settings, text)`: the type goes in brackets, as an index does.
fn type_in_brackets(name: &str, type_name: &str, rest: &[Arg], span: Span) -> Diagnostic {
    let text = rest.first().and_then(|arg| fennec_syntax::short_text(&arg.value));
    let text = text.unwrap_or_else(|| "text".to_owned());
    Diagnostic::new(format!("`{name}` takes the type to read in brackets"), span)
        .with_help(format!("write `{name}[{type_name}]({text})`"))
}

/// `json.dumps(value)`, `toml.dumps(value)`, and `loads` called without a type.
pub(super) fn result(cx: &mut FnCx<'_>, name: &str, plain: &[(Type, Span)], span: Span) -> Type {
    let (first, at) = plain.first().cloned().unwrap_or((Type::Unknown, span));
    cx.format_result(name, &first, (at, span))
}
