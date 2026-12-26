//! Diagnostics the checker shares among its passes, so a mistake reads the same wherever it's
//! caught.

use fennec_syntax::format::{MOST_WIDE, Width};
use fennec_syntax::{BinOp, Case, Diagnostic, ExprKind, Kind, Span};

use crate::types::{Type, a, article};

/// What an `IdMap` is called now, and where it is.
pub(crate) const TABLE: &str = "it's called `Table` now, from `std.collections`";

/// The name a function was written with, from the key it's checked by: `bump` for `main.bump`, and
/// for `main.bump'2`, a second function by that name written inside `main`.
pub(crate) fn own_name(key: &str) -> &str {
    let last = key.rsplit('.').next().unwrap_or(key);
    last.split(fennec_syntax::visit::HIDDEN).next().unwrap_or(last)
}

/// An unknown name, with a pointer to the Fennec spelling when it's a habit from elsewhere.
pub(crate) fn unknown_name(name: &str, span: Span) -> Diagnostic {
    if name.starts_with(&format!("_{}", fennec_syntax::visit::HIDDEN)) {
        return Diagnostic::new("`_` throws away what it's given, so it can't be read", span)
            .with_help("write a name where `_` is, as `item`, and read that");
    }
    let diagnostic = Diagnostic::new(format!("`{name}` doesn't exist"), span);
    match name {
        "print" | "console" => diagnostic.with_help(
            "there's no global output: a function reaches outside itself only through what's in its signature, like `stdout: Stdout`",
        ),
        "IdMap" => diagnostic.with_help(TABLE).with_fix(span, "Table"),
        "true" | "false" => diagnostic.with_help("write `True` or `False`"),
        "this" => diagnostic.with_help("write `self`, which a method names as its first parameter"),
        "Some" => diagnostic
            .with_help("a value goes as it is where one that may be None does: write `x` for `Some(x)`"),
        "Vec" | "ArrayList" | "Array" => {
            diagnostic.with_help("write `[]`, or `list[int]()` for an empty list of ints")
        }
        "HashMap" | "Map" | "defaultdict" => {
            diagnostic.with_help("write `{}`, or `dict[str, int]()` for an empty dict of ints by text")
        }
        "HashSet" | "Set" => diagnostic.with_help("write `set[int]()` for an empty set of ints"),
        "printf" | "println" | "puts" | "echo" => diagnostic
            .with_help("write `stdout.print(...)`, with `stdout: Stdout` among the parameters"),
        "null" | "NULL" | "nil" | "none" | "undefined" => diagnostic.with_help("write `None`"),
        "lambda" => diagnostic.with_help("write an arrow function: `(x) => x * 2`"),
        "raise" => diagnostic.with_help("Fennec has no exceptions: write `fail SomeError(...)`"),
        "ord" => diagnostic.with_help("a character's code is a method: write `c.code()`"),
        "abs" | "len" => diagnostic.with_help(format!("`{name}` is called on a value: write `{name}(x)`, or `(x) => {name}(x)` to pass it")),
        "chr" => diagnostic.with_help("make a character from its code with `str.from_code(n)`"),
        "embed_file" | "embed_folder" => diagnostic.with_help(format!(
            "`{name}` reads what's beside the source, and this source isn't in a file"
        )),
        "inf" | "infinity" => diagnostic.with_help("write `math.INFINITY`, after `from std import math`"),
        "nan" | "pi" => diagnostic.with_help(format!(
            "write `math.{}`, after `from std import math`",
            name.to_uppercase()
        )),
        "clamp" => diagnostic.with_help("write `min(max(x, low), high)`"),
        "TypeVar" => diagnostic.with_help(
            "a type parameter is declared in brackets where it's used, as `def first[T](items: list[T]) -> T:`",
        ),
        "spawn" | "Thread" | "ThreadPoolExecutor" | "create_task" | "gather" => diagnostic.with_help(
            "work runs beside other work in `with launch(() => work(...))?:`, or a round for each item in `for item in parallel(items):`",
        ),
        "raises" | "assert_raises" => diagnostic
            .with_help("a test asks what a call fails with: write `assert f() fails Missing()`"),
        "read_file" | "readFile" | "write_file" | "writeFile" => diagnostic.with_help(
            "files are reached through `fs: Fs` in `main`'s parameters, as `fs.read_text(path)?` and `fs.write_text(path, text)?`",
        ),
        "Mutex" | "RwLock" | "Lock" | "RLock" | "Arc" | "Rc" | "Atomic" => diagnostic.with_help(
            "a value several tasks change is made with `shared count = 0`, and changed under `lock ref count:`",
        ),
        "lock" => diagnostic
            .with_help("write `lock count:` to read it, or `lock ref count:` to change it, with what uses it under that"),
        "shared" => diagnostic.with_help("write `shared count = 0`, on a line of its own"),
        "embed" => diagnostic.with_help("`embed` is now `embed_file`: `fennec fix` makes this change").with_fix(span, "embed_file"),
        _ => match crate::builtins::modules_with(name, span).as_slice() {
            [] => diagnostic,
            modules @ [module, ..] => diagnostic.with_help(format!(
                "import it from std.{}, like `from std.{module} import {name}`",
                modules.join(" or std.")
            )),
        },
    }
}

/// Which of `names` was probably meant by a name that doesn't exist: the closest, if it's a slip
/// of a letter or two and not another word. A name of one or two letters is too short to tell.
pub(crate) fn spelled_most_like<'n>(name: &str, names: impl Iterator<Item = &'n str>) -> Option<&'n str> {
    let wanted: Vec<char> = name.chars().collect();
    let allowed = (wanted.len() / 3).min(2);
    let mut distances: Vec<(usize, &str)> = names
        .filter_map(|other| {
            let distance = edits(&wanted, &other.chars().collect::<Vec<char>>());
            (distance <= allowed && distance > 0).then_some((distance, other))
        })
        .collect();
    distances.sort_unstable();
    distances.first().map(|(_, closest)| *closest)
}

/// How many letters to add, remove, change or swap with the next one, to get from `a` to `b`.
fn edits(a: &[char], b: &[char]) -> usize {
    let at = |row: &[usize], column: usize| row.get(column).copied().unwrap_or(usize::MAX - 1);
    let mut two_back: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = (0..=b.len()).collect();
    for (i, letter) in a.iter().enumerate() {
        let mut row = vec![i + 1];
        for (j, other) in b.iter().enumerate() {
            let changed = at(&last, j) + usize::from(letter != other);
            let mut best = changed.min(at(&last, j + 1) + 1).min(at(&row, j) + 1);
            if i > 0 && j > 0 && a.get(i - 1) == Some(other) && b.get(j - 1) == Some(letter) {
                best = best.min(at(&two_back, j - 1) + 1);
            }
            row.push(best);
        }
        two_back = std::mem::replace(&mut last, row);
    }
    at(&last, b.len())
}

/// `name` given a new value, with where `mut ` would go in its declaration when there's one.
pub(crate) fn not_mut(name: &str, span: Span, mut_at: Option<u32>) -> Diagnostic {
    let diagnostic = Diagnostic::new(format!("`{name}` isn't mut"), span);
    match mut_at {
        // Adding `mut` changes what the program means, so it's a fix to make by hand.
        Some(at) => {
            diagnostic.with_hint(format!("declare it `mut {name}`"), Span { start: at, end: at }, "mut ")
        }
        None => diagnostic.with_help(format!("declare it with `mut {name} = ...` if it needs to change")),
    }
}

/// What to do about a value that might be None, where it isn't one with a name:
/// `with_nones_named` says it with the code.
pub(crate) const CHECK_FOR_NONE: &str =
    "give it a name and check that with `is not None`, or give a default with `else`";

/// `CHECK_FOR_NONE`, for a chain of fields and methods, which an `else` at its end covers whole.
const END_THE_CHAIN: &str =
    "end the chain with `else` and a default, or give it a name and check that with `is not None`";

pub(crate) fn might_be_none(span: Span) -> Diagnostic {
    Diagnostic::new("this might be None", span).with_help(CHECK_FOR_NONE)
}

