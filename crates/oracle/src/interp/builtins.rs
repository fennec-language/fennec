//! The builtin functions: `len`, `sum`, `sorted` and the rest, each modeled here on its own.

use std::cmp::Ordering;

use fennec_check::{Num, Type};
use fennec_syntax::{Expr, ExprKind, Span};

use super::calls::ArgVal;
use super::expr::{set_insert, sized};
use super::stream::Source;
use super::{Flow, Interp, MOST_ITEMS, Run, as_int, crash, past_budget, unsupported};
use crate::text;
use crate::value::{Cap, Held, Text, Value};

/// The arguments of a builtin call, by position and by name.
struct Given {
    positional: Vec<ArgVal>,
    named: Vec<(String, ArgVal)>,
    /// Where each argument by position is written, those not taken yet, or the call's place for
    /// each where that isn't known.
    spans: Vec<Span>,
    /// Where the argument [`Interp::first`] took last is written: a generator's second use stops
    /// there, as compiled code's does.
    /// Rests on: unpromised generator-second-use-stops-at-argument.
    taken: Span,
}

impl Given {
    fn of(given: Vec<ArgVal>, call: &Expr) -> Given {
        let mut positional = Vec::new();
        let mut named = Vec::new();
        for arg in given {
            match arg.name().map(str::to_owned) {
                Some(name) => named.push((name, arg)),
                None => positional.push(arg),
            }
        }
        let written: Vec<Span> = match &call.kind {
            ExprKind::Call { args, .. } => {
                args.iter().filter(|arg| arg.name.is_none()).map(|arg| arg.value.span).collect()
            }
            _ => Vec::new(),
        };
        let spans =
            if written.len() == positional.len() { written } else { vec![call.span; positional.len()] };
        Given { positional, named, spans, taken: call.span }
    }

    fn take_named(&mut self, name: &str) -> Option<ArgVal> {
        let at = self.named.iter().position(|(given, _)| given == name)?;
        Some(self.named.remove(at).1)
    }
}

