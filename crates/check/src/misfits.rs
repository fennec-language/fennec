//! What a value is told where its type never goes, whatever takes it: a value of a union where only
//! one of its types goes, as `count + 1` for a `count` that's an `int | str`, is told to ask which
//! it holds first, and a function where what it gives goes, as `total + 1` for a `def total()`, to be
//! called. A `shared` value is reached inside a `lock` wherever it goes. What each place that takes a value says is for another value, as "convert one side", which
//! neither can be, so it's said here once, for all of them.

use std::collections::HashSet;

use crate::checker::Checker;
use crate::types::{Type, a};
use fennec_syntax::{Diagnostic, Expr, ExprKind, Span};

/// What to say in place of a problem's own help, with the change that does it.
struct Said {
    /// What to say in place of the problem itself, and where it is.
    problem: Option<(String, Span)>,
    help: String,
    call: Option<(String, Span)>,
}

impl Checker {
    /// Says how to use each union and each function that `diagnostics` find where another value goes.
    pub(crate) fn say_what_misfits_take(&mut self) {
        for at in 0..self.diagnostics.len() {
            let Some(found) = self.diagnostics.get(at) else { continue };
            if found.span.in_prelude() || !(another_type_goes(found) || a_shared_one(found)) {
                continue;
            }
            let said = self.typed.iter().find_map(|(key, body)| {
                let (from, to) = ((found.span.start, 0), (found.span.end, u32::MAX));
                if !body.exprs.range(from..=to).any(|((_, end), _)| *end <= found.span.end) {
                    return None;
                }
                let def = &self.program.functions.get(key)?.def;
                // The one the others are inside: `held` in `twice(count) + held`, over what's given
                // to a call beside it.
                let mut told: Vec<(Span, Said)> = Vec::new();
                let mut inside: Vec<Span> = Vec::new();
                fennec_syntax::read::in_function(def, &mut |expr: &Expr| {
                    if expr.span.start < found.span.start || found.span.end < expr.span.end {
                        return;
                    }
                    inside.push(expr.span);
                    let ty = body.exprs.get(&(expr.span.start, expr.span.end));
                    if let Some(said) = ty.and_then(|ty| self.misfit(found, expr, &self.settled(ty))) {
                        told.push((expr.span, said));
                    }
                });
                let around = |span: Span| {
                    inside.iter().filter(|outer| outer.start <= span.start && span.end <= outer.end).count()
                };
                told.into_iter().min_by_key(|(span, _)| around(*span)).map(|(_, said)| said)
            });
            if let (Some(said), Some(found)) = (said, self.diagnostics.get_mut(at)) {
                if let Some((message, span)) = said.problem {
                    found.message = message;
                    found.span = span;
                }
                found.help = Some(said.help);
                found.hint = None;
                if let Some((says, end)) = said.call {
                    *found = found.clone().with_hint(says, end, "()");
                }
            }
        }
        // One changed outside its `lock`, as `add(ref total, 1)`, is told that, not of reading it too.
        let changed: HashSet<Span> =
            self.diagnostics.iter().filter(|found| told_changed(found)).map(|found| found.span).collect();
        self.diagnostics.retain(|found| told_changed(found) || !changed.contains(&found.span));
    }

