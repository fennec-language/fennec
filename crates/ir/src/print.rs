//! The IR as text, for tests and for reading.

use std::fmt;

use fennec_check::Type;
use fennec_syntax::UnaryOp;

use crate::{BlockId, FormatPart, Function, InstKind, LocalId, Operand, Program, Terminator};

impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut text = String::new();
        self.write(&mut text)?;
        f.write_str(&as_written(&text))
    }
}

impl Program {
    fn write(&self, f: &mut String) -> fmt::Result {
        use fmt::Write as _;
        for def in &self.structs {
            writeln!(f, "{} {}", if def.shared { "shared" } else { "struct" }, def.name)?;
            for (name, ty) in &def.fields {
                writeln!(f, "  {name}: {ty}")?;
            }
        }
        for def in &self.enums {
            writeln!(f, "enum {}", def.name)?;
            for case in &def.cases {
                let fields: Vec<String> =
                    case.fields.iter().map(|(name, ty)| format!("{name}: {ty}")).collect();
                writeln!(f, "  {}({})", case.name, fields.join(", "))?;
            }
        }
        for function in &self.functions {
            writeln!(f, "{function}")?;
        }
        for name in &self.external {
            writeln!(f, "# standard library: {name}")?;
        }
        for skipped in &self.not_lowered {
            writeln!(f, "# not lowered: {}: {}", skipped.function, skipped.why)?;
        }
        Ok(())
    }
}

impl fmt::Display for Function {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut text = String::new();
        self.write(&mut text)?;
        f.write_str(&as_written(&text))
    }
}

/// IR text with each type a program declares under a library type's name shown as written:
/// `Grid` for the checker's `Grid'`.
fn as_written(text: &str) -> String {
    let marker = fennec_syntax::rename::RENAMED;
    let mut shown = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(marker) {
        let (before, after) = rest.split_at(at);
        let after = after.strip_prefix(marker).unwrap_or(after);
        let ends_a_name = before.chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_')
            && !after.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_');
        shown.push_str(before);
        if !ends_a_name {
            shown.push_str(marker);
        }
        rest = after;
    }
    shown.push_str(rest);
    shown
}

impl Function {
    fn write(&self, f: &mut String) -> fmt::Result {
        use fmt::Write as _;
        let params: Vec<String> = (0..self.params)
            .map(|at| {
                let word = if self.mut_params.contains(&at) { "ref " } else { "" };
                format!("{word}{}", LocalId(at))
            })
            .collect();
        write!(f, "fn {}({})", self.name, params.join(", "))?;
        if self.returns != Type::Unit {
            write!(f, " -> {}", self.returns)?;
        }
        writeln!(f)?;
        for (at, local) in self.locals.iter().enumerate() {
            let name = local.name.as_ref().map_or(String::new(), |name| format!(" {name}"));
            writeln!(f, "  local {}{name}: {}", LocalId(at), local.ty)?;
        }
        for (at, block) in self.blocks.iter().enumerate() {
            writeln!(f, "  {}:", BlockId(at))?;
            for inst in &block.insts {
                writeln!(f, "    {}", inst.kind)?;
            }
            writeln!(f, "    {}", block.end)?;
        }
        Ok(())
    }
}

impl fmt::Display for LocalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "_{}", self.0)
    }
}

impl fmt::Display for BlockId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bb{}", self.0)
    }
}

impl fmt::Display for Operand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Operand::Local(id) => write!(f, "{id}"),
            Operand::Int(value) => write!(f, "{value}"),
            Operand::Float(value) => write!(f, "{value:?}"),
            Operand::Bool(value) => write!(f, "{value}"),
            Operand::Str(value) => write!(f, "{value:?}"),
            Operand::Bytes(data) => write!(f, "bytes({}, {})", data.0.len(), data.hash()),
            Operand::None => write!(f, "none"),
        }
    }
}

fn unary_symbol(op: UnaryOp) -> &'static str {
    match op {
        UnaryOp::Neg => "-",
        UnaryOp::Not => "not ",
        UnaryOp::BitNot => "~",
    }
}

