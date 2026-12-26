//! A type saves and loads through `def serialize` and `def deserialize`, which most types never
//! write: they're generated here from its fields, as code like any other, for the types whose
//! fields can all be saved. It only happens in a program that uses saving, so others check as if
//! it weren't there. A type that writes either one keeps what it wrote.

use std::collections::BTreeSet;
use std::fmt::Write;

use fennec_syntax::{Expr, ExprKind, Field, Item, Module, Pattern, TypeDef};

use crate::checker::Checker;
use crate::types::Type;

/// The modules that save through these methods: each one with a function or method that takes a
/// type to save or load, as `postgres`' `query[Entry]` does (`saving_modules_are_those_taking_a_type`).
const SAVING_MODULES: [&str; 6] = ["json", "toml", "pack", "sql", "sqlite", "postgres"];

/// The `std.net` functions and methods that take a type to save or load, which turn saving on by
/// their names, as `std.net` doesn't for a program that only serves text: `response.json[T]()`
/// reads what an HTTP call gave back as a `T`, and `json_response(value)` writes an answer as JSON.
const NET_SAVING: [&str; 2] = ["json", "json_response"];

/// The standard library's types that are never saved, though their fields could be: a `Secret`,
/// whose text mustn't leave the program that way, an `Instant`, which means nothing outside
/// the run that read it, and an `Html`, which loading would make from text `html.render` never saw.
/// Each is named as a message says it, with what to save instead.
const NEVER_SAVED: [(&str, &str, &str); 3] = [
    (
        "Secret",
        "a `Secret`",
        "a secret never leaves the program by being saved: save how to get it again, like the name of the variable it's read from",
    ),
    (
        "Instant",
        "an `Instant`",
        "an `Instant` means nothing outside this run: save a `Time`, from `clock.time()`",
    ),
    (
        "Html",
        "an `Html`",
        "a page loaded from saved text wasn't made by `html.render`: save what it's made from, and render it again",
    ),
];

/// Of those, the ones a program may load: loading a `Secret` brings one in, as a password in a
/// request's body, where saving one would let it out.
const LOADED_ONLY: [&str; 1] = ["Secret"];

/// Whether a type that's never saved may still be loaded.
pub(crate) fn loaded_only(name: &str) -> bool {
    LOADED_ONLY.contains(&name)
}

/// What to do instead of saving what holds a handle.
pub(crate) const HANDLE_INSTEAD: &str = "what the runtime keeps open for this run, as a file, a channel's end or a database, means nothing \
     saved and can't be made from text: save what it's made from, like a path, and open it again";

/// Whether a type holds a handle: what the runtime keeps for this run, as a file's or a channel's,
/// which std marks `@handle`. Nothing that holds one, in a field or a collection, through a
/// generic or another type, is saved or loaded, so a handle is never made from text.
/// A capability holds one too, and is refused in its own words, to pass it down from `main`.
pub(crate) fn holds_handle(program: &crate::program::Program, name: &str) -> bool {
    never_saved(name).is_none()
        && program.type_info(name).is_some_and(|info| {
            info.def
                .fields
                .iter()
                .chain(info.def.cases.iter().flat_map(|case| &case.fields))
                .any(Field::is_handle)
        })
}

/// How a message names a type that holds a handle.
pub(crate) fn handle_named(name: &str) -> String {
    let named = crate::types::a_named(&fennec_syntax::without_kits(name));
    format!("{named}, kept open by the runtime for this run")
}

/// What to do instead of saving a capability.
const CAPABILITY_INSTEAD: &str =
    "a capability is handed down from `main`, never saved or loaded: pass it to the code that needs it";

/// How a message names a standard library type that's never saved, if it's one, and what to save
/// instead.
pub(crate) fn never_saved(name: &str) -> Option<(&'static str, &'static str)> {
    NEVER_SAVED
        .iter()
        .find(|(never, ..)| *never == name)
        .map(|(_, what, instead)| (*what, *instead))
        .or_else(|| crate::values::capability_named(name).map(|what| (what, CAPABILITY_INSTEAD)))
}

/// The names that show a program uses saving.
const SAVING_NAMES: [&str; 4] = ["serialize", "deserialize", "Serializable", "Deserializable"];

/// Adds the methods a program's types don't write, when it uses saving.
pub(crate) fn generate(module: &mut Module) {
    if !uses_saving(module) {
        return;
    }
    let mut checker = Checker::new(module);
    let types = program_types(module);
    let all: Vec<TypeDef> = types.iter().cloned().chain(open_types().iter().cloned()).collect();
    let (generated, load_only) = saved_and_loaded(&mut checker, &all, &written_by_hand(module));
    crate::lend_lowering::past_std_written(module);
    let mut written = Written::default();
    let mut made = Vec::new();
    let made_for = types.iter().filter(|def| generated.contains(&def.name) || load_only.contains(&def.name));
    for (number, def) in made_for.enumerate() {
        let saves = generated.contains(&def.name);
        if let Some(items) = pair_for((&mut checker, &mut written), (number, saves), def) {
            made.extend(items);
        }
    }
    if written.fill(&mut made).is_some() {
        module.items.extend(made);
    }
}

/// Of `types`, the names of those saved and loaded, and of those only loaded: what can't be saved but
/// can be loaded, as a struct holding a `Secret` can, gets only its `deserialize`. What can't be
/// loaded takes what holds it with it in the same way.
fn saved_and_loaded(
    checker: &mut Checker,
    types: &[TypeDef],
    written: &BTreeSet<String>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let generated = generated_among(checker, types, written);
    let mut load_only: BTreeSet<String> = types
        .iter()
        .filter(|def| {
            !written.contains(&def.name)
                && !has_method(def)
                && never_saved(&def.name).is_none()
                && !generated.contains(&def.name)
        })
        .map(|def| def.name.clone())
        .collect();
    loop {
        let before = load_only.len();
        for def in types {
            if !load_only.contains(&def.name) {
                continue;
            }
            let loadable: BTreeSet<String> = generated.union(&load_only).cloned().collect();
            if !all_loaded(checker, def, &loadable) {
                load_only.remove(&def.name);
            }
        }
        if load_only.len() == before {
            return (generated, load_only);
        }
    }
}

/// The program's own types, a `shared` one's aside, which saving makes a pair for if it can.
fn program_types(module: &Module) -> Vec<TypeDef> {
    types_among(&module.items)
}

fn types_among(items: &[Item]) -> Vec<TypeDef> {
    let defined = items.iter().filter_map(|item| match item {
        Item::Struct(def) | Item::Enum(def) if !def.shared => Some(def.clone()),
        _ => None,
    });
    defined.collect()
}