    /// What `value`, a union or a function of type `ty`, is told, if it's what `found` is of.
    fn misfit(&self, found: &Diagnostic, value: &Expr, ty: &Type) -> Option<Said> {
        if a_shared_one(found) {
            return crate::lock::held(ty).map(|_| {
                let (message, help) = crate::lock::reached(value);
                Said { problem: Some((message, value.span)), help, call: None }
            });
        }
        let takes = match ty {
            Type::Union(members) => {
                let said = a(ty);
                // `"a" + given` is shown as an f-string, which takes a union as it is.
                return (found.hint.is_none() && found.message.contains(&said))
                    .then(|| asked_for(&found.message, &said, members, value))
                    .flatten()
                    .map(|help| Said { problem: None, help, call: None });
            }
            Type::Generic(name, _)
                if name == "Secret" && names_kind(&found.message.replace('`', ""), name) =>
            {
                let name = crate::loops::shown_place(value);
                let help = format!(
                    "write `{name}.expose_secret()` for what the `Secret` holds, where you mean to read it"
                );
                return Some(Said { problem: None, help, call: None });
            }
            Type::Param(name) if !asks_for_an_interface(found) => {
                let name = fennec_syntax::rename::shown_param(name);
                return names_kind(&found.message, name).then(|| {
                    let help = any_type(name, &found.message, value);
                    Said { problem: None, help, call: None }
                });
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
            problem: None,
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
        "the two sides of this ",
        " is given a",
        " takes a number, but",
        " can't be ordered",
        "this is always ",
    ];
    found.fixes.is_empty()
        && !found.message.contains(" needs a result, ")
        && (starts.iter().any(|start| found.message.starts_with(start))
            || holds.iter().any(|part| found.message.contains(part)))
}

/// Whether a problem is of a `shared` value where what it holds goes, or any other value. `"a" + word`
/// is shown as an f-string, which reads one as it is.
fn a_shared_one(found: &Diagnostic) -> bool {
    let message = &found.message;
    let wanted = message.split(", but this is ").next().filter(|wanted| wanted.len() < message.len());
    let quoted = ["`shared` can't be indexed", "`shared` has no field called "];
    found.hint.is_none()
        && found.fixes.is_empty()
        && !message.contains(" already, so ")
        && !wanted.is_some_and(|wanted| unquoted(wanted).contains("shared"))
        && (unquoted(message).contains("shared")
            || quoted.iter().any(|start| message.starts_with(start))
            || message.contains("`shared ") && message.contains(" can't be ordered"))
}

/// Whether a message is of a value of the type `name`, a `Secret` or a type parameter, by itself or
/// in another, and isn't of one that should be.
fn names_kind(message: &str, name: &str) -> bool {
    let names = |text: &str| {
        text.split(|letter: char| !letter.is_alphanumeric() && letter != '_').any(|word| word == name)
    };
    match message.split_once(", but this is ") {
        Some((wanted, found)) => names(found) && !names(&unquoted(wanted)),
        None => names(&unquoted(message)),
    }
}

/// Whether a problem of a type parameter's value has what to write already: an interface to bind it
/// to, or an f-string.
fn asks_for_an_interface(found: &Diagnostic) -> bool {
    found.hint.is_some() || found.help.as_ref().is_some_and(|help| help.contains("an `interface "))
}

/// What to do with `value`, of the type parameter `name`, where only some types go: `message` says
/// which.
fn any_type(name: &str, message: &str, value: &Expr) -> String {
    let wanted = message.split_once(" should be ").and_then(|(_, rest)| rest.split_once(", but this is "));
    let goes = match wanted {
        Some((wanted, _)) => wanted.split_once(' ').map_or(wanted, |(_, ty)| ty).to_owned(),
        None if message.contains(" needs a bool, ") => "bool".to_owned(),
        None if ["loop over", "a collection", "be indexed", "unpack"]
            .iter()
            .any(|it| message.contains(it)) =>
        {
            format!("list[{name}]")
        }
        None => "int".to_owned(),
    };
    let shown = match &value.kind {
        ExprKind::Name(held) => format!("{held}: {goes}"),
        _ => goes,
    };
    format!("`{name}` could be any type: where only some go, write the one it has to be, as `{shown}`")
}

/// Whether a message names one function, by its kind or by its type.
fn of_one_function(message: &str) -> bool {
    message.matches("a function").count() + message.matches("-> ").count() == 1
}

/// How to ask whether `value`, a union of `members` that `message` calls `said`, holds the one that
/// goes where it is. None if none of them does.
fn asked_for(message: &str, said: &str, members: &[Type], value: &Expr) -> Option<String> {
    let rest = unquoted(&message.replacen(said, "", 1));
    let ask = |member: &Type| crate::expr::named_first(value, &[member.to_string()], true);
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
    // Where another union goes, any of what it's made of does: what's left once the rest are ruled out.
    let wants_a_union = rest.split_once(" should be ").is_some_and(|(_, wanted)| wanted.contains(" | "));
    let (go, others): (Vec<&Type>, Vec<&Type>) = members.iter().partition(|member| named(member));
    if wants_a_union && go.len() > 1 && !others.is_empty() {
        let go: Vec<String> = go.into_iter().map(a).collect();
        let others: Vec<String> = others.into_iter().map(ToString::to_string).collect();
        if others.iter().any(|other| other.contains('[')) {
            return Some(format!("only {} goes here: use a `match`, with a case for each", go.join(" or ")));
        }
        return Some(format!(
            "only {} goes here: {}",
            go.join(" or "),
            crate::expr::named_first(value, &others, false)
        ));
    }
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

/// Whether `found` says that a `shared` value is changed outside a `lock`.
fn told_changed(found: &Diagnostic) -> bool {
    found.message.ends_with("is `shared`, so it's changed inside a `lock`")
}