impl Interp {
    #[expect(clippy::too_many_lines, reason = "one arm for each builtin")]
    pub(crate) fn builtin(&mut self, name: &str, given: Vec<ArgVal>, expr: &'static Expr) -> Run<Value> {
        let span = expr.span;
        if name.starts_with("std.json.") {
            return self.json_call(name, given, expr);
        }
        if name == "std.intrinsics.new_tag" {
            return Ok(Value::Int(i64::try_from(self.shared.new_tag()).unwrap_or(i64::MAX)));
        }
        if let Some(op) = name.strip_prefix("std.intrinsics.channel_") {
            return self.channel_intrinsic(op, given, span);
        }
        if let Some(intrinsic) = name.strip_prefix("std.intrinsics.")
            && WRITES_BYTES.contains(&intrinsic)
        {
            return self.write_bytes(intrinsic, given, span);
        }
        if name.starts_with("std.") {
            let mut args = Vec::with_capacity(given.len());
            for arg in given {
                if arg.name().is_some() {
                    return unsupported(format!("{name} with a named argument"));
                }
                args.push(self.arg_as_value(arg)?);
            }
            return super::library::call(name, &args, span);
        }
        let mut given = Given::of(given, expr);
        match name {
            "len" => {
                let value = self.one(&mut given, name)?;
                self.length(value, span).map(Value::Int)
            }
            "abs" => match self.one(&mut given, name)? {
                Value::Int(n) => n
                    .checked_abs()
                    .map_or_else(|| crash("this calculation overflows an int", span), |n| Ok(Value::Int(n))),
                Value::Float(x) => Ok(Value::Float(x.abs())),
                Value::F32(x) => Ok(Value::F32(x.abs())),
                Value::Sized(num, n) => sized(num, n.abs(), span),
                Value::Instance(instance) => match self.program.method(&instance.ty, "abs") {
                    Some(def) => {
                        let receiver = super::calls::Receiver::Value(Value::Instance(instance));
                        self.call_def(def, None, Some(receiver), Vec::new(), span)
                    }
                    None => unsupported(format!("`abs` of a {}", instance.ty)),
                },
                other => unsupported(format!("`abs` of a {}", other.kind())),
            },
            "str" => {
                let value = self.one(&mut given, name)?;
                self.display(&value).map(|shown| Value::Str(shown.into()))
            }
            "repr" => {
                let value = self.one(&mut given, name)?;
                self.repr(&value).map(|shown| Value::Str(shown.into()))
            }
            "int" | "i64" => match self.one(&mut given, name)? {
                Value::Int(n) => Ok(Value::Int(n)),
                Value::Bool(truth) => Ok(Value::Int(i64::from(truth))),
                Value::Float(x) => float_to_int(x, span).map(Value::Int),
                Value::F32(x) => float_to_int(f64::from(x), span).map(Value::Int),
                Value::Str(text) => parsed_int(&text, span),
                Value::Sized(_, n) => match i64::try_from(n) {
                    Ok(n) => Ok(Value::Int(n)),
                    // In compiled code's words, which say what an int holds.
                    // Rests on: unpromised runtime-stop-words.
                    Err(_) => crash(
                        format!("it doesn't fit in int, which holds {} to {}: {n}", i64::MIN, i64::MAX),
                        span,
                    ),
                },
                other => unsupported(format!("`int` of a {}", other.kind())),
            },
            "float" | "f64" => match self.one(&mut given, name)? {
                Value::Int(n) => Ok(Value::Float(text::int_as_float(n))),
                Value::Bool(truth) => Ok(Value::Float(f64::from(truth))),
                Value::Float(x) => Ok(Value::Float(x)),
                Value::F32(x) => Ok(Value::Float(f64::from(x))),
                Value::Str(text) => parsed_float(&text, span),
                Value::Sized(num, n) if !num.is_float() => Ok(Value::Float(super::expr::int128_as_float(n))),
                other => unsupported(format!("`float` of a {}", other.kind())),
            },
            // `f32(x)`: the nearest `f32`.
            "f32" => match self.one(&mut given, name)? {
                Value::Int(n) => Ok(Value::F32(super::expr::as_f32(text::int_as_float(n)))),
                // A finite float past an `f32`'s largest doesn't fit, as `u8(300)` doesn't. Rounding
                // is silent, and NaN and infinity convert as themselves.
                Value::Float(x) => match super::expr::as_f32(x) {
                    nearest if nearest.is_infinite() && x.is_finite() => {
                        crash(format!("{}{}", fennec_check::F32_DOESNT_FIT, text::float(x)), span)
                    }
                    nearest => Ok(Value::F32(nearest)),
                },
                Value::F32(x) => Ok(Value::F32(x)),
                Value::Sized(num, n) if !num.is_float() => Ok(Value::F32(int128_as_f32(n))),
                // std's `f32.parse`: text read straight to the nearest `f32`, rounded once.
                Value::Str(text) => match text.trim().parse::<f32>() {
                    Ok(x) => Ok(Value::F32(x)),
                    // Text that isn't one says so as `float`'s does, as `u8.parse` says `int`'s.
                    Err(_) => Err(not_a_number(&text, "a float", span)),
                },
                other => unsupported(format!("`f32` of a {}", other.kind())),
            },
            "i8" | "i16" | "i32" | "u8" | "u16" | "u32" | "u64" => {
                let Some(num) = Num::named(name) else { return unsupported(name.to_owned()) };
                match self.one(&mut given, name)? {
                    Value::Int(n) => fitting(num, i128::from(n), span),
                    Value::Sized(_, n) => fitting(num, n, span),
                    other => unsupported(format!("`{name}` of a {}", other.kind())),
                }
            }
            "range" => {
                let mut bounds = Vec::new();
                for arg in given.positional {
                    match self.arg_as_value(arg)? {
                        Value::Int(n) => bounds.push(n),
                        other => return unsupported(format!("`range` over a {}", other.kind())),
                    }
                }
                let (first, end, by) = match bounds.as_slice() {
                    [end] => (0, *end, 1),
                    [first, end] => (*first, *end, 1),
                    [first, end, by] => (*first, *end, *by),
                    _ => return unsupported("`range` with these arguments"),
                };
                range(first, end, by, span)
            }
            "enumerate" => {
                if !given.named.is_empty() {
                    return unsupported("`enumerate` with a named argument");
                }
                let over = Self::first(&mut given, name)?;
                if over.is_lazy() || self.gives_as_asked(expr) {
                    let source = self.source_of_arg(over, given.taken)?;
                    return Ok(Interp::stream_of(Source::Numbered(Box::new(source), 0), None));
                }
                let items = self.collect(over, given.taken)?;
                Ok(Value::List(
                    items
                        .into_iter()
                        .enumerate()
                        .map(|(at, item)| Value::Tuple(Held::new(vec![Value::Int(as_int(at)), item])))
                        .collect(),
                ))
            }
            "zip" => {
                let left = Self::first(&mut given, name)?;
                let left_at = given.taken;
                let right = Self::first(&mut given, name)?;
                // Compiled code starts `zip`'s second at the call, and its first where it's written.
                // Rests on: unpromised zip-and-enumerate-start-at-call.
                if left.is_lazy() || right.is_lazy() || self.gives_as_asked(expr) {
                    let left = self.source_of_arg(left, left_at)?;
                    let right = self.source_of_arg(right, span)?;
                    return Ok(Interp::stream_of(Source::Paired(Box::new(left), Box::new(right)), None));
                }
                let left = self.collect(left, left_at)?;
                let right = self.collect(right, span)?;
                Ok(Value::List(
                    left.into_iter().zip(right).map(|(a, b)| Value::Tuple(Held::new(vec![a, b]))).collect(),
                ))
            }
            "sorted" => {
                let over = Self::first(&mut given, name)?;
                let key = given.take_named("key").map(|key| self.arg_as_value(key)).transpose()?;
                let reverse =
                    match given.take_named("reverse").map(|arg| self.arg_as_value(arg)).transpose()? {
                        None => false,
                        Some(Value::Bool(reverse)) => reverse,
                        Some(_) => return unsupported("`sorted` with a `reverse` that isn't a bool"),
                    };
                let items = self.collect(over, given.taken)?;
                self.sorted(items, key.as_ref(), reverse, expr).map(|items| Value::List(Held::new(items)))
            }
            // Text turned around is text. Anything else a loop goes through gives a list of what the
            // loop would be given, a set, a tuple, a generator and a type's own `iter` too.
            "reversed" => match Self::first(&mut given, name)? {
                ArgVal::Value(_, Value::Str(text)) => Ok(Value::Str(text.chars().rev().collect())),
                over => {
                    let mut items = self.collect(over, given.taken)?;
                    items.reverse();
                    Ok(Value::List(Held::new(items)))
                }
            },
            "min" | "max" => self.extreme(name == "max", given, expr),
            "sum" => self.sum(given, expr),
            "any" | "all" => {
                let want = name == "any";
                let over = Self::first(&mut given, name)?;
                let mut found = !want;
                self.each_in(over, given.taken, &mut |_, item| match item {
                    Value::Bool(truth) if truth == want => {
                        found = want;
                        Ok(false)
                    }
                    Value::Bool(_) => Ok(true),
                    other => unsupported(format!("`any` or `all` over a {}", other.kind())),
                })?;
                Ok(Value::Bool(found))
            }
            // `parallel` where no loop or comprehension goes over it hands no rounds out.
            "list" | "parallel" => {
                let over = Self::first(&mut given, name)?;
                self.collect(over, given.taken).map(|items| Value::List(Held::new(items)))
            }
            "set" => {
                if given.positional.is_empty() {
                    return Ok(Value::Set(Held::new(Vec::new())));
                }
                let over = Self::first(&mut given, name)?;
                let mut set = Vec::new();
                for item in self.collect(over, given.taken)? {
                    set_insert(&mut set, item)?;
                }
                Ok(Value::Set(Held::new(set)))
            }
            "copy" => {
                let Value::Instance(mut instance) = self.one_keeping_named(&mut given, name)? else {
                    return unsupported("`copy` of something that isn't a struct");
                };
                for (field, arg) in std::mem::take(&mut given.named) {
                    let value = self.arg_as_value(arg)?;
                    match instance.field_mut(&field) {
                        Some(slot) => *slot = value,
                        None => return unsupported(format!("`copy` with the field `{field}`")),
                    }
                }
                self.ruled(instance.into_inner(), span)
            }
            "round" => {
                let value = Self::first(&mut given, name)?;
                let value = self.arg_as_value(value)?;
                let places = match given.positional.pop() {
                    Some(arg) => Some(self.arg_as_value(arg)?),
                    None => given.take_named("ndigits").map(|arg| self.arg_as_value(arg)).transpose()?,
                };
                match (value, places) {
                    (whole @ Value::Int(_), None) => Ok(whole),
                    (Value::Int(n), Some(Value::Int(places))) => {
                        Ok(Value::Float(round_places(text::int_as_float(n), places)))
                    }
                    (Value::Float(x), None) => float_to_int(x.round_ties_even(), span).map(Value::Int),
                    (Value::F32(x), None) => {
                        float_to_int(f64::from(x).round_ties_even(), span).map(Value::Int)
                    }
                    (Value::Float(x), Some(Value::Int(places))) => Ok(Value::Float(round_places(x, places))),
                    _ => unsupported("`round` of something that isn't a float"),
                }
            }
            // A core error, its one field its reason.
            "InvalidValue" | "ParseError" => {
                let message = match given.take_named("reason") {
                    Some(arg) => arg,
                    None => Self::first(&mut given, name)?,
                };
                let mut fields = match self.arg_as_value(message)? {
                    Value::Str(message) => vec![("reason".to_owned(), Value::Str(message))],
                    other => {
                        return unsupported(format!("`{name}` with a message that's a {}", other.kind()));
                    }
                };
                // A `ParseError` made in the program says where too, as std declares it.
                if name == "ParseError" {
                    for place in ["line", "column"] {
                        if let Some(arg) = given.take_named(place) {
                            fields.push((place.to_owned(), self.arg_as_value(arg)?));
                        }
                    }
                }
                Ok(Value::instance(name, None, fields))
            }
            // `bytes()`, empty, or `bytes(items)`: each item an int from 0 to 255, and any other
            // stops the program, as the runtime's does.
            "bytes" => match given.positional.pop() {
                None => Ok(Value::Bytes(Vec::new())),
                Some(arg) => match self.arg_as_value(arg)? {
                    Value::List(items) => {
                        let mut data = Vec::with_capacity(items.len());
                        for item in items {
                            match item {
                                Value::Int(n) => match u8::try_from(n) {
                                    Ok(byte) => data.push(byte),
                                    Err(_) => {
                                        return crash(
                                            format!("a byte is an int from 0 to 255, not {n}"),
                                            span,
                                        );
                                    }
                                },
                                other => {
                                    return unsupported(format!("`bytes` of a list of {}", other.kind()));
                                }
                            }
                        }
                        Ok(Value::Bytes(data))
                    }
                    other => unsupported(format!("`bytes` of a {}", other.kind())),
                },
            },
            other => unsupported(format!("the builtin `{other}`")),
        }
    }

