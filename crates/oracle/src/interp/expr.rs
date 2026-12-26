//! Expressions: literals, names, operators, `match`, comprehensions, and the `else` and
//! `except` that handle a missing value or a failure.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use fennec_check::{Num, Type};
use fennec_syntax::{
    BinOp, CompKind, Expr, ExprKind, FStrPart, FnDef, MatchArm, Pattern, Span, Stmt, StmtKind, UnaryOp, visit,
};

use super::{Flow, Interp, MOST_ITEMS, Place, Run, Step, crash, position, unsupported};
use crate::load::Kind;
use crate::text::{self, Number};
use crate::value::{Func, Held, Text, Value};

impl Interp {
    pub(crate) fn eval(&mut self, expr: &'static Expr) -> Run<Value> {
        self.tick()?;
        let middle = self.middles.iter().rposition(|(middle, _)| middle.span == expr.span && *middle == expr);
        if let Some((_, Some(given))) = middle.and_then(|at| self.middles.get(at)) {
            return Ok(given.clone());
        }
        let value = self.eval_written(expr)?;
        if let Some((_, given)) = middle.and_then(|at| self.middles.get_mut(at)) {
            *given = Some(value.clone());
        }
        Ok(value)
    }

    /// `eval` of an expression that isn't the middle of a chain of comparisons already worked out.
    #[expect(clippy::too_many_lines, reason = "one arm for each kind of expression")]
    fn eval_written(&mut self, expr: &'static Expr) -> Run<Value> {
        match &expr.kind {
            ExprKind::Int(n) => self.int_literal(i128::from(*n), expr.span),
            ExprKind::Float(x) => match self.program.type_at(expr.span) {
                Some(Type::Sized(num)) if num.is_float() => Ok(Value::F32(as_f32(*x))),
                Some(Type::Sized(_)) => unsupported("a float written where a sized int goes"),
                _ => Ok(Value::Float(*x)),
            },
            // A duration written out, as `30s`, is `std.time`'s `Duration`, when that module runs here.
            ExprKind::Duration(nanos)
                if self
                    .program
                    .from_std
                    .get("std.time.Duration")
                    .is_some_and(|found| found == "Duration") =>
            {
                let duration = crate::value::Instance {
                    ty: "Duration".to_owned(),
                    case: None,
                    fields: vec![("nanos".to_owned(), Value::Int(*nanos))],
                    notes: Vec::new(),
                };
                Ok(Value::Instance(Held::new(duration)))
            }
            ExprKind::Duration(_) => unsupported("durations"),
            // The files an `embed_folder` reads as the program loads are std's `EmbeddedFolder`,
            // their paths in order beside their bytes.
            ExprKind::Folder(files) if self.program.core_type("EmbeddedFolder") => {
                let paths = files.iter().map(|(path, _)| Value::Str(Text::from(path.clone()))).collect();
                let held = files.iter().map(|(_, data)| Value::Bytes(data.0.to_vec())).collect();
                let folder = crate::value::Instance {
                    ty: "EmbeddedFolder".to_owned(),
                    case: None,
                    fields: vec![
                        ("_paths".to_owned(), Value::List(Held::new(paths))),
                        ("_files".to_owned(), Value::List(Held::new(held))),
                    ],
                    notes: Vec::new(),
                };
                Ok(Value::Instance(Held::new(folder)))
            }
            ExprKind::Bytes(_) | ExprKind::Folder(_) => unsupported("embedded files"),
            ExprKind::Str(text) => Ok(Value::Str(Text::from(text.clone()))),
            ExprKind::FStr(parts) => self.fstring(parts),
            ExprKind::Bool(truth) => Ok(Value::Bool(*truth)),
            ExprKind::None => Ok(Value::None),
            ExprKind::Name(name) => self.name_value(name, expr.span),
            // A case is of the enum the check chose, whichever one loading the files gave it.
            ExprKind::Attr { .. } if let Some(case) = visit::dotted_case(expr) => {
                self.construct_case_at(case, expr, Vec::new())
            }
            ExprKind::Variant(case) => self.construct_case_at(case, expr, Vec::new()),
            ExprKind::List(items) => {
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    values.push(self.eval(item)?);
                }
                Ok(Value::List(Held::new(values)))
            }
            ExprKind::Tuple(items) => {
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    values.push(self.eval(item)?);
                }
                Ok(Value::Tuple(Held::new(values)))
            }
            ExprKind::Dict(pairs) => {
                let mut dict = Vec::with_capacity(pairs.len());
                for (key, value) in pairs {
                    let key = self.eval(key)?;
                    let value = self.eval(value)?;
                    dict_insert(&mut dict, key, value)?;
                }
                Ok(Value::Dict(Held::new(dict)))
            }
            ExprKind::Set(items) => {
                let mut set = Vec::with_capacity(items.len());
                for item in items {
                    let item = self.eval(item)?;
                    set_insert(&mut set, item)?;
                }
                Ok(Value::Set(Held::new(set)))
            }
            ExprKind::Comprehension { kind: CompKind::Generator, .. } => self.generator_of(expr),
            ExprKind::Comprehension { kind, elem, value, names, iter, cond } => {
                self.comprehension(*kind, (elem, value.as_deref()), names, iter, cond.as_deref())
            }
            // A `-` in front of a written number is part of the number, so the least of a size,
            // as `least: i8 = -128`, is held to that size whole, not as `128` first. `-0` is worked
            // out as any `-` is, since where a `float` goes it's `-0.0`.
            ExprKind::Unary { op: UnaryOp::Neg, expr: inner } if matches!(inner.kind, ExprKind::Int(n) if n != 0) =>
            {
                let ExprKind::Int(n) = inner.kind else { return unsupported("a written number") };
                // Where a float goes, `-0` is `-0.0`, as every whole number there has its `.0`.
                match self.int_literal(-i128::from(n), inner.span)? {
                    Value::Float(0.0) => Ok(Value::Float(-0.0)),
                    Value::F32(0.0) => Ok(Value::F32(-0.0)),
                    value => Ok(value),
                }
            }
            ExprKind::Unary { op, expr: inner } => {
                let value = self.eval(inner)?;
                unary(*op, value, expr.span)
            }
            ExprKind::Binary { op: BinOp::And, lhs, rhs } => {
                let chained = self.middles.len();
                self.middles.extend(expr.chained_middle().map(|middle| (middle, None)));
                let both = self
                    .truth(lhs)
                    .and_then(|left| if left { self.eval(rhs) } else { Ok(Value::Bool(false)) });
                self.middles.truncate(chained);
                both
            }
            ExprKind::Binary { op: BinOp::Or, lhs, rhs } => {
                if self.truth(lhs)? {
                    Ok(Value::Bool(true))
                } else {
                    self.eval(rhs)
                }
            }
            ExprKind::Binary { op: op @ (BinOp::Is | BinOp::IsNot), lhs, rhs } => {
                let (lhs, rhs) = if matches!(lhs.kind, ExprKind::None) { (rhs, lhs) } else { (lhs, rhs) };
                let left = self.eval(lhs)?;
                let is = self.is_test(&left, rhs)?;
                Ok(Value::Bool(is == (*op == BinOp::Is)))
            }
            ExprKind::Binary { op: op @ (BinOp::In | BinOp::NotIn), lhs, rhs } => {
                let left = self.eval(lhs)?;
                if !matches!(left, Value::Instance(_))
                    && let Some(place) = self.place_read(rhs)?
                {
                    let found = self.peek_place(&place, expr.span, |held| plain_contains(held, &left))??;
                    let found = if let Some(found) = found {
                        found
                    } else {
                        let right = self.read_place(&place, expr.span)?;
                        self.contains(&right, &left)?
                    };
                    return Ok(Value::Bool(found == (*op == BinOp::In)));
                }
                let right = self.eval(rhs)?;
                self.binary_values(*op, left, right, expr.span)
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let left = self.eval(lhs)?;
                let right = self.eval(rhs)?;
                self.binary_values(*op, left, right, expr.span)
            }
            ExprKind::Cond { then, cond, otherwise } => {
                let given = if self.truth(cond)? { then } else { otherwise };
                let value = self.eval(given)?;
                // The side taken may be typed with fewer levels of optional than the whole.
                let wanted = match self.static_type(expr.span) {
                    Some(ty @ Type::Optional(_)) => super::typed::levels(&ty),
                    _ => 0,
                };
                Ok(self.put_in(value, given.span, wanted))
            }
            ExprKind::Else { value, default, except } => self.else_expr(value, default, *except),
            ExprKind::Try { value, context: None } => {
                let given = self.eval(value);
                self.note_passed_up(&given, expr.span);
                given
            }
            // `value? from Context(...)`: a failure is passed up as the context, made only then. What
            // caused it is kept with it in native code, but nothing reads that yet.
            ExprKind::Try { value, context: Some(context) } => match self.eval(value) {
                Err(Flow::Fail(_, _)) => {
                    let wrapped = self.eval(context).and_then(|wrapper| Err(Flow::Fail(wrapper, expr.span)));
                    self.note_passed_up(&wrapped, expr.span);
                    wrapped
                }
                other => other,
            },
            ExprKind::Call { callee, args } => self.call(expr, callee, args),
            ExprKind::Attr { object, name, optional } => {
                if *optional {
                    return unsupported("`?.`");
                }
                self.attr(object, name, expr.span)
            }
            ExprKind::Index { object, index } => {
                // Left to right: what's indexed is read before the index. It's read where it is,
                // after the index, only when the index can't change it or stop the program. A read
                // of the whole is cheap, as its parts are shared until one is changed.
                if reads_only(index)
                    && let Some(place) = self.place_read(object)?
                {
                    let at = self.eval(index)?;
                    let own =
                        self.peek_place(&place, expr.span, |held| matches!(held, Value::Instance(_)))?;
                    if !own {
                        return self.read_place(&place.then(Step::At(at)), expr.span);
                    }
                    let object_value = self.read_place(&place, expr.span)?;
                    return self.index_value(object_value, at, expr.span);
                }
                let object_value = self.eval(object)?;
                let at = self.eval(index)?;
                self.index_value(object_value, at, expr.span)
            }
            ExprKind::Slice { object, start, end } => {
                let object = self.eval(object)?;
                let start = match start {
                    Some(start) => Some(self.eval(start)?),
                    None => None,
                };
                let end = match end {
                    Some(end) => Some(self.eval(end)?),
                    None => None,
                };
                slice(object, start, end)
            }
            ExprKind::Lambda { params, body } => {
                let captured = self.captured(&[body], params)?;
                Ok(Value::Func(Box::new(Func::Lambda {
                    params: params.clone(),
                    body,
                    captured: Held::new(captured),
                })))
            }
            ExprKind::Match { subject, arms } => {
                // A case with `ref` changes a part of what the match is over, which has to be a
                // place, read from where it is.
                if arms.iter().any(|arm| arm.pattern.holds_ref()) {
                    let Some(place) = self.place_of(subject)? else {
                        return unsupported("`case` with `ref` in a `match` over a value that isn't a place");
                    };
                    let value = self.read_place(&place, subject.span)?;
                    return self.match_value(&value, arms, Some(&place));
                }
                let subject = self.eval(subject)?;
                self.match_value(&subject, arms, None)
            }
        }
    }

    /// An int written out, with the `-` in front of it if there's one, which takes the type it
    /// goes into: an `int`, or another size.
    fn int_literal(&self, n: i128, span: Span) -> Run<Value> {
        let mut ty = self.program.type_at(span);
        while let Some(Type::Optional(inner)) = ty {
            ty = Some(inner);
        }
        if let Some(Type::Sized(num)) = ty
            && !num.is_float()
        {
            return sized(*num, n, span);
        }
        let Ok(n) = i64::try_from(n) else { return overflow(span) };
        match ty {
            Some(Type::Sized(_)) => Ok(Value::F32(as_f32(text::int_as_float(n)))),
            Some(Type::Float) => Ok(Value::Float(text::int_as_float(n))),
            _ => Ok(Value::Int(n)),
        }
    }

    /// What a name means where it's read: a local, a constant, a function, or a builtin.
    pub(crate) fn name_value(&mut self, name: &str, span: Span) -> Run<Value> {
        if let Some(value) = self.lookup(name, span)? {
            return Ok(self.as_read(value, span));
        }
        if self.program.constant_at(name, span)
            && let Some(value) = self.constant(name)?
        {
            return Ok(value);
        }
        if self.program.function_at(name, span).is_some() {
            return Ok(Value::Func(Box::new(Func::Named(name.to_owned()))));
        }
        if matches!(name, "len" | "str" | "abs" | "int" | "float") {
            return Ok(Value::Func(Box::new(Func::Builtin(name.to_owned()))));
        }
        if let Some(from) = self.program.imported.get(name, span) {
            return self.library_value(&from.clone());
        }
        unsupported(format!("the name `{name}`"))
    }

    /// A name from the standard library, as a value: a constant, a function the oracle models,
    /// or one of a module run from its own source.
    fn library_value(&mut self, path: &str) -> Run<Value> {
        if let Some(value) = super::library::constant(path) {
            return Ok(value);
        }
        if let Some(found) = self.program.from_std.get(path) {
            if self.program.functions.contains_key(found) {
                return Ok(Value::Func(Box::new(Func::Named(found.clone()))));
            }
            if let Some(value) = self.constant(&found.clone())? {
                return Ok(value);
            }
        }
        if super::library::has_function(path) {
            return Ok(Value::Func(Box::new(Func::Builtin(path.to_owned()))));
        }
        unsupported(path.to_owned())
    }

    fn fstring(&mut self, parts: &'static [FStrPart]) -> Run<Value> {
        let mut out = String::new();
        for part in parts {
            match part {
                FStrPart::Text(text) => out.push_str(text),
                FStrPart::Expr { expr, spec } => {
                    let value = self.eval(expr)?;
                    match spec.as_deref() {
                        None | Some("") => out.push_str(&self.display(&value)?),
                        Some(spec) => {
                            let (width, spec) = text::split_width(spec);
                            let is_number = matches!(
                                value,
                                Value::Int(_) | Value::Float(_) | Value::F32(_) | Value::Sized(..)
                            );
                            if spec.is_empty() {
                                out.push_str(&text::widened(self.display(&value)?, width, is_number));
                                continue;
                            }
                            let number = match value {
                                Value::Int(n) => Number::Int(n),
                                Value::Float(x) => Number::Float(x),
                                Value::F32(x) => Number::F32(x),
                                Value::Sized(num, n) if !num.is_float() => match i64::try_from(n) {
                                    Ok(n) => Number::Int(n),
                                    Err(_) => {
                                        return unsupported("a format spec on a u64 past the largest int");
                                    }
                                },
                                other => {
                                    return unsupported(format!(
                                        "the format spec `{spec}` on a {}",
                                        other.kind()
                                    ));
                                }
                            };
                            match text::with_spec(&number, spec) {
                                Some(shown) => out.push_str(&text::widened(shown, width, true)),
                                None => return unsupported(format!("the format spec `{spec}`")),
                            }
                        }
                    }
                }
            }
        }
        Ok(Value::Str(Text::from(out)))
    }

    /// `value else default` and `value except ...`: the default for a missing value, or the
    /// handler for a failure of the call `value` is.
    fn else_expr(&mut self, value: &'static Expr, default: &'static Expr, except: bool) -> Run<Value> {
        if !except {
            return match self.chain(value)? {
                None | Some(Value::None) => self.default_of(default, None),
                // `else` takes off one level: a `T??` holding an `int?` that's `None` gives it.
                Some(found) => Ok(found.unwrapped()),
            };
        }
        let ran = match &value.kind {
            ExprKind::Call { callee, args } => self.call_direct(value, callee, args),
            _ => self.eval(value),
        };
        match ran {
            Err(Flow::Fail(error, at)) => {
                let inside = |span: Span| value.span.start <= span.start && span.end <= value.span.end;
                match self.passed_up.take() {
                    Some((depth, by)) if depth == self.depth && by != value.span && inside(by) => {
                        self.passed_up = Some((depth, by));
                        Err(Flow::Fail(error, at))
                    }
                    _ => self.default_of(default, Some(error)),
                }
            }
            other => other,
        }
    }

    /// Notes that the `?` at `by` passes a failure up out of here.
    fn note_passed_up(&mut self, given: &Run<Value>, by: Span) {
        if matches!(given, Err(Flow::Fail(..))) {
            self.passed_up = Some((self.depth, by));
        }
    }

    /// The value of a chain an `else` ends, or `None` at its first step that's missing:
    /// `find(name).level else 0` gives 0 when `find` gives `None`. A failure isn't something
    /// missing, so one that a `?` passes up in it, as in `ages.get(read()?) else 0`, leaves.
    fn chain(&mut self, expr: &'static Expr) -> Run<Option<Value>> {
        match &expr.kind {
            ExprKind::Attr { object, name, optional: false } if !rooted_in_a_name(object) => {
                let Some(held) = self.chain(object)? else { return Ok(None) };
                match held {
                    Value::None => Ok(None),
                    Value::Instance(instance) => match instance.field(name) {
                        Some(field) => Ok(Some(field.clone())),
                        None => unsupported(format!("the field `{name}` of {}", instance.ty)),
                    },
                    other => unsupported(format!("the field `{name}` of a {}", other.kind())),
                }
            }
            ExprKind::Call { callee, args } => {
                if let ExprKind::Attr { object, name, optional: false } = &callee.kind
                    && !rooted_in_a_name(object)
                    && name != "expect"
                {
                    let Some(held) = self.chain(object)? else { return Ok(None) };
                    if matches!(held, Value::None) {
                        return Ok(None);
                    }
                    let receiver = super::calls::Receiver::Value(held);
                    let Some(target) = self.method_target(receiver, name, object.span)? else {
                        return Ok(None);
                    };
                    let mark = self.write_backs.len();
                    let mut given = Vec::with_capacity(args.len());
                    for arg in args {
                        match self.arg_value(arg, false) {
                            Ok(given_one) => given.push(given_one),
                            Err(failed) => return self.settled(mark, Err(failed), expr.span),
                        }
                    }
                    return self.invoke_settled(mark, (target, given), &[], expr).map(Some);
                }
                self.call_direct(expr, callee, args).map(Some)
            }
            _ => self.eval(expr).map(Some),
        }
    }

    /// What an `else` or `except` gives instead: a plain value, or a block that leaves or ends
    /// with its value, with the failure named for it.
    fn default_of(&mut self, default: &'static Expr, failure: Option<Value>) -> Run<Value> {
        if let Some((name, body)) = default.else_block() {
            let mark = self.mark();
            let value = match (name, failure) {
                (Some(name), Some(failure)) => {
                    self.excepts.push((self.cur, name, failure.clone()));
                    let value = self.bind(name, failure).and_then(|()| self.block_value(body));
                    self.excepts.pop();
                    value
                }
                _ => self.block_value(body),
            };
            self.restore(mark);
            return value;
        }
        self.eval(default)
    }

    // Operators.

    /// `left op right` on two values already worked out.
    pub(crate) fn binary_values(&mut self, op: BinOp, left: Value, right: Value, span: Span) -> Run<Value> {
        if matches!(left, Value::Room(_)) || matches!(right, Value::Room(_)) {
            return room_compared(op, &left, &right).map(Value::Bool);
        }
        match op {
            BinOp::Eq => self.equal(&left, &right).map(Value::Bool),
            BinOp::NotEq => self.equal(&left, &right).map(|same| Value::Bool(!same)),
            BinOp::Lt => self.compare(&left, &right).map(|order| Value::Bool(order == Ordering::Less)),
            BinOp::LtEq => self.compare(&left, &right).map(|order| Value::Bool(order != Ordering::Greater)),
            BinOp::Gt => self.compare(&left, &right).map(|order| Value::Bool(order == Ordering::Greater)),
            BinOp::GtEq => self.compare(&left, &right).map(|order| Value::Bool(order != Ordering::Less)),
            BinOp::In => self.contains(&right, &left).map(Value::Bool),
            BinOp::NotIn => self.contains(&right, &left).map(|found| Value::Bool(!found)),
            BinOp::And | BinOp::Or | BinOp::Is | BinOp::IsNot => unsupported("a logical operator on values"),
            _ => self.arithmetic(op, left, right, span),
        }
    }

    fn arithmetic(&mut self, op: BinOp, left: Value, right: Value, span: Span) -> Run<Value> {
        match (left, right) {
            (Value::Int(a), Value::Int(b)) => int_arithmetic(op, a, b, span),
            (Value::Sized(num, a), Value::Sized(other, b)) if num == other => {
                sized_arithmetic(op, num, a, b, span)
            }
            // A sized number is shifted by an int too.
            (Value::Sized(num, a), Value::Int(b)) if matches!(op, BinOp::ShiftLeft | BinOp::ShiftRight) => {
                sized_arithmetic(op, num, a, i128::from(b), span)
            }
            (Value::Float(a), Value::Float(b)) => float_arithmetic(op, a, b, span),
            (Value::F32(a), Value::F32(b)) => f32_arithmetic(op, a, b, span),
            (Value::Str(a), Value::Str(b)) if op == BinOp::Add => {
                Ok(Value::Str(Text::from(a.into_string() + &b)))
            }
            (Value::Bytes(mut a), Value::Bytes(b)) if op == BinOp::Add => {
                a.extend(b);
                Ok(Value::Bytes(a))
            }
            (Value::Str(a), Value::Int(times)) if op == BinOp::Mul => {
                let times = usize::try_from(times).unwrap_or(0);
                if a.len().saturating_mul(times) > MOST_ITEMS {
                    return super::past_budget("ran too long: a string too long");
                }
                Ok(Value::Str(Text::from(a.repeat(times))))
            }
            (Value::List(a), Value::Int(times)) if op == BinOp::Mul => {
                let times = usize::try_from(times).unwrap_or(0);
                if a.len().saturating_mul(times) > MOST_ITEMS {
                    return super::past_budget("ran too long: a list too long");
                }
                let mut made = Vec::with_capacity(a.len().saturating_mul(times));
                for _ in 0..times {
                    made.extend(a.iter().cloned());
                }
                Ok(Value::List(Held::new(made)))
            }
            (Value::List(mut a), Value::List(b)) if op == BinOp::Add => {
                a.extend(b);
                Ok(Value::List(a))
            }
            (Value::Instance(instance), right) => {
                let symbol = op.symbol();
                match self.operator(&instance.ty, symbol, &right)? {
                    Some(def) => {
                        let receiver = super::calls::Receiver::Value(Value::Instance(instance));
                        self.call_def(
                            def,
                            None,
                            Some(receiver),
                            vec![super::calls::ArgVal::Value(None, right)],
                            span,
                        )
                    }
                    None if op == BinOp::Div && instance.ty == "Path" && self.is_std_type("Path") => {
                        match instance.field("text") {
                            Some(Value::Str(text)) => super::paths::method(text, "/", &[right], span),
                            _ => unsupported("a Path without its text"),
                        }
                    }
                    None => unsupported(format!("`{symbol}` on a {}", instance.ty)),
                }
            }
            (left, right) => {
                unsupported(format!("`{}` on a {} and a {}", op.symbol(), left.kind(), right.kind()))
            }
        }
    }

    /// The definition of the operator `symbol` that `ty` with `right` on its right calls: the one that
    /// takes the type `right` is, when `ty` defines it for more than one.
    fn operator(&self, ty: &str, symbol: &str, right: &Value) -> Run<Option<&'static FnDef>> {
        let defined = self.program.operators(ty, symbol);
        if defined.len() < 2 {
            return Ok(defined.first().copied());
        }
        let mut taking = Vec::new();
        for def in defined {
            let Some(written) = def.params.get(1).and_then(|param| param.ty.as_ref()) else { continue };
            if self.has_type(right, &written.name)? {
                taking.push(def);
            }
        }
        match taking.as_slice() {
            [def] => Ok(Some(def)),
            _ => unsupported(format!("which `{symbol}` of a {ty} takes a {}", right.kind())),
        }
    }

    /// `value is T`: whether it's `None`, or holds a value of type `T`.
    fn is_test(&mut self, value: &Value, ty: &'static Expr) -> Run<bool> {
        match &ty.kind {
            ExprKind::None => Ok(matches!(value, Value::None)),
            ExprKind::Name(name) => self.has_type(value, name),
            _ => unsupported("`is` with a type in brackets"),
        }
    }

    pub(crate) fn has_type(&self, value: &Value, name: &str) -> Run<bool> {
        if let Value::Unknown(why) = value {
            return unsupported(why.clone());
        }
        Ok(match (name, value) {
            ("int", Value::Int(_))
            | ("float", Value::Float(_))
            | ("str", Value::Str(_))
            | ("bool", Value::Bool(_))
            | ("list", Value::List(_))
            | ("dict", Value::Dict(_))
            | ("set", Value::Set(_))
            | ("bytes", Value::Bytes(_))
            | ("f32", Value::F32(_)) => true,
            (_, Value::Sized(num, _)) => num.name() == name,
            (_, Value::Instance(instance)) => {
                if let Some(members) = self.program.aliases.get(name) {
                    let mut any = false;
                    for member in members {
                        any = any || self.has_type(value, member)?;
                    }
                    any
                } else {
                    instance.ty == name
                }
            }
            ("int" | "float" | "str" | "bool" | "list" | "dict" | "set" | "bytes", _) => false,
            _ if self.program.types.contains_key(name) => false,
            _ => return unsupported(format!("`is {name}`")),
        })
    }

    /// `item in container`.
    pub(crate) fn contains(&mut self, container: &Value, item: &Value) -> Run<bool> {
        match container {
            Value::List(items) | Value::Tuple(items) | Value::Set(items) => {
                for held in items {
                    if self.equal(held, item)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Value::Dict(pairs) => Ok(super::find_key(pairs, item)?.is_some()),
            Value::Table(table) => match item {
                Value::Id(id) => Ok(table.find(*id).is_some()),
                other => unsupported(format!("looking for a {} in a Table", other.kind())),
            },
            Value::Str(text) => match item {
                Value::Str(part) => Ok(text.contains(part.as_str())),
                other => unsupported(format!("looking for a {} in a str", other.kind())),
            },
            // A byte: an int, which is in `bytes` when one of its bytes is that number.
            Value::Bytes(data) => match item {
                Value::Int(byte) => Ok(data.iter().any(|held| i64::from(*held) == *byte)),
                other => unsupported(format!("looking for a {} in bytes", other.kind())),
            },
            Value::Instance(instance) => match self.program.method(&instance.ty, "in") {
                Some(def) => {
                    let receiver = super::calls::Receiver::Value(container.clone());
                    let given = vec![super::calls::ArgVal::Value(None, item.clone())];
                    match self.call_def(def, None, Some(receiver), given, def.span)? {
                        Value::Bool(found) => Ok(found),
                        _ => unsupported("a `def in` that doesn't give a bool"),
                    }
                }
                None => unsupported(format!("`in` on a {}", instance.ty)),
            },
            other => unsupported(format!("`in` on a {}", other.kind())),
        }
    }

    // Reading parts.

    fn attr(&mut self, object: &'static Expr, name: &str, span: Span) -> Run<Value> {
        if let ExprKind::Name(owner) = &object.kind
            && !self.is_bound(owner)
            && !self.program.constant_at(owner, object.span)
        {
            let owner = &self.type_named(owner).into_owned();
            if let Some(declared) = self.program.types.get(owner.as_str()) {
                if declared.kind != Kind::Struct && declared.def.cases.iter().any(|case| case.name == name) {
                    return self.construct(owner, Some(name), Vec::new(), span);
                }
                return unsupported(format!("`{owner}.{name}`"));
            }
            if let Some(from) = self.program.imported.get(owner, object.span) {
                return self.library_value(&format!("{from}.{name}"));
            }
            return unsupported(format!("`{owner}.{name}`"));
        }
        if let Some(place) = self.place_read(object)? {
            let found = self.peek_place(&place, span, |held| match held {
                Value::None => Some(Value::None),
                Value::Instance(instance) => instance.field(name).cloned(),
                _ => None,
            })?;
            return match found {
                Some(found) => Ok(found),
                None => unsupported(format!("the field `{name}`")),
            };
        }
        let value = self.eval(object)?;
        match value {
            // A step along a chain an `else` ends, past a value that's missing.
            Value::None => Ok(Value::None),
            Value::Instance(instance) => match instance.field(name) {
                Some(field) => Ok(field.clone()),
                None => unsupported(format!("the field `{name}` of {}", instance.ty)),
            },
            other => unsupported(format!("the field `{name}` of a {}", other.kind())),
        }
    }

    pub(crate) fn index_value(&mut self, object: Value, at: Value, span: Span) -> Run<Value> {
        match (object, at) {
            (Value::List(items) | Value::Tuple(items), Value::Int(at)) => {
                let at = position(at, items.len(), span)?;
                items.into_iter().nth(at).map_or_else(|| crash("index out of range", span), Ok)
            }
            (Value::Str(text), Value::Int(at)) => {
                let at = position(at, text.char_count(), span)?;
                Ok(Value::Str(text.char_at(at).map(Text::from).unwrap_or_default()))
            }
            // A byte of `bytes` is an int, 0 to 255.
            (Value::Bytes(data), Value::Int(at)) => {
                let at = position(at, data.len(), span)?;
                data.get(at).map_or_else(
                    || crash("index out of range", span),
                    |byte| Ok(Value::Int(i64::from(*byte))),
                )
            }
            (Value::Dict(pairs), key) => match super::find_key(&pairs, &key)? {
                Some(at) => pairs
                    .into_iter()
                    .nth(at)
                    .map(|(_, value)| value)
                    .map_or_else(|| crash("no key", span), Ok),
                None => super::show::missing_key(&key, span),
            },
            // A type's own `def []`, read for its value: the plain form where it has one, and
            // otherwise the `ref` form.
            (Value::Instance(instance), key) => match (self.program.method(&instance.ty, "[]"))
                .or_else(|| self.program.method(&instance.ty, "[]mut"))
            {
                Some(def) => {
                    let receiver = super::calls::Receiver::Value(Value::Instance(instance));
                    self.call_def(
                        def,
                        None,
                        Some(receiver),
                        vec![super::calls::ArgVal::Value(None, key)],
                        span,
                    )
                }
                None => unsupported(format!("`[]` on a {}", instance.ty)),
            },
            (Value::Cap(crate::value::Cap::Args(given)), Value::Int(at)) => {
                let at = position(at, given.len(), span)?;
                Ok(Value::Str(given.get(at).cloned().map(Text::from).unwrap_or_default()))
            }
            (Value::Table(mut table), Value::Id(id)) => {
                match table.find(id).and_then(|at| table.slots.get_mut(at)).and_then(|slot| slot.item.take())
                {
                    Some(item) => Ok(item),
                    None => crash(crate::value::MISSING, span),
                }
            }
            (object, at) => unsupported(format!("indexing a {} with a {}", object.kind(), at.kind())),
        }
    }

    // Arrow functions and generators read the names around them as they were when made.

    /// Copies of the names `exprs` read that are bound here, leaving out `own`.
    pub(crate) fn captured(&self, exprs: &[&'static Expr], own: &[String]) -> Run<Vec<(String, Value)>> {
        let mut names = BTreeSet::new();
        for expr in exprs {
            names_in_expr(expr, &mut names);
        }
        let mut captured = Vec::new();
        for name in names {
            if own.contains(&name) {
                continue;
            }
            if let Some(value) = self.lookup(&name, Span::default())? {
                captured.push((name, value));
            }
        }
        Ok(captured)
    }

    // Comprehensions.

    fn comprehension(
        &mut self,
        kind: CompKind,
        (elem, value): (&'static Expr, Option<&'static Expr>),
        names: &'static [String],
        iter: &'static Expr,
        cond: Option<&'static Expr>,
    ) -> Run<Value> {
        if let Some(call) = self.parallel_call(iter)? {
            return match kind {
                CompKind::List => self
                    .parallel_list((elem, None), names, call, cond)
                    .map(|items| Value::List(Held::new(items))),
                // Its rounds' items go in in the list's order, as a plain one's do, so the first
                // of equal ones is kept where it came.
                CompKind::Set => {
                    let mut made = Vec::new();
                    for item in self.parallel_list((elem, None), names, call, cond)? {
                        set_insert(&mut made, item)?;
                    }
                    Ok(Value::Set(Held::new(made)))
                }
                // Each round's key and value go in in the list's order too, so a key keeps its
                // first place and its last value.
                CompKind::Dict => {
                    let Some(value) = value else { return unsupported("a dict comprehension with no value") };
                    let mut pairs = Vec::new();
                    for pair in self.parallel_list((elem, Some(value)), names, call, cond)? {
                        let Value::Tuple(pair) = pair else {
                            return unsupported("a dict comprehension's pair");
                        };
                        let [key, made] = <[Value; 2]>::try_from(pair.into_inner())
                            .map_err(|_| Flow::Unsupported("a dict comprehension's pair".into()))?;
                        dict_insert(&mut pairs, key, made)?;
                    }
                    Ok(Value::Dict(Held::new(pairs)))
                }
                CompKind::Generator => unsupported("a generator comprehension here"),
            };
        }
        let over = self.eval(iter)?;
        let mut items = self.items_of(over, iter.span)?;
        let mark = self.frame()?.vars.len();
        let mut made = Vec::new();
        let mut pairs = Vec::new();
        let ran = (|| {
            while let Some(item) = self.next_item(&mut items)? {
                self.bind_fresh(names, item)?;
                if let Some(cond) = cond
                    && !self.truth(cond)?
                {
                    continue;
                }
                let made_item = self.eval(elem)?;
                match (kind, value) {
                    (CompKind::Dict, Some(value)) => {
                        let made_value = self.eval(value)?;
                        dict_insert(&mut pairs, made_item, made_value)?;
                    }
                    (CompKind::Set, _) => set_insert(&mut made, made_item)?,
                    _ => made.push(made_item),
                }
                if made.len() + pairs.len() > MOST_ITEMS {
                    return super::past_budget("ran too long: a collection too big");
                }
            }
            Ok(())
        })();
        if let Ok(frame) = self.frame_mut() {
            frame.vars.truncate(mark);
        }
        ran?;
        Ok(match kind {
            CompKind::Dict => Value::Dict(Held::new(pairs)),
            CompKind::Set => Value::Set(Held::new(made)),
            CompKind::List | CompKind::Generator => Value::List(Held::new(made)),
        })
    }

    /// Gives a comprehension's names an item, as new names that hide any outside it.
    pub(crate) fn bind_fresh(&mut self, names: &[String], item: Value) -> Run<()> {
        if let [name] = names {
            return self.bind(name, item);
        }
        let parts = match item {
            Value::Tuple(parts) | Value::List(parts) if parts.len() == names.len() => parts,
            other => return unsupported(format!("taking a {} apart", other.kind())),
        };
        for (name, part) in names.iter().zip(parts) {
            self.bind(name, part)?;
        }
        Ok(())
    }

    // Matching.

    /// `assert cond`. It stops at what's asserted, not at `assert`, as the compiled program does, and
    /// at the side that didn't hold of two joined with `and`.
    /// Rests on: unpromised assertion-stops-at-condition.
    pub(crate) fn assert(&mut self, cond: &'static Expr) -> Result<(), Flow> {
        if let Some((value, pattern)) = cond.asserted_failure() {
            return self.assert_fails(value, pattern, cond.span);
        }
        if let Some((first, second)) = cond.both_asserted() {
            self.assert(first)?;
            return self.assert(second);
        }
        if self.truth(cond)? { Ok(()) } else { crash("this assertion failed", cond.span) }
    }

    /// `assert load(text) fails Oops(line=3)`: the call has to fail, with what the pattern
    /// matches. One that gives a value, or fails with something else, stops the program as the
    /// compiled program does, at the asserted expression.
    /// Rests on: unpromised assertion-stops-at-condition.
    pub(crate) fn assert_fails(
        &mut self,
        value: &'static Expr,
        pattern: &'static Pattern,
        span: Span,
    ) -> Run<()> {
        let ran = match &value.kind {
            ExprKind::Call { callee, args } => self.call_direct(value, callee, args),
            _ => self.eval(value),
        };
        match ran {
            Err(Flow::Fail(why, _)) if self.fits(pattern, (&why, None), &mut Vec::new())? => Ok(()),
            Ok(_) | Err(Flow::Fail(..)) => crash("this assertion failed", span),
            Err(flow) => Err(flow),
        }
    }

    /// Runs the first arm whose pattern fits and whose guard holds, giving its block's value.
    /// `place` is where the subject is, for a case with `ref`.
    pub(crate) fn match_value(
        &mut self,
        subject: &Value,
        arms: &'static [MatchArm],
        place: Option<&Place>,
    ) -> Run<Value> {
        for arm in arms {
            let mut bound = Vec::new();
            if !self.fits(&arm.pattern, (subject, place), &mut bound)? {
                continue;
            }
            let mark = self.mark();
            let ran = self.arm(bound, arm);
            self.restore(mark);
            if let Some(value) = ran? {
                return Ok(value);
            }
        }
        unsupported("a `match` no case fits")
    }

    /// An arm whose pattern fits: its value, or `None` when its guard doesn't hold. A name a
    /// `ref` binds holds a copy of its part, which is put back where it was however the case
    /// ends, a failure or a crash included, as the checker writes it in for the compiled program.
    /// Rests on: case-put-back-however-body.
    fn arm(&mut self, bound: Vec<Caught>, arm: &'static MatchArm) -> Run<Option<Value>> {
        let mut put_back = Vec::new();
        for (name, value, place) in bound {
            self.bind(&name, value)?;
            if let Some(place) = place {
                put_back.push((name, place));
            }
        }
        let ran = match &arm.guard {
            Some(guard) if !self.truth(guard)? => Ok(None),
            _ => self.block_value(&arm.body).map(Some),
        };
        if matches!(ran, Err(Flow::Unsupported(_) | Flow::Abandoned)) {
            return ran;
        }
        for (name, place) in put_back {
            let Some(value) = self.lookup(&name, arm.span)? else {
                return unsupported("a `case` with `ref` whose name is gone");
            };
            let put = self.write_place(&place, value, arm.span);
            // What broke a `where` rule in the case has been said already, where it did.
            if !matches!(ran, Err(Flow::Crash(..))) {
                put?;
            }
        }
        ran
    }

    /// The type or case a pattern names, for a value: `PoolError.Open(...)` names a case of the
    /// type before its dot, which a value of another type never fits, and `physics.Hit(...)`, of
    /// a module imported whole, names what's after it.
    fn variant_named<'n>(&self, name: &'n str, value: &Value) -> Option<&'n str> {
        let Some((owner, last)) = name.rsplit_once('.') else { return Some(name) };
        match value {
            Value::Instance(instance) if self.program.types.contains_key(owner) => {
                (instance.ty == owner).then_some(last)
            }
            _ => Some(last),
        }
    }

    /// Whether a value fits a pattern, with the names it binds. `at` is where the value is, when
    /// it's in a place, for a `ref` in the pattern.
    fn fits(
        &mut self,
        pattern: &'static Pattern,
        (value, at): (&Value, Option<&Place>),
        bound: &mut Vec<Caught>,
    ) -> Run<bool> {
        match pattern {
            Pattern::Wildcard => Ok(true),
            Pattern::Bind(name) | Pattern::MutBind(name) => {
                bound.push((name.clone(), value.clone(), None));
                Ok(true)
            }
            Pattern::RefBind(name) => {
                let Some(place) = at else {
                    return unsupported("`case` with `ref` on a part that isn't a place");
                };
                bound.push((name.clone(), value.clone(), Some(place.clone())));
                Ok(true)
            }
            Pattern::Literal(expr) => {
                let literal = self.eval(expr)?;
                if matches!(literal, Value::None) {
                    return Ok(matches!(value, Value::None));
                }
                if matches!(value, Value::None) {
                    return Ok(false);
                }
                self.equal(&literal, value)
            }
            Pattern::Tuple(parts) => match value {
                Value::Tuple(items) if items.len() == parts.len() => {
                    for (position, (part, item)) in parts.iter().zip(items).enumerate() {
                        let inside =
                            at.map(|place| place.then(Step::At(Value::Int(super::as_int(position)))));
                        if !self.fits(part, (item, inside.as_ref()), bound)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                _ => Ok(false),
            },
            Pattern::List { items: parts, rest } => match value {
                Value::List(items) => self.fits_items((parts, *rest), items, bound),
                _ => Ok(false),
            },
            Pattern::Or(choices) => {
                for choice in choices {
                    let mut tried = Vec::new();
                    if self.fits(choice, (value, at), &mut tried)? {
                        bound.extend(tried);
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Pattern::Variant { name, args, fields, .. } => {
                self.fits_variant((name, args, fields), (value, at), bound)
            }
        }
    }

    /// Whether a list's items fit `["go", way]` or `[first, *more]`, `rest` being the place of the
    /// one with the `*`, with the names it binds.
    fn fits_items(
        &mut self,
        (parts, rest): (&'static [Pattern], Option<usize>),
        items: &[Value],
        bound: &mut Vec<Caught>,
    ) -> Run<bool> {
        let named = rest.map_or(parts.len(), |_| parts.len() - 1);
        if items.len() < named || (rest.is_none() && items.len() > named) {
            return Ok(false);
        }
        let mut left = items;
        for (at, part) in parts.iter().enumerate() {
            let taken = if rest == Some(at) { items.len() - named } else { 1 };
            let (these, others) = left.split_at(taken);
            left = others;
            let fits = match these {
                [one] if rest != Some(at) => self.fits(part, (one, None), bound)?,
                several => self.fits(part, (&Value::List(several.to_vec().into()), None), bound)?,
            };
            if !fits {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether a value fits a case's or a type's pattern, `name(args)` with `fields` naming them,
    /// with the names it binds.
    fn fits_variant(
        &mut self,
        (name, args, fields): (&'static str, &'static [Pattern], &'static [String]),
        (value, at): (&Value, Option<&Place>),
        bound: &mut Vec<Caught>,
    ) -> Run<bool> {
        let Some(name) = self.variant_named(name, value) else { return Ok(false) };
        let Value::Instance(instance) = value else {
            return match value {
                Value::None => Ok(false),
                _ if self.has_type(value, name)? => Ok(args.is_empty()),
                _ => Ok(false),
            };
        };
        let fits_case = instance.case.as_deref() == Some(name);
        let fits_type = instance.ty == name;
        if !fits_case && !fits_type {
            return Ok(false);
        }
        if fits_type && instance.case.is_some() && !fits_case {
            // A type-wide pattern, as `IoError()`, fits every case.
            return if args.is_empty() { Ok(true) } else { unsupported("a type-wide pattern with fields") };
        }
        for (position, part) in args.iter().enumerate() {
            let field = match fields.get(position) {
                Some(field_name) => instance.fields.iter().find(|(field, _)| field == field_name),
                None => instance.fields.get(position),
            };
            let Some((field_name, field)) = field else {
                return unsupported("a pattern with more fields than its case");
            };
            let inside = at.map(|place| place.then(Step::Field(field_name.clone())));
            if !self.fits(part, (field, inside.as_ref()), bound)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// A name a pattern binds, with what it holds, and for a `ref`, the place its value is put back to.
type Caught = (String, Value, Option<Place>);

/// Whether an expression is a name, or fields and positions of one, with no call along it.
fn rooted_in_a_name(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Name(_) => true,
        ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } => rooted_in_a_name(object),
        _ => false,
    }
}

/// A sized integer, which has to fit its size.
pub(crate) fn sized(num: Num, n: i128, span: Span) -> Run<Value> {
    let Some((least, most)) = num.range() else { return unsupported("f32") };
    if (least..=most).contains(&n) {
        Ok(Value::Sized(num, n))
    } else {
        // In compiled code's words, which name the size and what it holds.
        // Rests on: unpromised runtime-stop-words.
        let article = if num.is_unsigned() { "a" } else { "an" };
        crash(
            format!("this calculation overflows {article} {}, which holds {least} to {most}", num.name()),
            span,
        )
    }
}

fn overflow<T>(span: Span) -> Run<T> {
    crash("this calculation overflows an int", span)
}

fn unary(op: UnaryOp, value: Value, span: Span) -> Run<Value> {
    match (op, value) {
        (UnaryOp::Neg, Value::Int(n)) => {
            n.checked_neg().map_or_else(|| overflow(span), |n| Ok(Value::Int(n)))
        }
        (UnaryOp::Neg, Value::Float(x)) => Ok(Value::Float(-x)),
        (UnaryOp::Neg, Value::F32(x)) => Ok(Value::F32(-x)),
        (UnaryOp::Neg, Value::Sized(num, n)) => sized(num, -n, span),
        (UnaryOp::Not, Value::Bool(truth)) => Ok(Value::Bool(!truth)),
        (UnaryOp::BitNot, Value::Int(n)) => Ok(Value::Int(!n)),
        (UnaryOp::BitNot, Value::Sized(num, n)) => {
            let Some((_, most)) = num.range() else { return unsupported("f32") };
            if num.is_unsigned() { Ok(Value::Sized(num, most - n)) } else { Ok(Value::Sized(num, !n)) }
        }
        (op, value) => unsupported(format!("{op:?} on a {}", value.kind())),
    }
}

fn int_arithmetic(op: BinOp, a: i64, b: i64, span: Span) -> Run<Value> {
    if b == 0 && matches!(op, BinOp::Div | BinOp::FloorDiv | BinOp::Mod) {
        return crash("division by zero", span);
    }
    let result = match op {
        BinOp::BitAnd => return Ok(Value::Int(a & b)),
        BinOp::BitOr => return Ok(Value::Int(a | b)),
        BinOp::BitXor => return Ok(Value::Int(a ^ b)),
        BinOp::ShiftLeft | BinOp::ShiftRight => {
            let Ok(count) = u32::try_from(b) else {
                return crash("can't shift by a count outside 0 to 63", span);
            };
            if count >= 64 {
                return crash("can't shift by a count outside 0 to 63", span);
            }
            return Ok(Value::Int(if op == BinOp::ShiftLeft { a.wrapping_shl(count) } else { a >> count }));
        }
        BinOp::Add => a.checked_add(b),
        BinOp::Sub => a.checked_sub(b),
        BinOp::Mul => a.checked_mul(b),
        BinOp::Div => return Ok(Value::Float(text::int_as_float(a) / text::int_as_float(b))),
        BinOp::FloorDiv => {
            a.checked_div_euclid(b).map(|q| if b < 0 && a.rem_euclid(b) != 0 { q - 1 } else { q })
        }
        // Anything `% -1` is 0, the smallest int's too, as Python's and the compiled program's
        // (#2823): only its quotient overflows.
        // Rests on: unpromised int-mod-minus-one-is-zero.
        BinOp::Mod if b == -1 => Some(0),
        BinOp::Mod => a.checked_rem_euclid(b).map(|r| if b < 0 && r != 0 { r + b } else { r }),
        BinOp::Pow => {
            if b < 0 {
                return crash("an int can only be raised to a non-negative power", span);
            }
            power(i128::from(a), i128::from(b)).and_then(|n| i64::try_from(n).ok())
        }
        _ => return unsupported(format!("`{}` on ints", op.symbol())),
    };
    result.map_or_else(|| overflow(span), |n| Ok(Value::Int(n)))
}

/// `a ** b` for a `b` that isn't negative, or nothing where it's past what 128 bits hold, as every
/// size's own limit is well inside that.
fn power(a: i128, b: i128) -> Option<i128> {
    // The powers of 0, 1 and -1 never grow, and any other number's is past 128 bits by its 128th.
    match a {
        0 => Some(i128::from(b == 0)),
        1 => Some(1),
        -1 => Some(if b % 2 == 0 { 1 } else { -1 }),
        _ => u32::try_from(b).ok().and_then(|exponent| a.checked_pow(exponent)),
    }
}

fn sized_arithmetic(op: BinOp, num: Num, a: i128, b: i128, span: Span) -> Run<Value> {
    if num.is_float() {
        return unsupported("f32");
    }
    if b == 0 && matches!(op, BinOp::Div | BinOp::FloorDiv | BinOp::Mod) {
        return crash("division by zero", span);
    }
    let bits = num.bits();
    let wrap = |n: i128| -> Value {
        let modulus = 1_i128 << bits;
        let mut wrapped = n.rem_euclid(modulus);
        if !num.is_unsigned() && wrapped >= modulus / 2 {
            wrapped -= modulus;
        }
        Value::Sized(num, wrapped)
    };
    match op {
        BinOp::Add => sized(num, a + b, span),
        BinOp::Sub => sized(num, a - b, span),
        BinOp::Mul => a.checked_mul(b).map_or_else(|| overflow(span), |n| sized(num, n, span)),
        BinOp::Div => Ok(Value::Float(int128_as_float(a) / int128_as_float(b))),
        BinOp::FloorDiv => sized(num, a.div_euclid(b) - i128::from(b < 0 && a.rem_euclid(b) != 0), span),
        BinOp::Mod => {
            let r = a.rem_euclid(b);
            sized(num, if b < 0 && r != 0 { r + b } else { r }, span)
        }
        BinOp::Pow => {
            if b < 0 {
                return crash("a number can only be raised to a non-negative power", span);
            }
            power(a, b).map_or_else(|| overflow(span), |n| sized(num, n, span))
        }
        BinOp::BitAnd => Ok(Value::Sized(num, a & b)),
        BinOp::BitOr => Ok(Value::Sized(num, a | b)),
        BinOp::BitXor => Ok(wrap(a ^ b)),
        BinOp::ShiftLeft | BinOp::ShiftRight => {
            let count = u32::try_from(b).ok().filter(|count| *count < bits);
            let Some(count) = count else {
                // In compiled code's words: a `u64` is checked as an int's shift is.
                // Rests on: unpromised runtime-stop-words.
                if num == Num::U64 {
                    return crash("can't shift by a count outside 0 to 63", span);
                }
                return crash(
                    format!("can't shift {} by a count outside 0 to {}", num.name(), bits - 1),
                    span,
                );
            };
            if op == BinOp::ShiftLeft { Ok(wrap(a << count)) } else { Ok(Value::Sized(num, a >> count)) }
        }
        _ => unsupported(format!("`{}` on {}", op.symbol(), num.name())),
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a sized number becomes the nearest float, as the language says"
)]
pub(crate) fn int128_as_float(n: i128) -> f64 {
    n as f64
}

/// A float as the nearest `f32`, as a conversion or an `f32` written out takes it.
#[expect(clippy::cast_possible_truncation, reason = "an f32 is the nearest one, as the language says")]
pub(crate) fn as_f32(x: f64) -> f32 {
    x as f32
}

/// Arithmetic on `f32`s, each step rounded to 32 bits, as `docs/language.md` says: worked as on
/// floats, each `f32` taken as the float it is, and the answer rounded to the nearest `f32`. For
/// `+`, `-`, `*` and `/` that's Rust's `f32` arithmetic, since a float holds an `f32`'s every
/// answer to round once.
fn f32_arithmetic(op: BinOp, a: f32, b: f32, span: Span) -> Run<Value> {
    if b == 0.0 && matches!(op, BinOp::Div | BinOp::FloorDiv | BinOp::Mod) {
        return crash("division by zero", span);
    }
    Ok(Value::F32(match op {
        BinOp::Add => a + b,
        BinOp::Sub => a - b,
        BinOp::Mul => a * b,
        BinOp::Div => a / b,
        BinOp::FloorDiv | BinOp::Mod | BinOp::Pow => {
            let Value::Float(answer) = float_arithmetic(op, f64::from(a), f64::from(b), span)? else {
                return unsupported(format!("`{}` on f32s", op.symbol()));
            };
            as_f32(answer)
        }
        _ => return unsupported(format!("`{}` on f32s", op.symbol())),
    }))
}

/// `a % b` on floats: exact, with the sign of `b`, and 0.0 when nothing's left, as the compiled
/// program works it. Worked out from `a // b` it lost what's left: `1.0 % 0.1` was 0.0 (#2826).
/// Rests on: unpromised float-mod-sign-of-divisor.
fn float_remainder(a: f64, b: f64) -> f64 {
    let left = a % b;
    if left == 0.0 {
        0.0
    } else if (left < 0.0) != (b < 0.0) {
        left + b
    } else {
        left
    }
}

/// `a // b` on floats, the floor of the true quotient, as Python works it: from the exact
/// remainder, so `(a // b) * b + a % b` is `a`. `(a / b).floor()` gave 10.0 for `1.0 // 0.1`,
/// as the quotient rounds up to 10 before it's floored (#2823).
fn float_floor_div(a: f64, b: f64) -> f64 {
    let left = a % b;
    let mut count = (a - left) / b;
    if left != 0.0 && (left < 0.0) != (b < 0.0) {
        count -= 1.0;
    }
    if count == 0.0 {
        return 0.0_f64.copysign(a / b);
    }
    let floor = count.floor();
    if count - floor > 0.5 { floor + 1.0 } else { floor }
}

fn float_arithmetic(op: BinOp, a: f64, b: f64, span: Span) -> Run<Value> {
    if b == 0.0 && matches!(op, BinOp::Div | BinOp::FloorDiv | BinOp::Mod) {
        return crash("division by zero", span);
    }
    Ok(Value::Float(match op {
        BinOp::Add => a + b,
        BinOp::Sub => a - b,
        BinOp::Mul => a * b,
        BinOp::Div => a / b,
        BinOp::FloorDiv => float_floor_div(a, b),
        BinOp::Mod => float_remainder(a, b),
        BinOp::Pow => float_power(a, b),
        _ => return unsupported(format!("`{}` on floats", op.symbol())),
    }))
}

/// `a ** b` on floats: the powers the runtime works out without `libm`, each exact in IEEE 754,
/// and any other by `libm`'s `pow`, as `docs/language.md` says.
fn float_power(a: f64, b: f64) -> f64 {
    if b.to_bits() == 2.0_f64.to_bits() {
        a * a
    } else if b.to_bits() == 0.5_f64.to_bits() {
        if a == 0.0 {
            0.0
        } else if a == f64::NEG_INFINITY {
            f64::INFINITY
        } else {
            a.sqrt()
        }
    } else if b.to_bits() == 1.0_f64.to_bits() {
        a
    } else if b == 0.0 {
        1.0
    } else if b.to_bits() == (-1.0_f64).to_bits() {
        1.0 / a
    } else {
        libm::pow(a, b)
    }
}

/// `object[start:end]` on a list, a tuple or a string, each end counting from the end when it's
/// negative and held to the ends, as in Python.
fn slice(object: Value, start: Option<Value>, end: Option<Value>) -> Run<Value> {
    let bound = |value: Option<Value>, len: usize, default: usize| -> Run<usize> {
        match value {
            None => Ok(default),
            Some(Value::Int(at)) => {
                let signed = super::as_int(len);
                let resolved = if at < 0 { (at + signed).max(0) } else { at.min(signed) };
                Ok(usize::try_from(resolved).unwrap_or(0))
            }
            Some(other) => unsupported(format!("slicing with a {}", other.kind())),
        }
    };
    match object {
        Value::List(items) => {
            let from = bound(start, items.len(), 0)?;
            let to = bound(end, items.len(), items.len())?;
            Ok(Value::List(items.into_iter().skip(from).take(to.saturating_sub(from)).collect()))
        }
        Value::Tuple(items) => {
            let from = bound(start, items.len(), 0)?;
            let to = bound(end, items.len(), items.len())?;
            Ok(Value::Tuple(items.into_iter().skip(from).take(to.saturating_sub(from)).collect()))
        }
        Value::Str(text) => {
            let count = text.char_count();
            let from = bound(start, count, 0)?;
            let to = bound(end, count, count)?;
            Ok(Value::Str(Text::from(text.chars_between(from, to))))
        }
        Value::Bytes(data) => {
            let from = bound(start, data.len(), 0)?;
            let to = bound(end, data.len(), data.len())?;
            Ok(Value::Bytes(data.into_iter().skip(from).take(to.saturating_sub(from)).collect()))
        }
        other => unsupported(format!("slicing a {}", other.kind())),
    }
}

/// Whether working out `expr` only reads, and can't stop the program: a name, a value written
/// out, or a field of one. A call could change what's around it, and an operator or an index could
/// stop the program before what's left of it is read.
pub(super) fn reads_only(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Name(_) => true,
        ExprKind::Attr { object, optional: false, .. } => reads_only(object),
        _ => expr.is_plain_value(),
    }
}

/// `item in container` with no type's own `==`, or `None` for a container that needs one.
fn plain_contains(container: &Value, item: &Value) -> Run<Option<bool>> {
    Ok(Some(match (container, item) {
        (Value::Dict(pairs), key) => super::find_key(pairs, key)?.is_some(),
        (Value::Table(table), Value::Id(id)) => table.find(*id).is_some(),
        (Value::Str(text), Value::Str(part)) => text.contains(part.as_str()),
        (Value::Bytes(data), Value::Int(byte)) => data.iter().any(|held| i64::from(*held) == *byte),
        (Value::List(items) | Value::Tuple(items) | Value::Set(items), item) => {
            let mut found = false;
            for held in items {
                // One that holds others may hold a type with its own `==`, however deep.
                let holds = matches!(
                    held,
                    Value::Instance(_)
                        | Value::Some(_)
                        | Value::List(_)
                        | Value::Tuple(_)
                        | Value::Dict(_)
                        | Value::Set(_)
                        | Value::Table(_)
                        | Value::Shared(_)
                );
                if holds {
                    return Ok(None);
                }
                if super::show::plain_equal(held, item)? {
                    found = true;
                    break;
                }
            }
            found
        }
        _ => return Ok(None),
    }))
}

/// Adds a pair to a dict, replacing the value of a key it has, where the key is.
pub(crate) fn dict_insert(pairs: &mut Vec<(Value, Value)>, key: Value, value: Value) -> Run<()> {
    match super::find_key(pairs, &key)? {
        Some(at) => {
            if let Some(pair) = pairs.get_mut(at) {
                pair.1 = value;
            }
        }
        None => pairs.push((key, value)),
    }
    Ok(())
}

/// Adds an item to a set, unless it's there.
pub(crate) fn set_insert(items: &mut Vec<Value>, item: Value) -> Run<()> {
    if !set_holds(items, &item)? {
        items.push(item);
    }
    Ok(())
}

/// Whether a set's items have this one among them.
pub(crate) fn set_holds(items: &[Value], item: &Value) -> Run<bool> {
    for held in items {
        if super::show::plain_equal(held, item)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Every name an expression reads, and the names inside it that it binds: more than it needs,
/// which only means copying a name it doesn't read.
pub(crate) fn names_in_expr(expr: &Expr, names: &mut BTreeSet<String>) {
    match &expr.kind {
        ExprKind::Name(name) => {
            names.insert(name.clone());
        }
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
            for item in items {
                names_in_expr(item, names);
            }
        }
        ExprKind::Dict(pairs) => {
            for (key, value) in pairs {
                names_in_expr(key, names);
                names_in_expr(value, names);
            }
        }
        ExprKind::FStr(parts) => {
            for part in parts {
                if let FStrPart::Expr { expr, .. } = part {
                    names_in_expr(expr, names);
                }
            }
        }
        ExprKind::Comprehension { elem, value, iter, cond, .. } => {
            names_in_expr(elem, names);
            names_in_expr(iter, names);
            for part in [value, cond].into_iter().flatten() {
                names_in_expr(part, names);
            }
        }
        ExprKind::Unary { expr, .. } => names_in_expr(expr, names),
        ExprKind::Binary { lhs, rhs, .. } => {
            names_in_expr(lhs, names);
            names_in_expr(rhs, names);
        }
        ExprKind::Cond { then, cond, otherwise } => {
            for part in [then, cond, otherwise] {
                names_in_expr(part, names);
            }
        }
        ExprKind::Else { value, default, .. } => {
            names_in_expr(value, names);
            names_in_expr(default, names);
        }
        ExprKind::Try { value, context } => {
            names_in_expr(value, names);
            if let Some(context) = context {
                names_in_expr(context, names);
            }
        }
        ExprKind::Call { callee, args } => {
            names_in_expr(callee, names);
            for arg in args {
                names_in_expr(&arg.value, names);
            }
        }
        ExprKind::Attr { object, .. } => names_in_expr(object, names),
        ExprKind::Index { object, index } => {
            names_in_expr(object, names);
            names_in_expr(index, names);
        }
        ExprKind::Slice { object, start, end } => {
            names_in_expr(object, names);
            for part in [start, end].into_iter().flatten() {
                names_in_expr(part, names);
            }
        }
        ExprKind::Lambda { body, .. } => names_in_expr(body, names),
        ExprKind::Match { subject, arms } => {
            names_in_expr(subject, names);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    names_in_expr(guard, names);
                }
                names_in_stmts(&arm.body, names);
            }
        }
        _ => {}
    }
}

fn names_in_stmts(body: &[Stmt], names: &mut BTreeSet<String>) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::Expr(expr)
            | StmtKind::Return(Some(expr))
            | StmtKind::Fail(expr)
            | StmtKind::Yield(expr) => {
                names_in_expr(expr, names);
            }
            StmtKind::Assign { target, value, .. } => {
                names_in_expr(target, names);
                names_in_expr(value, names);
            }
            StmtKind::If { branches, otherwise } => {
                for (cond, body) in branches {
                    names_in_expr(cond, names);
                    names_in_stmts(body, names);
                }
                if let Some(body) = otherwise {
                    names_in_stmts(body, names);
                }
            }
            StmtKind::While { cond, body } => {
                names_in_expr(cond, names);
                names_in_stmts(body, names);
            }
            StmtKind::For { iter, body, .. } => {
                names_in_expr(iter, names);
                names_in_stmts(body, names);
            }
            StmtKind::With { value, body, .. } => {
                names_in_expr(value, names);
                names_in_stmts(body, names);
            }
            StmtKind::Assert(expr) => names_in_expr(expr, names),
            StmtKind::Lend { value, otherwise, .. } => {
                names_in_expr(value, names);
                names_in_stmts(otherwise, names);
            }
            StmtKind::Def(def) => names_in_stmts(&def.body, names),
            StmtKind::OnFailure { cleanup, body, .. } => {
                names_in_stmts(cleanup, names);
                names_in_stmts(body, names);
            }
            StmtKind::Return(None) | StmtKind::Break | StmtKind::Continue | StmtKind::Pass => {}
        }
    }
}

/// A comparison with a list's room that what's promised of it settles: that it's at least some
/// number no bigger than its promised least. Any other is refused, as its answer would hang on
/// how the runtime grows a list.
fn room_compared(op: BinOp, left: &Value, right: &Value) -> Run<bool> {
    let settled = match (op, left, right) {
        (BinOp::GtEq, Value::Room(least), Value::Int(than))
        | (BinOp::LtEq, Value::Int(than), Value::Room(least)) => least >= than,
        (BinOp::Gt, Value::Room(least), Value::Int(than))
        | (BinOp::Lt, Value::Int(than), Value::Room(least)) => least > than,
        _ => false,
    };
    if settled { Ok(true) } else { unsupported(super::show::ROOM_UNPROMISED) }
}