impl fmt::Display for InstKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstKind::Copy { dest, value } => write!(f, "{dest} = {value}"),
            InstKind::Unary { dest, op, value } => write!(f, "{dest} = {}{value}", unary_symbol(*op)),
            InstKind::Binary { dest, op, lhs, rhs } => write!(f, "{dest} = {lhs} {} {rhs}", op.symbol()),
            InstKind::Make { dest, type_name, fields } => {
                let fields: Vec<String> = fields.iter().map(ToString::to_string).collect();
                write!(f, "{dest} = make {type_name}({})", fields.join(", "))
            }
            InstKind::GetField { dest, object, field } => write!(f, "{dest} = {object}.{field}"),
            InstKind::SetField { object, path, value } => {
                write!(f, "{object}.{} = {value}", path.join("."))
            }
            InstKind::MakeCase { dest, type_name, case, fields } => {
                let fields: Vec<String> = fields.iter().map(ToString::to_string).collect();
                write!(f, "{dest} = make {type_name}.{case}({})", fields.join(", "))
            }
            InstKind::IsCase { dest, value, case } => write!(f, "{dest} = {value} is .{case}"),
            InstKind::GetCaseField { dest, value, case, field } => {
                write!(f, "{dest} = {value}.{case}.{field}")
            }
            InstKind::MakeList { dest, items } | InstKind::ConstantList { dest, items } => {
                let items: Vec<String> = items.iter().map(ToString::to_string).collect();
                write!(f, "{dest} = [{}]", items.join(", "))
            }
            InstKind::GetIndex { dest, object, index } => write!(f, "{dest} = {object}[{index}]"),
            InstKind::SetIndex { object, path, index, value } => {
                write!(f, "{object}")?;
                for field in path {
                    write!(f, ".{field}")?;
                }
                write!(f, "[{index}] = {value}")
            }
            InstKind::Format { dest, parts } => {
                let parts: Vec<String> = parts
                    .iter()
                    .map(|part| match part {
                        FormatPart::Text(text) => format!("{text:?}"),
                        FormatPart::Value { value, spec: Some(spec) } => format!("{{{value}:{spec}}}"),
                        FormatPart::Value { value, spec: None } => format!("{{{value}}}"),
                    })
                    .collect();
                write!(f, "{dest} = format {}", parts.join(" "))
            }
            InstKind::Builtin { dest, name, args, changes } => {
                let mut shown: Vec<String> = args.iter().map(ToString::to_string).collect();
                if let (true, Some(first)) = (*changes, shown.first_mut()) {
                    *first = format!("ref {first}");
                }
                if let Some(dest) = dest {
                    write!(f, "{dest} = ")?;
                }
                write!(f, "builtin {name}({})", shown.join(", "))
            }
            InstKind::MakeSet { .. }
            | InstKind::MakeDict { .. }
            | InstKind::MakeTuple { .. }
            | InstKind::GetTupleItem { .. }
            | InstKind::Slice { .. } => collection(self, f),
            InstKind::MakeSome { .. }
            | InstKind::IsNone { .. }
            | InstKind::GetSome { .. }
            | InstKind::MakeMember { .. }
            | InstKind::IsMember { .. }
            | InstKind::GetMember { .. } => wrapped(self, f),
            InstKind::MakeClosure { .. } | InstKind::CallClosure { .. } => closure(self, f),
            InstKind::MakeOk { .. }
            | InstKind::IsError { .. }
            | InstKind::AsError { .. }
            | InstKind::MakeErr { .. }
            | InstKind::IsErr { .. }
            | InstKind::GetOk { .. }
            | InstKind::GetErr { .. } => result(self, f),
            InstKind::Constant { dest, name } => write!(f, "{dest} = constant {name}"),
            InstKind::Call { dest, function, args } => call(*dest, function, args, f),
            other => generator(other, f),
        }
    }
}

/// The instructions for sets, dicts, tuples and slices.
fn collection(inst: &InstKind, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match inst {
        InstKind::MakeSet { dest, items } => {
            let items: Vec<String> = items.iter().map(ToString::to_string).collect();
            write!(f, "{dest} = set {{{}}}", items.join(", "))
        }
        InstKind::MakeDict { dest, pairs } => {
            let pairs: Vec<String> = pairs.iter().map(|(key, value)| format!("{key}: {value}")).collect();
            write!(f, "{dest} = dict {{{}}}", pairs.join(", "))
        }
        InstKind::MakeTuple { dest, items } => {
            let items: Vec<String> = items.iter().map(ToString::to_string).collect();
            write!(f, "{dest} = tuple ({})", items.join(", "))
        }
        InstKind::GetTupleItem { dest, value, at } => write!(f, "{dest} = {value}.{at}"),
        InstKind::Slice { dest, object, start, end } => {
            let bound = |bound: &Option<Operand>| bound.as_ref().map_or(String::new(), ToString::to_string);
            write!(f, "{dest} = {object}[{}:{}]", bound(start), bound(end))
        }
        _ => Ok(()),
    }
}

/// An instruction on a result.
/// A call to a function by name, and what it gives back, if anything keeps it.
fn call(dest: Option<LocalId>, function: &str, args: &[Operand], f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    if let Some(dest) = dest {
        write!(f, "{dest} = ")?;
    }
    write!(f, "call {function}({})", args.join(", "))
}