    /// The one argument a builtin takes, as a value.
    fn one(&mut self, given: &mut Given, name: &str) -> Run<Value> {
        if given.positional.len() != 1 || !given.named.is_empty() {
            return unsupported(format!("`{name}` with these arguments"));
        }
        self.one_keeping_named(given, name)
    }

    fn one_keeping_named(&mut self, given: &mut Given, name: &str) -> Run<Value> {
        let arg = Self::first(given, name)?;
        self.arg_as_value(arg)
    }

    /// The first argument by position.
    fn first(given: &mut Given, name: &str) -> Run<ArgVal> {
        if given.positional.is_empty() {
            return unsupported(format!("`{name}` with no argument"));
        }
        if !given.spans.is_empty() {
            given.taken = given.spans.remove(0);
        }
        Ok(given.positional.remove(0))
    }

    /// How many items something holds, as `len` says.
    pub(crate) fn length(&mut self, value: Value, span: Span) -> Run<i64> {
        Ok(as_int(match value {
            Value::Str(text) => text.char_count(),
            Value::Bytes(data) => data.len(),
            Value::List(items) | Value::Tuple(items) | Value::Set(items) => items.len(),
            Value::Dict(pairs) => pairs.len(),
            Value::Table(table) => table.len(),
            Value::Cap(Cap::Args(given)) => given.len(),
            Value::Instance(instance) => match self.program.method(&instance.ty, "len") {
                Some(def) => {
                    let receiver = super::calls::Receiver::Value(Value::Instance(instance));
                    return match self.call_def(def, None, Some(receiver), Vec::new(), span)? {
                        Value::Int(n) => Ok(n),
                        _ => unsupported("a `def len` that doesn't give an int"),
                    };
                }
                None => return unsupported(format!("`len` of a {}", instance.ty)),
            },
            other => return unsupported(format!("`len` of a {}", other.kind())),
        }))
    }