/// The standard library's types that keep nothing to themselves and have no way of their own to be
/// saved, as `Vec2` and `Path`: they save by their fields, as a program's types do. One with a `_`
/// field, as `Heap` has, isn't among them.
fn open_types() -> &'static [TypeDef] {
    static OPEN: std::sync::OnceLock<Vec<TypeDef>> = std::sync::OnceLock::new();
    OPEN.get_or_init(|| {
        let library = fennec_syntax::prelude_modules().unwrap_or_default();
        let by_hand: BTreeSet<String> = library.iter().flat_map(written_by_hand).collect();
        let mut found: Vec<TypeDef> = library.iter().flat_map(|module| types_among(&module.items)).collect();
        found.retain(|def| {
            !def.name.starts_with('_')
                && !has_method(def)
                && !by_hand.contains(&def.name)
                && !def.fields.iter().chain(def.cases.iter().flat_map(|case| &case.fields)).any(private)
        });
        found
    })
}

/// The names of the standard library's open types that save by their fields, and of those that only
/// load, as a `Certificate`, which holds a `Secret`. A program that saves one gets its pair written
/// in by [`library_pairs`], so programs that don't pay nothing for it.
pub(crate) fn library_saved(checker: &mut Checker) -> (BTreeSet<String>, BTreeSet<String>) {
    saved_and_loaded(checker, open_types(), &BTreeSet::new())
}

/// The pairs for the standard library's open types in `named` that have none yet.
pub(crate) fn library_pairs(checker: &mut Checker, named: &BTreeSet<String>) -> Vec<Item> {
    let (saved, load_only) = library_saved(checker);
    let mut written = Written::default();
    let mut made = Vec::new();
    // Numbered by where each is in the library, past any program's own, so a program checked again
    // with some of them trimmed away gives none another's number.
    for (at, def) in open_types().iter().enumerate() {
        let both = saved.contains(&def.name);
        if named.contains(&def.name)
            && (both || load_only.contains(&def.name))
            && checker.program.method(&def.name, "deserialize").is_none()
            && let Some(items) = pair_for((checker, &mut written), (LIBRARY_FROM + at, both), def)
        {
            made.extend(items);
        }
    }
    if written.fill(&mut made).is_none() {
        return Vec::new();
    }
    let mut pairs = Module { items: made, ..Module::default() };
    crate::hide_interfaces_in_library_pairs(&mut pairs);
    pairs.items
}

/// The number the first of the standard library's types has in what's written for it.
const LIBRARY_FROM: usize = 1_000_000;

/// The program's types `generate` makes a `serialize` and a `deserialize` for, or made them for
/// already, which `saved` takes. Asked once they're made, it's those still to make, none, and
/// `saved` finds the made ones by their methods, so `saved` answers the same before and after:
/// what asks needn't come after `generate`.
pub(crate) fn generated_types(checker: &mut Checker, module: &Module) -> BTreeSet<String> {
    let mut types = program_types(module);
    types.extend(open_types().iter().cloned());
    generated_among(checker, &types, &written_by_hand(module))
}

/// Of `types`, those that write neither method and aren't never saved, and whose fields can all
/// be saved. What can't be saved takes what holds it with it, until nothing more goes.
fn generated_among(checker: &mut Checker, types: &[TypeDef], written: &BTreeSet<String>) -> BTreeSet<String> {
    let mut generated: BTreeSet<String> = types
        .iter()
        .filter(|def| !written.contains(&def.name) && !has_method(def) && never_saved(&def.name).is_none())
        .map(|def| def.name.clone())
        .collect();
    loop {
        let before = generated.len();
        for def in types {
            if generated.contains(&def.name) && !all_saved(checker, def, &generated) {
                generated.remove(&def.name);
            }
        }
        if generated.len() == before {
            return generated;
        }
    }
}

pub(crate) fn uses_saving(module: &Module) -> bool {
    // A program's own interface by one of these names is its own business.
    let own = module.items.iter().any(|item| match item {
        Item::Interface(interface) => {
            SAVING_NAMES.contains(&fennec_syntax::rename::shown_type_name(&interface.name))
        }
        _ => false,
    });
    if own {
        return false;
    }
    let imported = module.items.iter().any(|item| match item {
        // `import std.json`, `from std.json import loads`, or `from std import json`.
        Item::Import(import) => match import.module.as_slice() {
            [std, name, ..] if std == "std" => SAVING_MODULES.contains(&name.as_str()),
            [std] if std == "std" => import.bound().any(|(name, _)| SAVING_MODULES.contains(&name)),
            _ => false,
        },
        _ => false,
    });
    if imported {
        return true;
    }
    let mut named = false;
    // Read where they are: copying a module of 200,000 lines to walk it cost more than the walk.
    fennec_syntax::read::exprs(module, &mut |expr| {
        named |= match &expr.kind {
            ExprKind::Name(name) | ExprKind::Attr { name, .. } => {
                SAVING_NAMES.contains(&name.as_str()) || NET_SAVING.contains(&name.as_str())
            }
            // `net.post(url, json=value)` writes the value as JSON.
            ExprKind::Call { args, .. } => args.iter().any(|arg| arg.name.as_deref() == Some("json")),
            _ => false,
        };
    });
    fennec_syntax::read::each_function(module, &mut |def| {
        named |= def
            .generics
            .iter()
            .flat_map(|generic| &generic.bounds)
            .any(|bound| SAVING_NAMES.contains(&bound.name.as_str()))
            || def
                .params
                .iter()
                .filter_map(|param| param.ty.as_ref())
                .any(|ty| SAVING_NAMES.contains(&ty.name.as_str()));
    });
    named
}

fn has_method(def: &TypeDef) -> bool {
    def.methods.iter().any(|method| method.name == "serialize" || method.name == "deserialize")
}

fn written_by_hand(module: &Module) -> BTreeSet<String> {
    let extended = module.items.iter().filter_map(|item| match item {
        Item::Extend(extension)
            if extension
                .methods
                .iter()
                .any(|method| method.name == "serialize" || method.name == "deserialize") =>
        {
            Some(extension.name.clone())
        }
        _ => None,
    });
    extended.collect()
}

/// Whether a field is left out of what's saved, and given its default when loaded
/// ([`Field::is_skipped`]).
fn skipped(field: &Field) -> bool {
    field.is_skipped()
}

/// Whether a field is a `_` one.
fn private(field: &Field) -> bool {
    field.name.starts_with('_')
}

/// Whether a type has a `_` field with no default, which a load can't give a value, as code in
/// another file can't build one.
pub(crate) fn private_without_default(def: &TypeDef) -> Option<&Field> {
    def.fields
        .iter()
        .chain(def.cases.iter().flat_map(|case| &case.fields))
        .find(|field| private(field) && field.default.is_none())
}

/// Whether a type is the standard library's, with `_` fields a load could give their defaults, as a
/// `Heap` is: loaded that way it would be empty, whatever was saved.
fn keeps_some_to_itself(checker: &Checker, name: &str) -> bool {
    checker.program.type_info(name).is_some_and(|info| {
        info.prelude && info.def.fields.iter().any(private) && private_without_default(&info.def).is_none()
    }) && !holds_handle(&checker.program, name)
}

/// The name a field is saved under, when `@serialize(name=...)` gave it one.
fn renamed(field: &Field) -> Option<&str> {
    let annotation = field.annotations.iter().find(|annotation| annotation.name == "serialize")?;
    annotation.args.iter().find_map(|arg| match &arg.value.kind {
        ExprKind::Str(name) if arg.name.as_deref() == Some("name") => Some(name.as_str()),
        _ => None,
    })
}

