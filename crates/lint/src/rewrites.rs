//! Lints with one plain way to say a thing, which `fennec fix` writes.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use fennec_syntax::{
    BinOp, Diagnostic, Edit, Expr, ExprKind, FStrPart, FnDef, Module, Pattern, Sources, Span, Stmt, StmtKind,
    TokenKind, UnaryOp, apply_fixes, lex_source, parse, read,
};

use crate::Lint;
use crate::sizes::{blocks, functions};

/// The source in `span`, as it is. An expression's holds every bracket in it, and leaves out those
/// around it.
pub(crate) fn raw(sources: &Sources, span: Span) -> Option<String> {
    let (_, text, base) = sources.file_at(span)?;
    let start = usize::try_from(span.start.checked_sub(base)?).ok()?;
    let end = usize::try_from(span.end.checked_sub(base)?).ok()?;
    Some(text.get(start..end)?.to_owned())
}

/// `span` with the `opened` brackets just after it that close ones in it, and the `closed` ones just
/// before it that ones in it close.
fn widened(sources: &Sources, span: Span, (opened, closed): (usize, usize)) -> Option<Span> {
    let (_, file, base) = sources.file_at(span)?;
    let mut start = usize::try_from(span.start.checked_sub(base)?).ok()?;
    let mut end = usize::try_from(span.end.checked_sub(base)?).ok()?;
    for _ in 0..closed {
        start = file.get(..start)?.trim_end().strip_suffix('(')?.len();
    }
    for _ in 0..opened {
        end = file.len() - file.get(end..)?.trim_start().strip_prefix(')')?.len();
    }
    Some(Span { start: base + u32::try_from(start).ok()?, end: base + u32::try_from(end).ok()? })
}

/// Lints whose fixes leave no bracket without its other half and lose no comment. A fix of a statement
/// or an argument can run up to an expression in it, whose span leaves out the brackets around it, as
/// the last one of `while (i < n):`. So the fix takes that one too. One that writes several lines as
/// one puts the comments between them above it. Where neither can be done, there is no fix.
pub(crate) fn with_whole_fixes(mut found: Vec<Lint>, sources: &Sources) -> Vec<Lint> {
    for lint in &mut found {
        let fixes = &mut lint.diagnostic.fixes;
        let whole = whole_brackets(fixes, sources).and_then(|whole| with_comments(whole, sources));
        *fixes = whole.unwrap_or_default();
    }
    found
}

/// A lint's fixes with the comments they'd take out put on lines of their own above the first. Fixes
/// that only take code out, as an item nothing uses, take its comments along.
fn with_comments(mut fixes: Vec<Edit>, sources: &Sources) -> Option<Vec<Edit>> {
    if fixes.iter().all(|fix| fix.text.is_empty()) {
        return Some(fixes);
    }
    let mut lost = Vec::new();
    for fix in &fixes {
        lost.extend(comments(&raw(sources, fix.span)?)?);
    }
    for fix in &fixes {
        for comment in comments(&fix.text)? {
            lost.iter().position(|lost| *lost == comment).map(|at| lost.remove(at));
        }
    }
    if lost.is_empty() {
        return Some(fixes);
    }
    let first = fixes.iter_mut().min_by_key(|fix| fix.span.start)?;
    let (_, text, base) = sources.file_at(first.span)?;
    let before = text.get(..usize::try_from(first.span.start.checked_sub(base)?).ok()?)?;
    let indent = before.get(before.rfind('\n').map_or(0, |newline| newline + 1)..)?;
    if !indent.trim().is_empty() {
        return None;
    }
    let above: String = lost.iter().map(|comment| format!("{comment}\n{indent}")).collect();
    first.text.insert_str(0, &above);
    Some(fixes)
}

/// The comments in a piece of a program, or `None` if it can't be read alone.
fn comments(text: &str) -> Option<Vec<String>> {
    if !text.contains('#') {
        return Some(Vec::new());
    }
    // Read inside brackets of its own, where a line's end and its indent mean nothing.
    let around = text.matches(')').count() + 1;
    let inside = format!("{}{text}", "(".repeat(around));
    let found = lex_source(&inside).ok()?.comments;
    found.iter().map(|span| inside.get(span.start as usize..span.end as usize).map(str::to_owned)).collect()
}