    /// Runs `each` on each item an argument goes over, until it says to stop.
    fn each_in(
        &mut self,
        arg: ArgVal,
        span: Span,
        each: &mut dyn FnMut(&mut Interp, Value) -> Run<bool>,
    ) -> Run<()> {
        if let ArgVal::Lazy(_, expr) = arg {
            let ExprKind::Comprehension { elem, names, iter, cond, .. } = &expr.kind else {
                return unsupported("a generator that isn't one");
            };
            return self.each_of(elem, names, iter, cond.as_deref(), each);
        }
        let over = self.arg_as_value(arg)?;
        let mut items = self.items_of(over, span)?;
        while let Some(item) = self.next_item(&mut items)? {
            if !each(self, item)? {
                break;
            }
        }
        Ok(())
    }

    /// Every item an argument goes over.
    pub(crate) fn collect(&mut self, arg: ArgVal, span: Span) -> Run<Vec<Value>> {
        let mut all = Vec::new();
        self.each_in(arg, span, &mut |_, item| {
            all.push(item);
            if all.len() > MOST_ITEMS {
                return past_budget("ran too long: too many items");
            }
            Ok(true)
        })?;
        Ok(all)
    }

    /// Whether an `enumerate` or a `zip` asks for items as the loop it's in does, one at a time. In
    /// a loop, one over a type with an `iter` of its own does, and elsewhere it gives a list.
    fn gives_as_asked(&self, expr: &Expr) -> bool {
        matches!(self.program.type_at(expr.span), Some(Type::Iterator(..)))
    }