fn all_saved(checker: &mut Checker, def: &TypeDef, generated: &BTreeSet<String>) -> bool {
    if private_without_default(def).is_some() {
        return false;
    }
    let fields = def.fields.iter().map(|field| (None, field));
    let in_cases =
        def.cases.iter().flat_map(|case| case.fields.iter().map(|field| (Some(case.name.as_str()), field)));
    let all: Vec<(Option<&str>, &Field)> = fields.chain(in_cases).collect();
    all.into_iter().filter(|(_, field)| !skipped(field)).all(|(case, field)| {
        let ty = checker.field_type(&def.name, case, &field.name);
        saved(checker, &ty, generated)
    })
}

/// Whether every field of a type that's saved can be loaded, though not all may be saved.
fn all_loaded(checker: &mut Checker, def: &TypeDef, loadable: &BTreeSet<String>) -> bool {
    if private_without_default(def).is_some() {
        return false;
    }
    let fields = def.fields.iter().map(|field| (None, field));
    let in_cases =
        def.cases.iter().flat_map(|case| case.fields.iter().map(|field| (Some(case.name.as_str()), field)));
    let all: Vec<(Option<&str>, &Field)> = fields.chain(in_cases).collect();
    all.into_iter().filter(|(_, field)| !skipped(field)).all(|(case, field)| {
        let ty = checker.field_type(&def.name, case, &field.name);
        loaded(checker, &ty, loadable)
    })
}

/// Whether a value of this type can be loaded: as `saved` asks, but a `Secret` loads as what it
/// holds, and a type whose own `deserialize` was made for it, without a `serialize`, loads too.
fn loaded(checker: &Checker, ty: &Type, loadable: &BTreeSet<String>) -> bool {
    match ty {
        Type::Optional(inner) if matches!(**inner, Type::Optional(_)) => false,
        Type::List(inner) | Type::Set(inner) | Type::Optional(inner) | Type::Table(inner)
            if !matches!(ty, Type::Set(_) | Type::Table(_)) || !holds_union(inner) =>
        {
            loaded(checker, inner, loadable)
        }
        Type::Dict(key, value) if !holds_union(key) => {
            loaded(checker, key, loadable) && loaded(checker, value, loadable)
        }
        Type::Tuple(items) => {
            items.len() > 1
                && !items.iter().any(holds_union)
                && items.iter().all(|item| loaded(checker, item, loadable))
        }
        Type::Named(name) | Type::Generic(name, _) if loaded_only(name) => {
            ty.type_args().iter().all(|arg| loaded(checker, arg, loadable))
        }
        Type::Named(name) | Type::Generic(name, _) if loadable.contains(name) => {
            ty.type_args().iter().all(|arg| loaded(checker, arg, loadable))
        }
        _ => saved(checker, ty, loadable),
    }
}

/// Whether a value of this type can be saved and loaded. A type parameter is the extension's to
/// ask of what it stands for.
pub(crate) fn saved(checker: &Checker, ty: &Type, generated: &BTreeSet<String>) -> bool {
    match ty {
        // A sized number saves as itself, an integer loaded back only when it fits.
        Type::Int
        | Type::Float
        | Type::Sized(_)
        | Type::Bool
        | Type::Str
        | Type::Bytes
        | Type::Param(_)
        | Type::Id(_) => true,
        // A union in a set's items or a dict's keys isn't saved: they were changed to and from a
        // type made for the union when a field's union was, which they couldn't be, and they
        // stay refused until launch's freeze ends (#2326).
        Type::Set(inner) | Type::Table(inner) if holds_union(inner) => false,
        Type::Dict(key, _) if holds_union(key) => false,
        // `null` can't tell `None` from an optional holding `None`.
        Type::Optional(inner) if matches!(**inner, Type::Optional(_)) => false,
        Type::List(inner) | Type::Set(inner) | Type::Optional(inner) | Type::Table(inner) => {
            saved(checker, inner, generated)
        }
        Type::Dict(key, value) => saved(checker, key, generated) && saved(checker, value, generated),
        // A tuple is saved as an array of its items (see `tuple_lowering`).
        // One of a single item can't be (see `Generic::fits_interface`).
        Type::Tuple(items) => {
            items.len() > 1
                && !items.iter().any(holds_union)
                && items.iter().all(|item| saved(checker, item, generated))
        }
        Type::Union(members) => {
            members.iter().all(|member| tested_by_name(member) && saved(checker, member, generated))
        }
        Type::Named(name) | Type::Generic(name, _) if never_saved(name).is_some() => false,
        Type::Named(name) | Type::Generic(name, _) => {
            let own = generated.contains(name) || has_both(checker, name);
            own && ty.type_args().iter().all(|arg| saved(checker, arg, generated))
        }
        _ => false,
    }
}

fn has_both(checker: &Checker, name: &str) -> bool {
    !checker.program.is_shared(&Type::named(name))
        && ["serialize", "deserialize"].iter().all(|method| checker.program.method(name, method).is_some())
}

/// What the saving functions' text names by a slot of its own, put in once it's parsed, so nothing
/// a program names is ever read again: each type, as a written type built from it (see `slots`);
/// each string that holds a name, as `@serialize(name=...)` gives one; and each field's name where
/// code names the field, as `self.if` would be, since a field may be named by any word, keywords
/// included. A local holding a field's value keeps its slot's name.
#[derive(Default)]
struct Written {
    types: Vec<(String, Type)>,
    texts: Vec<(String, String)>,
    fields: Vec<(String, String)>,
}

/// What stands for the type a pair is written for, where it's extended.
const OWNER: &str = "Owner__slot";

impl Written {
    /// The slot standing for a type.
    fn ty(&mut self, ty: &Type) -> String {
        if let Some((slot, _)) = self.types.iter().find(|(_, held)| held == ty) {
            return slot.clone();
        }
        let slot = format!("Type{}__slot", self.types.len());
        self.types.push((slot.clone(), ty.clone()));
        slot
    }

    /// A string literal holding `text`.
    fn text(&mut self, text: &str) -> String {
        let slot = format!("text{}__slot", self.texts.len());
        self.texts.push((slot.clone(), text.to_owned()));
        format!("\"{slot}\"")
    }

    /// The slot standing for a field's name.
    fn field(&mut self, name: &str) -> String {
        if let Some((slot, _)) = self.fields.iter().find(|(_, held)| held == name) {
            return slot.clone();
        }
        let slot = format!("field{}__slot", self.fields.len());
        self.fields.push((slot.clone(), name.to_owned()));
        slot
    }

    /// Puts what each slot stands for in, in each item. `None` when a type has no written form.
    fn fill(&self, items: &mut [Item]) -> Option<()> {
        let types: Vec<(&str, Type)> =
            self.types.iter().map(|(slot, ty)| (slot.as_str(), ty.clone())).collect();
        for item in items {
            match item {
                Item::Function(def) => self.fill_function(def, &types)?,
                Item::Extend(extension) => {
                    for method in &mut extension.methods {
                        self.fill_function(method, &types)?;
                    }
                }
                Item::Struct(def) => {
                    for ty in def.fields.iter_mut().filter_map(|field| field.ty.as_mut()) {
                        crate::slots::fill_type(ty, &types)?;
                    }
                }
                Item::Const { value, .. } => {
                    fennec_syntax::visit::in_expr(value, &mut |expr| self.texts_in(expr));
                }
                _ => {}
            }
        }
        Some(())
    }

