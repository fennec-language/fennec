//! The forms the checker refuses in a program that otherwise checks, each with what to write:
//! a `def`'s value on its last line with no `return`, `else` on a call that can fail, `x.len()`
//! for `len(x)`, a `match` over the failure under `except`, and a local or a top-level
//! definition named after a builtin. `fennec fix` writes in the `return` and the `len(x)`.

use std::collections::{HashMap, HashSet};

use fennec_syntax::{
    Diagnostic, Edit, Expr, ExprKind, FnDef, Item, Module, Sources, Span, Stmt, StmtKind, TokenKind,
};

use crate::builtins::reserved_name;
use crate::types::Type;

/// The fixes `fennec fix` makes for the forms refused here: `return` before a `def`'s value on
/// its last line, and `len(x)` and `abs(x)` for `x.len()` and `x.abs()`, which need the module to
/// type.
#[must_use]
pub fn form_fixes(module: &Module, sources: &Sources) -> Vec<Diagnostic> {
    fixes_in(&[module], sources, module, false)
}

/// The same for the standard library's own code, checked with `module`. Its spans are past
/// `Span::PRELUDE`, each file in its own range.
pub(crate) fn library_form_fixes(module: &Module) -> Vec<Diagnostic> {
    let library: Vec<&Module> = fennec_syntax::prelude_modules().unwrap_or_default().iter().collect();
    fixes_in(&library, &Sources::new(), module, true)
}

/// The fixes in `modules`, those of the standard library's code when `library`, typed by
/// checking `program`.
fn fixes_in(modules: &[&Module], sources: &Sources, program: &Module, library: bool) -> Vec<Diagnostic> {
    let mut defs = Vec::new();
    for item in modules.iter().flat_map(|module| &module.items) {
        match item {
            Item::Function(def) => defs.push(def),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => defs.extend(&def.methods),
            Item::Extend(extension) => defs.extend(&extension.methods),
            _ => {}
        }
    }
    let mut all = Vec::new();
    for def in defs {
        nested(def, &mut all);
    }
    let mut found: Vec<Diagnostic> =
        all.iter().filter(|def| def.span.in_prelude() == library).flat_map(|def| def_return(def)).collect();
    let Ok(checked) = crate::check_typed(program) else { return found };
    let types: HashMap<(u32, u32), &Type> = checked
        .types
        .iter()
        .flat_map(|(_, body)| body.exprs().map(|(span, ty)| ((span.start, span.end), ty)))
        .collect();
    for module in modules {
        fennec_syntax::read::exprs(module, &mut |expr| {
            if expr.span.in_prelude() == library
                && let Some(fix) = builtin_call(expr, &types, sources)
            {
                found.push(fix);
            }
        });
    }
    found
}

/// A `def` and each one written inside it, however deep.
fn nested<'d>(def: &'d FnDef, all: &mut Vec<&'d FnDef>) {
    all.push(def);
    let mut stmts = Vec::new();
    statements(&def.body, &mut stmts);
    for stmt in stmts {
        if let StmtKind::Def(inner) = &stmt.kind {
            nested(inner, all);
        }
    }
}

/// Every statement in `body`, those in blocks inside it included, a `match` case's among them,
/// but not those in a `def` written inside it, which is walked as its own.
fn statements<'s>(body: &'s [Stmt], all: &mut Vec<&'s Stmt>) {
    for stmt in body {
        all.push(stmt);
        match &stmt.kind {
            StmtKind::If { branches, otherwise } => {
                for (_, body) in branches {
                    statements(body, all);
                }
                if let Some(body) = otherwise {
                    statements(body, all);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. }
            | StmtKind::Lend { otherwise: body, .. } => statements(body, all),
            StmtKind::OnFailure { cleanup, body, .. } => {
                statements(cleanup, all);
                statements(body, all);
            }
            _ => {}
        }
        if !matches!(stmt.kind, StmtKind::Def(_)) {
            let mut cases = Vec::new();
            fennec_syntax::read::in_stmts(std::slice::from_ref(stmt), &mut |expr| {
                if let ExprKind::Match { arms, .. } = &expr.kind {
                    cases.extend(arms.iter().map(|arm| arm.body.as_slice()));
                }
            });
            for body in cases {
                statements(body, all);
            }
        }
    }
}

