//! What native code makes that a program's text doesn't say, and what the text says to make that
//! it never does. Each value of a struct that holds itself is a block. Never made are the list
//! `enumerate(items)` gives a loop that only goes through it, a map's `.items()` the same way, a
//! slice only looked up by, and a tuple or a case held in place. A model of the language can only
//! say each may allocate.
//!
//! Like `copies_made`, this is what the code generator itself decided, from the analysis it writes
//! the code from, so `@hot` doesn't refuse a line for what isn't there.

use fennec_check::Type;
use fennec_ir::{Built, Function, InstKind, LocalId, Operand, Program};
use fennec_layout::Layouts;

use crate::analysis::{Analysis, whole};
use crate::kinds::Kind;

/// Where each function makes nothing, though what it's lowered to says to make something, and the
/// structs whose values are each a block, though a struct is otherwise held in place.
#[must_use]
pub fn built(program: &Program) -> Built {
    // A program whose layouts disagree doesn't build, which says why.
    let Ok(layouts) = crate::layouts_of(program) else { return Built::default() };
    let everything = whole(program);
    let is_a_block =
        |name: &str| layouts.id(name).and_then(|id| layouts.get(id)).is_some_and(|layout| layout.boxed);
    let structs = program.structs.iter().map(|def| &def.name);
    let blocks = structs.filter(|name| is_a_block(name)).cloned().collect();
    let mut found = Built { blocks, ..Built::default() };
    for function in &program.functions {
        let Some(known) = everything.analyses.get(function.name.as_str()) else { continue };
        for (block, written) in function.blocks.iter().enumerate() {
            for (at, inst) in written.insts.iter().enumerate() {
                if never_made(function, known, &layouts, &inst.kind) {
                    found.unmade.entry(function.name.clone()).or_default().insert((block, at));
                }
            }
        }
    }
    found
}

/// Whether the native code makes nothing for an instruction that says to make something.
fn never_made(function: &Function, known: &Analysis, layouts: &Layouts, inst: &InstKind) -> bool {
    match inst {
        InstKind::Slice { dest, .. } => known.unmade.contains(&dest.0),
        InstKind::Builtin { dest: Some(dest), .. } => {
            known.enumerated.contains_key(&dest.0)
                || known.map_walks.contains_key(&dest.0)
                || known.walk_items.contains_key(&dest.0)
        }
        InstKind::MakeTuple { dest, items } => {
            let Some(Type::Tuple(types)) = type_of(function, *dest) else { return false };
            matches!(kind_of(function, layouts, *dest), Some(Kind::Struct(_)))
                && types.len() == items.len()
                && items.iter().zip(types).all(|(item, ty)| {
                    Kind::of(layouts, ty).is_ok_and(|wanted| goes_as_it_is(layouts, function, item, &wanted))
                })
        }
        InstKind::MakeCase { dest, case, fields, .. } => {
            let Some(Kind::Enum(id)) = kind_of(function, layouts, *dest) else { return false };
            let case = layouts
                .get(id)
                .and_then(|layout| layout.cases.as_ref()?.iter().find(|written| written.name == *case));
            case.is_some_and(|case| {
                case.fields.len() == fields.len()
                    && case.fields.iter().zip(fields).all(|(field, given)| {
                        Kind::from_ty(layouts, field.ty)
                            .is_some_and(|wanted| goes_as_it_is(layouts, function, given, &wanted))
                    })
            })
        }
        _ => false,
    }
}

fn type_of(function: &Function, local: LocalId) -> Option<&Type> {
    function.locals.get(local.0).map(|local| &local.ty)
}

fn kind_of(function: &Function, layouts: &Layouts, local: LocalId) -> Option<Kind> {
    Kind::of(layouts, type_of(function, local)?).ok()
}

/// Whether a value goes in a place of this kind with nothing made to hold it there, as one of a
/// union's types is where the union is held in a block.
fn goes_as_it_is(layouts: &Layouts, function: &Function, value: &Operand, wanted: &Kind) -> bool {
    match value {
        Operand::Local(local) => kind_of(function, layouts, *local).as_ref() == Some(wanted),
        Operand::Int(_) | Operand::Float(_) | Operand::Bool(_) => {
            matches!(wanted, Kind::Int | Kind::Float | Kind::F32 | Kind::U64 | Kind::Bool)
        }
        _ => false,
    }
}