    fn fill_function(&self, def: &mut fennec_syntax::FnDef, types: &[(&str, Type)]) -> Option<()> {
        crate::slots::fill(def, types)?;
        fennec_syntax::visit::in_function(def, &mut |expr| {
            self.texts_in(expr);
            match &mut expr.kind {
                // `self.if`: the field, by its own name.
                ExprKind::Attr { name, .. } => self.field_named(name),
                // `Self(if=...)`: the field given, by its own name, from the local holding it.
                ExprKind::Call { args, .. } => {
                    for name in args.iter_mut().filter_map(|arg| arg.name.as_mut()) {
                        self.field_named(name);
                    }
                }
                // `case .Gate(if=field0__slot)`: the case's field, read into the local.
                ExprKind::Match { arms, .. } => {
                    for arm in arms {
                        if let Pattern::Variant { fields, .. } = &mut arm.pattern {
                            for name in fields {
                                self.field_named(name);
                            }
                        }
                    }
                }
                _ => {}
            }
        });
        Some(())
    }

    fn texts_in(&self, expr: &mut Expr) {
        if let ExprKind::Str(written) = &expr.kind
            && let Some((_, text)) = self.texts.iter().find(|(slot, _)| slot == written)
        {
            expr.kind = ExprKind::Str(text.clone());
        }
    }

    fn field_named(&self, name: &mut String) {
        if let Some((_, field)) = self.fields.iter().find(|(slot, _)| slot == name) {
            field.clone_into(name);
        }
    }
}

/// One field to read: the slot standing for its type, and whether it holds an optional already.
/// One that holds a union is saved as the union is anywhere, tagged with its member, through the
/// pair `tuple_lowering` writes for the union's type.
struct Read<'f> {
    field: &'f Field,
    /// The local holding its value.
    local: String,
    ty: String,
    /// Its type made optional, when it isn't one already.
    or_none: String,
    optional: bool,
    /// Whether it's a union, or holds one.
    union: bool,
}

impl Read<'_> {
    /// Reads the field's value.
    fn read(&self) -> String {
        format!("src__.value[{}]()?", self.ty)
    }
}

/// The fields saved of a struct, or of every case of an enum, each with its case. A field with
/// `@skip` isn't saved, so it can be of a type that can't be.
pub(crate) fn saved_fields(program: &crate::program::Program, name: &str) -> Vec<(Option<String>, String)> {
    let Some(info) = program.type_info(name) else { return Vec::new() };
    let own =
        info.def.fields.iter().filter(|field| !field.is_skipped()).map(|field| (None, field.name.clone()));
    let cases = info.def.cases.iter().flat_map(|case| {
        let saved = case.fields.iter().filter(|field| !field.is_skipped());
        saved.map(move |field| (Some(case.name.clone()), field.name.clone()))
    });
    own.chain(cases).collect()
}

/// Whether a type is a union, or holds one.
pub(crate) fn holds_union(ty: &Type) -> bool {
    match ty {
        Type::Union(_) => true,
        Type::List(inner) | Type::Set(inner) | Type::Optional(inner) | Type::Table(inner) => {
            holds_union(inner)
        }
        Type::Dict(key, value) => holds_union(key) || holds_union(value),
        _ => false,
    }
}

/// Why a union can't be saved, and what to do instead, when one of its members can't be told apart
/// by its name. It's saved tagged with the member's name, which `list[int]` hasn't got.
pub(crate) fn not_told_apart(ty: &Type) -> Option<(String, String)> {
    let Type::Union(members) = ty else { return None };
    let known = |member: &&Type| !matches!(member, Type::Unknown | Type::Var(_) | Type::Param(_));
    let member = members.iter().filter(known).find(|member| !tested_by_name(member))?;
    Some((
        format!("{} in a union can't be saved yet", crate::types::a(member)),
        "save an enum with a case for each type instead".to_owned(),
    ))
}

/// Whether a union's member can be told apart by its name alone, as `value is Circle` does.
pub(crate) fn tested_by_name(member: &Type) -> bool {
    match member {
        Type::Int | Type::Float | Type::Bool | Type::Str | Type::Bytes => true,
        Type::Named(name) => !name.contains('.'),
        _ => false,
    }
}

/// What loading a type's fields needs: those it reads, and those it leaves out, with the slot of
/// each one's type, when it has a written form.
type Fields<'f> = (Vec<Read<'f>>, Vec<(&'f Field, Option<String>)>);

fn reads<'f>(
    (checker, written): (&mut Checker, &mut Written),
    owner: &str,
    case: Option<&str>,
    fields: &'f [Field],
) -> Option<Fields<'f>> {
    let mut saved = Vec::new();
    let mut left_out = Vec::new();
    for field in fields {
        let held = checker.field_type(owner, case, &field.name);
        if skipped(field) {
            left_out.push((field, held.source().map(|_| written.ty(&held))));
        } else {
            held.source()?;
            let optional = matches!(held, Type::Optional(_));
            let union = holds_union(&held);
            let or_none = written.ty(&Type::or_none(held.clone()));
            let ty = written.ty(&held);
            let local = written.field(&field.name);
            saved.push(Read { field, local, ty, or_none, optional, union });
        }
    }
    Some((saved, left_out))
}