    /// Where `enumerate` or `zip` reads an argument's items from, as they're asked for.
    fn source_of_arg(&mut self, arg: ArgVal, span: Span) -> Run<Source> {
        let value = match arg {
            ArgVal::Lazy(_, expr) => self.generator_of(expr)?,
            other => self.arg_as_value(other)?,
        };
        self.source_of(value, span)
    }

    /// Sorted, steadily: items that order the same keep their order, the other way round too.
    pub(crate) fn sorted(
        &mut self,
        items: Vec<Value>,
        key: Option<&Value>,
        reverse: bool,
        expr: &'static Expr,
    ) -> Run<Vec<Value>> {
        let mut keyed = Vec::with_capacity(items.len());
        for item in items {
            let by = match key {
                Some(key) => self.call_value(key, vec![item.clone()], expr)?,
                None => item.clone(),
            };
            keyed.push((by, item));
        }
        let sorted = self.merge_sort(keyed, reverse)?;
        Ok(sorted.into_iter().map(|(_, item)| item).collect())
    }

    /// A merge sort, which never puts an item before an equal one that came before it.
    pub(crate) fn merge_sort(
        &mut self,
        items: Vec<(Value, Value)>,
        reverse: bool,
    ) -> Run<Vec<(Value, Value)>> {
        if items.len() <= 1 {
            return Ok(items);
        }
        let mut left = items;
        let right = left.split_off(left.len() / 2);
        let left = self.merge_sort(left, reverse)?;
        let right = self.merge_sort(right, reverse)?;
        let mut merged = Vec::with_capacity(left.len() + right.len());
        let mut left = left.into_iter().peekable();
        let mut right = right.into_iter().peekable();
        loop {
            let take_right = match (left.peek(), right.peek()) {
                (Some((a, _)), Some((b, _))) => {
                    let order = self.compare(a, b)?;
                    if reverse { order == Ordering::Less } else { order == Ordering::Greater }
                }
                (Some(_), None) => false,
                (None, Some(_)) => true,
                (None, None) => break,
            };
            let next = if take_right { right.next() } else { left.next() };
            merged.extend(next);
        }
        Ok(merged)
    }

    /// `min` or `max`: of an argument's items, or of several arguments, by `key=` if given. The
    /// first of equal ones wins.
    fn extreme(&mut self, most: bool, mut given: Given, expr: &'static Expr) -> Run<Value> {
        let key = given.take_named("key").map(|key| self.arg_as_value(key)).transpose()?;
        if !given.named.is_empty() {
            return unsupported("`min` or `max` with a named argument");
        }
        let items = if given.positional.len() == 1 {
            let over = Self::first(&mut given, "max")?;
            self.collect(over, given.taken)?
        } else {
            let mut items = Vec::new();
            for arg in given.positional {
                items.push(self.arg_as_value(arg)?);
            }
            items
        };
        let mut best: Option<(Value, Value)> = None;
        for item in items {
            let by = match &key {
                Some(key) => self.call_value(key, vec![item.clone()], expr)?,
                None => item.clone(),
            };
            let better = match &best {
                None => true,
                Some((held, _)) => {
                    let order = self.compare(&by, held)?;
                    if most { order == Ordering::Greater } else { order == Ordering::Less }
                }
            };
            if better {
                best = Some((by, item));
            }
        }
        match best {
            Some((_, item)) => Ok(item),
            None => crash(format!("`{}` of an empty list", if most { "max" } else { "min" }), expr.span),
        }
    }