/// `return` before a `def`'s last line, when that line is the value it gives back: a value,
/// or each case's or branch's last line, of a `match` or an `if` that ends it, or a `with` block's.
fn def_return(def: &FnDef) -> Vec<Diagnostic> {
    let Some(ret) = def.ret.as_ref() else { return Vec::new() };
    if ret.name == "None"
        || ret.name == "with"
        || def.body.iter().any(|stmt| matches!(stmt.kind, StmtKind::Yield(_)))
    {
        return Vec::new();
    }
    let mut found = Vec::new();
    tails(&def.body, &mut found);
    found
        .into_iter()
        .map(|line| {
            let at = Span { start: line.span.start, end: line.span.start };
            Diagnostic::new("a `def` gives its value with `return`", line.span)
                .with_help("write `return` at the start of the line: `fennec fix` writes it in")
                .with_fix(at, "return ")
        })
        .collect()
}

/// The lines that give a block's value: its last, when that's a value, or the last of each
/// case or branch of a `match` or an `if` that ends it, or of a `with` block that does.
fn tails<'s>(body: &'s [Stmt], found: &mut Vec<&'s Stmt>) {
    let Some(last) = body.last() else { return };
    match &last.kind {
        StmtKind::Expr(Expr { kind: ExprKind::Match { arms, .. }, .. }) => {
            for arm in arms {
                tails(&arm.body, found);
            }
        }
        StmtKind::Expr(_) => found.push(last),
        StmtKind::With { body, .. } => tails(body, found),
        StmtKind::If { branches, otherwise: Some(otherwise) } => {
            for (_, branch) in branches {
                tails(branch, found);
            }
            tails(otherwise, found);
        }
        _ => {}
    }
}

/// `x.len()` or `x.abs()` on a value, written as the builtin, `len(x)` or `abs(x)`. One holding
/// another, like `x.len().abs()`, is left for the next round, so the two never write over each
/// other.
fn builtin_call(expr: &Expr, types: &HashMap<(u32, u32), &Type>, sources: &Sources) -> Option<Diagnostic> {
    let ExprKind::Call { callee, args } = &expr.kind else { return None };
    let ExprKind::Attr { object, name, optional: false } = &callee.kind else { return None };
    if !args.is_empty() || !matches!(name.as_str(), "len" | "abs") {
        return None;
    }
    // On a value, not a type's or module's name, like `Grid.len()`. Not at the end of a chain a
    // step of which can fail or be missing, as `find(1).name.len() else 0`, whose `else` ends the
    // chain: `len(...)` would hold the chain as an argument.
    let mut chained = false;
    let mut step = object.as_ref();
    loop {
        if matches!(types.get(&(step.span.start, step.span.end)), Some(Type::Optional(_) | Type::Result(..)))
        {
            chained = true;
        }
        step = match &step.kind {
            ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } => object,
            ExprKind::Call { callee, .. } => match &callee.kind {
                ExprKind::Attr { object, .. } => object,
                _ => break,
            },
            _ => break,
        };
    }
    if chained || matches!(types.get(&(object.span.start, object.span.end)), None | Some(Type::Unknown)) {
        return None;
    }
    let mut holds_one = false;
    fennec_syntax::read::in_expr(object, &mut |inner| {
        holds_one |= matches!(&inner.kind, ExprKind::Call { callee, args } if args.is_empty()
            && matches!(&callee.kind, ExprKind::Attr { name, .. } if matches!(name.as_str(), "len" | "abs")));
    });
    if holds_one {
        return None;
    }
    // The receiver as written, with the parentheses a builtin's own make needless.
    let text = Text::of(sources, expr.span)?;
    let written = text.get(Span { start: expr.span.start, end: callee.span.end })?;
    let receiver = written.strip_suffix(name.as_str())?.trim_end().strip_suffix('.')?.trim_end();
    // A receiver in parentheses, like `(a + b).len()`, is written from inside them: its `(`
    // is before where the call starts, and its `)` is the receiver's last, which no `(` opens.
    let mut at = expr.span;
    let mut receiver = one_group(receiver).unwrap_or(receiver);
    if receiver.matches(')').count() > receiver.matches('(').count() {
        let before = text.get(Span { start: text.base, end: at.start })?.trim_end();
        let opened = before.strip_suffix('(')?;
        at.start = text.base + u32::try_from(opened.len()).ok()?;
        receiver = receiver.strip_suffix(')')?.trim_end();
    }
    let message = format!("`{name}` is a builtin: write `{name}(x)`");
    Some(Diagnostic::new(message, at).with_fix(at, format!("{name}({receiver})")))
}