/// The constant and the extension for the type numbered `number`, parsed, with their slots put in
/// by `written` once every type's are written.
/// `saves` says whether the type is saved too, or only loaded, as one holding a `Secret` is.
fn pair_for(
    (checker, written): (&mut Checker, &mut Written),
    (number, saves): (usize, bool),
    def: &TypeDef,
) -> Option<Vec<Item>> {
    let name = &def.name;
    let owner = written.ty(&Type::named(name));
    // As the messages about a value that doesn't load name it: `one.Note` for a kit's type.
    let shown = fennec_syntax::rename::shown_type_name(name).replace(fennec_syntax::KIT_MARK, ".");
    let shown = written.text(&shown);
    let mut text = String::new();
    let (saving, loading) = if def.cases.is_empty() {
        let fields = reads((checker, written), name, None, &def.fields)?;
        let list = field_list(written, &def.fields);
        // Its type is written, since a struct with no fields lists none, and an empty list can't
        // tell what it holds.
        let _ = writeln!(text, "{}: list[(str, str)] = [{list}]\n", constant(number, None));
        let saving = save_struct(written, &shown, &fields.0);
        (saving, load_struct((written, &shown), number, &def.fields, &fields))
    } else {
        let cases: Vec<String> = def
            .cases
            .iter()
            .map(|case| {
                format!(
                    "({}, {})",
                    written.text(&case.name),
                    if case.fields.is_empty() { "False" } else { "True" }
                )
            })
            .collect();
        let _ = writeln!(text, "{} = [{}]\n", constant(number, None), cases.join(", "));
        let mut saving = String::from("        match self:\n");
        let mut loading = format!("        match src__.enum_case({shown}, {})?:\n", constant(number, None));
        for (at, case) in def.cases.iter().enumerate() {
            let fields = reads((checker, written), name, Some(&case.name), &case.fields)?;
            save_case(written, &mut saving, &shown, (at, &case.name), &fields.0);
            load_case(
                written,
                (&mut text, &mut loading),
                (number, &owner, &shown),
                (at, &case.name),
                (&case.fields, &fields),
            );
        }
        let _ = writeln!(
            loading,
            "            case _:\n                fail src__.rule({})",
            written.text(&format!("`{name}` has no such case"))
        );
        (saving, loading)
    };
    if saves {
        let bounds = bounded(def, "Serializable");
        let _ = writeln!(
            text,
            "extend {OWNER}{bounds}:\n    def serialize(self, ref out__: Serializer):\n{saving}"
        );
    }
    let bounds = bounded(def, "Deserializable");
    let _ = writeln!(
        text,
        "extend {OWNER}{bounds}:\n    def deserialize(ref src__: Deserializer) -> Self fails ParseError:\n{loading}"
    );
    let mut parsed = crate::lend_lowering::parsed_as_std(&text)?;
    for item in &mut parsed.items {
        if let Item::Extend(extension) = item {
            name.clone_into(&mut extension.name);
            for (written, generic) in extension.generics.iter_mut().zip(&def.generics) {
                written.name.clone_from(&generic.name);
            }
        }
    }
    fill_in(&mut parsed, written, def);
    Some(parsed.items)
}

/// The type parameters of `def`, each held to `bound`, by names of their own: one the program calls
/// after a type goes by a name that can't be written (`fennec_syntax::rename::type_params_apart`).
fn bounded(def: &TypeDef, bound: &str) -> String {
    if def.generics.is_empty() {
        return String::new();
    }
    let params: Vec<String> = (0..def.generics.len()).map(|at| format!("P{at}__: {bound}")).collect();
    format!("[{}]", params.join(", "))
}

/// The constant listing the fields of the type numbered `number`, or of one of its cases, by
/// where the case is among them.
fn constant(number: usize, case: Option<usize>) -> String {
    match case {
        Some(case) => format!("SAVED__NAMES_{number}_{case}"),
        None => format!("SAVED__NAMES_{number}_"),
    }
}

fn field_list(written: &mut Written, fields: &[Field]) -> String {
    let mut listed = Vec::new();
    for field in fields.iter().filter(|field| !skipped(field)) {
        let shown = written.text(renamed(field).unwrap_or(&field.name));
        listed.push(format!("({shown}, {})", written.text(&field.name)));
    }
    for field in fields.iter().filter(|field| skipped(field)) {
        listed.push(format!("(\"\", {})", written.text(&field.name)));
    }
    listed.join(", ")
}