    /// `sum`: ints added one at a time and checked, sized numbers in their size, and floats into
    /// eight running totals, item `at` into total `at % 8`, added pairwise at the end, as native
    /// code adds them.
    fn sum(&mut self, mut given: Given, expr: &'static Expr) -> Run<Value> {
        let over = Self::first(&mut given, "sum")?;
        let start = match given.positional.pop() {
            Some(start) => Some(self.arg_as_value(start)?),
            None => given.take_named("start").map(|start| self.arg_as_value(start)).transpose()?,
        };
        if let ArgVal::Lazy(_, generator) = &over
            && let ExprKind::Comprehension { iter, .. } = &generator.kind
            && let Some(call) = self.parallel_call(iter)?
        {
            return self.parallel_sum(generator, call, start, expr);
        }
        // Compiled code adds these in ranges of its own, which floats round apart.
        // Rests on: float-sum-over-parallel-may.
        if matches!(self.program.type_at(expr.span), Some(Type::Float))
            && let ExprKind::Call { args, .. } = &expr.kind
            && let Some(summed) = args.first()
        {
            let iter = match &summed.value.kind {
                ExprKind::Comprehension { iter, .. } => iter,
                _ => &summed.value,
            };
            if self.parallel_call(iter)?.is_some() {
                return unsupported("a float `sum` of a list made over `parallel`");
            }
        }
        self.summed(over, start, expr, given.taken)
    }

    /// The items of `over`, written at `written`, added up from `start`, in order, as `sum` adds them.
    pub(crate) fn summed(
        &mut self,
        over: ArgVal,
        start: Option<Value>,
        expr: &'static Expr,
        written: Span,
    ) -> Run<Value> {
        let floats = match self.program.type_at(expr.span) {
            Some(Type::Float) => true,
            Some(Type::Sized(num)) if num.is_float() => return unsupported("f32"),
            Some(Type::Int | Type::Sized(_)) => false,
            // Anything else is added with its `+`, from the start it's given.
            _ if start.is_some() => false,
            _ => return unsupported("`sum` of something other than numbers, with no start"),
        };
        let span = expr.span;
        if floats {
            let mut lanes = [0.0_f64; 8];
            let mut at = 0_usize;
            self.each_in(over, written, &mut |_, item| match item {
                Value::Float(x) => {
                    if let Some(lane) = lanes.get_mut(at % 8) {
                        *lane += x;
                    }
                    at += 1;
                    Ok(true)
                }
                other => unsupported(format!("`sum` of a {} among floats", other.kind())),
            })?;
            for (into, from) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (4, 6), (0, 4)] {
                let added = lanes.get(from).copied().unwrap_or(0.0);
                if let Some(lane) = lanes.get_mut(into) {
                    *lane += added;
                }
            }
            let start = match start {
                None => 0.0,
                Some(Value::Float(x)) => x,
                Some(_) => return unsupported("`sum` of floats from something else"),
            };
            return Ok(Value::Float(start + lanes.first().copied().unwrap_or(0.0)));
        }
        let mut total = start;
        self.each_in(over, written, &mut |interp, item| {
            total = Some(match total.take() {
                None => item,
                Some(so_far) => interp.binary_values(fennec_syntax::BinOp::Add, so_far, item, span)?,
            });
            Ok(true)
        })?;
        match (total, self.program.type_at(expr.span)) {
            (Some(total), _) => Ok(total),
            (None, Some(Type::Sized(num))) => Ok(Value::Sized(*num, 0)),
            (None, _) => Ok(Value::Int(0)),
        }
    }
}

impl ArgVal {
    /// Whether an argument's items are made as they're asked for.
    fn is_lazy(&self) -> bool {
        match self {
            ArgVal::Lazy(..) => true,
            ArgVal::Value(_, value) | ArgVal::Optional(_, value, _) => Interp::is_stream(value),
            ArgVal::Ref(..) => false,
        }
    }
}