/// What's inside `text` when it's all one pair of parentheses, as `(a + b)` is and
/// `(a) + (b)` isn't.
fn one_group(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('(')?.strip_suffix(')')?;
    let mut depth = 0_usize;
    for c in inner.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    (depth == 0).then_some(inner)
}

/// The text of the file a span is in, read by spans.
struct Text<'a> {
    text: &'a str,
    base: u32,
}

impl<'a> Text<'a> {
    fn of(sources: &'a Sources, span: Span) -> Option<Self> {
        let (_, text, base) = sources.file_at(span).or_else(|| fennec_syntax::prelude_file_at(span))?;
        Some(Text { text, base })
    }

    fn get(&self, span: Span) -> Option<&'a str> {
        let from = usize::try_from(span.start.checked_sub(self.base)?).ok()?;
        let to = usize::try_from(span.end.checked_sub(self.base)?).ok()?;
        self.text.get(from..to)
    }
}

/// The forms a program that checks may still have, refused with what to write: `else` on a call
/// that can fail, a `def`'s value on its last line without `return`, `x.len()` for `len(x)`, a
/// `match` over the failure under `except`, and a local named after a builtin. `checked` is what
/// checking `module` found.
pub(crate) fn refused_forms(module: &Module, checked: &crate::Checked) -> Vec<Diagnostic> {
    let mut found = elses_on_failures(module, checked);
    found.extend(missing_returns(module));
    found.extend(methods_for_builtins(module, checked));
    found.extend(nested_matches(module));
    for (span, name, _) in checked.types.functions.values().flat_map(crate::Body::names) {
        if reserved_name(name) && by_hand(span) {
            let (what, instead) = local_instead_of(name);
            found.push(
                Diagnostic::new(
                    format!("`{name}` is {what}, so a local can't take its name: try `{instead}`"),
                    span,
                )
                .with_help(format!("name it for what it holds, so `{name}` stays the language's")),
            );
        }
    }
    found.sort_by_key(|diagnostic| (diagnostic.span.start, diagnostic.span.end));
    found.dedup_by_key(|diagnostic| (diagnostic.span.start, diagnostic.span.end));
    found
}

/// The words that end a local's refusal and say the name it could take instead.
const TRY_INSTEAD: &str = ", so a local can't take its name: try `";

/// Gives each refusal of a local named after a builtin its fix, which renames it to the name
/// the refusal says, everywhere it's written in its function: a method's, a top-level
/// function's, and those nested in it. Only one refusal of a name in a function gets the fix.
/// None is made where it could change what the function means: where a parameter has the name,
/// which a call may give by name; where it's called, or written as a named argument or after
/// a `.`, as a field's or a method's; or where the new name is written in the function already.
pub fn add_reserved_rename_fixes(diagnostics: &mut [Diagnostic], module: &Module, sources: &Sources) {
    let mut defs = Vec::new();
    fennec_syntax::read::each_function(module, &mut |def| defs.push(def));
    let mut renamed = HashSet::new();
    for diagnostic in diagnostics.iter_mut() {
        if !diagnostic.fixes.is_empty() {
            continue;
        }
        let Some((said, instead)) = diagnostic.message.split_once(TRY_INSTEAD) else { continue };
        let (Some(old), Some(new)) = (said.split('`').nth(1), instead.strip_suffix('`')) else { continue };
        let at = diagnostic.span.start;
        let Some(def) = defs.iter().filter(|def| def.span.start <= at).max_by_key(|def| def.span.start)
        else {
            continue;
        };
        if !renamed.insert((def.span.start, old.to_owned())) || names_a_parameter(def, old) {
            continue;
        }
        if let Some(edits) = renamed_in(sources, def.span.start, at, (old, new)) {
            diagnostic.fixes = edits;
        }
    }
}