fn save_fields(
    written: &mut Written,
    out: &mut String,
    indent: &str,
    fields: &[Read<'_>],
    value: impl Fn(&Read<'_>) -> String,
) {
    for read in fields {
        let saved = value(read);
        let _ = match renamed(read.field) {
            Some(shown) => writeln!(out, "{indent}out__.renamed({}, {saved})", written.text(shown)),
            None => writeln!(out, "{indent}out__.field({}, {saved})", written.text(&read.field.name)),
        };
    }
    let _ = writeln!(out, "{indent}out__.end()");
}

fn save_struct(written: &mut Written, shown: &str, fields: &[Read<'_>]) -> String {
    let mut out = format!("        out__.record({shown}, {})\n", fields.len());
    save_fields(written, &mut out, "        ", fields, |read| format!("self.{}", read.local));
    out
}

/// Writes a case by its name, and by `at`, where it is among the type's cases, for a format that
/// saves no names.
fn save_case(
    written: &mut Written,
    out: &mut String,
    shown: &str,
    (at, case): (usize, &str),
    fields: &[Read<'_>],
) {
    let case_shown = written.text(case);
    if fields.is_empty() {
        let _ = writeln!(
            out,
            "            case .{case}:\n                out__.enum_case({shown}, {case_shown}, {at})"
        );
        return;
    }
    // Each field by its own name, read into the local that holds it.
    let names: Vec<String> = fields.iter().map(|read| format!("{0}={0}", read.local)).collect();
    let _ = writeln!(out, "            case .{case}({}):", names.join(", "));
    let _ = writeln!(out, "                out__.case_record({shown}, {case_shown}, {at}, {})", fields.len());
    save_fields(written, out, "                ", fields, |read| read.local.clone());
    let _ = writeln!(out, "                out__.end()");
}

/// Reads fields into names of their own, each what the type's constructor is given.
fn load_fields(
    written: &mut Written,
    out: &mut String,
    indent: &str,
    list: &str,
    (fields, left_out): &Fields<'_>,
) {
    for read in fields {
        let _ = writeln!(out, "{indent}mut read_{}: {} = None", read.local, read.or_none);
        // An optional field's own None can't be told from one not read, so whether it was read
        // is kept apart, and a None read stays None rather than taking the default.
        if read.optional && read.field.default.is_some() {
            let _ = writeln!(out, "{indent}mut seen_{} = False", read.local);
        }
    }
    let _ = writeln!(out, "{indent}while src__.next_field({list})?:\n{indent}    match src__.field_at():");
    for (at, read) in fields.iter().enumerate() {
        let local = &read.local;
        let _ = writeln!(out, "{indent}        case {at}:");
        if read.optional {
            let _ = writeln!(out, "{indent}            read_{local} = {}", read.read());
            if read.field.default.is_some() {
                let _ = writeln!(out, "{indent}            seen_{local} = True");
            }
            continue;
        }
        // A format whose saved data can say a value isn't there, as pack's does for a field that
        // was optional when it was saved, may give one for any field, which then takes its
        // default. JSON's and SQL's null is a value, which a field that isn't optional can't
        // hold, so they say no. Either way the value is read as what the field holds, never
        // wrapped as an optional on the way.
        let _ = writeln!(
            out,
            "{indent}            if src__.none_next() and src__.none()?:\n{indent}                read_{local} = None\n{indent}            else:\n{indent}                read_{local} = {}",
            read.read()
        );
    }
    let _ = writeln!(out, "{indent}        case _:\n{indent}            pass");
    for read in fields {
        let local = &read.local;
        if read.field.default.is_some() && read.optional {
            // Read, it holds what was read, None included; left out, it takes its default.
            let _ = writeln!(
                out,
                "{indent}mut {local}: {} = DEFAULT_{local}\n{indent}if seen_{local}: {local} = read_{local}",
                read.ty
            );
        } else if read.field.default.is_some() && read.union {
            // A default that's one of a union's members is given as the union.
            let _ = writeln!(
                out,
                "{indent}mut {local}: {} = DEFAULT_{local}\n{indent}if read_{local} is not None: {local} = read_{local}",
                read.ty
            );
        } else if read.field.default.is_some() {
            let _ = writeln!(out, "{indent}{local} = read_{local} else DEFAULT_{local}");
        } else if read.optional {
            let _ = writeln!(out, "{indent}{local} = read_{local}");
        } else {
            let shown = written.text(renamed(read.field).unwrap_or(&read.field.name));
            let _ = writeln!(out, "{indent}if read_{local} is None: fail src__.missing({shown})");
            let _ = writeln!(out, "{indent}{local} = read_{local}");
        }
    }
    for (field, ty) in left_out {
        let local = written.field(&field.name);
        let _ = match ty {
            Some(ty) => writeln!(out, "{indent}{local}: {ty} = DEFAULT_{local}"),
            None => writeln!(out, "{indent}{local} = DEFAULT_{local}"),
        };
    }
}

/// Each field given to the type's constructor by its own name, from the local holding it.
fn given(written: &mut Written, all: &[Field]) -> String {
    all.iter().map(|field| format!("{0}={0}", written.field(&field.name))).collect::<Vec<_>>().join(", ")
}

/// Fails the load at the first field read that breaks its `where` rule, saying which, what was
/// read and what the rule asks (fennec#2917), as "Unit.health is -1, which breaks its `where`
/// rule `health >= 0`". `ruled` is the type's name as text and what follows it, as `.Case` for an
/// enum's case, and each field's value is in the local named by its slot after `prefix`. A field
/// left out takes its default, which the checker holds to its rule already.
fn rule_checks(
    written: &mut Written,
    out: &mut String,
    indent: &str,
    (named, after): &(&str, String),
    (reads, prefix): (&[Read<'_>], &str),
) {
    for read in reads.iter().filter(|read| read.field.rule.is_some()) {
        let field = read.field;
        let local = format!("{prefix}{}", read.local);
        let asks =
            field.rule.as_ref().and_then(Expr::shown).map(|rule| format!(" `{rule}`")).unwrap_or_default();
        let message = if shows_its_value(field) {
            let quote = if is_text(field) { "\"" } else { "" };
            let before = written.text(&format!("{after}.{} is {quote}", field.name));
            let tail = written.text(&format!("{quote}, which breaks its `where` rule{asks}"));
            format!("{named} + {before} + str({local}) + {tail}")
        } else {
            let tail = written.text(&format!("{after}.{} breaks its `where` rule{asks}", field.name));
            format!("{named} + {tail}")
        };
        let _ = writeln!(out, "{indent}if not RULE_{local}:\n{indent}    fail src__.rule({message})");
    }
}

/// How a field's value is shown when a load finds it breaks its `where` rule: `None` when it
/// isn't, `Some(true)` for text, in quotes, and `Some(false)` for a number or a bool. The reference
/// evaluator words its failure the same way.
#[must_use]
pub fn rule_value_shown(field: &Field) -> Option<bool> {
    shows_its_value(field).then(|| is_text(field))
}

/// Whether a field's value is shown when it breaks its rule: a number, a bool or text, whose
/// value says what was wrong in a few characters.
fn shows_its_value(field: &Field) -> bool {
    let written = field.ty.as_ref().map(|ty| ty.name.as_str());
    let plain = |name: &str| {
        Type::plain(name).is_some_and(|ty| {
            matches!(ty, Type::Int | Type::Float | Type::Bool | Type::Str | Type::LiteralStr | Type::Sized(_))
        })
    };
    match (written, field.ty.as_ref().map(|ty| ty.optional)) {
        (Some(name), Some(false)) => plain(name) && field.ty.as_ref().is_some_and(|ty| ty.args.is_empty()),
        (Some(_), _) => false,
        (None, _) => field.default.as_ref().is_some_and(|default| {
            matches!(
                default.kind,
                ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::Str(_)
            )
        }),
    }
}

/// Whether a field holds text, whose value is shown in quotes.
fn is_text(field: &Field) -> bool {
    match &field.ty {
        Some(ty) => matches!(ty.name.as_str(), "str" | "LiteralStr"),
        None => field.default.as_ref().is_some_and(|default| matches!(default.kind, ExprKind::Str(_))),
    }
}

/// Gives back the value. One with a `where` rule fails to load when what was read breaks it.
fn made(written: &mut Written, out: &mut String, indent: &str, make: &str, all: &[Field]) {
    let given = given(written, all);
    if all.iter().all(|field| field.rule.is_none()) {
        let _ = writeln!(out, "{indent}return {make}({given})");
        return;
    }
    let _ = writeln!(out, "{indent}value__ = {make}({given}) except broken__:");
    let _ = writeln!(out, "{indent}    fail src__.rule(broken__.message())\n{indent}return value__");
}

/// Reads fields that come in order, every one there, as a format that saves no names gives them,
/// each straight into a name of its own, then gives back the value made of them.
fn load_in_order(
    written: &mut Written,
    out: &mut String,
    indent: &str,
    (shown, make, case): (&str, &str, bool),
    (all, fields, ruled): (&[Field], &Fields<'_>, &(&str, String)),
) {
    let (reads, left_out) = fields;
    let _ = writeln!(out, "{indent}if src__.ordered({shown})?:");
    for read in reads {
        let _ = writeln!(out, "{indent}    in_{} = {}", read.local, read.read());
    }
    let _ = writeln!(out, "{indent}    src__.end_ordered()");
    if case {
        let _ = writeln!(out, "{indent}    src__.end_case()?");
    }
    let given: Vec<String> = all
        .iter()
        .map(|field| {
            let local = written.field(&field.name);
            if left_out.iter().any(|(gone, _)| gone.name == field.name) {
                format!("{local}=DEFAULT_{local}")
            } else {
                format!("{local}=in_{local}")
            }
        })
        .collect();
    rule_checks(written, out, &format!("{indent}    "), ruled, (reads, "in_"));
    if all.iter().all(|field| field.rule.is_none()) {
        let _ = writeln!(out, "{indent}    return {make}({})", given.join(", "));
        return;
    }
    let _ = writeln!(out, "{indent}    value__ = {make}({}) except broken__:", given.join(", "));
    let _ = writeln!(out, "{indent}        fail src__.rule(broken__.message())\n{indent}    return value__");
}

fn load_struct(
    (written, shown): (&mut Written, &str),
    number: usize,
    all: &[Field],
    fields: &Fields<'_>,
) -> String {
    let mut out = String::new();
    let ruled = (shown, String::new());
    load_in_order(written, &mut out, "        ", (shown, "Self", false), (all, fields, &ruled));
    let _ = writeln!(out, "        src__.record({shown})?");
    load_fields(written, &mut out, "        ", &constant(number, None), fields);
    rule_checks(written, &mut out, "        ", &ruled, (&fields.0, ""));
    made(written, &mut out, "        ", "Self", all);
    out
}

fn load_case(
    written: &mut Written,
    (text, out): (&mut String, &mut String),
    (number, owner, named): (usize, &str, &str),
    (at, case): (usize, &str),
    (all, fields): (&[Field], &Fields<'_>),
) {
    let _ = writeln!(out, "            case {at}:");
    let indent = "                ";
    if all.is_empty() {
        let _ = writeln!(out, "{indent}return {owner}.{case}");
        return;
    }
    let list = constant(number, Some(at));
    let _ = writeln!(text, "{list} = [{}]\n", field_list(written, all));
    let case_shown = written.text(case);
    let ruled = (named, format!(".{case}"));
    load_in_order(
        written,
        out,
        indent,
        (&case_shown, &format!("{owner}.{case}"), true),
        (all, fields, &ruled),
    );
    let _ = writeln!(out, "{indent}src__.record({case_shown})?");
    load_fields(written, out, indent, &list, fields);
    let _ = writeln!(out, "{indent}src__.end_case()?");
    rule_checks(written, out, indent, &ruled, (&fields.0, ""));
    made(written, out, indent, &format!("{owner}.{case}"), all);
}

/// Puts each field's default where the generated code names it, as it's written in the type.
fn fill_in(parsed: &mut Module, written: &Written, def: &TypeDef) {
    let fields: Vec<&Field> =
        def.fields.iter().chain(def.cases.iter().flat_map(|case| &case.fields)).collect();
    fennec_syntax::visit::exprs_mut(parsed, &mut |expr: &mut Expr| {
        let ExprKind::Name(name) = &expr.kind else { return };
        // A field's rule, read of the local holding what was loaded for it (`rule_checks`).
        if let Some(local) = name.strip_prefix("RULE_") {
            let slot = local.strip_prefix("in_").unwrap_or(local);
            let Some((_, wanted)) = written.fields.iter().find(|(held, _)| held == slot) else { return };
            let Some(field) = fields.iter().find(|field| field.name == *wanted) else { return };
            let Some(rule) = &field.rule else { return };
            let (held, local) = (field.name.clone(), local.to_owned());
            let mut rule = rule.clone();
            fennec_syntax::visit::in_expr(&mut rule, &mut |inner: &mut Expr| {
                if matches!(&inner.kind, ExprKind::Name(name) if *name == held) {
                    inner.kind = ExprKind::Name(local.clone());
                }
            });
            *expr = rule;
            return;
        }
        let Some(slot) = name.strip_prefix("DEFAULT_") else { return };
        let Some((_, wanted)) = written.fields.iter().find(|(held, _)| held == slot) else { return };
        if let Some(default) =
            fields.iter().find(|field| field.name == *wanted).and_then(|field| field.default.as_ref())
        {
            *expr = default.clone();
        }
    });
}

/// Whether all that stops a type being saved is something that may still be loaded, as a `Secret`
/// in it is: such a type has a `deserialize` and no `serialize`, and can't have both.
pub(crate) fn loads_only(checker: &mut Checker, name: &str) -> bool {
    let secret = LOADED_ONLY.iter().filter_map(|loaded| never_saved(loaded)).map(|(what, _)| what);
    let stopped = what_stops_saving(checker, &Type::named(name));
    stopped.is_some_and(|(_, what, _, _)| secret.clone().any(|loaded| loaded == what))
}

/// What [`what_stops_saving`] says a `_` field with no default is.
pub(crate) const PRIVATE_WITHOUT_DEFAULT: &str = "private, with no default for a load to give it";

/// The first thing in a value of this type that stops it being saved: where it is, what it is, the
/// field to `@skip`, and the type to write the methods for.
pub(crate) fn what_stops_saving(
    checker: &mut Checker,
    ty: &Type,
) -> Option<(String, String, String, String)> {
    // What a collection or an optional holds is what stops it, as `Note` does in `list[Note]`.
    match ty {
        Type::List(inner) | Type::Set(inner) | Type::Optional(inner) | Type::Table(inner) => {
            return what_stops_saving(checker, inner);
        }
        Type::Dict(key, value) => {
            return what_stops_saving(checker, key).or_else(|| what_stops_saving(checker, value));
        }
        _ => {}
    }
    let name = ty.type_name()?.to_owned();
    stops_in(checker, &name, &name, &mut Vec::new())
}

/// `what_stops_saving` for the type named `name`, reached at `path`. `seen` holds the types looked
/// inside, each once: a type can hold itself, and one held in many places has nothing new there.
fn stops_in(
    checker: &mut Checker,
    name: &str,
    path: &str,
    seen: &mut Vec<String>,
) -> Option<(String, String, String, String)> {
    if seen.iter().any(|before| before == name) || has_both(checker, name) {
        return None;
    }
    // Asked of the type itself, as `pack.loads[File]` asks: one that holds a handle is what stops.
    if holds_handle(&checker.program, name) {
        return Some((path.to_owned(), handle_named(name), name.to_owned(), name.to_owned()));
    }
    let def = checker.program.type_info(name)?.def.clone();
    if let Some(field) = private_without_default(&def) {
        let place = format!("{path}.{}", field.name);
        return Some((place, PRIVATE_WITHOUT_DEFAULT.to_owned(), field.name.clone(), name.to_owned()));
    }
    seen.push(name.to_owned());
    let fields = def.fields.iter().map(|field| (None, field));
    let in_cases =
        def.cases.iter().flat_map(|case| case.fields.iter().map(|field| (Some(case.name.as_str()), field)));
    let all: Vec<(Option<&str>, &Field)> =
        fields.chain(in_cases).filter(|(_, field)| !skipped(field)).collect();
    let mut found = None;
    for (case, field) in all {
        let ty = checker.field_type(name, case, &field.name);
        let place = format!("{path}.{}", field.name);
        found = field_stops(checker, &ty, &place, (&field.name, name), seen);
        if found.is_some() {
            break;
        }
    }
    found
}

fn field_stops(
    checker: &mut Checker,
    ty: &Type,
    place: &str,
    (field, owner): (&str, &str),
    seen: &mut Vec<String>,
) -> Option<(String, String, String, String)> {
    let stop = |what: String| Some((place.to_owned(), what, field.to_owned(), owner.to_owned()));
    match ty {
        Type::Int
        | Type::Float
        | Type::Sized(_)
        | Type::Bool
        | Type::Str
        | Type::Bytes
        | Type::Param(_)
        | Type::Unknown
        | Type::Id(_) => None,
        Type::Set(inner) | Type::Table(inner) if holds_union(inner) => stop(crate::types::a(ty)),
        Type::Dict(key, _) if holds_union(key) => stop(crate::types::a(ty)),
        Type::Optional(inner) if matches!(**inner, Type::Optional(_)) => stop(format!(
            "{}, an optional of an optional, which `null` can't tell from `None`",
            crate::types::a(ty)
        )),
        Type::List(inner) | Type::Set(inner) | Type::Optional(inner) | Type::Table(inner) => {
            field_stops(checker, inner, place, (field, owner), seen)
        }
        Type::Dict(key, value) => field_stops(checker, key, place, (field, owner), seen)
            .or_else(|| field_stops(checker, value, place, (field, owner), seen)),
        Type::Function(_) | Type::Arrow(..) => stop("a function".to_owned()),
        Type::Tuple(items) if items.len() < 2 => stop("a tuple of one item".to_owned()),
        Type::Tuple(items) if items.iter().any(holds_union) => stop("a tuple holding a union".to_owned()),
        Type::Tuple(items) => items
            .iter()
            .filter(|item| **item != Type::None)
            .find_map(|item| field_stops(checker, item, place, (field, owner), seen)),
        Type::Union(members) if members.iter().all(tested_by_name) => {
            members.iter().find_map(|member| field_stops(checker, member, place, (field, owner), seen))
        }
        Type::Named(name) | Type::Generic(name, _) if holds_handle(&checker.program, name) => {
            stop(handle_named(name))
        }
        Type::Named(_) | Type::Generic(..) if checker.program.is_shared(ty) => stop("`shared`".to_owned()),
        Type::Named(name) | Type::Generic(name, _) if let Some((what, _)) = never_saved(name) => {
            stop(what.to_owned())
        }
        Type::Named(name) | Type::Generic(name, _)
            if keeps_some_to_itself(checker, name) && !has_both(checker, name) =>
        {
            stop(format!("a standard library `{name}`"))
        }
        Type::Named(name) | Type::Generic(name, _) if checker.program.type_info(name).is_some() => {
            stops_in(checker, name, place, seen)
        }
        other => stop(crate::types::a(other)),
    }
}

#[cfg(test)]
mod tests {
    /// Each standard library module with a function or method a program hands a type to save or
    /// load, as `json.loads[Entry]` or a Postgres transaction's `query[Entry]`, is one that turns
    /// saving on, or a program importing only it can't load a plain struct: a Postgres query
    /// couldn't. `std.net`'s are `NET_SAVING`, which turn it on by their names instead, so each one
    /// there is listed.
    #[test]
    fn saving_modules_are_those_taking_a_type() {
        let mut taking = std::collections::BTreeSet::new();
        let mut net = std::collections::BTreeSet::new();
        for (file, source) in fennec_syntax::prelude_files() {
            let module = fennec_syntax::parse_prelude(source).unwrap();
            let mut functions: Vec<&fennec_syntax::FnDef> = Vec::new();
            for item in &module.items {
                match item {
                    fennec_syntax::Item::Function(def) => functions.push(def),
                    fennec_syntax::Item::Struct(def) | fennec_syntax::Item::Enum(def) => {
                        functions.extend(def.methods.iter().filter(|method| !method.name.starts_with('_')));
                    }
                    _ => {}
                }
            }
            let bounded = |def: &fennec_syntax::FnDef| {
                def.generics.iter().any(|generic| {
                    generic.bounds.iter().any(|bound| super::SAVING_NAMES.contains(&bound.name.as_str()))
                })
            };
            for def in functions.into_iter().filter(|def| bounded(def)) {
                if file == "net" {
                    net.insert(def.name.clone());
                } else {
                    taking.insert(file);
                }
            }
        }
        let saving: std::collections::BTreeSet<&str> = super::SAVING_MODULES.into_iter().collect();
        let missing: Vec<&&str> = taking.iter().filter(|file| !saving.contains(**file)).collect();
        assert!(taking.contains("postgres"), "the modules found were {taking:?}");
        assert_eq!(missing, Vec::<&&str>::new(), "these take a type to save or load, so they turn saving on");
        let listed: std::collections::BTreeSet<String> =
            super::NET_SAVING.into_iter().map(String::from).collect();
        assert_eq!(net, listed, "`std.net`'s functions taking a type to save or load are `NET_SAVING`");
    }

    /// Each type's saving functions, a tuple's too, are at spans of their own, and none in the
    /// standard library's text. What the check finds is kept by its span, so in some programs with
    /// many saved types an enum's functions were given what was found for another's.
    #[test]
    fn saving_functions_share_no_spans() {
        let source = "from std import json\n\nstruct Point:\n    x: int\n    y: int\n\nstruct Place:\n    x: int\n    y: int\n\n\
            enum Kind:\n    Off\n    On(x: int, y: int)\n\nenum Mode:\n    Off\n    On(x: int, y: int)\n";
        let mut module = fennec_syntax::parse(source).unwrap();
        super::generate(&mut module);
        let tuple = |item: &str| {
            crate::types::Type::Tuple(vec![crate::types::Type::named(item), crate::types::Type::Int])
        };
        let tuples = std::collections::BTreeSet::from([tuple("Point"), tuple("Place")]);
        assert!(crate::tuple_lowering::lower(&mut module, &tuples));
        let mut taken: Vec<(u32, u32)> = Vec::new();
        for item in module.items {
            let made = matches!(item, fennec_syntax::Item::Extend(_) | fennec_syntax::Item::Function(_));
            let only = fennec_syntax::Module { items: vec![item], ..fennec_syntax::Module::default() };
            let (mut start, mut end) = (u32::MAX, 0);
            fennec_syntax::read::exprs(&only, &mut |expr| {
                start = start.min(expr.span.start);
                end = end.max(expr.span.end);
            });
            if made {
                assert!(start >= fennec_syntax::Span::STD_WRITTEN, "{:?}", only.items);
                taken.push((start, end));
            }
        }
        taken.sort_unstable();
        // A pair for each of the four types, and two functions for each tuple.
        assert_eq!(taken.len(), 12, "{taken:?}");
        assert!(taken.windows(2).all(|two| matches!(two, [one, next] if one.1 <= next.0)), "{taken:?}");
    }

    /// Std's private `int` fields with no default that aren't handles: plain numbers std's own code
    /// sets, which a value made from text may hold.
    const PLAIN_PRIVATE_INTS: [&str; 3] = ["_height", "_label", "_width"];

    /// A handle is an `int` the runtime gave, kept in a private field with no default, so every
    /// such field in std is marked `@handle` or named here as a plain number. A new type holding
    /// one, as a socket or a timer would, fails this until it's said which it is, so nothing can
    /// make one from text by loading it.
    #[test]
    fn every_private_int_std_keeps_is_a_handle_or_said_to_be_plain() {
        let mut unsaid = Vec::new();
        let mut handles = 0;
        for (file, source) in fennec_syntax::prelude_files() {
            let module = fennec_syntax::parse_prelude(source).unwrap();
            for item in &module.items {
                let (fennec_syntax::Item::Struct(def) | fennec_syntax::Item::Enum(def)) = item else {
                    continue;
                };
                for field in def.fields.iter().chain(def.cases.iter().flat_map(|case| &case.fields)) {
                    let int = field
                        .ty
                        .as_ref()
                        .is_some_and(|ty| ty.name == "int" && ty.args.is_empty() && !ty.optional);
                    if !(field.name.starts_with('_') && int && field.default.is_none()) {
                        continue;
                    }
                    if field.is_handle() {
                        handles += 1;
                    } else if !PLAIN_PRIVATE_INTS.contains(&field.name.as_str()) {
                        unsaid.push(format!("{file}: {}.{}", def.name, field.name));
                    }
                }
            }
        }
        assert!(handles >= 15, "only {handles} fields are marked `@handle`");
        assert_eq!(unsaid, Vec::<String>::new(), "mark each `@handle`, or name it in PLAIN_PRIVATE_INTS");
    }
}