fn whole_brackets(fixes: &[Edit], sources: &Sources) -> Option<Vec<Edit>> {
    let mut whole = Vec::new();
    for fix in fixes {
        let (before, after) = (lone_brackets(&raw(sources, fix.span)?)?, lone_brackets(&fix.text)?);
        let lone = (before.0.saturating_sub(after.0), before.1.saturating_sub(after.1));
        whole.push(Edit { span: widened(sources, fix.span, lone)?, text: fix.text.clone() });
    }
    Some(whole)
}

/// Whether each text of several lines still reads the same once `span` is `written`. A change that
/// moves lines in or out moves a text's own lines too, and one that ends beside its last words, as
/// `"""one\n    two"""` does, holds the spaces its lines start with.
pub(crate) fn keeps_texts(sources: &Sources, span: Span, written: &str) -> bool {
    if !written.contains("\"\"\"") {
        return true;
    }
    let Some((_, before, base)) = sources.file_at(span) else { return false };
    let fix = Diagnostic::new("", span).with_fix(span, written);
    let after = apply_fixes(before, base, &[fix]).and_then(|after| long_texts(&after));
    after.is_some_and(|after| long_texts(before) == Some(after))
}

/// The texts in `source` that have a line's end in them, in the order they're written.
fn long_texts(source: &str) -> Option<Vec<String>> {
    let module = parse(source).ok()?;
    let mut found = Vec::new();
    read::exprs(&module, &mut |expr| match &expr.kind {
        ExprKind::Str(text) => found.extend(text.contains('\n').then(|| text.clone())),
        ExprKind::FStr(parts) => found.extend(parts.iter().filter_map(|part| match part {
            FStrPart::Text(text) => text.contains('\n').then(|| text.clone()),
            FStrPart::Expr { .. } => None,
        })),
        _ => {}
    });
    Some(found)
}

/// How many `(` in `text` have no `)` after them there, and how many `)` have no `(` before them,
/// or `None` if it can't be read alone. One in a string or a comment isn't a bracket.
fn lone_brackets(text: &str) -> Option<(usize, usize)> {
    if !text.contains(['(', ')']) {
        return Some((0, 0));
    }
    // Read inside brackets of its own, where a line's end and its indent mean nothing.
    let around = text.matches(')').count() + 1;
    let inside = format!("{}{text}", "(".repeat(around));
    let (mut opened, mut closed) = (0, 0);
    for token in lex_source(&inside).ok()?.tokens.iter().skip(around) {
        if token.kind != TokenKind::Punct {
            continue;
        }
        match inside.get(token.span.start as usize..token.span.end as usize)? {
            "(" => opened += 1,
            ")" if opened > 0 => opened -= 1,
            ")" => closed += 1,
            _ => {}
        }
    }
    Some((opened, closed))
}

/// The source of an operand that's going beside a new operator, in brackets if it needs them:
/// its span leaves out its own.
pub(crate) fn operand(sources: &Sources, expr: &Expr) -> Option<String> {
    let text = raw(sources, expr.span)?;
    let loose = matches!(expr.kind, ExprKind::Binary { .. } | ExprKind::Unary { .. } | ExprKind::Cond { .. });
    Some(if loose { format!("({text})") } else { text })
}

/// Whether an expression is a `bool` for certain: `True`, `False`, a comparison, `not`, `and`,
/// `or`, or a parameter written as a `bool` that nothing in the function binds again. A `bool?`
/// compared with `True` isn't the same as the `bool?` itself, so only these can lose the `== True`.
fn surely_bool(expr: &Expr, def: &FnDef, rebound: &HashSet<String>) -> bool {
    match &expr.kind {
        ExprKind::Bool(_) | ExprKind::Unary { op: UnaryOp::Not, .. } => true,
        ExprKind::Binary { op, .. } => matches!(
            op,
            BinOp::Eq
                | BinOp::NotEq
                | BinOp::Lt
                | BinOp::LtEq
                | BinOp::Gt
                | BinOp::GtEq
                | BinOp::And
                | BinOp::Or
                | BinOp::In
                | BinOp::NotIn
                | BinOp::Is
                | BinOp::IsNot
        ),
        ExprKind::Name(name) => {
            !rebound.contains(name)
                && def.params.iter().any(|param| {
                    param.name == *name
                        && param
                            .ty
                            .as_ref()
                            .is_some_and(|ty| ty.name == "bool" && !ty.optional && ty.args.is_empty())
                })
        }
        _ => false,
    }
}

