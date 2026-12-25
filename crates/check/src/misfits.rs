//! What a value is told where its type never goes, whatever takes it: a value of a union where only
//! one of its types goes, as `count + 1` for a `count` that's an `int | str`, is told to ask which
//! it holds first, and a function where what it gives goes, as `total + 1` for a `def total()`, to be
//! called. What each place that takes a value says is for another value, as "convert one side", which
//! neither can be, so it's said here once, for all of them.

use crate::checker::Checker;
use crate::types::{Type, a};
use fennec_syntax::{Diagnostic, Expr, ExprKind, Span};

/// What to say in place of a problem's own help, with the change that does it.
struct Said {
    help: String,
    call: Option<(String, Span)>,
}

impl Checker {
    /// Says how to use each union and each function that `diagnostics` find where another value goes.
    pub(crate) fn say_what_misfits_take(&mut self) {
        for at in 0..self.diagnostics.len() {
            let Some(found) = self.diagnostics.get(at) else { continue };
            if found.span.in_prelude() || !another_type_goes(found) {
                continue;
            }
            let said = self.typed.iter().find_map(|(key, body)| {
                let (from, to) = ((found.span.start, 0), (found.span.end, u32::MAX));
                if !body.exprs.range(from..=to).any(|((_, end), _)| *end <= found.span.end) {
                    return None;
                }
                let def = &self.program.functions.get(key)?.def;
                let mut said = None;
                fennec_syntax::read::in_function(def, &mut |expr: &Expr| {
                    let inside = found.span.start <= expr.span.start && expr.span.end <= found.span.end;
                    if !inside || said.is_some() {
                        return;
                    }
                    let ty = body.exprs.get(&(expr.span.start, expr.span.end));
                    said = ty.and_then(|ty| self.misfit(found, expr, &self.settled(ty)));
                });
                said
            });
            if let (Some(said), Some(found)) = (said, self.diagnostics.get_mut(at)) {
                found.help = Some(said.help);
                found.hint = None;
                if let Some((says, end)) = said.call {
                    *found = found.clone().with_hint(says, end, "()");
                }
            }
        }
    }

    /// What `value`, a union or a function of type `ty`, is told, if it's what `found` is of.
    fn misfit(&self, found: &Diagnostic, value: &Expr, ty: &Type) -> Option<Said> {
        let takes = match ty {
            Type::Union(members) => {
                let said = a(ty);
                // `"a" + given` is shown as an f-string, which takes a union as it is.
                return (found.hint.is_none() && found.message.contains(&said))
                    .then(|| asked_for(&found.message, &said, members, value))
                    .flatten()
                    .map(|help| Said { help, call: None });
            }
            Type::Function(key) => {
                let params = &self.program.functions.get(key)?.def.params;
                params
                    .iter()
                    .filter(|param| param.default.is_none())
                    .map(|param| param.name.clone())
                    .collect()
            }
            Type::Arrow(params, _) => params.iter().map(|_| "...".to_owned()).take(1).collect::<Vec<_>>(),
            _ => return None,
        };
        // A function where another kind of function goes isn't one to call.
        if !of_one_function(&found.message) || matches!(value.kind, ExprKind::Lambda { .. }) {
            return None;
        }
        let name = fennec_syntax::short_text(value)?;
        let called = format!("{name}({})", takes.join(", "));
        let end = Span { start: value.span.end, end: value.span.end };
        Some(Said {
            help: format!("`{name}` is a function: call it, as `{called}`"),
            call: takes.is_empty().then(|| (format!("write `{called}`"), end)),
        })
    }
}

/// Whether a problem is of a value whose type doesn't go where it is.
fn another_type_goes(found: &Diagnostic) -> bool {
    let starts = [
        "can't use `",
        "can't order ",
        "can't loop over ",
        "can't negate ",
        "can't look for ",
        "can't unpack ",
        "a function has no ",
        "a function can't be ",
    ];
    let holds = [
        ", but this is ",
        " must be an int, not ",
        " converts a number, not ",
        " can't be indexed",
        " is given a () -> ",
        " and a () -> ",
        " give a () -> ",
    ];
    found.fixes.is_empty()
        && !found.message.contains(" needs a result, ")
        && (starts.iter().any(|start| found.message.starts_with(start))
            || holds.iter().any(|part| found.message.contains(part)))
}

/// Whether a message names one function, by its kind or by its type.
fn of_one_function(message: &str) -> bool {
    message.matches("a function").count() + message.matches("-> ").count() == 1
}

/// How to ask whether `value`, a union of `members` that `message` calls `said`, holds the one that
/// goes where it is. None if none of them does.
fn asked_for(message: &str, said: &str, members: &[Type], value: &Expr) -> Option<String> {
    let rest = unquoted(&message.replacen(said, "", 1));
    let ask = |member: &Type| crate::expr::named_first(value, &member.to_string());
    if rest.contains(said) {
        return members.first().map(|member| format!("it's one of these at a time: {}", ask(member)));
    }
    let number = |ty: &Type| matches!(ty, Type::Int | Type::Float | Type::Sized(_));
    let many = |ty: &Type| matches!(ty, Type::List(_) | Type::Dict(..) | Type::Set(_) | Type::Str);
    let words: Vec<&str> = rest.split(|letter: char| !letter.is_alphanumeric() && letter != '_').collect();
    let named = |ty: &Type| {
        let whole = ty.to_string();
        words.contains(&whole.split('[').next().unwrap_or(&whole))
    };
    let holds = |any: &[&str]| any.iter().any(|word| words.contains(word));
    let member = members.iter().find(|member| named(member)).or_else(|| {
        if holds(&["number", "negate", "int", "ints", "float"]) {
            members.iter().find(|member| number(member))
        } else if holds(&["loop", "collection", "indexed"]) {
            members.iter().find(|member| many(member))
        } else if holds(&["unpack"]) {
            members.iter().find(|member| matches!(member, Type::Tuple(_)))
        } else if holds(&["struct"]) {
            members.iter().find(|member| matches!(member, Type::Named(_) | Type::Generic(..)))
        } else {
            None
        }
    })?;
    Some(format!("only {} goes here: {}", a(member), ask(member)))
}

/// A message without what's in backticks, whose words are the program's.
fn unquoted(message: &str) -> String {
    message.split('`').step_by(2).collect::<Vec<_>>().join(" ")
}
