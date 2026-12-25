//! Failures called out of a release's way. A check's failing side calls the runtime to say what went
//! wrong, and that call, never made in a program that works, cost every pass through the function
//! it's in: the runtime's own code for it was inlined there, with its stack, and what's kept in
//! registers across the call was saved on the way in, on every call. `deltablue`'s `execute` saved
//! four registers and made 392 bytes of stack for a `match` that covers every case.
//!
//! So a release calls each through a stub of its own, `fen_cold_…`, never inlined, which keeps
//! every register its caller uses but the vector ones (LLVM's `preserve_most`), and saves them
//! itself on the way to the runtime.
//!
//! The units' text is changed as it goes to LLVM, not as it's emitted: a dev build compiles each
//! function alone, with nothing of the runtime to inline, and what reads emitted text finds the
//! runtime's own names.

use std::borrow::Cow;
use std::collections::BTreeMap;

/// The runtime's functions that only a failing check, or a failure on its way out, calls, and the
/// one that reads a character the program's own code doesn't: of a short text that isn't ASCII.
const SELDOM: [&str; 11] = [
    "fennec_at_call",
    "fennec_dict_missing",
    "fennec_dict_missing_header",
    "fennec_dict_missing_key",
    "fennec_fail",
    "fennec_no_case",
    "fennec_no_match",
    "fennec_out_of_range",
    "fennec_pop_empty",
    "fennec_str_index_char",
    "fennec_trace_frame",
];

/// On a call only a failure makes, so LLVM doesn't count it when it weighs whether to inline the
/// function it's in. Each counted as much as several steps that do run, and a small function that
/// can fail in a few ways stayed a call wherever it was used.
pub(crate) const UNCOUNTED: &str = " \"call-inline-cost\"=\"0\"";

/// The stubs a release's units call: what each function gives back and takes, by its name.
#[derive(Default)]
pub(crate) struct Stubs(BTreeMap<&'static str, (String, String)>);

impl Stubs {
    /// A unit's text calling the stubs, which are noted to be written.
    pub(crate) fn called_in<'t>(&mut self, text: &'t str) -> Cow<'t, str> {
        let mut changed = Cow::Borrowed(text);
        for name in SELDOM {
            let Some((before, after)) = text.split_once(&format!(" @{name}(")) else { continue };
            // Its declaration comes before any call of it.
            let gives = before.lines().next_back().and_then(|line| line.strip_prefix("declare "));
            let (Some(gives), Some((params, _))) = (gives, after.split_once(')')) else { continue };
            let declared = changed.replace(
                &format!("declare {gives} @{name}("),
                &format!("declare preserve_mostcc {gives} @fen_cold_{name}("),
            );
            let call = format!("call {gives} @{name}(");
            let mut parts = declared.split(&call);
            let mut called = parts.next().unwrap_or_default().to_owned();
            for part in parts {
                let (given, rest) = part.split_once('\n').unwrap_or((part, ""));
                called +=
                    &format!("call preserve_mostcc {gives} @fen_cold_{name}({given}{UNCOUNTED}\n{rest}");
            }
            self.0.entry(name).or_insert_with(|| (gives.to_owned(), params.to_owned()));
            changed = Cow::Owned(called);
        }
        changed
    }

    /// The module that defines them, or `None` when no unit calls one.
    pub(crate) fn module(&self) -> Result<Option<String>, String> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let mut module = String::from(crate::header()?);
        for (name, (gives, params)) in &self.0 {
            let given: Vec<String> = params
                .split(", ")
                .filter(|ty| !ty.is_empty())
                .enumerate()
                .map(|(at, ty)| format!("{ty} %a{at}"))
                .collect();
            let given = given.join(", ");
            let (call, back) = if gives == "void" { ("", "void") } else { ("%given = ", "%given") };
            let back = if gives == "void" { back.to_owned() } else { format!("{gives} {back}") };
            module.push_str(&format!(
                "declare {gives} @{name}({params})\n\ndefine preserve_mostcc {gives} @fen_cold_{name}({given}) cold noinline nounwind {{\n  {call}call {gives} @{name}({given})\n  ret {back}\n}}\n\n"
            ));
        }
        Ok(Some(module))
    }
}

#[cfg(test)]
mod tests {
    use super::{SELDOM, Stubs};

    #[test]
    fn a_failure_is_called_through_its_stub_and_nothing_else_changes() {
        let text = "declare void @fennec_fail(i64, i64, i64) #1\ndeclare void @fennec_free(ptr) nounwind\ndefine void @f() #0 {\n  call void @fennec_fail(i64 1, i64 2, i64 3)\n  call void @fennec_free(ptr null)\n  ret void\n}\n";
        let mut stubs = Stubs::default();
        let called = stubs.called_in(text);
        assert_eq!(
            called,
            "declare preserve_mostcc void @fen_cold_fennec_fail(i64, i64, i64) #1\ndeclare void @fennec_free(ptr) nounwind\ndefine void @f() #0 {\n  call preserve_mostcc void @fen_cold_fennec_fail(i64 1, i64 2, i64 3) \"call-inline-cost\"=\"0\"\n  call void @fennec_free(ptr null)\n  ret void\n}\n"
        );
        let module = stubs.module().unwrap().unwrap();
        assert!(
            module.contains(
                "define preserve_mostcc void @fen_cold_fennec_fail(i64 %a0, i64 %a1, i64 %a2) cold noinline nounwind {\n  call void @fennec_fail(i64 %a0, i64 %a1, i64 %a2)\n"
            ),
            "{module}"
        );
        assert!(!module.contains("fennec_no_match"), "only what's called has a stub: {module}");
    }

    #[test]
    fn a_program_that_checks_nothing_has_no_stubs() {
        let mut stubs = Stubs::default();
        let text = "define void @f() #0 {\n  ret void\n}\n";
        assert!(matches!(stubs.called_in(text), std::borrow::Cow::Borrowed(same) if same == text));
        assert_eq!(stubs.module(), Ok(None));
    }

    #[test]
    fn what_the_runtime_gives_back_comes_through_the_stub() {
        let text = "declare i64 @fennec_str_index_char(i64, i64) nounwind\ndefine i64 @f() #0 {\n  %t = call i64 @fennec_str_index_char(i64 1, i64 2)\n  ret i64 %t\n}\n";
        let mut stubs = Stubs::default();
        let called = stubs.called_in(text);
        assert!(
            called.contains("%t = call preserve_mostcc i64 @fen_cold_fennec_str_index_char(i64 1, i64 2) \"call-inline-cost\"=\"0\"\n"),
            "{called}"
        );
        let module = stubs.module().unwrap().unwrap();
        assert!(
            module
                .contains("  %given = call i64 @fennec_str_index_char(i64 %a0, i64 %a1)\n  ret i64 %given\n"),
            "{module}"
        );
    }

    /// A name that isn't the runtime's would never be in a program's text, and change nothing.
    #[test]
    fn each_is_the_runtimes() {
        let exports = include_str!("../../runtime/src/lib.rs");
        for name in SELDOM {
            assert!(
                exports.lines().any(|line| line.trim_start().starts_with(&format!("{name}("))),
                "the runtime doesn't export {name}"
            );
        }
    }
}
