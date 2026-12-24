//! A tuple saves and loads as an array of its items, as in Python's `json.dumps`, when every item
//! can be saved, and a union as its member, tagged with the member's name, as it is in a field.
//! Once a program that saves checks, each tuple type and each union type its code holds gets a
//! function to save it and one to load it, written in Fennec as a program could write them:
//!
//! ```fennec
//! def fennec_tuple_serialize__of_int_and_str_end_[S: Serializer](held: (int, str), ref out: S):
//!     out.items("(int, str)", 2)
//!     out.item(held[0])
//!     out.item(held[1])
//!     out.end_items()
//! ```
//!
//! Their names start `fennec_tuple_`, or `fennec_union_` for a union's. Lowering calls them for
//! `serialize` and `deserialize` on a tuple or a union, which generic code like
//! `JsonWriter.item[T]` makes once `T` is one: a union given to `json.dumps` whole, or in a list,
//! is saved tagged as one in a field is, so what's saved loads back (#2326).

use std::collections::BTreeSet;
use std::fmt::Write as _;

use fennec_syntax::{FnDef, Item, Module};

use crate::types::Type;

/// The function written for a tuple or union type's `serialize` or `deserialize`, by `method`: the type is
/// in its name with each of its marks spelled out, since a function's key keeps brackets for its
/// type arguments. It's a name a program could write but wouldn't, as `fennec_test_` names are,
/// since a program's cached image is kept as source, which a name no program can write wouldn't
/// read back from.
pub fn saving_function(method: &str, tuple: &Type) -> String {
    let kind = if matches!(tuple, Type::Union(_)) { "union" } else { "tuple" };
    let mut name = format!("fennec_{kind}_{method}_");
    // A program's own type checked under another name is named as it's written.
    for c in fennec_syntax::rename::shown_key(&tuple.to_string()).chars() {
        match c {
            '(' => name.push_str("_of_"),
            ')' => name.push_str("_end_"),
            '[' => name.push_str("_in_"),
            ']' => name.push_str("_out_"),
            ',' => name.push_str("_and_"),
            '?' => name.push_str("_maybe_"),
            '|' => name.push_str("_or_"),
            '.' => name.push_str("_dot_"),
            ' ' => {}
            other => name.push(other),
        }
    }
    name
}

/// Writes in the functions that save and load each tuple and union type reached from what the program saves,
/// and says whether it wrote any, for the program to be checked again. `saved` is every type the
/// check asked whether it saves or loads.
pub(crate) fn lower(module: &mut Module, saved: &BTreeSet<Type>) -> bool {
    if !crate::saving::uses_saving(module)
        || !saved.iter().any(|ty| ty.type_name().is_some() || holds_tuple(ty) || holds_a_union(ty))
    {
        return false;
    }
    let mut checker = crate::checker::Checker::new(module);
    let mut tuples = BTreeSet::new();
    let mut open = BTreeSet::new();
    for ty in saved {
        reach(&mut checker, ty, &mut tuples, &mut open);
    }
    // Only those whose items can all be saved: the rest can't be, so nothing calls for them. A
    // type of the program's own saves through the pair saving makes it, whether or not it's made
    // yet.
    let generated = crate::saving::generated_types(&mut checker, module);
    tuples.retain(|tuple| {
        // A union saves when each member does and is told apart by its name.
        if matches!(tuple, Type::Union(_)) {
            return crate::saving::saved(&checker, tuple, &generated);
        }
        let Type::Tuple(items) = tuple else { return false };
        // A union in a tuple isn't saved, as one in a set isn't (see `saving::saved`).
        !items.iter().any(crate::saving::holds_union)
            && items
                .iter()
                .all(|item| *item == Type::None || crate::saving::saved(&checker, item, &generated))
    });
    let named: BTreeSet<String> =
        open.iter().filter_map(|ty| Some(ty.split('[').next()?.to_owned())).collect();
    crate::lend_lowering::past_std_written(module);
    let pairs = crate::saving::library_pairs(&mut checker, &named);
    if tuples.is_empty() && pairs.is_empty() {
        return false;
    }
    let written: BTreeSet<String> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Function(def) => Some(def.name.clone()),
            _ => None,
        })
        .collect();
    let mut made = Vec::new();
    for tuple in &tuples {
        let (save, load) = (saving_function("serialize", tuple), saving_function("deserialize", tuple));
        if written.contains(&save) {
            continue;
        }
        let made_for =
            if matches!(tuple, Type::Union(_)) { union_functions(tuple) } else { functions_for(tuple) };
        let Some((mut saving, mut loading)) = made_for else { continue };
        saving.name = save;
        loading.name = load;
        made.push(saving);
        made.push(loading);
    }
    if made.is_empty() && pairs.is_empty() {
        return false;
    }
    module.items.extend(pairs);
    module.items.extend(made.into_iter().map(Item::Function));
    true
}