/// Whether `def`, or a function nested in it, has a parameter named `name`.
fn names_a_parameter(def: &FnDef, name: &str) -> bool {
    let mut found = def.params.iter().any(|param| param.name == name);
    let mut nested = Vec::new();
    statements(&def.body, &mut nested);
    for stmt in nested {
        if let StmtKind::Def(inner) = &stmt.kind {
            found |= names_a_parameter(inner, name);
        }
    }
    found
}

/// The edits renaming `old` to `new` in the function whose header starts at `start`: from
/// there to the first line after it indented no further than the header. `None` when it can't be
/// done safely, or when the function doesn't reach `at`, the refusal.
fn renamed_in(sources: &Sources, start: u32, at: u32, (old, new): (&str, &str)) -> Option<Vec<Edit>> {
    let (path, base) = sources.files().find_map(|(path, text)| {
        let (_, base) = sources.by_path(path)?;
        let length = u32::try_from(text.len()).ok()?;
        (base <= start && start < base + length).then_some((path, base))
    })?;
    let (text, _) = sources.by_path(path)?;
    let from = usize::try_from(start - base).ok()?;
    let line_start = text.get(..from)?.rfind('\n').map_or(0, |at| at + 1);
    let indent = from - line_start;
    // The function ends where a line is indented no further than its header.
    let mut end = text.len();
    let mut offset = text.get(from..)?.find('\n').map_or(text.len(), |at| from + at + 1);
    while offset < text.len() {
        let line = text.get(offset..)?.split('\n').next().unwrap_or_default();
        let trimmed = line.trim_start();
        if !trimmed.is_empty() && !trimmed.starts_with('#') && line.len() - trimmed.len() <= indent {
            end = offset;
            break;
        }
        offset += line.len() + 1;
    }
    if usize::try_from(at - base).ok()? >= end {
        return None;
    }
    let lexed = fennec_syntax::lex_source(text).ok()?;
    let tokens: Vec<_> = lexed
        .tokens
        .iter()
        .filter(|token| {
            usize::try_from(token.span.start)
                .is_ok_and(|token_start| from <= token_start && token_start < end)
        })
        .collect();
    let written = |at: usize| {
        let token = tokens.get(at)?;
        text.get(usize::try_from(token.span.start).ok()?..usize::try_from(token.span.end).ok()?)
    };
    let mut edits = Vec::new();
    for (place, token) in tokens.iter().enumerate() {
        let here = written(place)?;
        let before = place.checked_sub(1).and_then(written);
        let after = written(place + 1);
        match token.kind {
            TokenKind::Name if here == new => return None,
            TokenKind::Name if here == old => {
                let field = before == Some(".");
                let called = after == Some("(");
                let named = after == Some("=") && matches!(before, Some("(" | ","));
                if field || called || named {
                    return None;
                }
                edits.push(Edit {
                    span: Span { start: base + token.span.start, end: base + token.span.end },
                    text: new.to_owned(),
                });
            }
            TokenKind::FStr if has_word(here, new) => return None,
            TokenKind::FStr => {
                let token_start = base + token.span.start;
                for inside in braced_words(here, old)? {
                    let start = token_start + u32::try_from(inside).ok()?;
                    let end = start + u32::try_from(old.len()).ok()?;
                    edits.push(Edit { span: Span { start, end }, text: new.to_owned() });
                }
            }
            _ => {}
        }
    }
    (!edits.is_empty()).then_some(edits)
}

/// Where `name` is written as a whole word inside an f-string's braces, by byte offset in
/// `text`, the f-string as written. `None` when one there is a field or method, after a `.`, or
/// is called, or when the f-string's text outside its braces has it, which a rename by hand
/// would weigh.
fn braced_words(text: &str, name: &str) -> Option<Vec<usize>> {
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut found = Vec::new();
    let mut depth = 0usize;
    let mut chars = text.char_indices().peekable();
    let mut outside = String::new();
    while let Some((at, ch)) = chars.next() {
        match ch {
            '{' if depth == 0 && chars.peek().is_some_and(|(_, next)| *next == '{') => {
                chars.next();
            }
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => outside.push(ch),
            _ if text.get(at..).is_some_and(|rest| rest.starts_with(name)) => {
                let before = text.get(..at).and_then(|text| text.chars().next_back());
                let after = text.get(at + name.len()..).and_then(|text| text.chars().next());
                if before.is_some_and(word) || after.is_some_and(word) {
                    continue;
                }
                if before == Some('.') || after == Some('(') {
                    return None;
                }
                found.push(at);
            }
            _ => {}
        }
    }
    if has_word(&outside, name) {
        return None;
    }
    Some(found)
}