/// Says each value `problems` find might be None with its own code: `maybe` in `"a" + maybe` is
/// told `if maybe is not None:` and `(maybe else ...)`. What's found knows only where its value is,
/// so it's looked up here, once, for every place that finds one.
pub(crate) fn with_nones_named(problems: &mut [Diagnostic], module: &fennec_syntax::Module) {
    let general =
        |problem: &Diagnostic| matches!(problem.help.as_deref(), Some(CHECK_FOR_NONE | END_THE_CHAIN));
    let mut found: Vec<&mut Diagnostic> =
        problems.iter_mut().filter(|problem| general(problem) || adds_an_else(problem)).collect();
    if found.is_empty() {
        return;
    }
    // What an operator, an index, a `?` or an `if` takes needs brackets round an `else`.
    let mut in_brackets: Vec<Span> = Vec::new();
    // `if next == None:`, which shows nothing of `next` after it: each with what it compares.
    let mut compared: Vec<(String, Span, bool)> = Vec::new();
    let functions = function_starts(module);
    fennec_syntax::visit::exprs_mut(&mut module.clone(), &mut |expr| {
        match &expr.kind {
            ExprKind::Binary { lhs, rhs, .. } => in_brackets.extend([lhs.span, rhs.span]),
            ExprKind::Unary { expr: held, .. }
            | ExprKind::Call { callee: held, .. }
            | ExprKind::Try { value: held, .. }
            | ExprKind::Attr { object: held, .. }
            | ExprKind::Index { object: held, .. }
            | ExprKind::Slice { object: held, .. } => in_brackets.push(held.span),
            ExprKind::Cond { then, cond, otherwise } => {
                in_brackets.extend([then.span, cond.span, otherwise.span]);
            }
            ExprKind::Comprehension { iter, cond, .. } => {
                in_brackets.push(iter.span);
                in_brackets.extend(cond.as_ref().map(|cond| cond.span));
            }
            _ => {}
        }
        if let ExprKind::Binary { op: op @ (BinOp::Eq | BinOp::NotEq), lhs, rhs } = &expr.kind
            && matches!(rhs.kind, ExprKind::None)
            && let Some(path) = fennec_syntax::dotted(lhs)
        {
            compared.push((path, expr.span, *op == BinOp::Eq));
        }
        if in_brackets.contains(&expr.span) {
            for problem in found.iter_mut().filter(|problem| problem.span == expr.span) {
                bracket_the_else(problem, expr);
            }
        }
        for problem in found.iter_mut().filter(|problem| problem.span == expr.span && general(problem)) {
            let Some(shown) = fennec_syntax::short_text(expr) else { continue };
            problem.help = Some(if problem.help.as_deref() == Some(END_THE_CHAIN) {
                format!(
                    "end the chain with `else` and a default, or give `{shown}` a name and check that with `is not None`"
                )
            } else {
                let default = if in_brackets.contains(&expr.span) {
                    format!("({shown} else ...)")
                } else {
                    format!("{shown} else ...")
                };
                match fennec_syntax::dotted(expr) {
                    Some(path)
                        if let Some(equals) = compared_above(&path, expr.span, &compared, &functions) =>
                    {
                        let (mark, word) = if equals { ("==", "is") } else { ("!=", "is not") };
                        format!(
                            "`{path} {mark} None` above only compares: a check that's known after it is written `{path} {word} None`"
                        )
                    }
                    Some(path) => format!(
                        "check it first, as `if {path} is not None:`, or give a default, as `{default}`"
                    ),
                    None => format!(
                        "give a default, as `{default}`, or give it a name and check that with `is not None`"
                    ),
                }
            });
        }
    });
}

/// Whether `path` was compared with None by `==`, or by `!=`, above `at` in the same function.
fn compared_above(
    path: &str,
    at: Span,
    compared: &[(String, Span, bool)],
    functions: &[u32],
) -> Option<bool> {
    let around = around(functions, at);
    let above = |span: &Span| around <= span.start && span.end <= at.start;
    compared.iter().rev().find(|(name, span, _)| name == path && above(span)).map(|(_, _, equals)| *equals)
}

/// Where each function and test of a module starts, in order.
fn function_starts(module: &fennec_syntax::Module) -> Vec<u32> {
    let mut starts = Vec::new();
    fennec_syntax::visit::functions_mut(&mut module.clone(), &mut |def| starts.push(def.span.start));
    for item in &module.items {
        if let fennec_syntax::Item::Test(def) = item {
            starts.push(def.span.start);
        }
    }
    starts.sort_unstable();
    starts
}

/// Where the function that `at` is in starts, of the ones that start at `functions`.
fn around(functions: &[u32], at: Span) -> u32 {
    functions.iter().rev().find(|start| **start <= at.start).copied().unwrap_or(0)
}

/// Leaves one of the mistakes that a single word cures, as a missing `mut` or `ref` does however
/// many lines change the name, and one of those about a name that's never made.
pub(crate) fn told_once(problems: &mut Vec<Diagnostic>, module: &fennec_syntax::Module) {
    // Text and bytes change nowhere, so a `mut` wouldn't help.
    let fixed: Vec<Span> = problems
        .iter()
        .filter(|problem| problem.message.ends_with("` can't be changed in place"))
        .map(|problem| problem.span)
        .collect();
    problems.retain(|problem| !(fixed.contains(&problem.span) && problem.message.ends_with("` isn't mut")));
    let one_word = |message: &str| {
        message == UNHANDLED_RESULT
            || ["` isn't mut", "` isn't `ref`", "` doesn't exist yet"]
                .iter()
                .any(|end| message.ends_with(end))
    };
    if !problems.iter().any(|problem| one_word(&problem.message)) {
        return;
    }
    let functions = function_starts(module);
    let mut said: Vec<(u32, Diagnostic)> = Vec::new();
    problems.retain(|problem| {
        let function = around(&functions, problem.span);
        let again = said.iter().any(|(there, one)| {
            *there == function
                && one.span != problem.span
                && (one.message == problem.message && one.help == problem.help && one.hint == problem.hint
                    || one.message.strip_suffix(" yet").is_some_and(|missing| missing == problem.message))
        });
        // One that doesn't say which name holds the failure may be about any.
        let of_a_name = problem.message != UNHANDLED_RESULT
            || problem.help.as_ref().is_some_and(|help| help.contains("` holds what `"));
        if !again && of_a_name && one_word(&problem.message) {
            said.push((function, problem.clone()));
        }
        !again
    });
}

/// Gives each name that one module of std exports, and that isn't imported, the import as its fix: in
/// the line its file has for that module, or on a new one under the file's last import. A file with
/// no import has no place that's surely right, under what it says of itself at its top.
pub(crate) fn with_imports_added(problems: &mut [Diagnostic], module: &fennec_syntax::Module) {
    for problem in problems.iter_mut().filter(|problem| problem.fixes.is_empty()) {
        let Some((from, name)) = problem.help.as_deref().and_then(one_import) else { continue };
        let here = crate::place(&module.files, problem.span);
        let imports = module.items.iter().filter_map(|item| match item {
            fennec_syntax::Item::Import(import)
                if import.span.start < import.span.end
                    && crate::place(&module.files, import.span) == here =>
            {
                Some(import)
            }
            _ => None,
        });
        let imports: Vec<_> = imports.collect();
        let same = imports.iter().find(|import| {
            !import.names.is_empty()
                && matches!(import.module.as_slice(), [std, of] if std == "std" && *of == from)
        });
        let (at, text) = match (same, imports.last()) {
            (Some(import), _) => (import.span.end, format!(", {name}")),
            (None, Some(last)) => (last.span.end, format!("\nfrom std.{from} import {name}")),
            (None, None) => continue,
        };
        problem.fixes.push(fennec_syntax::Edit { span: Span { start: at, end: at }, text });
        if let Some(help) = &mut problem.help {
            help.push_str(": `fennec fix` makes this change");
        }
    }
}

/// The module and the name that a problem's help says to import, where there's one module that has it.
fn one_import(help: &str) -> Option<(String, String)> {
    let (from, line) = help.strip_prefix("import it from std.")?.split_once(", like `from std.")?;
    let name = line.strip_suffix('`')?.strip_prefix(from)?.strip_prefix(" import ")?;
    Some((from.to_owned(), name.to_owned()))
}

/// Whether the change a problem gives is `missing_field`'s, an ` else ""` after its value.
fn adds_an_else(problem: &Diagnostic) -> bool {
    problem.hint.as_ref().is_some_and(|hint| {
        matches!(hint.edits.as_slice(), [edit] if edit.text.starts_with(" else ") && edit.span.start == problem.span.end)
    })
}

/// `missing_field`'s ` else ""`, in brackets with its value, `(find("a").name else "") + "x"`: with
/// none, it takes all that's after it as what's given instead.
fn bracket_the_else(problem: &mut Diagnostic, value: &fennec_syntax::Expr) {
    if !adds_an_else(problem) {
        return;
    }
    let (Some(hint), Some(shown)) = (&mut problem.hint, fennec_syntax::short_text(value)) else { return };
    let Some(edit) = hint.edits.first_mut() else { return };
    let (plain, bracketed) = (format!("{shown}{}", edit.text), format!("({shown}{})", edit.text));
    edit.text.push(')');
    let start = value.span.start;
    hint.edits.insert(0, fennec_syntax::Edit { span: Span { start, end: start }, text: "(".to_owned() });
    hint.says = format!("write `{bracketed}`");
    problem.help = problem.help.take().map(|help| help.replacen(&plain, &bracketed, 1));
}

/// A `yield` inside a `with launch` block. A task's failure is caught where its block ends, on
/// the stack of the code that made the block, and a generator's block isn't on its caller's: the
/// failure would go uncaught (#3243).
pub(crate) fn yield_in_launch_block(span: Span) -> Diagnostic {
    Diagnostic::new("a `yield` inside a `with launch` block isn't built yet (#3243)", span).with_help(
        "gather the items into a list in the block and yield them after it, or take them over a channel",
    )
}

