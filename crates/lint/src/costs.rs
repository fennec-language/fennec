//! What may copy or allocate, from what the IR finds. Anything that costs in a `@hot` function or
//! what it calls is a compile error. The rest are hints, a copy made each time round a loop
//! included: they flag correct code, since every copy is a snapshot as the program says, so they
//! never fail `fennec lint`, but whoever is looking at a hot path wants every one, with where it
//! runs.

use fennec_ir::{Cost, Finding, HotReach, Shared, is_copy_of, shown_name, shown_value};
use fennec_syntax::Diagnostic;

use crate::Lint;

/// How often a finding runs, in words, when that's more than once a call.
fn how_often(finding: &Finding) -> Option<String> {
    match (finding.loops, &finding.called_from_loop) {
        (0, None) => None,
        (0, Some(caller)) => {
            Some(format!("this runs each time `{}` calls it from a loop", shown_name(caller)))
        }
        (1, _) => Some("this runs on every pass of its loop".to_owned()),
        (loops, _) => Some(format!("this runs on every pass of {loops} nested loops")),
    }
}

/// A hint for each place that may copy once, and each that may allocate where it runs often.
pub(crate) fn of(findings: &[Finding]) -> Vec<Lint> {
    findings
        .iter()
        .filter_map(|finding| {
            let rule = match finding.cost {
                Cost::Copy { .. } if finding.per_iteration() => {
                    return Some(Lint::hint("copies", problem(finding)?));
                }
                Cost::Copy { .. } => "copies",
                Cost::Allocation { .. } if finding.is_hot() => "allocates",
                Cost::Allocation { .. } => return None,
            };
            let diagnostic = Diagnostic::new(finding.message(), finding.span);
            let diagnostic = match how_often(finding) {
                Some(often) => diagnostic.with_help(often),
                None => diagnostic,
            };
            Some(Lint::hint(rule, diagnostic))
        })
        .collect()
}

/// Whether anything is copied each time round a loop.
pub(crate) fn copies_each_round(findings: &[Finding]) -> bool {
    findings.iter().any(|finding| finding.per_iteration() && matches!(finding.cost, Cost::Copy { .. }))
}

/// The function a problem is in, as its message says it: the `@hot` one keyed `root`, or one it calls.
pub fn hot_function(function: &str, root: &str) -> String {
    let shown = shown_name(root);
    if is_copy_of(function, root) {
        format!("`@hot` `{shown}`")
    } else {
        format!("`{}`, which `@hot` `{shown}` calls", shown_name(function))
    }
}

pub(crate) fn hot(findings: &[Finding], reach: &HotReach) -> Vec<Diagnostic> {
    let mut problems: Vec<Diagnostic> = findings
        .iter()
        .filter_map(|finding| {
            let (_, root) = reach.reached.iter().find(|(name, _)| *name == finding.function)?;
            let help = match &finding.cost {
                Cost::Allocation { .. } => {
                    "a `@hot` function and what it calls may not allocate: make it before the hot path and pass it in, or take `@hot` off".to_owned()
                }
                Cost::Copy { value, .. } => format!(
                    "a `@hot` function and what it calls may not copy: stop holding `{value}` elsewhere while this changes it, or take `@hot` off"
                ),
            };
            let message = format!("{} in {}", finding.message(), hot_function(&finding.function, root));
            Some(Diagnostic::new(message, finding.span).with_help(help))
        })
        .collect();
    for (span, callee, root) in &reach.unlowered {
        let message = format!(
            "`@hot` `{}` calls `{}`, which can't be shown not to allocate or copy, since it isn't built natively yet",
            shown_name(root),
            shown_name(callee)
        );
        problems.push(Diagnostic::new(message, *span).with_help("take `@hot` off until it is"));
    }
    problems
}

fn problem(finding: &Finding) -> Option<Diagnostic> {
    let Cost::Copy { value, why } = &finding.cost else { return None };
    let (because, later) = match why {
        Shared::HeldBy { name, later } => {
            (format!("{} still holds it and is used again", shown_value(name)), *later)
        }
        Shared::PutInto { container, later } => {
            (format!("it was put into {}, which is used again", shown_value(container)), *later)
        }
        Shared::Caller => ("the caller still holds it".to_owned(), None),
    };
    let when = match &finding.called_from_loop {
        Some(caller) if finding.loops == 0 => {
            format!("each time a loop in `{}` gets here", shown_name(caller))
        }
        _ => "each time round the loop".to_owned(),
    };
    let value = shown_value(value);
    let message = format!("{value} is copied {when}, since {because}");
    let help = format!("to change it where it is, stop holding {value} elsewhere before this changes it");
    let diagnostic = Diagnostic::new(message, finding.span).with_help(help);
    Some(match later {
        Some(later) => diagnostic.also_at(later),
        None => diagnostic,
    })
}

#[cfg(test)]
mod tests {
    use fennec_ir::{Cost, Finding, Shared};
    use fennec_syntax::Span;

    /// A hint names the function that calls it from a loop as it's written, not as the copy the
    /// compiler made of it, named with what it was made for.
    #[test]
    fn a_hint_names_its_caller_as_written() {
        let finding = Finding {
            function: "join[]".to_owned(),
            span: Span::new(0, 1),
            cost: Cost::Allocation { what: "this f-string".to_owned() },
            loops: 0,
            called_from_loop: Some("plays[]".to_owned()),
            every_time: false,
        };
        let hints = super::of(&[finding]);
        let said = hints.iter().filter_map(|hint| hint.diagnostic.help.as_deref()).collect::<Vec<_>>();
        assert_eq!(said, ["this runs each time `plays` calls it from a loop"]);
    }

    /// A copy says which loop makes it again and again: the one it's in, or its caller's.
    #[test]
    fn a_copy_says_whose_loop_it_is_in() {
        let said = |loops: usize, caller: Option<&str>| {
            let why = Shared::HeldBy { name: "before".to_owned(), later: None };
            let finding = Finding {
                function: "adds".to_owned(),
                span: Span::new(0, 1),
                cost: Cost::Copy { value: "names".to_owned(), why },
                loops,
                called_from_loop: caller.map(str::to_owned),
                every_time: true,
            };
            super::problem(&finding).map(|problem| problem.message).unwrap_or_default()
        };
        let since = "since `before` still holds it and is used again";
        assert_eq!(said(1, None), format!("`names` is copied each time round the loop, {since}"));
        assert_eq!(said(1, Some("plays")), format!("`names` is copied each time round the loop, {since}"));
        assert_eq!(
            said(0, Some("plays[int]")),
            format!("`names` is copied each time a loop in `plays` gets here, {since}")
        );
    }
}
