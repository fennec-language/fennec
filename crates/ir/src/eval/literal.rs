//! A worked-out constant's value written back as a literal, which the program holds instead of
//! the code that made it.

use std::collections::HashMap;

use fennec_check::{Num, Type};
use fennec_syntax::{Arg, Expr, ExprKind, Span, TypeExpr, UnaryOp};

use super::value::{Instance, Value};
use crate::Program;

/// Where the literals point: each unique, so the typed tree tells them apart, and in the
/// prelude's range, past its own text and short of what `lend_lowering` copies, as code the
/// compiler writes is. A check of the program then holds them to nothing a person writes, as a
/// case named in full where its type is known, which is how a literal names every enum value.
const BAKED_SPANS: u32 = Span::PRELUDE + (1 << 29);

/// What writing literals needs: the program's own types, which it can name to build one, and
/// each one's fields.
pub struct Written<'a> {
    own: &'a [&'a str],
    fields: HashMap<String, Vec<(String, Type)>>,
    next: u32,
}

impl<'a> Written<'a> {
    /// `own` names the module's own structs and enums.
    pub fn new(program: &Program, own: &'a [&'a str]) -> Self {
        let mut fields = HashMap::new();
        for def in &program.structs {
            fields.insert(def.name.clone(), def.fields.clone());
        }
        for def in &program.enums {
            for case in &def.cases {
                fields.insert(format!("{}.{}", def.name, case.name), case.fields.clone());
            }
        }
        Written { own, fields, next: BAKED_SPANS }
    }

    fn span(&mut self) -> Span {
        let span = Span { start: self.next, end: self.next + 1 };
        self.next += 2;
        span
    }

    fn expr(&mut self, kind: ExprKind) -> Expr {
        Expr { kind, span: self.span() }
    }

    fn all<'v>(&mut self, items: impl IntoIterator<Item = &'v Value>, ty: &Type) -> Option<Vec<Expr>> {
        items.into_iter().map(|item| literal(item, ty, self)).collect()
    }

    /// A number made by its type, as `u8(5)`.
    fn made_by(&mut self, ty: &Type, given: Expr) -> Expr {
        let callee = Box::new(self.expr(ExprKind::Name(ty.to_string())));
        let args = vec![Arg { name: None, is_mut: false, value: given }];
        self.expr(ExprKind::Call { callee, args })
    }

    /// A value of one of a union's types, `ty`. A number of a size of its own is made by its type,
    /// since a plain one there is an `int`. A collection, whose items would have to say
    /// their type too, has no literal.
    fn member(&mut self, value: &Value, ty: &Type) -> Option<Expr> {
        match ty {
            Type::Sized(_) => {
                let given = literal(value, ty, self)?;
                // One past the largest `int` says its type already.
                let said = matches!(given.kind, ExprKind::Unary { op: UnaryOp::BitNot, .. });
                Some(if said { given } else { self.made_by(ty, given) })
            }
            Type::None | Type::Bool | Type::Int | Type::Float | Type::Str | Type::Bytes | Type::Named(_) => {
                literal(value, ty, self)
            }
            _ => None,
        }
    }

    /// The type to write beside a constant's literal, where the literal alone would say another: a
    /// `1` that's a `u8`, or a `4` that may be `None`. The outer `None` is for one that needs a
    /// type and can't have it written, as one of a library's type the program needn't have
    /// imported. A `str` is let be too, as it may be the `LiteralStr` that this no longer knows.
    #[expect(clippy::option_option, reason = "no type needed and none to be had aren't the same")]
    fn type_beside(&mut self, ty: &Type) -> Option<Option<TypeExpr>> {
        let mut needed = false;
        let mut named = true;
        let _ = ty.replaced(&mut |part| {
            match part {
                Type::Sized(_) | Type::Optional(_) | Type::Union(_) | Type::Array(..) => needed = true,
                Type::Named(name) => named &= self.own.contains(&name.as_str()),
                Type::None
                | Type::Bool
                | Type::Int
                | Type::Float
                | Type::Bytes
                | Type::List(_)
                | Type::Set(_)
                | Type::Dict(..)
                | Type::Tuple(_) => {}
                _ => named = false,
            }
            None
        });
        match (needed, named) {
            (false, _) => Some(None),
            (true, true) => ty.written(self.span()).map(Some),
            (true, false) => None,
        }
    }

    /// A struct or an enum case built by name, or a `Duration` as its literal. An error, a type
    /// the program can't name, and a struct with `_` fields, which only its own methods can
    /// set, have no literal.
    fn instance(&mut self, instance: &Instance) -> Option<Expr> {
        let type_name = instance.type_name.as_ref();
        if type_name == "Duration"
            && let [Value::Int(nanos)] = instance.fields.as_slice()
        {
            return Some(self.expr(ExprKind::Duration(*nanos)));
        }
        if !self.own.contains(&type_name) {
            return None;
        }
        let key = match &instance.case {
            Some(case) => format!("{type_name}.{case}"),
            None => type_name.to_owned(),
        };
        let fields = self.fields.get(&key)?.clone();
        if fields.len() != instance.fields.len() {
            return None;
        }
        let mut args = Vec::new();
        for ((name, ty), value) in fields.into_iter().zip(&instance.fields) {
            if name.starts_with('_') {
                return None;
            }
            args.push(Arg { name: Some(name), is_mut: false, value: literal(value, &ty, self)? });
        }
        let owner = self.expr(ExprKind::Name(type_name.to_owned()));
        let callee = match &instance.case {
            Some(case) => {
                let attr =
                    ExprKind::Attr { object: Box::new(owner), name: case.to_string(), optional: false };
                if args.is_empty() {
                    return Some(self.expr(attr));
                }
                self.expr(attr)
            }
            None => owner,
        };
        Some(self.expr(ExprKind::Call { callee: Box::new(callee), args }))
    }
}

