//! The type checker's tests, as one program. Each test checks a small Fennec program and
//! compares what the checker reports, message by message, with the code each one points at.

mod builtins;
mod calls;
mod cases;
mod constants;
mod durations;
mod errors;
mod generics;
mod intrinsics;
mod kept;
mod keys;
mod leading_dot;
mod lent;
mod library;
mod list_patterns;
mod loops;
mod lost;
mod mutation;
mod names;
mod narrowing;
mod once;
mod put_first;
mod returns;
mod safety;
mod shared;
mod signatures;
mod strict;
mod typed;
mod types;
mod unions;

use fennec_check::{Signatures, Type};

/// Removes the indentation the test's own source code adds to a Fennec program. Fennec
/// strings use double quotes, so single quotes stand in for them in the tests.
fn dedent(text: &str) -> String {
    let text = &text.replace('\'', "\"");
    let indent = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let lines: Vec<&str> = text.lines().map(|line| line.get(indent..).unwrap_or("")).collect();
    format!("{}\n", lines.join("\n").trim_matches('\n'))
}

/// The message of the problem a `def` that gives back a value without writing its type has.
const MISSING_RETURN_TYPE: &str = "so its return type has to be written";

/// The message of the problem a `main` whose last line gives back a value has.
const UNUSED_LAST: &str = "the last line of `main` gives back a value that nothing uses";

/// The message of the problem a `def` that can fail without saying `fails` has.
const MISSING_FAILS: &str = "so its signature says `fails";

/// The message of the problem a `def` whose value is its last line without `return` has.
const MISSING_RETURN: &str = "a `def` gives its value with `return`";

/// A program as `fennec fix` leaves it, with the types its `def`s give back, how they fail, and
/// the `return` before each value, written in, and what checking that finds. Most tests are about
/// something else, so their programs leave them out.
fn with_return_types(source: String) -> (String, Found) {
    let mut source = source;
    let mut found = found_in(&source);
    for _ in 0..4 {
        let Ok(Err(diagnostics)) = &found else { break };
        let missing: Vec<fennec_syntax::Diagnostic> = diagnostics
            .iter()
            .filter(|diagnostic| {
                diagnostic.message.ends_with(MISSING_RETURN_TYPE)
                    || diagnostic.message.contains(MISSING_FAILS)
                    || [MISSING_RETURN, UNUSED_LAST].contains(&diagnostic.message.as_str())
            })
            .cloned()
            .collect();
        let Some(fixed) = fennec_syntax::apply_fixes(&source, 0, &missing) else { break };
        found = found_in(&fixed);
        source = fixed;
    }
    (source, found)
}

/// What checking a program found, or why it doesn't parse.
type Found = Result<Result<Signatures, Vec<fennec_syntax::Diagnostic>>, fennec_syntax::Diagnostic>;

fn found_in(source: &str) -> Found {
    Ok(fennec_check::check(&fennec_syntax::parse(source)?))
}

/// Checks a program, returning its signatures or every problem as `message @ code`. The
/// return types its `def`s give back are written in first.
fn check(text: &str) -> Result<Signatures, Vec<String>> {
    let (source, found) = with_return_types(dedent(text));
    as_problems(&source, found)
}

/// Checks a program exactly as it's written.
fn check_as_written(source: &str) -> Result<Signatures, Vec<String>> {
    as_problems(source, found_in(source))
}

/// What was found in a program, each problem as `message @ code`.
fn as_problems(source: &str, found: Found) -> Result<Signatures, Vec<String>> {
    let found = found.map_err(|diagnostic| vec![format!("parse: {}", diagnostic.message)])?;
    found.map_err(|diagnostics| {
        diagnostics
            .iter()
            .map(|diagnostic| {
                let start = usize::try_from(diagnostic.span.start).unwrap_or(0);
                let end = usize::try_from(diagnostic.span.end).unwrap_or(0);
                format!("{} @ {}", diagnostic.message, source.get(start..end).unwrap_or("?"))
            })
            .collect()
    })
}

/// What the checker reports about a program exactly as it's written.
fn problems_as_written(text: &str) -> Vec<String> {
    check_as_written(&dedent(text)).err().unwrap_or_default()
}

/// What the checker reports about a program: nothing when it's fine.
fn problems(text: &str) -> Vec<String> {
    check(text).err().unwrap_or_default()
}

/// The help on each problem.
fn helps(text: &str) -> Vec<String> {
    match with_return_types(dedent(text)).1 {
        Err(_) => vec!["parse error".to_owned()],
        Ok(Ok(_)) => Vec::new(),
        Ok(Err(diagnostics)) => {
            // A fix to make by hand is shown as `change: ...` where there's no help.
            let help = |diagnostic: fennec_syntax::Diagnostic| match (diagnostic.help, diagnostic.hint) {
                (Some(help), _) => help,
                (None, Some(hint)) => format!("change: {}", hint.says),
                (None, None) => String::new(),
            };
            diagnostics.into_iter().map(help).collect()
        }
    }
}

/// The problems in statements, wrapped in a `main` that receives `stdout`.
fn in_main(body: &str) -> Vec<String> {
    in_main_after("", body)
}

/// The problems in statements, wrapped in a `main` after some declarations.
fn in_main_after(declarations: &str, body: &str) -> Vec<String> {
    let body: String = dedent(body).lines().map(|line| ["    ", line, "\n"].concat()).collect();
    // `main` gives back nothing, whatever its last statement is.
    problems(&format!("{declarations}\ndef main(stdout: Stdout):\n{body}    pass\n"))
}

/// The return type inferred for a function, or the problems that stopped the check.
fn returns(text: &str, function: &str) -> Result<Type, Vec<String>> {
    let signatures = check(text)?;
    signatures
        .get(function)
        .map(|signature| signature.returns.clone())
        .ok_or_else(|| vec![format!("no {function}")])
}

fn list(item: Type) -> Type {
    Type::List(Box::new(item))
}

fn optional(inner: Type) -> Type {
    Type::Optional(Box::new(inner))
}

fn result(value: Type, error: Type) -> Type {
    Type::Result(Box::new(value), Box::new(error))
}

fn named(name: &str) -> Type {
    Type::Named(name.to_owned())
}