/// Whether `name` is written in `text` as a whole word.
fn has_word(text: &str, name: &str) -> bool {
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    text.match_indices(name).any(|(at, _)| {
        let before = text.get(..at).and_then(|text| text.chars().next_back());
        let after = text.get(at + name.len()..).and_then(|text| text.chars().next());
        !before.is_some_and(word) && !after.is_some_and(word)
    })
}

/// What a reserved name is, and a name a local could take in its place, for what it would
/// likely hold: `total` for `sum`, `text` for `str`.
fn local_instead_of(name: &str) -> (&'static str, &'static str) {
    const FUNCTION: &str = "a built-in function";
    const TYPE: &str = "a built-in type";
    match name {
        "len" => (FUNCTION, "count"),
        "abs" => (FUNCTION, "size"),
        "sum" => (FUNCTION, "total"),
        "sorted" => (FUNCTION, "in_order"),
        "min" => (FUNCTION, "smallest"),
        "max" => (FUNCTION, "largest"),
        "range" => (FUNCTION, "span"),
        "enumerate" => (FUNCTION, "numbered"),
        "zip" => (FUNCTION, "pairs"),
        "int" | "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" => (TYPE, "number"),
        "float" | "f32" | "f64" => (TYPE, "amount"),
        "bool" => (TYPE, "flag"),
        "str" => (TYPE, "text"),
        "bytes" => (TYPE, "data"),
        "list" | "array" => (TYPE, "items"),
        "dict" => (TYPE, "table"),
        "set" => (TYPE, "seen"),
        _ => ("a word `except` uses", "choice"),
    }
}

/// Each top-level function, type or constant a program names after a builtin, as `def len` or
/// `struct range`: it would hide the language's everywhere it's seen, a dependency's code
/// included. A method or a field may take the name, as `len(x)` calls `x.len()`.
pub(crate) fn reserved_definitions(module: &Module) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for item in &module.items {
        let (name, span, what) = match item {
            Item::Function(def) => (&def.name, def.span, "a function"),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => (&def.name, def.span, "a type"),
            Item::Interface(interface) => (&interface.name, interface.span, "an interface"),
            Item::TypeAlias { name, span, .. } => (name, *span, "a type"),
            Item::Const { name, span, .. } => (name, *span, "a constant"),
            Item::Extend(_) | Item::Import(_) | Item::Test(_) | Item::Stmt(_) => continue,
        };
        // A dependency's names have its kit's name in front of them in a merged module.
        let written = name.rsplit(fennec_syntax::KIT_MARK).next().unwrap_or(name);
        if reserved_name(written) && by_hand(span) {
            found.push(
                Diagnostic::new(format!("`{written}` is a builtin's name, which {what} can't take"), span)
                    .with_help(format!(
                        "name it for what it does, so `{written}` stays the language's everywhere"
                    )),
            );
        }
    }
    found
}

/// Whether a program wrote what's at `span`, rather than the library or a lowering.
fn by_hand(span: Span) -> bool {
    !span.in_prelude() && !crate::lend_lowering::written_in(span) && span.start < span.end
}