/// Whether a type holds a tuple anywhere in it.
fn holds_tuple(ty: &Type) -> bool {
    matches!(ty, Type::Tuple(_)) || ty.children().iter().any(|child| holds_tuple(child))
}

/// Whether a type holds a union anywhere in it.
fn holds_a_union(ty: &Type) -> bool {
    matches!(ty, Type::Union(_)) || ty.children().iter().any(|child| holds_a_union(child))
}

/// Notes each tuple and union type in `ty` and in what it holds: its items, a collection's, a type's type
/// arguments, and the fields of a type of the program's own, once each.
fn reach(
    checker: &mut crate::checker::Checker,
    ty: &Type,
    tuples: &mut BTreeSet<Type>,
    open: &mut BTreeSet<String>,
) {
    for child in ty.children() {
        reach(checker, child, tuples, open);
    }
    // One of a single item can't be saved (see `Generic::fits_interface`).
    if let Type::Tuple(items) = ty
        && items.len() > 1
        && written_plainly(ty)
    {
        tuples.insert(ty.clone());
    }
    if matches!(ty, Type::Union(_)) && written_plainly(ty) {
        tuples.insert(ty.clone());
    }
    let Some(name) = ty.type_name().map(str::to_owned) else { return };
    if !open.insert(ty.to_string()) {
        return;
    }
    let Some(def) = checker.program.type_info(&name).map(|info| info.def.clone()) else { return };
    let given: Vec<(String, Type)> =
        def.generics.iter().map(|generic| generic.name.clone()).zip(ty.type_args().iter().cloned()).collect();
    let fields = def.fields.iter().map(|field| (None, field.name.clone()));
    let in_cases = def
        .cases
        .iter()
        .flat_map(|case| case.fields.iter().map(|field| (Some(case.name.clone()), field.name.clone())));
    let all: Vec<(Option<String>, String)> = fields.chain(in_cases).collect();
    for (case, field) in all {
        let held = checker.field_type(&name, case.as_deref(), &field).substitute(&given);
        reach(checker, &held, tuples, open);
    }
}

/// Whether a type is written the same wherever it's used: no type parameter, nothing still being
/// worked out, and a written form.
fn written_plainly(ty: &Type) -> bool {
    !matches!(ty, Type::Param(_) | Type::Var(_) | Type::Unknown)
        && ty.source().is_some()
        && ty.children().into_iter().all(written_plainly)
}

/// What stands where the tuple's type goes in the functions' text, where each item's does, and
/// the tuple's name as its messages show it.
const TUPLE: &str = "Tuple__slot";
const LABEL: &str = "Label__slot";

fn item_slot(at: usize) -> String {
    format!("Item{at}__slot")
}

