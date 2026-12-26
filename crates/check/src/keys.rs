//! What can be a dict key or set item. Keys compare and hash by Fennec's one equality, so a struct
//! with its own idea of equal would find the wrong entry or none. A float field is fine: `-0.0` is
//! `0.0` and NaN is NaN, for `==` and hashing alike.

use std::collections::{BTreeMap, HashSet};

use fennec_syntax::{Diagnostic, Span};

use crate::checker::Checker;
use crate::function::FnCx;
use crate::program::{Program, TypeKind};
use crate::types::Type;
use crate::values::Handle;

/// Reports a dict or set in a function that holds optionals, where what it holds came from what was
/// put in it or a call, as `set(names)` of a `list[str?]`. One written out is refused where it is,
/// so this looks only in a function with nothing else wrong.
pub(crate) fn check_no_optionals_held(cx: &mut FnCx<'_>, exprs: &BTreeMap<(u32, u32), Type>) {
    if cx.reported > 0 {
        return;
    }
    let found = exprs.iter().find_map(|((start, end), ty)| {
        optional_held(&cx.checker.program, &cx.checker.settled(ty), Span { start: *start, end: *end })
    });
    if let Some(problem) = found {
        cx.error(problem);
    }
}

/// What's wrong with the first dict or set in a type that holds optionals.
fn optional_held(program: &Program, ty: &Type, span: Span) -> Option<Diagnostic> {
    program
        .optional_inside(ty, span)
        .or_else(|| ty.children().into_iter().find_map(|child| optional_held(program, child, span)))
}

/// Reports each dict or set in a function whose keys can't be keys.
pub(crate) fn check_dict_keys(cx: &mut FnCx<'_>, exprs: &BTreeMap<(u32, u32), Type>) {
    let mut seen = HashSet::new();
    for ((start, end), ty) in exprs {
        let mut keys = Vec::new();
        keys_in(ty, &mut keys);
        for key in keys {
            cx.kept_apart(&key, crate::copies::Apart::Key);
            let problem = unfit_key(cx.checker, &key);
            if let Some((problem, help)) = problem
                && seen.insert(key.to_string())
            {
                let message = format!("`{key}` can't be a dict key or set item, because {problem}");
                let span = Span { start: *start, end: *end };
                cx.error(Diagnostic::new(message, span).with_help(help));
            }
        }
    }
}

/// Why `key` can't be a dict's key or a set's item, if it can't, and what to key by instead.
pub(crate) fn unfit_key(checker: &mut Checker, key: &Type) -> Option<(String, &'static str)> {
    // A handle isn't a value to find again, and nor is what holds one (`values.rs`).
    match (checker.handle_of(key), checker.handle_where(key, &|_| true)) {
        (Some(Handle::Capability), _) => Some((
            "a capability is how a program reaches outside itself, not a value".to_owned(),
            CAPABILITY_KEY,
        )),
        (Some(kind), _) => Some((
            format!("{} is a handle, used through its methods, not a value to find again", kind.said()),
            HANDLE_KEY,
        )),
        (None, Some(Handle::Capability)) => Some((
            "it holds a capability, which is how a program reaches outside itself, not a value".to_owned(),
            "key it by one of its fields instead",
        )),
        (None, Some(kind)) => Some((
            format!("it holds {}, a handle used through its methods, not a value", kind.said()),
            "key it by one of its fields instead",
        )),
        (None, None) => key_problem(checker, key, &mut Vec::new())
            .map(|problem| (problem, "key it by one of its fields instead")),
    }
}

/// What to key by in place of a capability.
const CAPABILITY_KEY: &str = "key it by a value, as a name or a number, and keep the capability beside it";

/// What to key by in place of another handle.
const HANDLE_KEY: &str = "key it by a value, as a name or a number, and keep the handle beside it";

/// The key types of the dicts and sets in a type.
fn keys_in(ty: &Type, keys: &mut Vec<Type>) {
    match ty {
        Type::Dict(key, _) | Type::Set(key) => keys.push(key.as_ref().clone()),
        _ => {}
    }
    for child in ty.children() {
        keys_in(child, keys);
    }
}

/// Why a type can't be a key, if it can't. `seen` holds the types looked inside, each once: a
/// type can hold itself, and one held in many places has nothing new there.
fn key_problem(checker: &mut Checker, ty: &Type, seen: &mut Vec<String>) -> Option<String> {
    // A union hashes by which type it holds and then that value, so each type has to be a key.
    if let Type::Union(members) = ty {
        return members.iter().find_map(|member| {
            let problem = key_problem(checker, member, seen)?;
            Some(format!("`{member}` is one of its types, and {problem}"))
        });
    }
    let name = match ty {
        Type::Named(name) => name,
        Type::Generic(name, _) => {
            let held: Vec<Type> = checker.held_in(ty).into_iter().cloned().collect();
            if let Some(problem) = held.iter().find_map(|held| key_problem(checker, held, seen)) {
                return Some(problem);
            }
            name
        }
        Type::Id(_) => return None,
        _ => return ty.children().into_iter().find_map(|child| key_problem(checker, child, seen)),
    };
    if seen.contains(name) {
        return None;
    }
    let info = checker.program.type_info(name)?;
    let (kind, def) = (info.kind, info.def.clone());
    if !matches!(kind, TypeKind::Struct | TypeKind::Enum) {
        return None;
    }
    if checker.program.method(name, "==").is_some() {
        return Some(format!("`{name}` has its own `==`"));
    }
    seen.push(name.clone());
    let fields = def.fields.iter().map(|field| (None, field));
    let in_cases =
        def.cases.iter().flat_map(|case| case.fields.iter().map(|field| (Some(case.name.as_str()), field)));
    let mut found = None;
    for (case, field) in fields.chain(in_cases) {
        let held = checker.field_type(name, case, &field.name);
        found = key_problem(checker, &held, seen);
        if found.is_some() {
            break;
        }
    }
    found
}