/// `range(first, end, by)`, as a list.
fn range(first: i64, end: i64, by: i64, span: Span) -> Run<Value> {
    if by == 0 {
        return crash("`range` can't step by 0", span);
    }
    let count = if by > 0 {
        (i128::from(end) - i128::from(first) + i128::from(by) - 1) / i128::from(by)
    } else {
        (i128::from(first) - i128::from(end) - i128::from(by) - 1) / -i128::from(by)
    };
    let count = usize::try_from(count.max(0)).unwrap_or(usize::MAX);
    if count > MOST_ITEMS {
        return past_budget("ran too long: a range too long");
    }
    let mut items = Vec::with_capacity(count);
    let mut at = i128::from(first);
    for _ in 0..count {
        items.push(Value::Int(i64::try_from(at).unwrap_or(0)));
        at += i128::from(by);
    }
    Ok(Value::List(Held::new(items)))
}

/// A sized number made from another, which has to fit: one that doesn't is a bug.
fn fitting(num: Num, n: i128, span: Span) -> Run<Value> {
    let Some((least, most)) = num.range() else { return unsupported("f32") };
    if (least..=most).contains(&n) {
        Ok(Value::Sized(num, n))
    } else {
        // In compiled code's words, which say what the size holds.
        // Rests on: unpromised runtime-stop-words.
        crash(format!("it doesn't fit in {}, which holds {least} to {most}: {n}", num.name()), span)
    }
}

/// A sized int as the nearest `f32`, rounded once from its exact value.
#[expect(clippy::cast_precision_loss, reason = "an f32 is the nearest one, as the language says")]
fn int128_as_f32(n: i128) -> f32 {
    n as f32
}

/// A float's whole part as an int, which has to be one.
#[expect(clippy::cast_possible_truncation, reason = "the float is checked to be inside an int's range first")]
pub(crate) fn float_to_int(x: f64, span: Span) -> Run<i64> {
    let whole = x.trunc();
    if !whole.is_finite() || whole < -9_223_372_036_854_775_808.0 || whole >= 9_223_372_036_854_775_808.0 {
        return crash("can't turn a float into an int", span);
    }
    Ok(whole as i64)
}

/// `int(text)`: the int it writes, with the whitespace around it ignored, or an `InvalidValue`.
fn parsed_int(text: &str, span: Span) -> Run<Value> {
    match text.trim().parse::<i64>() {
        Ok(n) => Ok(Value::Int(n)),
        Err(_) => Err(not_a_number(text, "an int", span)),
    }
}

fn parsed_float(text: &str, span: Span) -> Run<Value> {
    match text.trim().parse::<f64>() {
        Ok(x) => Ok(Value::Float(x)),
        Err(_) => Err(not_a_number(text, "a float", span)),
    }
}

/// The `InvalidValue` text that isn't a number fails with, quoting text from outside whole or,
/// past 40 characters, its first 20.
pub(crate) fn not_a_number(input: &str, what: &str, span: Span) -> Flow {
    let length = input.chars().count();
    let quoted = if length <= 40 {
        text::quoted(input)
    } else {
        let start: String = input.chars().take(20).collect();
        let mut count = length.to_string();
        let mut grouped = String::new();
        while count.len() > 3 {
            let tail = count.split_off(count.len() - 3);
            grouped = format!(",{tail}{grouped}");
        }
        format!("\"{}…\" ({count}{grouped} characters)", start.escape_debug())
    };
    invalid(format!("{quoted} isn't {what}"), span)
}

/// A failure with an `InvalidValue` saying `message`.
pub(crate) fn invalid(message: String, span: Span) -> Flow {
    let error =
        Value::instance("InvalidValue", None, vec![("reason".to_owned(), Value::Str(Text::from(message)))]);
    Flow::Fail(error, span)
}

/// The powers of ten a float holds exactly, ten to 0 up to ten to 22, written out as the runtime
/// has them: `powi`'s precision is left to the platform.
const EXACT_TENS: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18,
    1e19, 1e20, 1e21, 1e22,
];

/// `round(x, places)`, by the number `x` really is, as the runtime rounds it.
fn round_places(x: f64, places: i64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    if places < 0 {
        return round_to_tens(x, places);
    }
    if places > 1100 {
        return x;
    }
    if let Some(scale) = usize::try_from(places).ok().and_then(|places| EXACT_TENS.get(places)).copied() {
        let scaled = x * scale;
        if scaled.abs() < 4_503_599_627_370_496.0 && (scaled.fract().abs() - 0.5).abs() > 1e-6 {
            return scaled.round_ties_even() / scale;
        }
    }
    let digits = usize::try_from(places).unwrap_or(0);
    format!("{x:.digits$}").parse().unwrap_or(x)
}