/// Each `else` on a call that can fail.
fn elses_on_failures(module: &Module, checked: &crate::Checked) -> Vec<Diagnostic> {
    // `with source() else fail E as x:` is refused too, with what to write instead.
    let mut sources = HashSet::new();
    for body in bodies_of(module) {
        let mut stmts = Vec::new();
        statements(body, &mut stmts);
        for stmt in stmts {
            if let StmtKind::With { value, .. } = &stmt.kind {
                sources.insert((value.span.start, value.span.end));
            }
        }
    }
    let mut failing = HashSet::new();
    fennec_syntax::read::exprs(module, &mut |expr| {
        if let ExprKind::Else { value, except: false, .. } = &expr.kind
            && by_hand(expr.span)
        {
            failing.insert((value.span.start, value.span.end));
        }
    });
    if failing.is_empty() {
        return Vec::new();
    }
    let fails: HashSet<(u32, u32)> = checked
        .types
        .functions
        .values()
        .flat_map(crate::Body::exprs)
        .filter(|(span, ty)| failing.contains(&(span.start, span.end)) && matches!(ty, Type::Result(..)))
        .map(|(span, _)| (span.start, span.end))
        .collect();
    let mut found = Vec::new();
    fennec_syntax::read::exprs(module, &mut |expr| {
        let ExprKind::Else { value, default, except: false } = &expr.kind else { return };
        if !fails.contains(&(value.span.start, value.span.end)) {
            return;
        }
        let word = Span { start: value.span.end, end: default.span.start.max(value.span.end) };
        let help = if sources.contains(&(expr.span.start, expr.span.end)) {
            "replace the failure inside the source (`except why: fail E(...)` there), then `with source()? as name:`"
        } else {
            "write `x = f() except why:` and use `why`, or name what it handles, as `x = f() except Missing(): 0`"
        };
        found.push(
            Diagnostic::new("a failure is handled with `except`: `else` is for a value that's missing", word)
                .with_help(help),
        );
    });
    found
}

/// Each `x.len()` or `x.abs()` on a value: `len` and `abs` are builtins, written `len(x)` and
/// `abs(x)`, as in Python. A type's name before one, as `Grid.len()`, is a call of its own
/// function, and the standard library's own code is its own.
fn methods_for_builtins(module: &Module, checked: &crate::Checked) -> Vec<Diagnostic> {
    let mut calls = Vec::new();
    fennec_syntax::read::exprs(module, &mut |expr| {
        if let ExprKind::Call { callee, args } = &expr.kind
            && args.is_empty()
            && let ExprKind::Attr { object, name, optional: false } = &callee.kind
            && matches!(name.as_str(), "len" | "abs")
            && by_hand(expr.span)
            // What the checker writes in for `len(x)` keeps the name's own span, before `x`.
            && callee.span.end > object.span.start
        {
            calls.push((expr.span, (object.span.start, object.span.end), name.clone()));
        }
    });
    if calls.is_empty() {
        return Vec::new();
    }
    let values: HashSet<(u32, u32)> = checked
        .types
        .functions
        .values()
        .flat_map(crate::Body::exprs)
        .filter(|(_, ty)| !matches!(ty, Type::Unknown))
        .map(|(span, _)| (span.start, span.end))
        .collect();
    calls
        .into_iter()
        .filter(|(_, object, _)| values.contains(object))
        .map(|(span, _, name)| {
            Diagnostic::new(format!("`{name}` is a builtin, written `{name}(x)`, as in Python"), span)
                .with_help(format!("write `{name}(x)` for `x.{name}()`; `fennec fix` makes this change"))
        })
        .collect()
}

/// Each `match why:` under `except why:`, whose arms go right under the `except` with no `match`.
fn nested_matches(module: &Module) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    fennec_syntax::read::exprs(module, &mut |expr| {
        if let ExprKind::Else { default, except: true, .. } = &expr.kind
            && by_hand(expr.span)
            && let Some((name, body)) = default.failure_named()
            && name != crate::except::ONE_CASE
            && crate::except::arms_under(name, body).is_none()
            && let Some(span) = crate::except::nested_match(name, body)
        {
            found.push(
                Diagnostic::new(
                    format!("under `except {name}:`, its `case` arms are written with no `match`"),
                    span,
                )
                .with_help(format!("write the `case` arms right under `except {name}:`, with no `match`")),
            );
        }
    });
    found
}

/// The body of each function, method and test in a module, those written inside them included.
fn bodies_of(module: &Module) -> Vec<&[Stmt]> {
    let mut defs = Vec::new();
    let mut bodies: Vec<&[Stmt]> = Vec::new();
    for item in &module.items {
        match item {
            Item::Function(def) => defs.push(def),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => defs.extend(&def.methods),
            Item::Extend(extension) => defs.extend(&extension.methods),
            Item::Test(test) => bodies.push(&test.body),
            _ => {}
        }
    }
    let mut all = Vec::new();
    for def in defs {
        nested(def, &mut all);
    }
    bodies.extend(all.iter().map(|def| def.body.as_slice()));
    bodies
}

