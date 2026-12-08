//! What the language refuses of the forms before 2026-11-11, and the names a program can't take.
//!
//! - `else` on a call that can fail, `else as why:` among them, `lend x else:`, a `def`'s value on
//!   its last line without `return`, a `len` or `abs` written as a method, and a `match` on a
//!   failure that's all its block: each refused, saying what to write.
//! - A local, a top-level definition or a type parameter named after a builtin or a built-in
//!   type, which would hide it: refused, and `fennec fix` renames a local to the name the refusal
//!   says.

use std::collections::HashSet;

use fennec_syntax::{
    Diagnostic, Edit, Expr, ExprKind, FnDef, Item, Module, Sources, Span, Stmt, StmtKind, TokenKind,
};

use crate::types::Type;

/// Whether a local can't take `name`: a builtin's, a built-in type's, or `case`.
pub fn reserved_name(name: &str) -> bool {
    RESERVED.contains(&name)
}

/// The names a local can't take: the builtins and the built-in types, and `case`, which starts an
/// arm under `except why:`.
const RESERVED: [&str; 29] = [
    "len",
    "abs",
    "sum",
    "sorted",
    "min",
    "max",
    "range",
    "enumerate",
    "zip",
    "int",
    "float",
    "bool",
    "str",
    "bytes",
    "list",
    "dict",
    "set",
    "array",
    "i8",
    "i16",
    "i32",
    "i64",
    "u8",
    "u16",
    "u32",
    "u64",
    "f32",
    "f64",
    "case",
];

/// The forms of before 2026-11-11 that a program checked as it was written still has, refused
/// with what to write: `else` on a call that can fail, `else as why:` among them, `lend x else:`, a
/// `def`'s value on its last line without `return`, and a local named after a builtin. `checked`
/// is what checking `module` found, before anything was written in.
pub(crate) fn old_forms(module: &Module, checked: &crate::Checked) -> Vec<Diagnostic> {
    let mut found = elses_on_failures(module, checked);
    found.extend(old_returns(module));
    found.extend(methods_for_builtins(module, checked));
    found.extend(nested_matches(module));
    for (span, name, _) in checked.types.functions.values().flat_map(crate::Body::names) {
        if RESERVED.contains(&name) && by_hand(span) {
            let (what, instead) = local_instead_of(name);
            found.push(
                Diagnostic::new(
                    format!("`{name}` is {what}, so a local can't take its name: try `{instead}`"),
                    span,
                )
                .with_help(format!("name it for what it holds, so `{name}` stays the language's"))
                .with_kind(fennec_syntax::Kind::ReservedLocal {
                    name: name.to_owned(),
                    instead: instead.to_owned(),
                }),
            );
        }
    }
    found.sort_by_key(|diagnostic| (diagnostic.span.start, diagnostic.span.end));
    found.dedup_by_key(|diagnostic| (diagnostic.span.start, diagnostic.span.end));
    found
}

/// Gives each refusal of a local named after a builtin its fix, which renames it to the name
/// the refusal says, everywhere it's written in its function: a method's, a top-level
/// function's, and those nested in it. Only one refusal of a name in a function gets the fix.
/// None is made where it could change what the function means: where a parameter has the name,
/// which a call may give by name; where it's called, or written as a named argument or after
/// a `.`, as a field's or a method's; or where the new name is written in the function already.
pub(crate) fn add_reserved_rename_fixes(diagnostics: &mut [Diagnostic], module: &Module, sources: &Sources) {
    let mut defs = Vec::new();
    fennec_syntax::read::each_function(module, &mut |def| defs.push(def));
    let mut renamed = HashSet::new();
    for diagnostic in diagnostics.iter_mut() {
        let Some(fennec_syntax::Kind::ReservedLocal { name, instead }) = diagnostic.kind() else { continue };
        if !diagnostic.fixes.is_empty() {
            continue;
        }
        let (old, new) = (name.clone(), instead.clone());
        let (old, new) = (old.as_str(), new.as_str());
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
/// included. A method or a field may take the name, as `len(x)` calls `x.len()`. A type
/// parameter can't either, as `def same[int](value: int)`, where `int` would mean the builtin
/// type all the same (fennec#2832).
pub(crate) fn reserved_definitions(module: &Module) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for item in &module.items {
        reserved_type_parameters(item, &mut found);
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
        if RESERVED.contains(&written) && by_hand(span) {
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

/// Each type parameter of an item, or of its methods, named after a builtin or a built-in type.
fn reserved_type_parameters(item: &Item, found: &mut Vec<Diagnostic>) {
    let (generics, methods): (&[fennec_syntax::Generic], &[FnDef]) = match item {
        Item::Function(def) => (&def.generics, &[]),
        Item::Struct(def) | Item::Enum(def) | Item::Error(def) => (&def.generics, &def.methods),
        Item::Extend(extension) => (&extension.generics, &extension.methods),
        _ => return,
    };
    let all = generics.iter().chain(methods.iter().flat_map(|method| &method.generics));
    for generic in all.filter(|generic| !generic.is_hidden()) {
        let name = generic.name.as_str();
        if (RESERVED.contains(&name) || crate::provided_everywhere(name)) && by_hand(generic.span) {
            found.push(
                Diagnostic::new(
                    format!("`{name}` is a builtin's name, which a type parameter can't take"),
                    generic.span,
                )
                .with_help("name it for what it stands for, as `T` or `Item`"),
            );
        }
    }
}

/// Whether a program wrote what's at `span`, rather than the library or a lowering.
fn by_hand(span: Span) -> bool {
    !span.in_prelude() && !crate::lend_lowering::written_in(span) && span.start < span.end
}

/// Each `else` on a call that can fail, `else as why:` among them.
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
            Diagnostic::new(
                "a failure is handled with `except` now: `else` is for a value that's missing",
                word,
            )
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
            // Where the object isn't in brackets, the method starts where it does, and the fix
            // writes `len(` before it and `)` for the rest.
            let plain = callee.span.start == object.span.start;
            calls.push((expr.span, (object.span.start, object.span.end), name.clone(), plain));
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
        .filter(|(_, object, ..)| values.contains(object))
        .map(|(span, (start, end), name, plain)| {
            let said =
                Diagnostic::new(format!("`{name}` is a builtin, written `{name}(x)`, as in Python"), span)
                    .with_help(format!("write `{name}(x)` for `x.{name}()`"));
            if !plain {
                return said;
            }
            said.with_fix(Span { start, end: start }, format!("{name}("))
                .with_fix(Span { start: end, end: span.end }, ")")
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
                Diagnostic::new(format!("`match {name}:` goes away under `except`"), span).with_help(
                    format!("write the `case` arms right under `except {name}:`, with no `match`"),
                ),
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
fn old_returns(module: &Module) -> Vec<Diagnostic> {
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

/// The forms of before 2026-11-11 the standard library's own code still has, of those that need
/// no types: a `def`'s value on its last line without `return`, and a `match` on a failure that's
/// all its block. `library_problems` holds std to them, as a program's check does.
pub(crate) fn in_library() -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for module in fennec_syntax::prelude_modules().unwrap_or_default() {
        found.extend(old_returns(module));
        found.extend(nested_matches(module));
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