/// A constant's value of type `ty` as a literal, with the type to write beside it where the literal
/// alone would say another.
pub fn constant_literal(
    value: &Value,
    ty: &Type,
    written: &mut Written<'_>,
) -> Option<(Expr, Option<TypeExpr>)> {
    let beside = written.type_beside(ty)?;
    Some((literal(value, ty, written)?, beside))
}

/// A value of type `ty` as a literal, or nothing when it has none: an empty collection, whose
/// items' type a literal can't say, a float that isn't finite, a result, a closure, or a value of a
/// type the program can't name or build.
fn literal(value: &Value, ty: &Type, written: &mut Written<'_>) -> Option<Expr> {
    // A `None` could be either of an `int??`'s, and a value in it takes more than a literal.
    if let Type::Optional(inner) = ty {
        return match (value, inner.as_ref()) {
            (_, Type::Optional(_)) => None,
            (Value::None, _) => Some(written.expr(ExprKind::None)),
            (value, inner) => literal(value, inner, written),
        };
    }
    let kind = match value {
        Value::None => ExprKind::None,
        Value::Bool(value) => ExprKind::Bool(*value),
        // A `u64` past the largest `int` is held as a negative one, and no literal says it: it's
        // written as `~u64(1)`, from one that can be written.
        Value::Int(value) if *value < 0 && *ty == Type::Sized(Num::U64) => {
            let inner = written.expr(ExprKind::Int(!*value));
            ExprKind::Unary { op: UnaryOp::BitNot, expr: Box::new(written.made_by(ty, inner)) }
        }
        Value::Int(value) if *value < 0 => {
            let inner = written.expr(ExprKind::Int(value.checked_neg()?));
            ExprKind::Unary { op: UnaryOp::Neg, expr: Box::new(inner) }
        }
        Value::Int(value) => ExprKind::Int(*value),
        Value::Float(value) if !value.is_finite() => return None,
        Value::Float(value) if value.is_sign_negative() => {
            let inner = written.expr(ExprKind::Float(-value));
            ExprKind::Unary { op: UnaryOp::Neg, expr: Box::new(inner) }
        }
        Value::Float(value) => ExprKind::Float(*value),
        Value::Str(text) => ExprKind::Str(text.to_string()),
        Value::Bytes(data) => ExprKind::Bytes(data.to_vec().into()),
        Value::List(items) if !items.is_empty() => {
            let (Type::List(item) | Type::Array(item, _)) = ty else { return None };
            ExprKind::List(written.all(items.iter(), item)?)
        }
        Value::Tuple(items) => {
            let Type::Tuple(types) = ty else { return None };
            let each = items.iter().zip(types).map(|(item, ty)| literal(item, ty, written));
            ExprKind::Tuple(each.collect::<Option<_>>()?)
        }
        Value::Set(items) if !items.is_empty() => {
            let Type::Set(item) = ty else { return None };
            ExprKind::Set(written.all(items.keys(), item)?)
        }
        Value::Dict(pairs) if !pairs.is_empty() => {
            let Type::Dict(key_type, value_type) = ty else { return None };
            let mut all = Vec::new();
            for (key, value) in &pairs.pairs {
                all.push((literal(key, key_type, written)?, literal(value, value_type, written)?));
            }
            ExprKind::Dict(all)
        }
        Value::Member(at, inner) => {
            let Type::Union(types) = ty else { return None };
            return written.member(inner, types.get(*at)?);
        }
        Value::Instance(instance) => return written.instance(instance),
        _ => return None,
    };
    Some(written.expr(kind))
}