/// Each `def`'s value on its last line without `return`.
fn missing_returns(module: &Module) -> Vec<Diagnostic> {
    let mut defs = Vec::new();
    for item in &module.items {
        match item {
            Item::Function(def) => defs.push(def),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => defs.extend(&def.methods),
            Item::Extend(extension) => defs.extend(&extension.methods),
            _ => {}
        }
    }
    let mut all = Vec::new();
    for def in defs {
        nested(def, &mut all);
    }
    all.iter().filter(|def| by_hand(def.span)).flat_map(|def| def_return(def)).collect()
}

#[cfg(test)]
mod tests {
    /// What `form_fixes` writes for `source`, and that what it writes checks.
    fn fixed(source: &str) -> String {
        let mut sources = fennec_syntax::Sources::new();
        let base = sources.add("forms.fen", source);
        let module = fennec_syntax::parse(source).unwrap();
        let fixes = super::form_fixes(&module, &sources);
        let written = fennec_syntax::apply_fixes(source, base, &fixes).unwrap_or_else(|| source.to_owned());
        let rewritten = fennec_syntax::parse(&written).unwrap();
        assert!(crate::check_typed(&rewritten).is_ok(), "{written}");
        written
    }

    /// `x.len()` and `x.abs()` are written as the builtins, without the parentheses a receiver
    /// needed, one at a time where one holds another, and a type's own `def len` too.
    #[test]
    fn a_len_or_abs_method_is_written_as_the_builtin() {
        let source = "struct Bag:\n    items: list[int]\n\n    def len(self) -> int:\n        return len(self.items)\n\n\
            def main(stdout: Stdout):\n    numbers = [1, -2]\n    bag = Bag(items=numbers)\n    \
            stdout.print(numbers.len(), (numbers + [3]).len(), bag.len(), (-2).abs(), numbers.len().abs())\n";
        let once = fixed(source);
        assert_eq!(
            once,
            source.replace(
                "numbers.len(), (numbers + [3]).len(), bag.len(), (-2).abs(), numbers.len().abs()",
                "len(numbers), len(numbers + [3]), len(bag), abs(-2), len(numbers).abs()"
            )
        );
        assert_eq!(fixed(&once), once.replace("len(numbers).abs()", "abs(len(numbers))"));
    }

    /// `return` goes where the line starts, before a parenthesis, and into each case of a
    /// `match` and each branch of an `if` that ends a def, where they don't leave already.
    #[test]
    fn return_goes_on_each_line_that_gives_the_value() {
        let source = "enum Order:\n    Hold\n    Move\n\n\
            def half(n: int) -> int:\n    (n + 1) // 2\n\n\
            def steps(order: Order) -> int:\n    match order:\n        case .Hold:\n            return 0\n        case .Move:\n            2\n\n\
            def sign(n: int) -> int:\n    if n < 0:\n        -1\n    else:\n        1\n\n\
            def main(stdout: Stdout):\n    stdout.print(half(3), steps(.Move), sign(-2))\n";
        assert_eq!(
            fixed(source),
            source
                .replace("    (n + 1) // 2", "    return (n + 1) // 2")
                .replace("            2\n", "            return 2\n")
                .replace("        -1\n", "        return -1\n")
                .replace("        1\n\n", "        return 1\n\n")
        );
    }

    /// `x.len()` at the end of a chain whose step can be missing stays: the chain's `else` ends
    /// it, and `len(...)` would hold the chain as an argument.
    #[test]
    fn a_len_ending_a_chain_that_can_be_missing_stays_a_method() {
        let source = "def main(stdout: Stdout):\n    \
            ages = {\"a\": \"x\"}\n    kept = ages.get(\"a\").len() else 0\n    stdout.print(kept, \"ab\".len())\n";
        let written = fixed(source);
        assert!(written.contains("ages.get(\"a\").len() else 0"), "{written}");
        assert!(written.contains("len(\"ab\")"), "{written}");
    }

    /// A def's last value gets `return`, and a def that gives nothing is left as it is.
    #[test]
    fn a_defs_last_value_is_returned() {
        let source = "def two() -> int:\n    1 + 1\n\n\
            def shown(stdout: Stdout):\n    stdout.print(two())\n\n\
            def main(stdout: Stdout):\n    shown(stdout)\n";
        assert_eq!(fixed(source), source.replace("    1 + 1", "    return 1 + 1"));
    }
}