/// The two functions for a tuple type, saving and loading it. Their text is the same for every
/// tuple of as many items with `None` in the same places, with slots where its types go, which
/// are put in afterwards as written types built from them (see `slots::fill`).
fn functions_for(tuple: &Type) -> Option<(FnDef, FnDef)> {
    let Type::Tuple(items) = tuple else { return None };
    let count = items.len();
    let mut out = format!(
        "def tuple_save__[S: Serializer](held: {TUPLE}, ref out: S):\n    out.items(\"{LABEL}\", {count})\n"
    );
    for (at, item) in items.iter().enumerate() {
        // An item that's always `None` is saved as missing, as an optional's `None` is.
        if *item == Type::None {
            let _ = writeln!(out, "    out.item[int?](None)");
        } else {
            let _ = writeln!(out, "    out.item(held[{at}])");
        }
    }
    out.push_str("    out.end_items()\n\n");
    let _ = writeln!(
        out,
        "def tuple_load__[D: Deserializer](ref src: D) -> {TUPLE} fails ParseError:\n    src.items(\"{LABEL}\", {count})?"
    );
    let mut made = Vec::with_capacity(count);
    let mut slots = vec![(TUPLE.to_owned(), tuple.clone())];
    for (at, item) in items.iter().enumerate() {
        if *item == Type::None {
            let _ = writeln!(out, "    _ = src.item[int?]()?");
            made.push("None".to_owned());
        } else {
            let _ = writeln!(out, "    item{at} = src.item[{}]()?", item_slot(at));
            made.push(format!("item{at}"));
            slots.push((item_slot(at), item.clone()));
        }
    }
    let made = if count == 1 { format!("({},)", made.join(", ")) } else { format!("({})", made.join(", ")) };
    let _ = write!(out, "    src.end_items()?\n    return {made}\n");
    let parsed = crate::lend_lowering::parsed_as_std(&out)?;
    let slots: Vec<(&str, Type)> = slots.iter().map(|(slot, ty)| (slot.as_str(), ty.clone())).collect();
    // A program's own type checked under another name is shown as it's written, and a kit's as
    // `one.Note`.
    let shown = fennec_syntax::rename::shown_key(&tuple.source()?).replace(fennec_syntax::KIT_MARK, ".");
    let mut functions = parsed.items.into_iter().filter_map(|item| match item {
        Item::Function(def) => Some(def),
        _ => None,
    });
    let (mut saving, mut loading) = (functions.next()?, functions.next()?);
    for def in [&mut saving, &mut loading] {
        crate::slots::fill(def, &slots)?;
        crate::slots::fill_text(def, LABEL, &shown);
    }
    Some((saving, loading))
}

/// What stands where a union's type goes, where each member's does, and each member's name as
/// it's saved.
const UNION: &str = "Union__slot";

fn member_slot(at: usize) -> String {
    format!("Member{at}__slot")
}

fn label_slot(at: usize) -> String {
    format!("Label{at}__slot")
}