/// A field or method of something that might be None, which a chain ending in `else` can read.
pub(crate) fn missing_step(span: Span) -> Diagnostic {
    Diagnostic::new("this might be None", span).with_help(END_THE_CHAIN)
}

/// `place`, which might be None, where something in it is changed or called: a name and its fields
/// are checked where they are. An item is read again by its index, so checking one says nothing of
/// the next read, and it's given a name first.
pub(crate) fn missing_place(place: &fennec_syntax::Expr, span: Span) -> Diagnostic {
    let found = Diagnostic::new("this might be None", span);
    let Some(shown) = fennec_syntax::short_text(place) else { return missing_step(span) };
    match (fennec_syntax::dotted(place), &place.kind) {
        (Some(_), _) => found.with_help(format!("check it first, as `if {shown} is not None:`")),
        (None, ExprKind::Attr { .. } | ExprKind::Index { .. }) => found.with_help(format!(
            "give it a name, as `ref found = {shown}`, and check that with `if found is not None:`"
        )),
        _ => missing_step(span),
    }
}

/// `object.name`, read from what might be None, of a field of type `field`: the help says it with
/// the code, and where the field's type has a plain default, gives the change that adds it.
///
/// `checked` says `object` is a name or a chain of fields, which an `if` can check: a call, as
/// `events.popleft()`, would be called again.
pub(crate) fn missing_field(
    (object, checked): (&str, bool),
    name: &str,
    field: &Type,
    span: Span,
) -> Diagnostic {
    let default = match field {
        Type::Str | Type::LiteralStr => Some("\"\""),
        Type::Int => Some("0"),
        Type::Float => Some("0.0"),
        Type::Bool => Some("False"),
        _ => None,
    };
    let found = Diagnostic::new("this might be None", span);
    let or_check =
        if checked { format!(", or check with `if {object} is None:` first") } else { String::new() };
    let Some(default) = default else {
        return found
            .with_help(format!("end it with `else` and a default, as `{object}.{name} else ...`{or_check}"));
    };
    found
        .with_help(format!("end it with `else` and a default, as `{object}.{name} else {default}`{or_check}"))
        .with_hint(
            format!("write ` else {default}` after it"),
            Span { start: span.end, end: span.end },
            format!(" else {default}"),
        )
}

/// A chain ending in `else` that goes through a call that can fail, at that call: `else` is for a
/// value that's missing, and a failure is handled with `except`, on a line of its own.
pub(crate) fn else_through_failure(call: Span) -> Diagnostic {
    Diagnostic::new(
        "this can fail, and `else` doesn't handle a failure: `else` is for a value that's missing",
        call,
    )
    .with_help(
        "give the call its own line with `except`, as `found = find(id) except why:` or `found = find(id) except Lost(): None`, then go on from it: `found.name else \"?\"`",
    )
}

/// What to do with a failure nothing handles, in the forms of 2026-11-11.
const HANDLE_IT: &str = "pass the failure up with `?` from a function that says `fails`, or handle it with `except why:` and a block that uses `why`";

/// What a failure nothing handles is told as, here and where it's given the fix that passes it
/// up (`Checker::pass_failures_up`).
pub(crate) const UNHANDLED_RESULT: &str = "this is the result of something that can fail";
pub(crate) const UNHANDLED: &str = "this can fail, but nothing handles it";
/// What to do about a name that holds what can fail, where that was `made`: a `?` or an `except`
/// goes there, however far above it is.
pub(crate) fn where_its_made(
    problem: &Diagnostic,
    failing: &[u32],
    made: &std::collections::BTreeMap<u32, (&str, &fennec_syntax::Expr)>,
) -> Option<String> {
    let [end] = failing else { return None };
    let (name, value) = made.get(end).filter(|_| problem.message == UNHANDLED_RESULT)?;
    let written = fennec_syntax::short_text(value)?;
    Some(format!(
        "`{name}` holds what `{written}` gives, which can fail: write `{written}?` there to pass the failure up, or handle it there with `except why:` and a block that uses `why`"
    ))
}

/// Whether a problem tells of a failure nothing handles, in any of its forms.
pub(crate) fn unhandled_failure(diagnostic: &Diagnostic) -> bool {
    diagnostic.kind() == Some(&Kind::UnhandledFailure)
}

/// A function's name as a type's is written: `ReadAll` for `read_all`.
pub(crate) fn as_type_name(name: &str) -> String {
    let capital = |word: &str| {
        let mut letters = word.chars();
        letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
    };
    name.split('_').map(capital).collect()
}

/// A type's own name where a value goes, with how to make one: one of its `cases`, if it has any.
pub(crate) fn type_as_value(name: &str, cases: &[Case], holds: bool, span: Span) -> Diagnostic {
    let help = match cases {
        [] if holds => format!("make one with `{name}(...)`"),
        [] => format!("make one with `{name}()`"),
        [first, ..] => format!(
            "a value is one of its cases, as `{name}.{}`: to go through several, write them in a list",
            with_its_fields(first, "...")
        ),
    };
    Diagnostic::new(format!("`{name}` is a type, not a value"), span).with_help(help)
}

/// A case's name, with `held` in brackets after it where it has fields.
pub(crate) fn with_its_fields(case: &Case, held: &str) -> String {
    if case.fields.is_empty() { case.name.clone() } else { format!("{}({held})", case.name) }
}

/// How to read `field` of a value that's one of `cases`: a `match` with the case that has it, or
/// `str(value)` for the name every enum of another language has.
pub(crate) fn field_of_a_case(cases: &[Case], field: &str, shown: &str) -> String {
    let having = cases.iter().find(|case| case.fields.iter().any(|has| has.name == field));
    let example = having.or_else(|| cases.iter().find(|case| !case.fields.is_empty()));
    match example {
        _ if having.is_none() && field == "name" => format!(
            "write `str({shown})` for the case as text, as `Color.Red`: for other words, write a method with a `match`"
        ),
        Some(case) => {
            let fields: Vec<&str> = case.fields.iter().map(|has| has.name.as_str()).collect();
            format!("get them with `match`, like `case .{}:`", with_its_fields(case, &fields.join(", ")))
        }
        None => {
            "its cases hold nothing: `match` it, or write a method that gives what each stands for".to_owned()
        }
    }
}

pub(crate) fn unhandled_result(span: Span) -> Diagnostic {
    Diagnostic::new(UNHANDLED_RESULT, span).with_kind(Kind::UnhandledFailure).with_help(
        "handle the failure where it's made, on a line of its own: pass it up with `?`, or handle it with `except why:` and a block that uses `why`",
    )
}

/// What can fail given where a plain value goes, as an argument: said with where it goes, and
/// that an `except` on the call it's given to handles only that call's own failure, as
/// `json.loads[Item](body.decode()) except why:` doesn't handle `decode`'s.
fn unhandled_given(what: &str, expected: &Type, span: Span) -> Diagnostic {
    let message =
        format!("{what} should be {}, but this can fail, and nothing handles that here", a(expected));
    Diagnostic::new(message, span).with_kind(Kind::UnhandledFailure).with_help(
        "write `?` after it to pass the failure up, from a function that says `fails`, or give it a line of its own with `except`: an `except` after the call it's given to handles only that call's own failure",
    )
}

/// A method called on what can fail, as `parse("12").upper()`: said with the call and what it
/// fails with.
pub(crate) fn result_used(called: &fennec_syntax::Expr, ty: &Type) -> Diagnostic {
    let found = Diagnostic::new(UNHANDLED_RESULT, called.span).with_kind(Kind::UnhandledFailure);
    let (Some(written), Type::Result(_, error)) = (fennec_syntax::short_text(called), ty) else {
        return found.with_help("handle the failure where it's made, on a line of its own: pass it up with `?`, or handle it with `except`");
    };
    let error = match error.as_ref() {
        Type::Errors(names) => Some(names.join(" | ")),
        other => other.source(),
    };
    let fails = error.map_or_else(String::new, |error| format!(" with `{error}`"));
    found.with_help(format!(
        "`{written}` can fail{fails}: write `{written}?` to pass it up, from a function that says `fails`, or give it a line of its own with `except`"
    ))
}

pub(crate) fn dropped_failure(span: Span) -> Diagnostic {
    Diagnostic::new("`_ =` would drop this failure", span).with_help(HANDLE_IT)
}

/// What can fail, of type `ty`, that nothing handles, with the help said from the call.
pub(crate) fn unhandled(expr: &fennec_syntax::Expr, ty: Option<&Type>) -> Diagnostic {
    Diagnostic::new(UNHANDLED, expr.span)
        .with_kind(Kind::UnhandledFailure)
        .with_help(crate::plain::handle_it(expr, ty))
}