/// The names a function binds besides its parameters: by assigning, looping, `with`, and in
/// comprehensions, arrow functions and `match` arms.
fn rebound(def: &FnDef) -> HashSet<String> {
    fn block(stmts: &[Stmt], found: &mut HashSet<String>) {
        for stmt in stmts {
            match &stmt.kind {
                StmtKind::Assign { target, .. } => {
                    if let ExprKind::Name(name) = &target.kind {
                        found.insert(name.clone());
                    }
                }
                StmtKind::For { names, .. } => found.extend(names.iter().cloned()),
                StmtKind::With { names, .. } => found.extend(names.iter().map(|held| held.name.clone())),
                _ => {}
            }
            for inner in blocks(stmt) {
                block(inner, found);
            }
        }
    }
    let mut found = HashSet::new();
    block(&def.body, &mut found);
    read::in_function(def, &mut |expr| match &expr.kind {
        ExprKind::Comprehension { names, .. } | ExprKind::Lambda { params: names, .. } => {
            found.extend(names.iter().cloned());
        }
        ExprKind::Match { arms, .. } => {
            for arm in arms {
                bound_by(&arm.pattern, &mut found);
            }
        }
        _ => {}
    });
    found
}

/// The names a pattern binds.
fn bound_by(pattern: &Pattern, found: &mut HashSet<String>) {
    match pattern {
        Pattern::Bind(name) | Pattern::RefBind(name) | Pattern::MutBind(name) => {
            found.insert(name.clone());
        }
        Pattern::Variant { args: items, .. }
        | Pattern::Tuple(items)
        | Pattern::List { items, .. }
        | Pattern::Or(items) => {
            for item in items {
                bound_by(item, found);
            }
        }
        Pattern::Wildcard | Pattern::Literal(_) => {}
    }
}

/// Where each comparison with `True` or `False` starts and ends, and whether what it compares is
/// surely a `bool`, judged in the innermost function it's in: those come after the functions
/// they're in, so their judgment is the one kept.
fn compared_bools(module: &Module) -> HashSet<(u32, u32)> {
    let mut judged: HashMap<(u32, u32), bool> = HashMap::new();
    for def in functions(module) {
        let rebound = rebound(def);
        read::in_function(def, &mut |expr| {
            if let ExprKind::Binary { op: BinOp::Eq | BinOp::NotEq, lhs, rhs } = &expr.kind
                && matches!(rhs.kind, ExprKind::Bool(_))
            {
                judged.insert((expr.span.start, expr.span.end), surely_bool(lhs, def, &rebound));
            }
        });
    }
    judged.into_iter().filter_map(|(at, sure)| sure.then_some(at)).collect()
}

/// What a comparison with `True`, `False` or `None` should say instead. One with `True` or
/// `False` is only flagged when what it compares is surely a `bool`.
fn plain_compare(expr: &Expr, sources: &Sources, bools: &HashSet<(u32, u32)>) -> Option<Lint> {
    let ExprKind::Binary { op, lhs, rhs } = &expr.kind else { return None };
    let (is_eq, value) = match op {
        BinOp::Eq => (true, operand(sources, lhs)?),
        BinOp::NotEq => (false, operand(sources, lhs)?),
        _ => return None,
    };
    let (rule, fixed) = match rhs.kind {
        ExprKind::Bool(_) if !bools.contains(&(expr.span.start, expr.span.end)) => return None,
        ExprKind::Bool(wanted) if wanted == is_eq => ("bool-compare", value),
        ExprKind::Bool(_) => ("bool-compare", format!("not {value}")),
        ExprKind::None if is_eq => ("none-compare", format!("{value} is None")),
        ExprKind::None => ("none-compare", format!("{value} is not None")),
        _ => return None,
    };
    let diagnostic =
        Diagnostic::new(format!("write this as `{fixed}`"), expr.span).with_fix(expr.span, fixed);
    Some(Lint::new(rule, diagnostic))
}

