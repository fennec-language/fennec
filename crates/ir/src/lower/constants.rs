//! Constants. One whose value is a literal is written out where it's read, and any other is
//! a function of no arguments that the program runs once.

use std::collections::{HashMap, HashSet};

use fennec_check::Type;
use fennec_syntax::{Expr, ExprKind, Item, Module, UnaryOp};

use super::{Context, Lowered, Lowering, Tail};
use crate::{Function, InstKind, NotLowered, Operand, Program};

/// A constant's value, as written. `prelude` says it's the standard library's.
#[derive(Clone, Copy)]
pub(super) struct Written<'a> {
    pub(super) value: &'a Expr,
    prelude: bool,
}

impl Written<'_> {
    /// Whether it's the standard library's constant.
    pub(super) fn prelude(&self) -> bool {
        self.prelude
    }
}

/// The constants a module can read: its own, and the standard library's where it doesn't
/// have one of that name.
pub(super) fn written(module: &Module) -> HashMap<&str, Written<'_>> {
    let library = fennec_syntax::prelude_to_run().unwrap_or_default();
    let mut found = HashMap::new();
    for (items, prelude) in library.iter().map(|module| (&module.items, true)).chain([(&module.items, false)])
    {
        for item in items {
            if let Item::Const { name, value, .. } = item {
                found.insert(name.as_str(), Written { value, prelude });
            }
        }
    }
    found
}

/// How far lowering the program's constants has got, so each time it's asked it reads only the
/// functions lowered since the last.
#[derive(Default)]
pub(super) struct Constants {
    /// Whether the module's own constants `wanted` picks have been lowered.
    started: bool,
    /// How many of the program's functions have had the constants they read lowered.
    read: usize,
    /// The constants lowered.
    lowered: HashSet<String>,
}

/// Lowers the module's constants `wanted` picks, the first time, and any constant the functions
/// lowered since the last time read. The program's constants are put in order once it's all
/// lowered.
pub(super) fn lower_all(
    context: &Context<'_>,
    program: &mut Program,
    wanted: &dyn Fn(&str) -> bool,
    so_far: &mut Constants,
) {
    let mut waiting: Vec<String> = Vec::new();
    if !so_far.started {
        so_far.started = true;
        waiting = context
            .constants
            .iter()
            .filter(|(name, written)| !written.prelude && literal(written.value).is_none() && wanted(name))
            .map(|(name, _)| (*name).to_owned())
            .collect();
        waiting.sort();
    }
    waiting.extend(read_by(program.functions.get(so_far.read..).unwrap_or_default()));
    while let Some(name) = waiting.pop() {
        let done = |function: &Function| function.name == name;
        // An empty collection a field defaults to is made as it's first read, in `field_default`.
        if so_far.lowered.contains(&name)
            || context.empties.borrow().iter().any(done)
            || program.not_lowered.iter().any(|skipped| skipped.function == name)
        {
            continue;
        }
        match Lowering::constant(&name, context) {
            Ok(mut functions) => {
                waiting.extend(read_by(&functions));
                program.functions.extend(functions.drain(1..));
                so_far.lowered.extend(functions.iter().map(|function| function.name.clone()));
                program.constants.extend(functions);
            }
            Err(why) => program.not_lowered.push(NotLowered { function: name, why }),
        }
    }
    // The functions lifted out of a constant were read as it was lowered.
    so_far.read = program.functions.len();
}

/// The names of the constants functions read.
fn read_by(functions: &[Function]) -> Vec<String> {
    let insts = functions.iter().flat_map(|function| &function.blocks).flat_map(|block| &block.insts);
    insts
        .filter_map(|inst| match &inst.kind {
            InstKind::Constant { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect()
}

/// A constant's value when it's a literal.
fn literal(value: &Expr) -> Option<Operand> {
    match &value.kind {
        ExprKind::Int(value) => Some(Operand::Int(*value)),
        ExprKind::Float(value) => Some(Operand::Float(*value)),
        ExprKind::Bool(value) => Some(Operand::Bool(*value)),
        ExprKind::Str(value) => Some(Operand::Str(value.clone())),
        ExprKind::Bytes(data) => Some(Operand::Bytes(data.clone())),
        ExprKind::Unary { op: UnaryOp::Neg, expr } => match expr.kind {
            ExprKind::Int(value) => value.checked_neg().map(Operand::Int),
            ExprKind::Float(value) => Some(Operand::Float(-value)),
            _ => None,
        },
        _ => None,
    }
}

impl<'a> Lowering<'a> {
    /// A function giving a constant's value, and those lifted out of it.
    fn constant(name: &str, context: &'a Context<'a>) -> Lowered<Vec<Function>> {
        let written = context.constants.get(name).ok_or("there's no such constant")?;
        let (body, returns) = held_type(context, name, written.value)?;
        // What's written inside it, as a nested function, is found by the key it was checked by.
        let mut instance = super::generics::FunctionInstance::plain(name);
        instance.base = format!("const {name}");
        let mut lowering = Lowering::new(&instance, context, body, returns);
        lowering.tail_expr(written.value, Tail::Return)?;
        Ok(lowering.finished(0, Vec::new()))
    }

    /// Reads a name that isn't a local: a constant's value, when that's a literal of the type
    /// it's read as, or else the constant, or a built-in value, like an import of
    /// `PI`.
    pub(super) fn read_constant(&mut self, name: &str, expr: &Expr) -> Lowered<Operand> {
        if let Some(Type::Function(key)) = self.type_at(expr.span) {
            return self.function_value(&key, expr);
        }
        // A program's constant of the same name as a built-in one, like `PI`, is its
        // own: std's code and a dependency's still mean the builtin.
        let Some(written) = self.context.constants.get(name).filter(|written| {
            let compilers = written.prelude || fennec_check::compiler_written(written.value.span);
            fennec_check::reaches(&self.name, self.in_library(), name, compilers)
        }) else {
            return self.std_value(self.std_member(expr).unwrap_or_else(|| name.to_owned()), expr);
        };
        let ty = self.ty(expr)?;
        if let Some(value) = literal(written.value)
            && crate::type_in(&self.locals, &value).as_ref() == Some(&ty)
        {
            return Ok(value);
        }
        let dest = self.temporary(held_type(self.context, name, written.value)?.1);
        self.emit(InstKind::Constant { dest, name: name.to_owned() }, expr.span);
        self.narrowed(Operand::Local(dest), expr)
    }
}

/// A constant's types, and its own as the IR holds it: a generic one is its copy, as a `Box[int]` is.
fn held_type<'a>(context: &Context<'a>, name: &str, value: &Expr) -> Lowered<(&'a fennec_check::Body, Type)> {
    let body = context.signatures.types().body(&format!("const {name}")).ok_or("it has no types")?;
    let ty = body.name(value.span, name).ok_or("it has no type")?;
    // A function by its name, as in `STEP = walk`, is held as a closure of its arrow's type.
    let ty = match ty {
        Type::Function(key) => &context.arrow_of(key).ok_or("it names a function with no type")?,
        ty => ty,
    };
    let held = context.concrete(ty, &super::generics::Subst::new());
    if context.holds(&held) { Ok((body, held)) } else { Err(format!("`{name}` is {ty}")) }
}