/// A `with` source that can fail with `error`, and no `?` after it.
pub(crate) fn unhandled_source(source: &fennec_syntax::Expr, error: &Type) -> Diagnostic {
    let error = match error {
        Type::Errors(names) => Some(names.join(" | ")),
        other => other.source(),
    };
    let from = error.map_or_else(|| "`fails`".to_owned(), |error| format!("`fails {error}`"));
    let written = fennec_syntax::short_text(source).unwrap_or_else(|| "...".to_owned());
    Diagnostic::new(UNHANDLED, source.span).with_kind(Kind::UnhandledFailure).with_help(format!(
        "pass the failure up with `?`, as `with {written}?`, from a function that says {from}"
    ))
}

/// A condition that isn't a bool: Fennec has no truthiness. A bool from something that can fail,
/// like `fs.exists(path)`, gets `?` from `fennec fix`, which passes the failure up.
/// `counted` is whether it has a length, and `span` is `cond`, with the `not` before it.
pub(crate) fn not_bool(
    keyword: &str,
    (ty, counted): (&Type, bool),
    (cond, span): (&fennec_syntax::Expr, Span),
) -> Diagnostic {
    if let Type::Result(value, _) = ty
        && **value == Type::Bool
    {
        return Diagnostic::new(format!("`{keyword}` needs a bool, but this can fail"), span)
            .with_help("pass the failure up with `?`, or handle it with `except why:` first")
            .with_fix(Span { start: span.end, end: span.end }, "?");
    }
    if matches!(ty, Type::Result(..)) {
        return unhandled(cond, Some(ty));
    }
    let said =
        Diagnostic::new(format!("`{keyword}` needs a bool, but this is {}", article(&ty.kind())), span);
    // `assert(count == 3, "no")`.
    if keyword == "assert" && matches!(ty, Type::Tuple(_)) {
        return said.with_help("an `assert` takes one thing and no message: write `assert count == 3`, which shows the values in it when it fails");
    }
    // `if ready is not None:` is true for a `ready` that's False.
    if matches!(ty, Type::Optional(held) if **held == Type::Bool) {
        return maybe_bool(said, cond);
    }
    // Said with what's tested, as `len(items) > 0`, with the change that writes it.
    // `if None:` has nothing to test, so it's told both ways to write one.
    let written = fennec_syntax::short_text(cond).filter(|_| !matches!(cond.kind, ExprKind::None));
    let shown = written.as_deref().unwrap_or("x");
    let literal = matches!(cond.kind, ExprKind::Int(_) | ExprKind::Float(_));
    let number = matches!(ty, Type::Int | Type::Float | Type::Sized(_)) && !literal;
    let (test, other) = if counted {
        (format!("len({shown}) > 0"), format!("len({shown}) == 0"))
    } else if ty.maybe_none() {
        (format!("{shown} is not None"), format!("{shown} is None"))
    } else if number && written.is_some() {
        (format!("{shown} != 0"), format!("{shown} == 0"))
    } else {
        return said.with_help("Fennec has no truthiness: compare explicitly, like `count > 0`");
    };
    let test = if keyword == "not" { other } else { test };
    match written {
        Some(_) => said.with_help(format!("Fennec has no truthiness: write `{test}`")).with_hint(
            format!("write `{test}`"),
            span,
            test,
        ),
        None if !counted && keyword != "not" => {
            said.with_help("Fennec has no truthiness: write `x is None` or `x is not None`")
        }
        None => said.with_help(format!("Fennec has no truthiness: write `{test}`")),
    }
}

/// `said`, that `cond` is no bool, for one that's a bool or None: the default that makes it one.
/// Under a `not` it's in brackets, and `with_nones_named` puts them in the other places.
fn maybe_bool(said: Diagnostic, cond: &fennec_syntax::Expr) -> Diagnostic {
    let Some(shown) = fennec_syntax::short_text(cond).filter(|_| !matches!(cond.kind, ExprKind::Cond { .. }))
    else {
        return said.with_help("it might be None: give a default with `else`, as `(... else False)`");
    };
    let default = format!("{shown} else False");
    let whole = said.span == cond.span;
    let written = if whole { default } else { format!("({default})") };
    let said = said.with_help(format!("it might be None: give a default, as `{written}`"));
    let end = Span { start: cond.span.end, end: cond.span.end };
    let mut edits = vec![fennec_syntax::Edit { span: end, text: " else False".to_owned() }];
    if !whole {
        let start = Span { start: cond.span.start, end: cond.span.start };
        edits = vec![
            fennec_syntax::Edit { span: start, text: "(".to_owned() },
            fennec_syntax::Edit { span: end, text: " else False)".to_owned() },
        ];
    }
    said.with_hint_edits(format!("write `{written}`"), edits)
}

/// How Fennec formats text, for Python's `%` and `.format()`.
pub(crate) const F_STRINGS: &str = "Fennec formats text with f-strings, as `f\"{count} items\"`";

pub(crate) fn no_method(ty: &Type, method: &str, span: Span) -> Diagnostic {
    if *ty == Type::Unit {
        return Diagnostic::new(format!("this calls `{method}` on what gives back nothing"), span)
            .with_help("call each on a line of its own");
    }
    let who = describe(ty);
    let diagnostic = Diagnostic::new(format!("{who} has no method `{method}`"), span)
        // As the message says it, a name from another kit dotted.
        .with_kind(Kind::NoMethod {
            who: who.replace(fennec_syntax::KIT_MARK, "."),
            method: method.to_owned(),
        });
    if let Some(help) = crate::habits::std_type_help(ty, method) {
        return diagnostic.with_help(help);
    }
    match method {
        "len" if matches!(ty, Type::Iterator(..)) => {
            diagnostic.with_help("its items are made as they're asked for: make a list of them first, as `len(list(items))`")
        }
        "len" if matches!(ty, Type::Int | Type::Float | Type::Bool | Type::Sized(_)) => {
            diagnostic.with_help("text, a list and what else holds items have a length: a number's digits are counted as `len(str(count))`")
        }
        "abs" if is_text(ty) => {
            diagnostic.with_help("a number has one: read the text as a number first, as `abs(int.parse(text)?)`")
        }
        "abs" if matches!(ty, Type::Sized(num) if num.is_unsigned()) => {
            diagnostic.with_help(format!("{} is never below zero: use it as it is", a(ty)))
        }
        "abs" if matches!(ty, Type::Sized(_)) => {
            diagnostic.with_help("make it an int first, which holds every answer: `abs(int(x))`")
        }
        "length" | "size" | "count" => diagnostic.with_help("use `len(x)`"),
        "add" if matches!(ty, Type::Dict(key, _) if !key.is_known()) => {
            diagnostic.with_help("`{}` is an empty dict: start an empty set as `set[int]()`")
        }
        "add" if matches!(ty, Type::Dict(..)) => {
            diagnostic.with_help("a key goes in with its value, as `ages[key] = value`")
        }
        "push" | "append" | "insert" if matches!(ty, Type::Set(_)) => diagnostic.with_help("use `add`"),
        "push" | "add" if !is_text(ty) => diagnostic.with_help("use `append`"),
        "trim" => diagnostic.with_help("use `strip()`"),
        "remove" if matches!(ty, Type::Dict(..)) => {
            diagnostic.with_help("a dict takes a key out with `pop(key)`, which gives `None` when it isn't there")
        }
        "is_alpha" | "is_alphabetic" | "is_letter" | "isletter" if is_text(ty) => diagnostic.with_help("use `isalpha()`"),
        "is_alnum" | "is_alphanumeric" | "isalphanumeric" if is_text(ty) => diagnostic.with_help("use `isalnum()`"),
        "is_space" | "is_whitespace" | "iswhitespace" if is_text(ty) => diagnostic.with_help("use `isspace()`"),
        "is_upper" | "is_uppercase" | "isuppercase" if is_text(ty) => diagnostic.with_help("use `isupper()`"),
        "is_lower" | "is_lowercase" | "islowercase" if is_text(ty) => diagnostic.with_help("use `islower()`"),
        "is_digit" | "is_numeric" | "isnumeric" | "isdecimal" if is_text(ty) => {
            diagnostic.with_help("use `isdigit()`, which takes the digits 0 to 9")
        }
        "toUpperCase" | "to_uppercase" => diagnostic.with_help("use `upper()`"),
        "toLowerCase" | "to_lowercase" => diagnostic.with_help("use `lower()`"),
        "print" if *ty == Type::named("Stderr") => diagnostic.with_help(
            "`Stderr` writes a line with `write_line`, which can fail: `stderr.write_line(...)?`, from a function that says `fails IoError`",
        ),
        "log" | "println" => diagnostic.with_help("use `stdout.print(...)`"),
        "copy" | "clone" => diagnostic.with_help("a plain `=` makes a copy already: `kept = value`"),
        "format" if matches!(ty, Type::Str | Type::LiteralStr) => diagnostic.with_help(F_STRINGS),
        // Python's name, spelled too far from Fennec's to be offered as one like it.
        "splitlines" if matches!(ty, Type::Str | Type::LiteralStr) => diagnostic.with_help("use `lines()`"),
        _ => match crate::habits::method_help(ty, method) {
            Some(help) => diagnostic.with_help(help),
            None => diagnostic,
        },
    }
}