fn result(inst: &InstKind, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match inst {
        InstKind::MakeOk { dest, value: Some(value) } => write!(f, "{dest} = ok {value}"),
        InstKind::MakeOk { dest, value: None } => write!(f, "{dest} = ok"),
        InstKind::IsError { dest, value, type_name } => write!(f, "{dest} = {value} is {type_name}"),
        InstKind::AsError { dest, value } => write!(f, "{dest} = {value} as error"),
        InstKind::MakeErr { dest, error } => write!(f, "{dest} = err {error}"),
        InstKind::IsErr { dest, value } => write!(f, "{dest} = {value} is err"),
        InstKind::GetOk { dest, value } => write!(f, "{dest} = {value} as ok"),
        InstKind::GetErr { dest, value } => write!(f, "{dest} = {value} as err"),
        _ => Ok(()),
    }
}

/// An instruction on a generator's block.
fn generator(inst: &InstKind, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match inst {
        InstKind::MakeGenerator { dest, generator, args } => {
            write!(f, "{dest} = generator {generator}")?;
            for (at, value) in args {
                write!(f, " [{at}]={value}")?;
            }
            Ok(())
        }
        InstKind::GetSlot { dest, generator, slot } => write!(f, "{dest} = {generator}[slot {slot}]"),
        InstKind::SetSlot { generator, slot, value } => write!(f, "{generator}[slot {slot}] = {value}"),
        InstKind::Resume { dest, generator, .. } => write!(f, "{dest} = resume {generator}"),
        InstKind::Lock { handle, write: true } => write!(f, "lock {handle} to write"),
        InstKind::Lock { handle, write: false } => write!(f, "lock {handle} to read"),
        InstKind::Unlock { handle } => write!(f, "unlock {handle}"),
        InstKind::CrashCleanup { cleanup, said: None } => write!(f, "on crash run {cleanup}"),
        InstKind::CrashCleanup { cleanup, said: Some(said) } => {
            write!(f, "on crash run {cleanup}, said by {said}")
        }
        InstKind::CrashCleanupDone { cleanup } => write!(f, "on crash no longer run {cleanup}"),
        InstKind::LockAll { handles } => {
            let each: Vec<String> = handles
                .iter()
                .map(|(handle, write)| format!("{handle} to {}", if *write { "write" } else { "read" }))
                .collect();
            write!(f, "lock all {}", each.join(", "))
        }
        InstKind::UnlockAll { handles } => {
            let each: Vec<String> = handles.iter().map(ToString::to_string).collect();
            write!(f, "unlock all {}", each.join(", "))
        }
        _ => Ok(()),
    }
}

/// The instructions for closures.
fn closure(inst: &InstKind, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match inst {
        InstKind::MakeClosure { dest, function, captures } => {
            let captures: Vec<String> = captures.iter().map(ToString::to_string).collect();
            write!(f, "{dest} = closure {function}[{}]", captures.join(", "))
        }
        InstKind::CallClosure { dest, closure, args } => {
            let args: Vec<String> = args.iter().map(ToString::to_string).collect();
            if let Some(dest) = dest {
                write!(f, "{dest} = ")?;
            }
            write!(f, "call closure {closure}({})", args.join(", "))
        }
        _ => Ok(()),
    }
}

impl fmt::Display for Terminator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Terminator::Jump(target) => write!(f, "jump {target}"),
            Terminator::Branch { cond, then, otherwise } => write!(f, "branch {cond} {then} {otherwise}"),
            Terminator::Return(Some(value)) => write!(f, "return {value}"),
            Terminator::Return(None) => write!(f, "return"),
            Terminator::NoMatch { value, .. } => write!(f, "no match {value}"),
            Terminator::Stop { message, .. } => write!(f, "stop {message:?}"),
            Terminator::Unreachable => write!(f, "unreachable"),
        }
    }
}

/// An optional's and a union's instructions: a value wrapped, tested, or read back out. A
/// union's name the member by its place in the union.
fn wrapped(inst: &InstKind, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match inst {
        InstKind::MakeSome { dest, value } => write!(f, "{dest} = some {value}"),
        InstKind::IsNone { dest, value } => write!(f, "{dest} = {value} is none"),
        InstKind::GetSome { dest, value } => write!(f, "{dest} = {value} as some"),
        InstKind::MakeMember { dest, value, member } => write!(f, "{dest} = member {member} {value}"),
        InstKind::IsMember { dest, value, member } => write!(f, "{dest} = {value} is member {member}"),
        InstKind::GetMember { dest, value, member } => write!(f, "{dest} = {value} as member {member}"),
        _ => Ok(()),
    }
}
