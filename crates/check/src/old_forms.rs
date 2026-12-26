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
    Diagnostic, Edit, Expr, ExprKind, FnDef, Item, Module, Param, SourceToken, Sources, Span, Stmt, StmtKind,
    TokenKind,
};

use crate::loops::statements;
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
/// which a call may give by name; where it's called, or written as a named argument, after a `.`, as
/// a field's or a method's, or as a type; where an f-string shows it, as `f"{sum=}"` does; or where
/// the new name is written in the function already.
pub(crate) fn add_reserved_rename_fixes(diagnostics: &mut [Diagnostic], module: &Module, sources: &Sources) {
    // Each function and test: where it is, the names of its parameters, and its statements.
    let mut blocks = Vec::new();
    fennec_syntax::read::each_function(module, &mut |def| {
        blocks.push((def.span, names_of(&def.params), def.body.as_slice()));
    });
    for item in &module.items {
        if let Item::Test(test) = item {
            let mut params = names_of(&test.capabilities);
            params.extend(names_of(&test.inputs));
            blocks.push((test.span, params, test.body.as_slice()));
        }
    }
    let mut renamed = HashSet::new();
    for diagnostic in diagnostics.iter_mut() {
        let Some(fennec_syntax::Kind::ReservedLocal { name, instead }) = diagnostic.kind() else { continue };
        if !diagnostic.fixes.is_empty() {
            continue;
        }
        let (old, new) = (name.clone(), instead.clone());
        let (old, new) = (old.as_str(), new.as_str());
        let at = diagnostic.span.start;
        let Some((span, params, body)) =
            blocks.iter().filter(|(span, _, _)| span.start <= at).max_by_key(|(span, _, _)| span.start)
        else {
            continue;
        };
        if !renamed.insert((span.start, old.to_owned()))
            || params.contains(&old)
            || names_a_parameter(body, old)
        {
            continue;
        }
        if let Some(edits) = renamed_in(sources, *span, at, (old, new)) {
            diagnostic.fixes = edits;
        }
    }
}

fn names_of(params: &[Param]) -> Vec<&str> {
    params.iter().map(|param| param.name.as_str()).collect()
}

/// Whether a function inside `body` has a parameter named `name`.
fn names_a_parameter(body: &[Stmt], name: &str) -> bool {
    let mut nested = Vec::new();
    statements(body, &mut nested);
    nested.iter().any(|stmt| match &stmt.kind {
        StmtKind::Def(inner) => {
            names_of(&inner.params).contains(&name) || names_a_parameter(&inner.body, name)
        }
        _ => false,
    })
}

/// The edits renaming `old` to `new` in the function or test whose header is at `def`. `None` when
/// it can't be done safely, or when the function doesn't reach `at`, the refusal.
fn renamed_in(sources: &Sources, def: Span, at: u32, (old, new): (&str, &str)) -> Option<Vec<Edit>> {
    let (_, text, base) = sources.file_at(def)?;
    let fennec_syntax::IntoBraces { tokens, texts } = fennec_syntax::lex_into_braces(text)?;
    let start = def.start.checked_sub(base)?;
    let tokens = through_block(tokens.get(tokens.partition_point(|token| token.span.start < start)..)?);
    let whole = start..tokens.last()?.span.end;
    if !whole.contains(&at.checked_sub(base)?)
        || texts.iter().any(|(at, shown)| whole.contains(&at.start) && has_word(shown, old))
    {
        return None;
    }
    let written = |at: usize| {
        let token = tokens.get(at)?;
        text.get(usize::try_from(token.span.start).ok()?..usize::try_from(token.span.end).ok()?)
    };
    let mut edits = Vec::new();
    // Each bracket still open: whether it's a type's, as in `list[int]`, and the edits before it.
    let mut open = Vec::new();
    for (place, token) in tokens.iter().enumerate() {
        let here = written(place)?;
        let before = place.checked_sub(1).and_then(written);
        let after = written(place + 1);
        if token.kind == TokenKind::Punct && matches!(here, "(" | "[" | "{") {
            open.push((here == "[" && before.is_some_and(names_a_type), edits.len()));
        } else if token.kind == TokenKind::Punct && matches!(here, ")" | "]" | "}") {
            // `read[int](text)` gives a function a type.
            let (_, before) = open.pop()?;
            if here == "]" && after == Some("(") && edits.len() > before && is_type(old) {
                return None;
            }
        }
        if token.kind != TokenKind::Name {
            continue;
        }
        if here == new {
            return None;
        }
        if here == old {
            let field = before == Some(".");
            let called = after == Some("(");
            let named = after == Some("=") && matches!(before, Some("(" | ","));
            let a_type = is_type(old)
                && (matches!(before, Some(":" | "->" | "|" | "is" | "not"))
                    || open.iter().any(|(of_type, _)| *of_type));
            if field || called || named || a_type {
                return None;
            }
            edits.push(Edit {
                span: Span { start: base + token.span.start, end: base + token.span.end },
                text: new.to_owned(),
            });
        }
    }
    (!edits.is_empty()).then_some(edits)
}