/// Whether a method is called on text, a `str` or one written in the source.
fn is_text(ty: &Type) -> bool {
    matches!(ty, Type::Str | Type::LiteralStr)
}

/// What a problem `no_method` made says is missing: who it's missing from, as it says it, and the
/// method. For telling a caller that can see more of a program than the checker does.
#[must_use]
pub fn missing_method(diagnostic: &Diagnostic) -> Option<(&str, &str)> {
    match diagnostic.kind()? {
        Kind::NoMethod { who, method } => Some((who, method)),
        _ => None,
    }
}

/// A call given another number of arguments than its function takes, at the first one too many,
/// or the call when it's given too few, with how it's written: `signature`, as `strip()` or
/// `replace(str, str)`. `takes` is how many it takes: at least, at most.
pub(crate) fn wrong_count(
    function: &str,
    signature: &str,
    (low, high): (usize, usize),
    given: &[(Type, Span)],
    span: Span,
) -> Diagnostic {
    let count = |number: usize| match number {
        0 => "no arguments".to_owned(),
        1 => "1 argument".to_owned(),
        number => format!("{number} arguments"),
    };
    let takes = match (low, high) {
        (low, high) if low == high => count(low),
        (low, usize::MAX) => format!("at least {}", count(low)),
        (0, high) => format!("at most {}", count(high)),
        (low, high) => format!("{low} to {high} arguments"),
    };
    let at = given.get(high).map_or(span, |(_, at)| *at);
    if function == "list" && given.is_empty() {
        return Diagnostic::new("`list()` doesn't say what it holds", at)
            .with_help("an empty list is `[]`, or `list[int]()` where nothing else says what goes in it");
    }
    let message = format!("`{function}` takes {takes}, but this gives it {}", given.len());
    Diagnostic::new(message, at).with_help(format!("it's written `{signature}`"))
}

/// How a function written in Rust is called, from the types of its arguments: `split(str)`, and
/// for one that may be left out, `split(str = ...)`.
pub(crate) fn signature_of(function: &str, params: &[Type], (low, high): (usize, usize)) -> String {
    let mut shown: Vec<String> = params
        .iter()
        .take(high)
        .enumerate()
        .map(|(at, ty)| if at < low { ty.to_string() } else { format!("{ty} = ...") })
        .collect();
    // Arguments past the typed ones can be anything.
    for at in params.len()..high.min(params.len() + 3) {
        shown.push(if at < low { "value".to_owned() } else { "value = ...".to_owned() });
    }
    format!("{function}({})", shown.join(", "))
}

pub(crate) fn needless_mut(function: &str, span: Span) -> Diagnostic {
    Diagnostic::new(format!("`{function}` doesn't change its arguments, so don't pass `ref`"), span)
        .with_help("take `ref` off the argument")
}

/// A value of the wrong type for a parameter or field.
/// What a `LiteralStr` is, for where a `str` was given instead.
pub(crate) const LITERAL_HELP: &str = "a `LiteralStr` is text written in quotes here in the source, or such text joined with `+`; \
     an f-string or a `str` made while the program runs isn't one, so pass what changes as a value instead";

/// How to use a generator that can fail where it can't go: it fails where it's looped over, so
/// only the function that made it, which passes its failure up, can loop over it.
const FAILING_GENERATOR_HELP: &str = "loop over a generator that can fail where it's made, so its failure passes up from there, or keep its items with `list(...)` first";

/// A generator that can fail, or a value holding one, used inside a nested function, an arrow
/// function, a generator kept for later or a `parallel` body, which would loop over it where its
/// failure can't pass up as it says.
pub(crate) fn failing_generator_inside(name: &str, holds: bool, span: Span) -> Diagnostic {
    let what = if holds { "holds a generator that can fail" } else { "is a generator that can fail" };
    let message = format!(
        "`{name}` {what}, so a nested function, an arrow function, a generator kept for later or a `parallel` body can't use it"
    );
    Diagnostic::new(message, span).with_help(FAILING_GENERATOR_HELP)
}

/// An arrow function's own parameter given a generator that can fail, or a value holding one: the
/// arrow is a function of its own, so looping over it there can't pass its failure up.
pub(crate) fn failing_generator_given_to_arrow(name: &str, holds: bool, span: Span) -> Diagnostic {
    let what = if holds { "a value holding a generator that can fail" } else { "a generator that can fail" };
    let message = format!(
        "this arrow function's `{name}` is given {what}, and its failure can't pass up from inside the arrow"
    );
    Diagnostic::new(message, span).with_help(FAILING_GENERATOR_HELP)
}

/// A function giving back a generator that can fail, given where what's called works out what
/// the function gives back, as `make: () -> T` (#2149): code there can't tell the generator is
/// one, so it may handle the failure the function's `?` counted, or keep the generator where
/// nothing counts it.
pub(crate) fn failing_generator_maker_given(called: &str, param: &str, span: Span) -> Diagnostic {
    let message = format!(
        "`{param}` can't hold a function that gives back a generator that can fail: `{called}` works out what that function gives back, so it can't tell the generator's failure is still to come"
    );
    Diagnostic::new(message, span).with_help(
        "give back the generator's items instead, with `list(...)`, or loop over it where it's made, so its failure passes up from there",
    )
}

/// `parallel` over items that hold a generator that can fail: each item goes to another task,
/// where its failure can't pass up as it says.
pub(crate) fn failing_generator_in_parallel(span: Span) -> Diagnostic {
    let message =
        "`parallel` hands each item to another task, so its items can't hold a generator that can fail";
    Diagnostic::new(message, span).with_help(FAILING_GENERATOR_HELP)
}

/// A `with` or a `lock`, by `word`, whose block gives a generator that can fail: it's held while the
/// source's own code runs, or the lock is let go, where its failure can't pass up as it says.
pub(crate) fn failing_generator_from_a(word: &str, span: Span) -> Diagnostic {
    let message = format!("a `{word}` can't give a generator that can fail as its value");
    Diagnostic::new(message, span).with_help(FAILING_GENERATOR_HELP)
}

/// `except` on an arrow function's call whose value holds a generator that can fail: the arrow's
/// `?` counted that failure as the arrow's own, and `except` leaves it nowhere to go here.
pub(crate) fn except_on_an_arrow_giving_one(span: Span) -> Diagnostic {
    let message = "this arrow function gives back a generator that can fail, and `except` on its call leaves nothing to pass that generator's failure up";
    Diagnostic::new(message, span)
        .with_help("write `?`: then this function passes the generator's failure up where it's looped over")
}

/// `except` on a generator function's call. Making a generator runs none of its body, so it can't
/// fail there: its failure comes from where it's looped over, and the `except` would never run.
pub(crate) fn except_on_a_generator(span: Span) -> Diagnostic {
    let message =
        "making a generator runs none of its body, so this can't fail here and `except` would never run";
    Diagnostic::new(message, span).with_help(
        "write `?`: its failure passes up from where it's looped over, so handle it around the call that loops over it",
    )
}

/// Whether `{}`, an empty dict, is given where a set goes, as Python's `set()` is often written.
pub(crate) fn empty_dict_for_a_set(expected: &Type, actual: &Type) -> bool {
    matches!((expected, actual), (Type::Set(_), Type::Dict(key, _)) if !key.is_known())
}

/// `{}` written where `wanted`, a set, goes.
pub(crate) fn empty_dict_where_a_set_goes(wanted: &Type, span: Span) -> Diagnostic {
    let made = format!("{wanted}()");
    Diagnostic::new(format!("`{{}}` is an empty dict, and this has to be {}", a(wanted)), span)
        .with_help(format!("write `{made}`"))
        .with_fix(span, made)
}

/// A number where one of another size goes, as an int where a float or a `u8` does, with the change
/// that converts it. What isn't two numbers is left as it was.
pub(crate) fn converted(diagnostic: Diagnostic, wanted: &Type, given: &Type, span: Span) -> Diagnostic {
    let whole = |ty: &Type| matches!(ty, Type::Int) || matches!(ty, Type::Sized(num) if !num.is_float());
    let half = |ty: &Type| matches!(ty, Type::Float) || matches!(ty, Type::Sized(num) if num.is_float());
    let help = match (wanted, given) {
        (Type::Float, Type::Int) => {
            "convert it with `float(...)`: only a whole number written out is a float by itself".to_owned()
        }
        (Type::Int, given) if half(given) => {
            return diagnostic.with_help("convert it with int(...), round(...) or math.floor(...)");
        }
        (wanted, given) if whole(wanted) && half(given) => {
            return diagnostic.with_help(format!("make it a whole number first, as `{wanted}(round(x))`"));
        }
        (wanted, given) if whole(wanted) && whole(given) && !always_fits(wanted, given) => {
            format!("convert it with `{wanted}(...)`, which stops the program where the number doesn't fit")
        }
        (wanted, given) if (whole(wanted) || half(wanted)) && (whole(given) || half(given)) => {
            format!("convert it with `{wanted}(...)`: numbers of different sizes never mix on their own")
        }
        _ => return diagnostic,
    };
    wrapped(diagnostic.with_help(help), wanted, span, "it")
}