/// `round(x, places)` for a negative `places`, worked on the digits `x` really has, a character at
/// a time: the last `-places` go, and what's left goes up past half of them, or at half when it's odd.
fn round_to_tens(x: f64, places: i64) -> f64 {
    let digits = format!("{:.0}", x.abs().trunc());
    let cut = usize::try_from(places.unsigned_abs()).unwrap_or(usize::MAX);
    let Some(keep) = digits.len().checked_sub(cut) else {
        return 0.0_f64.copysign(x);
    };
    let (kept, gone) = digits.split_at(keep);
    let more = gone.bytes().skip(1).any(|digit| digit != b'0') || x.fract() != 0.0;
    let odd = kept.bytes().last().is_some_and(|digit| digit % 2 == 1);
    let up = match gone.bytes().next() {
        Some(b'5') => more || odd,
        Some(digit) => digit > b'5',
        None => false,
    };
    let mut kept: Vec<u8> = std::iter::once(b'0').chain(kept.bytes()).collect();
    if up {
        for digit in kept.iter_mut().rev() {
            if *digit == b'9' {
                *digit = b'0';
            } else {
                *digit += 1;
                break;
            }
        }
    }
    let text = String::from_utf8_lossy(&kept).into_owned() + &"0".repeat(cut);
    text.parse().unwrap_or(x).copysign(x)
}

/// `n` as `bytes_push_varint` writes it: as unsigned, 7 bits a byte, low first, with the top bit
/// of each saying more come.
fn varint(n: i64) -> Vec<u8> {
    let mut rest = u64::from_le_bytes(n.to_le_bytes());
    let mut out = Vec::new();
    while rest >= 128 {
        out.push(u8::try_from(rest & 127).unwrap_or(0) | 128);
        rest >>= 7;
    }
    out.push(u8::try_from(rest).unwrap_or(0));
    out
}

/// The intrinsics that write into a byte builder the standard library's own code holds, through
/// a `ref`: each as `intrinsics.fen` says it works.
const WRITES_BYTES: [&str; 6] = [
    "bytes_push",
    "bytes_push_word",
    "bytes_push_varint",
    "bytes_push_text",
    "bytes_push_bytes",
    "bytes_set",
];

impl Interp {
    /// One of `WRITES_BYTES`, on the builder its first argument is the place of.
    fn write_bytes(&mut self, intrinsic: &str, given: Vec<ArgVal>, span: Span) -> Run<Value> {
        let mut given = given.into_iter();
        let Some(ArgVal::Ref(_, place)) = given.next() else {
            return unsupported(format!("`{intrinsic}` on something that isn't a place"));
        };
        let mut args = Vec::new();
        for arg in given {
            args.push(self.arg_as_value(arg)?);
        }
        // What's written, worked out before the builder is reached.
        let byte = |value: &Value| match value {
            Value::Int(n) => u8::try_from(*n).ok(),
            _ => None,
        };
        let more: Vec<u8> = match (intrinsic, args.as_slice()) {
            ("bytes_push", [value]) => match byte(value) {
                Some(byte) => vec![byte],
                None => return unsupported("`bytes_push` of something other than a byte"),
            },
            ("bytes_push_word", [Value::Int(bits)]) => bits.to_le_bytes().to_vec(),
            ("bytes_push_varint", [Value::Int(n)]) => varint(*n),
            ("bytes_push_text", [Value::Str(text)]) => text.as_bytes().to_vec(),
            ("bytes_push_bytes", [Value::Bytes(data)]) => data.clone(),
            ("bytes_set", [Value::Int(at), value]) => {
                let (Ok(at), Some(byte)) = (usize::try_from(*at), byte(value)) else {
                    return unsupported("`bytes_set` of a place or a byte out of range");
                };
                return self.change_place(&place, span, false, |held| match held {
                    Value::Bytes(data) if at < data.len() => {
                        if let Some(slot) = data.get_mut(at) {
                            *slot = byte;
                        }
                        Ok(Value::Unit)
                    }
                    _ => unsupported("`bytes_set` past a builder's end"),
                });
            }
            _ => return unsupported(format!("`{intrinsic}` given what it doesn't take")),
        };
        self.change_place(&place, span, false, |held| match held {
            Value::Bytes(data) => {
                data.extend(more);
                Ok(Value::Unit)
            }
            other => unsupported(format!("`{intrinsic}` on a {}", other.kind())),
        })
    }
}