/// The tokens of the statement `tokens` start with, through the end of the block under it.
fn through_block(tokens: &[SourceToken]) -> &[SourceToken] {
    // The blocks that end where the statement starts are no part of it.
    let before = tokens.iter().take_while(|token| token.kind == TokenKind::Dedent).count();
    let tokens = tokens.get(before..).unwrap_or(tokens);
    let mut depth = 0_usize;
    for (at, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::Indent => depth += 1,
            TokenKind::Dedent => depth = depth.saturating_sub(1),
            TokenKind::Newline => {}
            _ => continue,
        }
        let opens = tokens.get(at + 1).is_some_and(|next| next.kind == TokenKind::Indent);
        if depth == 0 && !opens {
            return tokens.get(..=at).unwrap_or(tokens);
        }
    }
    tokens
}

/// Whether a reserved name is a type's, which can be written where one goes.
fn is_type(name: &str) -> bool {
    crate::program::BUILT_IN_TYPES.contains(&name)
}

/// Whether `name` is a type's, by how it's written: a built-in one's, or one with a capital.
fn names_a_type(name: &str) -> bool {
    crate::program::is_built_in_type(name) || name.starts_with(|first: char| first.is_ascii_uppercase())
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
pub(crate) fn by_hand(span: Span) -> bool {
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
        .filter(|(_, object, ..)| values.contains(object))
        .map(|(span, (start, end), name)| {
            // Brackets around the object alone are the call's: `(a + b).len()` is `len(a + b)`.
            Diagnostic::new(format!("`{name}` is a builtin, written `{name}(x)`, as in Python"), span)
                .with_help(format!("write `{name}(x)` for `x.{name}()`"))
                .with_fix(Span { start: span.start, end: start }, format!("{name}("))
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
            && !crate::except::is_one_case(name)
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
pub(crate) fn bodies_of(module: &Module) -> Vec<&[Stmt]> {
    let tests = module.items.iter().filter_map(|item| match item {
        Item::Test(test) => Some(test.body.as_slice()),
        _ => None,
    });
    let values = fennec_syntax::read::value_blocks(module);
    tests.chain(values).chain(every_def(module).into_iter().map(|def| def.body.as_slice())).collect()
}

/// Each function and method in a module, those written inside them, inside tests and inside a
/// constant's or a field's value included.
pub(crate) fn every_def(module: &Module) -> Vec<&FnDef> {
    let mut all = Vec::new();
    fennec_syntax::read::each_function(module, &mut |def| nested(def, &mut all));
    for item in &module.items {
        if let Item::Test(test) = item {
            nested_in(&test.body, &mut all);
        }
    }
    for block in fennec_syntax::read::value_blocks(module) {
        nested_in(block, &mut all);
    }
    all
}

/// Each `def`'s value on its last line without `return`.
fn old_returns(module: &Module) -> Vec<Diagnostic> {
    every_def(module).into_iter().filter(|def| by_hand(def.span)).flat_map(def_return).collect()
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
    nested_in(&def.body, all);
}

/// Each `def` written inside `body`, however deep.
fn nested_in<'d>(body: &'d [Stmt], all: &mut Vec<&'d FnDef>) {
    let mut stmts = Vec::new();
    statements(body, &mut stmts);
    for stmt in stmts {
        if let StmtKind::Def(inner) = &stmt.kind {
            nested(inner, all);
        }
    }
}

/// `return` before a `def`'s last line, when that line is the value it gives back: a value,
/// or each case's or branch's last line, of a `match` or an `if` that ends it, or a `with` block's.
fn def_return(def: &FnDef) -> Vec<Diagnostic> {
    let Some(ret) = def.ret.as_ref() else { return Vec::new() };
    if ret.name == "None" || ret.name == "with" || fennec_syntax::fuse::has_yield(&def.body) {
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