/// How a number is made one of another size, as `u64(...)`, where both are numbers.
pub(crate) fn conversion(wanted: &Type, given: &Type) -> Option<String> {
    let number = |ty: &Type| matches!(ty, Type::Int | Type::Float | Type::Sized(_));
    let half = |ty: &Type| matches!(ty, Type::Float) || matches!(ty, Type::Sized(num) if num.is_float());
    (number(wanted) && number(given)).then(|| match wanted {
        Type::Sized(num) if !num.is_float() && half(given) => format!("{wanted}(round(...))"),
        _ => format!("{wanted}(...)"),
    })
}

/// Whether every `given` is a `wanted`, both of them integers.
fn always_fits(wanted: &Type, given: &Type) -> bool {
    let size = |ty: &Type| match ty {
        Type::Sized(num) => (num.bits(), !num.is_unsigned()),
        _ => (64, true),
    };
    let ((wanted, wanted_signed), (given, given_signed)) = (size(wanted), size(given));
    if wanted_signed == given_signed { wanted >= given } else { wanted_signed && wanted > given }
}

/// `1 << count` or `~1` where a sized integer goes: the number written out says the size, so that's
/// what's converted. Converting the whole, as `u64(1 << 63)` or `u8(~1)`, would stop the program,
/// since it's a negative int by then.
pub(crate) fn sized_inside(diagnostic: Diagnostic, wanted: &Type, inside: Inside) -> Diagnostic {
    let (help, at, named) = match inside {
        Inside::Shifted(at) => {
            let help =
                format!("a shift keeps the size of what it shifts: convert that, as `{wanted}(1) << count`");
            (help, at, "the number shifted")
        }
        Inside::Flipped(at) => {
            let help = format!("`~` keeps the size of what it flips: convert that, as `~{wanted}(1)`");
            (help, at, "the number flipped")
        }
    };
    wrapped(diagnostic.with_help(help), wanted, at, named)
}

/// A whole number written out whose size is that of the bit work around it, by its span: the `1` of
/// `1 << count`, and of `~1`.
#[derive(Clone, Copy)]
pub(crate) enum Inside {
    Shifted(Span),
    Flipped(Span),
}

/// The change that writes a conversion to `wanted` around what's at `span`, which `named` names.
fn wrapped(diagnostic: Diagnostic, wanted: &Type, span: Span, named: &str) -> Diagnostic {
    let edit = |at, text| fennec_syntax::Edit { span: Span { start: at, end: at }, text };
    diagnostic.with_hint_edits(
        format!("write `{wanted}(...)` around {named}"),
        vec![edit(span.start, format!("{wanted}(")), edit(span.end, ")".to_owned())],
    )
}

/// How to turn a list of one type into a list of another, item by item.
fn each_item_help(wanted: &Type, given: &Type) -> Option<String> {
    if given.maybe_none() && !wanted.maybe_none() {
        return Some(
            "an item in it might be None: give each a default with `else`, or leave those out, as `[item for item in items if item is not None]`".to_owned(),
        );
    }
    let turned = match (wanted, given) {
        (Type::Int, Type::Sized(num)) | (Type::Sized(num), Type::Int) if !num.is_float() => wanted,
        (Type::Sized(num), Type::Int | Type::Float | Type::Sized(_)) if num.is_float() => wanted,
        (Type::Sized(_), Type::Sized(num)) if !num.is_float() => wanted,
        (Type::Float, Type::Int | Type::Sized(_)) => wanted,
        (Type::Str, Type::Int | Type::Float | Type::Bool) => {
            return Some("make each text, as `[str(each) for each in items]`".to_owned());
        }
        _ => return None,
    };
    Some(format!("make each {}, as `[{turned}(each) for each in items]`", a(turned)))
}

/// The type written in brackets of its own in `expected`, as `(int?)` in `list[(int?)]`, where `given`
/// has what goes there without them.
fn in_brackets<'t>(expected: &'t Type, given: &Type) -> Option<&'t Type> {
    match (expected, given) {
        (Type::Tuple(only), given) if let [one] = only.as_slice() => match one {
            Type::Optional(inner) if **inner == *given => Some(one),
            _ => (one == given).then_some(one),
        },
        (Type::List(a), Type::List(b))
        | (Type::Set(a), Type::Set(b))
        | (Type::Dict(_, a), Type::Dict(_, b))
        | (Type::Optional(a), Type::Optional(b)) => in_brackets(a, b),
        (Type::Optional(a), given) => in_brackets(a, given),
        _ => None,
    }
}

/// An arrow function with more names than the values it's given, as `(name, unit) => unit.hp` for
/// each item of a dict's `items()`: a pair comes as one value.
pub(crate) fn arrow_given_fewer(names: &[String], given: &[Type], span: Span) -> Diagnostic {
    let values = if given.len() == 1 { "1 value".to_owned() } else { format!("{} values", given.len()) };
    let message = format!("this arrow function is given {values}, but it names {}", names.len());
    let help = match given {
        [pair @ Type::Tuple(parts)] if parts.len() == names.len() => {
            let one = if parts.len() == 2 { "pair" } else { "row" };
            format!(
                "it's {} as one value: give it one name and read its parts by place, as `({one}) => {one}[1]`",
                a(pair)
            )
        }
        _ => "take out the names it isn't given anything for".to_owned(),
    };
    Diagnostic::new(message, span).with_help(help)
}

/// An arrow function where a plain value goes, as `text.replace("a", (found) => "b")`.
pub(crate) fn arrow_for_a_value(expected: &Type, span: Span) -> Diagnostic {
    Diagnostic::new(format!("{} goes here, not a function", a(expected)), span)
        .with_help("give the value itself, with no `=>`")
}

/// A list, or another collection, where an `Iterator` of `item`s goes.
fn collection_for_an_iterator(
    what: &str,
    (item, expected): (&Type, &Type),
    actual: &Type,
    span: Span,
) -> Diagnostic {
    // `Iterator[T]`, with nothing yet to say what `T` is.
    let wanted = if matches!(item, Type::Var(_)) { "an Iterator".to_owned() } else { a(expected) };
    Diagnostic::new(format!("{what} should be {wanted}, but this is {}", a(actual)), span).with_help(format!(
        "an Iterator gives its items one at a time: write one over it, as `(item for item in items)`, or take a `{}` where it's declared",
        actual.kind()
    ))
}

/// What's said of a value that doesn't go where it is for a reason apart from its type's name: a
/// `None`, a failure nothing handles, or a collection where an `Iterator` goes.
fn mismatch_of_kind(what: &str, expected: &Type, actual: &Type, span: Span) -> Option<Diagnostic> {
    if empty_dict_for_a_set(expected, actual) {
        return Some(empty_dict_where_a_set_goes(expected, span));
    }
    if *actual == Type::None && !expected.maybe_none() {
        let missing = Type::Optional(Box::new(expected.clone()));
        return Some(
            Diagnostic::new(format!("{what} should be {}, but this is `None`", a(expected)), span)
                .with_help(format!("a type that can have no value says so with a `?`, as `{missing}`")),
        );
    }
    if actual.maybe_none() && !expected.maybe_none() {
        return Some(might_be_none(span));
    }
    if matches!(actual, Type::Result(..)) && !matches!(expected, Type::Result(..)) {
        return Some(unhandled_given(what, expected, span));
    }
    if let Type::Iterator(item, None) = expected
        && matches!(actual, Type::List(_) | Type::Array(..) | Type::Set(_) | Type::Dict(..))
    {
        return Some(collection_for_an_iterator(what, (item, expected), actual, span));
    }
    None
}