/// The two functions for a union type, saving and loading it as its member, by the member's
/// type's name as the program writes it and where it is among the members, as a union in a field
/// is saved (see `saving::Unions::wrapper`).
fn union_functions(union: &Type) -> Option<(FnDef, FnDef)> {
    let Type::Union(members) = union else { return None };
    let mut saving = format!("def union_save__[S: Serializer](held: {UNION}, ref out: S):\n");
    let listed: Vec<String> = (0..members.len()).map(|at| format!("\"{}\"", label_slot(at))).collect();
    let mut loading = format!(
        "def union_load__[D: Deserializer](ref src: D) -> {UNION} fails ParseError:\n    at = src.member([{}])?\n",
        listed.join(", ")
    );
    let mut slots = vec![(UNION.to_owned(), union.clone())];
    let mut labels = Vec::with_capacity(members.len());
    // Each member is saved under its name as the program writes it.
    for ((at, member), shown) in members.iter().enumerate().zip(Type::member_labels(members)?) {
        let (slot, label) = (member_slot(at), label_slot(at));
        // Each test on its own, so each sees every member.
        let _ = writeln!(
            saving,
            "    if held is {slot}:\n        out.member(\"{label}\", {at})\n        out.value(held)"
        );
        let read = format!("value{at} = src.value[{slot}]()?\n    src.end_member()?\n    return value{at}");
        if at + 1 < members.len() {
            let read = read.replace("\n    ", "\n        ");
            let _ = writeln!(loading, "    if at == {at}:\n        {read}");
        } else {
            let _ = writeln!(loading, "    {read}");
        }
        slots.push((slot, member.clone()));
        labels.push((label, shown));
    }
    saving.push_str("    out.end_member()\n\n");
    let parsed = crate::lend_lowering::parsed_as_std(&(saving + &loading))?;
    let slots: Vec<(&str, Type)> = slots.iter().map(|(slot, ty)| (slot.as_str(), ty.clone())).collect();
    let mut functions = parsed.items.into_iter().filter_map(|item| match item {
        Item::Function(def) => Some(def),
        _ => None,
    });
    let (mut saving, mut loading) = (functions.next()?, functions.next()?);
    for def in [&mut saving, &mut loading] {
        crate::slots::fill(def, &slots)?;
        for (slot, shown) in &labels {
            crate::slots::fill_text(def, slot, shown);
        }
    }
    Some((saving, loading))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use fennec_syntax::Item;

    use crate::types::Type;

    /// The tuple functions `lower` writes into a program for what it saves, with saving's own
    /// pairs made first or not at all.
    fn written(source: &str, saved: &Type, pairs_first: bool) -> Vec<String> {
        let mut module = fennec_syntax::parse(source).unwrap();
        if pairs_first {
            crate::saving::generate(&mut module);
        }
        super::lower(&mut module, &BTreeSet::from([saved.clone()]));
        module
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Function(def)
                    if def.name.starts_with("fennec_tuple_") || def.name.starts_with("fennec_union_") =>
                {
                    Some(def.name.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// A tuple holding a program's own type saves through the pair saving makes that type,
    /// whether tuples are lowered before the pair is made or after, so nothing hangs on which
    /// comes first. One holding a type that can't be saved gets nothing either way.
    #[test]
    fn a_tuple_of_a_programs_type_saves_whether_its_pair_is_made_before_or_after() {
        let source = "from std import json\n\nstruct Point:\n    x: int\n\nstruct Printer:\n    out: Stdout\n\n\
            def main(stdout: Stdout):\n    stdout.print(json.dumps([(Point(x=1), 2)]))\n";
        let tuple = Type::Tuple(vec![Type::named("Point"), Type::Int]);
        let made =
            [super::saving_function("serialize", &tuple), super::saving_function("deserialize", &tuple)];
        let saved = Type::list(tuple);
        assert_eq!(written(source, &saved, false), made);
        assert_eq!(written(source, &saved, true), made);
        let unsaved = Type::list(Type::Tuple(vec![Type::named("Printer"), Type::Int]));
        assert_eq!(written(source, &unsaved, false), Vec::<String>::new());
        assert_eq!(written(source, &unsaved, true), Vec::<String>::new());
    }

    /// A union given whole or in a list gets a pair of its own, which saves it tagged as one in a
    /// field is, and one with a member that isn't told apart by its name gets none (#2326).
    #[test]
    fn a_union_saved_whole_gets_a_pair_of_its_own() {
        let source = "from std import json\n\nstruct Circle:\n    radius: float\n\nstruct Square:\n    side: float\n\n\
            def main(stdout: Stdout):\n    stdout.print(json.dumps(Circle(radius=1.0)))\n";
        let union = Type::Union(vec![Type::named("Circle"), Type::named("Square")]);
        let made =
            [super::saving_function("serialize", &union), super::saving_function("deserialize", &union)];
        assert!(made[0].starts_with("fennec_union_serialize_"), "{}", made[0]);
        assert_eq!(written(source, &Type::list(union.clone()), false), made);
        assert_eq!(written(source, &union, true), made);
        let untold = Type::Union(vec![Type::named("Circle"), Type::list(Type::Int)]);
        assert_eq!(written(source, &untold, true), Vec::<String>::new());
    }
}