/// `not a == b` as `a != b`.
fn negated_compare(expr: &Expr, sources: &Sources) -> Option<Lint> {
    let ExprKind::Unary { op: UnaryOp::Not, expr: inner } = &expr.kind else { return None };
    let ExprKind::Binary { op, lhs, rhs } = &inner.kind else { return None };
    let opposite = match op {
        BinOp::Eq => "!=",
        BinOp::NotEq => "==",
        BinOp::Is => "is not",
        BinOp::IsNot => "is",
        BinOp::In => "not in",
        BinOp::NotIn => "in",
        _ => return None,
    };
    let fixed = format!("{} {opposite} {}", operand(sources, lhs)?, operand(sources, rhs)?);
    let diagnostic =
        Diagnostic::new(format!("write this as `{fixed}`"), expr.span).with_fix(expr.span, fixed);
    Some(Lint::new("negated-compare", diagnostic))
}

/// `"{\"name\": \"fox\"}"` between `"""`s, where a `"` needs no `\`. It's a hint, since a short one
/// reads well enough as it is.
fn escaped_quotes(expr: &Expr, sources: &Sources) -> Option<Lint> {
    if !matches!(expr.kind, ExprKind::Str(_) | ExprKind::FStr(_)) || expr.span.in_prelude() {
        return None;
    }
    // A template is read as a string for each of its parts, every one on the whole template's span.
    let text = raw(sources, expr.span).filter(|text| text.starts_with(['"', 'f']))?;
    let escaped = text.matches("\\\"").count();
    // Beside the `"""` at either end, a `"` is still hard to read.
    let beside_an_end = text.trim_start_matches(['f', '"']).starts_with('\\') || text.ends_with("\\\"\"");
    if escaped < 2 || beside_an_end || text.contains("\"\"\"") {
        return None;
    }
    let message = format!("this string has {escaped} quotes written `\\\"`");
    let help =
        "between `\"\"\"`s a `\"` is written as it is, on one line too: `\"\"\"say \"hi\" twice\"\"\"`";
    Some(Lint::hint("escaped-quotes", Diagnostic::new(message, expr.span).with_help(help)))
}

/// `f"ready"` as `"ready"`. Braces read differently in the two, so those are left alone.
fn plain_fstring(expr: &Expr, sources: &Sources) -> Option<Lint> {
    let ExprKind::FStr(parts) = &expr.kind else { return None };
    if parts.iter().any(|part| matches!(part, FStrPart::Expr { .. })) {
        return None;
    }
    let text = raw(sources, expr.span)?;
    let plain = text.strip_prefix('f').filter(|rest| !rest.contains(['{', '}']))?;
    let diagnostic =
        Diagnostic::new(format!("this f-string has nothing to fill in: write `{plain}`"), expr.span)
            .with_fix(expr.span, plain);
    Some(Lint::new("plain-fstring", diagnostic))
}

/// The operands of a chain of `+`, left to right. `a + b + c` is `(a + b) + c`, so the chain
/// runs down the left.
fn added(expr: &Expr) -> Vec<&Expr> {
    match &expr.kind {
        ExprKind::Binary { op: BinOp::Add, lhs, rhs } => {
            let mut operands = added(lhs);
            operands.push(rhs);
            operands
        }
        _ => vec![expr],
    }
}

/// Text as it's written inside an f-string's quotes.
fn fstring_text(text: &str) -> String {
    let mut written = String::new();
    for ch in text.chars() {
        match ch {
            '\\' => written.push_str("\\\\"),
            '"' => written.push_str("\\\""),
            '{' => written.push_str("{{"),
            '}' => written.push_str("}}"),
            '\n' => written.push_str("\\n"),
            '\t' => written.push_str("\\t"),
            '\r' => written.push_str("\\r"),
            ch if ch.is_control() => {
                let _ = write!(written, "\\u{:04x}", u32::from(ch));
            }
            ch => written.push(ch),
        }
    }
    written
}