pub(crate) fn mismatch(what: &str, expected: &Type, actual: &Type, span: Span) -> Diagnostic {
    if let Some(problem) = mismatch_of_kind(what, expected, actual, span) {
        return problem;
    }
    let diagnostic =
        Diagnostic::new(format!("{what} should be {}, but this is {}", a(expected), a(actual)), span);
    match (expected, actual) {
        (expected, _) if expected.has_literal() => diagnostic.with_help(LITERAL_HELP),
        (expected, given) if let Some(one) = in_brackets(expected, given) => {
            diagnostic.with_help(format!("`({one})` is a tuple of one thing: take out the brackets, as `{one}`"))
        }
        (Type::Generic(wanted, _), Type::Str) if wanted == "Template" => diagnostic.with_help(
            "write `t` before its quotes, in place of an `f`, as `t\"select * from notes\"`: a value in its `{}`s stays apart from the text",
        ),
        (Type::Generic(wanted, _), Type::Generic(given, _)) if wanted == given => diagnostic.with_help(format!(
            "a generic type's arguments have to be the same on both sides, since a `shared` value or a channel's \
             end is one value, read and written through every name for it: make both {}, or both {}",
            a(expected),
            a(actual)
        )),
        (Type::List(wanted), Type::List(given)) if let Some(help) = each_item_help(wanted, given) => {
            diagnostic.with_help(help)
        }
        (Type::Int | Type::Float | Type::Sized(_), Type::Int | Type::Float | Type::Sized(_)) => {
            converted(diagnostic, expected, actual, span)
        }
        (Type::Int | Type::Float, Type::Str) => {
            let number = if *expected == Type::Int { "int" } else { "float" };
            diagnostic.with_help(format!(
                "read the text as a number, as `{number}.parse(text)?`, or write a number"
            ))
        }
        (Type::Str, Type::Int | Type::Float | Type::Bool) => {
            diagnostic.with_help("turn it into text with an f-string, as `f\"{count}\"`, or `str(count)`")
        }
        (Type::Array(..), Type::List(_)) => diagnostic.with_help(format!(
            "an array is written out item by item, or made with `{expected}()`, each item its type's zero, and then set",
        )),
        (Type::Iterator(_, None), Type::Iterator(_, Some(_))) => diagnostic.with_help(FAILING_GENERATOR_HELP),
        // `work: () -> None`, and `work: ()`, given one that gives nothing back.
        (wanted, Type::Arrow(_, given)) if gives_nothing(given) && takes_none(wanted) => {
            diagnostic.with_help(NOTHING_HELP)
        }
        (Type::Arrow(..), Type::Function(key)) => {
            let name = own_name(key);
            diagnostic.with_help(format!(
                "`{name}` has to take and give back what {} says, with no `ref` parameter or type parameters of its own",
                a(expected)
            ))
        }
        (Type::Generic(wanted, _), given) if wanted == crate::lock::SHARED && given.is_known() => diagnostic
            .with_help(
                "a plain value never becomes `shared` by itself: make the shared one on a line of its own, as \
                 `shared scores = ...`, and give that name here",
            ),
        (Type::Generic(wanted, held), given) if wanted == "Secret" && held.first() == Some(given) => {
            diagnostic.with_help("make a `Secret` of it, as `Secret.of(text)`")
        }
        (Type::None, given) if given.is_known() => diagnostic.with_help(format!(
            "what holds only `None` takes nothing else: say what it may hold, as `mut found: list[{given}?] = [None] * 3`"
        )),
        (wanted, given) if let Some(help) = member_said_first(wanted, given) => diagnostic.with_help(help),
        _ => match another_collection(expected, actual).or_else(|| another_kind(expected, actual)) {
            Some(help) => diagnostic.with_help(help),
            None => diagnostic,
        },
    }
}

/// What to do with a list, set or dict of narrower items given where a union with a wider one goes,
/// as a `list[int]` where a `bool | list[int | str]` goes: only what's one of a union's types goes
/// there, but a name declared with the wider type takes it.
pub(crate) fn member_said_first(expected: &Type, actual: &Type) -> Option<String> {
    let Type::Union(members) = expected.without_none() else { return None };
    let (name, same): (_, fn(&Type) -> bool) = match actual {
        Type::List(_) => ("items", |ty| matches!(ty, Type::List(_))),
        Type::Set(_) => ("seen", |ty| matches!(ty, Type::Set(_))),
        Type::Dict(..) => ("rows", |ty| matches!(ty, Type::Dict(..))),
        _ => return None,
    };
    let mut alike = members.iter().filter(|member| same(member));
    let (Some(member), None) = (alike.next(), alike.next()) else { return None };
    let fits = match (member, actual) {
        (Type::List(wanted), Type::List(given)) | (Type::Set(wanted), Type::Set(given)) => {
            widens(wanted, given)
        }
        (Type::Dict(key, wanted), Type::Dict(held, given)) => widens(key, held) && widens(wanted, given),
        _ => false,
    };
    fits.then(|| {
        format!(
            "what goes where a union does is one of its types: give this a name with that type first, as \
             `{name}: {member} = ...`, and give that name here"
        )
    })
}

/// Whether a value of type `given` goes where `wanted` does by being one of its types or by being
/// there at all, or isn't known yet.
fn widens(wanted: &Type, given: &Type) -> bool {
    match wanted {
        _ if wanted == given || !given.is_known() => true,
        Type::Optional(inner) => *given == Type::None || widens(inner, given),
        Type::Union(members) => match given {
            Type::Union(others) => others.iter().all(|other| members.contains(other)),
            given => members.contains(given),
        },
        _ => false,
    }
}

/// How the type of a function that gives nothing back is written.
pub(crate) const NOTHING_HELP: &str = "the type of a function that gives nothing back is written `() -> nothing`, with what it takes in the brackets";

/// Whether what a function gives back is nothing, or that or a failure.
fn gives_nothing(returns: &Type) -> bool {
    match returns {
        Type::Result(held, _) => **held == Type::Unit,
        returns => *returns == Type::Unit,
    }
}

/// Whether this is what another language writes for a function that gives nothing back, as
/// `() -> None`, `() -> ()` or only `()`.
fn takes_none(wanted: &Type) -> bool {
    let none = |ty: &Type| *ty == Type::None || matches!(ty, Type::Tuple(items) if items.is_empty());
    match wanted {
        Type::Arrow(_, returns) => match &**returns {
            Type::Result(held, _) => none(held),
            returns => none(returns),
        },
        Type::Optional(held) => takes_none(held),
        wanted => none(wanted) && *wanted != Type::None,
    }
}

/// What makes text of bytes and bytes of text, and a duration of a number.
fn another_kind(expected: &Type, actual: &Type) -> Option<&'static str> {
    let duration = |ty: &Type| *ty == Type::named("Duration");
    Some(match (expected, actual) {
        (Type::Str, Type::Bytes) => "read the bytes as text, as `data.decode()?`",
        (Type::Bytes, Type::Str) => "make bytes of the text, as `text.encode()`",
        (wanted, Type::Int | Type::Float) if duration(wanted) => {
            "write its unit after the number, as `2s` or `500ms`, or for one worked out `1s * count`"
        }
        (Type::Int | Type::Float, given) if duration(given) => {
            "take a number from it, as `wait.as_seconds()` or `wait.as_millis()`"
        }
        _ => return None,
    })
}

/// What makes the collection that's wanted from one that holds the same things.
fn another_collection(expected: &Type, actual: &Type) -> Option<&'static str> {
    Some(match (expected, actual) {
        (Type::List(wanted), Type::Dict(key, _)) if wanted == key => {
            "take its keys, as `list(ages)`, or its values, as `list(ages.values())`"
        }
        (Type::List(wanted), Type::Str) if **wanted == Type::Str => {
            "split it, as `line.split(\",\")`, or take its characters, as `list(line)`"
        }
        (Type::Str, Type::List(given)) if **given == Type::Str => "join them, as `\", \".join(names)`",
        (Type::List(wanted), given) if *given != Type::Str && items_are(given, wanted) => {
            "make a list of what it holds, as `list(names)`"
        }
        (Type::Set(wanted), given) if *given != Type::Str && items_are(given, wanted) => {
            "make a set of what it holds, as `set(names)`"
        }
        (Type::Dict(key, value), Type::List(pair)) if matches!(&**pair, Type::Tuple(both) if *both == [(**key).clone(), (**value).clone()]) => {
            "make a dict of the pairs, as `{name: age for name, age in pairs}`"
        }
        _ => return None,
    })
}

/// Whether a loop over `ty`, one of the collections a list can be made from, goes over `item`s.
fn items_are(ty: &Type, item: &Type) -> bool {
    match ty {
        Type::List(held) | Type::Set(held) | Type::Array(held, _) | Type::Iterator(held, None) => {
            **held == *item
        }
        Type::Tuple(items) => !items.is_empty() && items.iter().all(|each| each == item),
        Type::Generic(name, held) if matches!(name.as_str(), "Deque" | "SortedSet") => {
            held.first() == Some(item)
        }
        Type::Named(name) => name == "Args" && *item == Type::Str,
        _ => false,
    }
}

/// A type for the start of a sentence: `Enemy` for a named type, "a list" for the others.
pub(crate) fn describe(ty: &Type) -> String {
    match ty {
        Type::Named(name) | Type::Param(name) => format!("`{name}`"),
        other => article(&other.kind()),
    }
}

/// What's wrong with the width a format starts with, if anything, with what to write instead.
fn bad_width(width: &Width, rest: &str, ty: &Type) -> Option<(String, String)> {
    let Width { side, zeros, at_least, .. } = *width;
    if at_least == 0 || at_least > MOST_WIDE {
        let message = format!("a width is from 1 to {MOST_WIDE} characters, not {at_least}");
        return Some((message, "write how many characters it takes at least, as `{name:<12}`".to_owned()));
    }
    if !zeros {
        return None;
    }
    if side.is_some() {
        let message = "a `0` before the width already says which side the zeros go".to_owned();
        let help = format!(
            "write `{{n:0{at_least}{rest}}}` for zeros after the sign, or `{{n:0>{at_least}{rest}}}` before it"
        );
        return Some((message, help));
    }
    if rest.starts_with(',') {
        let message = "zeros and thousands separators don't go together".to_owned();
        return Some((message, format!("fill with spaces, as `{{n:{at_least}{rest}}}`, or drop the `,`")));
    }
    let number = matches!(ty, Type::Int | Type::Float | Type::Sized(_) | Type::Unknown);
    (!number).then(|| {
        let message = format!("zeros go before a number, and this is {}", a(ty));
        (message, format!("say the side to fill with them, as `{{text:0>{at_least}}}`"))
    })
}

