//! A measuring probe, changing nothing the check does. With `FENNEC_PROBE_NESTED_OPTIONAL` set
//! to a file, the check adds to the end of that file each place an optional of an optional, `T??`, forms once
//! generics are worked out: each expression whose type holds one though nothing inside it does,
//! and each signature that holds one. A name read that holds one, or what's built of something
//! that does, is where it went, not where it formed, so it isn't written.

use std::collections::HashMap;

use fennec_syntax::{Expr, ExprKind};

use crate::checker::Checker;
use crate::types::Type;

/// Turns the probe on.
const PROBE: &str = "FENNEC_PROBE_NESTED_OPTIONAL";

/// Adds each place a `T??` forms to the probe's file, one line each, tab-separated: `T??`, `std` or `program`, the
/// function's key, what forms it, the type of what it's read from or called on, and the type.
pub(crate) fn nested_optionals(checker: &mut Checker) {
    let Some(file) = std::env::var_os(PROBE) else { return };
    let mut lines = Vec::new();
    for (key, body) in &checker.typed {
        let Some(entry) = checker.program.functions.get(key) else { continue };
        let origin = if entry.prelude { "std" } else { "program" };
        let mut shapes: HashMap<(u32, u32), &Expr> = HashMap::new();
        fennec_syntax::read::in_function(&entry.def, &mut |expr| {
            shapes.entry((expr.span.start, expr.span.end)).or_insert(expr);
        });
        let nested: Vec<(&(u32, u32), &Type)> =
            body.exprs.iter().filter(|(_, ty)| holds_nested(ty)).collect();
        for &(span, ty) in &nested {
            let inside =
                nested.iter().any(|(other, _)| *other != span && span.0 <= other.0 && other.1 <= span.1);
            let Some(expr) = shapes.get(span) else { continue };
            if inside || matches!(expr.kind, ExprKind::Name(_)) {
                continue;
            }
            let (shape, from) = shape(expr, &body.exprs);
            lines.push(format!("T??\t{origin}\t{key}\t{shape}\t{from}\t{ty}\t{}..{}", span.0, span.1));
        }
        let Some(found) = checker.signature_found(key) else { continue };
        let mut signature: Vec<Type> = found.params.iter().map(|param| checker.settled(&param.ty)).collect();
        signature.push(checker.settled(&found.returns));
        if signature.iter().any(holds_nested) {
            let shown: Vec<String> = signature.iter().map(ToString::to_string).collect();
            lines.push(format!("T??\t{origin}\t{key}\tsignature\t-\t{}\t-", shown.join(", ")));
        }
    }
    lines.sort();
    lines.dedup();
    if lines.is_empty() {
        return;
    }
    let text: String = lines.into_iter().map(|line| line + "\n").collect();
    // One write of every line, so checks running at once add whole lines. A probe that can't
    // write fails the check, so a measure can't come back empty for that.
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .and_then(|mut out| std::io::Write::write_all(&mut out, text.as_bytes()));
    if let Err(problem) = written {
        let message = format!("{PROBE}: couldn't write to {}: {problem}", file.to_string_lossy());
        checker.diagnostics.push(fennec_syntax::Diagnostic::new(message, fennec_syntax::Span::default()));
    }
}

/// Whether `ty` is or holds an optional of something that can already be `None`.
fn holds_nested(ty: &Type) -> bool {
    match ty {
        Type::Optional(inner) if matches!(**inner, Type::Optional(_) | Type::None) => true,
        other => other.children().into_iter().any(holds_nested),
    }
}

/// What an expression is, for grouping: the method or function called, or the field read, and
/// the type of what it's called on or read from.
fn shape(expr: &Expr, types: &std::collections::BTreeMap<(u32, u32), Type>) -> (String, String) {
    let type_of = |at: &Expr| {
        types.get(&(at.span.start, at.span.end)).map_or_else(|| "?".to_owned(), ToString::to_string)
    };
    match &expr.kind {
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Attr { object, name, .. } => (format!("method .{name}()"), type_of(object)),
            ExprKind::Name(name) => (format!("call {name}()"), "-".to_owned()),
            _ => ("call".to_owned(), type_of(callee)),
        },
        ExprKind::Attr { object, name, .. } => (format!("field .{name}"), type_of(object)),
        ExprKind::Index { object, .. } => ("index".to_owned(), type_of(object)),
        other => {
            (format!("{other:?}").split([' ', '(', '{']).next().unwrap_or("expr").to_owned(), "-".to_owned())
        }
    }
}