/// What goes in an f-string's braces for one operand: what `str(...)` holds, or the operand
/// itself, which is text already. None when its source can't sit inside the quotes as it is:
/// a quote, a backslash, or a `:`, which would start a format.
fn filling(sources: &Sources, operand: &Expr) -> Option<String> {
    let inner = match &operand.kind {
        ExprKind::Call { callee, args }
            if matches!(&callee.kind, ExprKind::Name(name) if name == "str")
                && args.len() == 1
                && args.iter().all(|arg| arg.name.is_none() && !arg.is_mut) =>
        {
            &args.first()?.value
        }
        _ => operand,
    };
    let text = raw(sources, inner.span)?;
    let fits = !text.contains(['"', '\'', '\\', ':', '\n', '#', '{', '}']);
    fits.then_some(text)
}

/// Text built with `+` and `str(...)`, as one f-string. A string literal in the chain makes
/// every `+` in it join text, since text only adds to text, so each other operand is text or
/// `str(...)` of something, and `f"{x}"` shows `x` just as `str(x)` does.
fn concat_to_fstring(expr: &Expr, sources: &Sources) -> Option<Lint> {
    let operands = added(expr);
    let literal = |operand: &&Expr| matches!(operand.kind, ExprKind::Str(_));
    let converted = |operand: &&Expr| matches!(&operand.kind, ExprKind::Call { callee, .. } if matches!(&callee.kind, ExprKind::Name(name) if name == "str"));
    if operands.len() < 2 || !operands.iter().any(literal) || !operands.iter().any(converted) {
        return None;
    }
    let mut fixed = String::from("f\"");
    for operand in operands {
        match &operand.kind {
            // A raw string's source isn't what it holds, but its value is.
            ExprKind::Str(text) => fixed.push_str(&fstring_text(text)),
            _ => {
                let _ = write!(fixed, "{{{}}}", filling(sources, operand)?);
            }
        }
    }
    fixed.push('"');
    let diagnostic = Diagnostic::new(format!("build this text as one f-string: `{fixed}`"), expr.span)
        .with_fix(expr.span, fixed);
    Some(Lint::new("concat-to-fstring", diagnostic))
}

/// Every lint here that looks at one expression.
fn expressions(module: &Module, sources: &Sources) -> Vec<Lint> {
    let mut found = Vec::new();
    let bools = compared_bools(module);
    read::exprs(module, &mut |expr| {
        found.extend(plain_compare(expr, sources, &bools));
        found.extend(negated_compare(expr, sources));
        found.extend(plain_fstring(expr, sources));
        found.extend(escaped_quotes(expr, sources));
        found.extend(concat_to_fstring(expr, sources));
    });
    // A chain of `+` holds shorter chains, which the whole one's fix covers.
    let chains: Vec<Span> = found
        .iter()
        .filter(|lint| lint.rule == "concat-to-fstring")
        .map(|lint| lint.diagnostic.span)
        .collect();
    let inside = |span: Span| {
        chains.iter().any(|chain| *chain != span && chain.start <= span.start && span.end <= chain.end)
    };
    found.retain(|lint| lint.rule != "concat-to-fstring" || !inside(lint.diagnostic.span));
    found
}

/// `pass` in a block that has something else in it. A block of nothing but `pass` keeps one.
fn needless_pass(stmts: &[Stmt], found: &mut Vec<Lint>) {
    let is_pass = |stmt: &&Stmt| matches!(stmt.kind, StmtKind::Pass);
    if stmts.len() > 1 {
        let kept = usize::from(stmts.iter().all(|stmt| is_pass(&stmt)));
        for stmt in stmts.iter().filter(is_pass).skip(kept) {
            let diagnostic =
                Diagnostic::new("this block doesn't need `pass`", stmt.span).with_fix(stmt.span, "");
            found.push(Lint::new("needless-pass", diagnostic));
        }
    }
    for block in stmts.iter().flat_map(blocks) {
        needless_pass(block, found);
    }
}

pub(crate) fn of(module: &Module, sources: &Sources) -> Vec<Lint> {
    let mut found = expressions(module, sources);
    // A `def` gives its value with `return`, on its last line too, so no lint takes one off.
    for def in functions(module) {
        needless_pass(&def.body, &mut found);
    }
    found
}