/// An f-string format spec that doesn't fit its value, or `None` when it fits.
/// A spec is an optional width, as `<12`, `>8`, `*^9` or `02`, then an optional `,` for thousands
/// separators, an optional `.N` for decimal places, and an optional `f` or `d`. Anything takes a
/// width, and only a number the rest.
pub(crate) fn bad_spec(spec: &str, ty: &Type, span: Span) -> Option<Diagnostic> {
    const FORMS: &str = "a format is an optional width, as `<12`, `>8` or `02`, then `,` for thousands separators, then `.N` for N decimal places, then `f` or `d`: like `{name:<12}`, `{x:>8.2f}` or `{n:,}`";
    if spec.contains('{') {
        return Some(Diagnostic::new("a format is written out, with no `{}` in it", span).with_help(
            "for a width that's worked out, pad the text, as `{str(value).rjust(width)}`, or `ljust` or `center`",
        ));
    }
    let (width, inner) = match fennec_syntax::format::width(spec) {
        Some((width, inner)) => (Some(width), inner),
        None => (None, spec),
    };
    if let Some((message, help)) = width.and_then(|width| bad_width(&width, inner, ty)) {
        return Some(Diagnostic::new(message, span).with_help(help));
    }
    let rest = inner.strip_prefix(',').unwrap_or(inner);
    let (places, kind) = match rest.strip_prefix('.') {
        Some(rest) => {
            let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            let (number, kind) = rest.split_at(digits);
            if number.parse::<usize>().is_err() {
                return Some(
                    Diagnostic::new(format!("`{spec}` needs a number after `.`"), span).with_help(FORMS),
                );
            }
            (true, kind)
        }
        None => (false, rest),
    };
    if !matches!(kind, "" | "d" | "f") {
        let percent = "a percent is worked out, as `{share * 100:.1f}%`";
        let help = if kind == "%" { percent } else { FORMS };
        return Some(Diagnostic::new(format!("Fennec has no format `{spec}`"), span).with_help(help));
    }
    // A sized integer formats as an int does, and an `f32` as a float.
    let number = match ty {
        Type::Sized(num) if num.is_float() => &Type::Float,
        Type::Sized(_) => &Type::Int,
        other => other,
    };
    let help = match (number, kind, places) {
        (Type::Unknown, _, _)
        | (Type::Int, "" | "d", false)
        | (Type::Float, "" | "f", false)
        | (Type::Int | Type::Float, "" | "f", true) => return None,
        (_, _, _) if inner.is_empty() => return None,
        (Type::Int, "f", false) => "say how many decimal places, like `.2f`",
        (Type::Int, "d", true) => {
            "`d` shows a whole number: drop the `.N`, or write `.Nf` for decimal places"
        }
        (Type::Float, "d", _) => {
            "show it with no decimal places with `.0f`, or round it to an int with `round(x)`"
        }
        (Type::Str, _, _) => {
            "drop the format, or read the text as a number first, as `{float.parse(text)?:.2f}`"
        }
        _ => "only an int or a float takes more than a width: turn it into one first, or drop the rest",
    };
    Some(Diagnostic::new(format!("the format `{spec}` doesn't apply to {}", a(ty)), span).with_help(help))
}

/// `.NotFound` where more than one of the errors it could be has that case, matched or built: it
/// names each and shows each written out.
pub(crate) fn shared_case(owners: &[String], case: &str, span: Span) -> Diagnostic {
    let shown: Vec<String> = owners.iter().map(|owner| format!("`{owner}`")).collect();
    let named = match shown.split_last() {
        Some((last, [only])) => format!("both {only} and {last}"),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    };
    let written: Vec<String> = owners.iter().map(|owner| format!("`{owner}.{case}(...)`")).collect();
    let message = format!("`.{case}` is a case of {named}, so say which");
    let help = format!("write which: {}", written.join(" or "));
    Diagnostic::new(message, span).with_help(help)
}

/// How to compare what `shared` values hold, said where one is compared outside its lock.
pub(crate) const SHARED_COMPARED_FIX: &str = "compare where it's true, inside the lock: `lock ana, ben:` then `ana == ben`; to ask whether two are the same one, compare the keys or `Id`s they were found by";

/// `==`, `!=` or `in` on a value holding a `shared` one, which `what` names.
pub(crate) fn shared_compared(what: &str, at: Span) -> Diagnostic {
    Diagnostic::new(
        format!("{what} can't compare a `shared` value: what it holds is read under its lock, and the answer would be old by the time it's used"),
        at,
    )
    .with_help(SHARED_COMPARED_FIX)
}

/// `==`, `!=` or `in`, which `what` names, on a handle of `kind`, or on what holds one when not
/// `bare` (`values.rs`), with what to compare instead. A `shared` value and a capability are said
/// in their own words.
pub(crate) fn handle_compared(what: &str, kind: crate::values::Handle, bare: bool, at: Span) -> Diagnostic {
    let instead =
        if bare { "compare what it gives or holds instead" } else { "compare its plain fields instead" };
    match kind {
        crate::values::Handle::Shared => shared_compared(what, at),
        crate::values::Handle::Capability if bare => capability_compared(what, at),
        crate::values::Handle::Capability => capability_compared(what, at).with_help(instead),
        other => Diagnostic::new(
            format!(
                "{what} can't compare {}: a handle is used through its methods, not compared",
                other.said()
            ),
            at,
        )
        .with_help(instead),
    }
}

/// `==`, `!=` or `in` on a capability, which `what` names.
pub(crate) fn capability_compared(what: &str, at: Span) -> Diagnostic {
    Diagnostic::new(
        format!("{what} can't compare a capability: it's how a program reaches outside itself, not a value"),
        at,
    )
    .with_help("compare what you read or got through it instead")
}

/// `with value as name:` where `value` isn't a source: it lends nothing for a block, so `name`
/// would only be a copy, and a change to it, as `with total as ref running: running += 10`,
/// would change nothing.
pub(crate) fn with_takes_a_source((name, value): (&str, &fennec_syntax::Expr), ty: &Type) -> Diagnostic {
    let help = match &value.kind {
        _ if name.is_empty() => "take the `with` off, and write its block's lines after it".to_owned(),
        ExprKind::Name(given) => format!(
            "to change `{given}`, change it where it is, as `{given} += 1`, or give it another name for several changes with `ref {name} = {given}`"
        ),
        _ => format!(
            "to change it, change it where it is, or give it another name for several changes with `ref {name} = {}`",
            fennec_syntax::short_text(value).unwrap_or_else(|| "...".to_owned())
        ),
    };
    Diagnostic::new(
        format!("a `with` takes a source, which lends something for a block, but this is {}", a(ty)),
        value.span,
    )
    .with_help(help)
}

/// A `return` or `yield` in a `parallel` round: the rounds run at once, so one can't leave the
/// function while the others run on.
pub(crate) fn leaves_a_round(word: &str, span: Span) -> Diagnostic {
    let message = format!(
        "a `parallel` round can't `{word}`: its rounds run at once, so one can't leave the function while the others run"
    );
    Diagnostic::new(message, span)
        .with_help("`continue` ends this round, and `break` stops new rounds from starting")
}

/// A `parallel(xs)` that no loop goes straight over, as `kept = parallel(xs)`: there are no rounds
/// to run at once, so what goes over it later would run one at a time.
pub(crate) fn parallel_with_no_rounds(span: Span) -> Diagnostic {
    Diagnostic::new("`parallel` runs the rounds of a loop at once, and there's no loop straight over it here", span)
        .with_help(
            "loop over it, as `for item in parallel(items):` or `[work(item) for item in parallel(items)]`, with `enumerate(parallel(items))` for each one's position; where nothing has to run at once, take `parallel` off",
        )
}

/// `enumerate(parallel(server))`: there's no last connection, and rounds start as they come.
pub(crate) fn numbered_connections(span: Span) -> Diagnostic {
    Diagnostic::new(
        "`enumerate` can't number a server's connections, whose rounds run as each one comes",
        span,
    )
    .with_help("write `for conn in parallel(server):`, and count them in a `shared` value")
}

/// A `for ref` over `parallel(xs)` whose body reads `xs`: the other rounds change `xs` while it
/// reads, at once.
pub(crate) fn round_reads_its_items(items: &str, span: Span) -> Diagnostic {
    let message = format!(
        "a `for ref` over `parallel({items})` can't read `{items}` in its body: its rounds run at once, and the others change it as it reads"
    );
    Diagnostic::new(message, span).with_help(
        "read what the body needs before the loop, or loop without `parallel` to go one item at a time",
    )
}
