//! Dead code: imports nothing uses, and locals nothing reads.

use std::collections::{HashMap, HashSet};

use fennec_syntax::{
    Diagnostic, Expr, ExprKind, FnDef, Import, Item, Module, Param, Sources, Span, Stmt, StmtKind, TokenKind,
    lex_source, parse_at,
};

use crate::Lint;
use crate::sizes::{blocks, functions};

/// Whether `text` has `name` in it as a whole word.
pub(crate) fn has_word(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let word = |ch: char| ch.is_alphanumeric() || ch == '_';
        let before = text.get(..at).and_then(|before| before.chars().next_back());
        let after = text.get(at + name.len()..).and_then(|after| after.chars().next());
        !before.is_some_and(word) && !after.is_some_and(word)
    })
}

/// The names a file uses outside its imports, as names or inside f-strings.
fn used_in(text: &str, imports: &[Span]) -> (Vec<String>, Vec<String>) {
    let Ok(lexed) = lex_source(text) else { return (Vec::new(), Vec::new()) };
    let outside =
        |span: Span| !imports.iter().any(|import| import.start <= span.start && span.end <= import.end);
    let mut names = Vec::new();
    let mut fstrings = Vec::new();
    for token in lexed.tokens.iter().filter(|token| outside(token.span)) {
        let Some(written) = text.get(token.span.start as usize..token.span.end as usize) else { continue };
        match token.kind {
            TokenKind::Name => names.push(written.to_owned()),
            TokenKind::FStr => fstrings.push(written.to_owned()),
            _ => {}
        }
    }
    (names, fstrings)
}

/// An import as it's written, with only some of its names.
fn written(import: &Import, keep: &[usize]) -> String {
    let names: Vec<String> = keep
        .iter()
        .filter_map(|at| {
            let name = import.names.get(*at)?;
            Some(match import.aliases.get(*at).and_then(Option::as_deref) {
                Some(alias) => format!("{name} as {alias}"),
                None => name.clone(),
            })
        })
        .collect();
    format!("from {} import {}", import.module.join("."), names.join(", "))
}

/// The span from `start` to the end of its line, newline included, in a file at `base`.
fn through_line_end(text: &str, base: u32, span: Span) -> Span {
    let end = (span.end - base) as usize;
    let line_end = text.get(end..).and_then(|rest| rest.find('\n')).map_or(text.len(), |at| end + at + 1);
    Span { start: span.start, end: base + u32::try_from(line_end).unwrap_or(0) }
}

/// Imports in one file that nothing in that file uses. A file that extends a type is imported for
/// that, with nothing to name: `extending` says which files do.
fn unused_imports(text: &str, base: u32, extending: &[&str], found: &mut Vec<Lint>) {
    let Ok(module) = parse_at(text, base) else { return };
    let imports: Vec<&Import> = module
        .items
        .iter()
        .filter_map(|item| if let Item::Import(import) = item { Some(import) } else { None })
        .collect();
    let local = |span: Span| Span { start: span.start - base, end: span.end - base };
    let (names, fstrings) =
        used_in(text, &imports.iter().map(|import| local(import.span)).collect::<Vec<_>>());
    let used = |bound: &str| {
        names.iter().any(|name| name == bound) || fstrings.iter().any(|text| has_word(text, bound))
    };
    for import in imports {
        if import.names.is_empty() {
            let bound =
                import.alias.as_deref().or_else(|| import.module.first().map(String::as_str)).unwrap_or("");
            let path = format!("{}.fen", import.module.join("/"));
            let extends = extending.iter().any(|file| {
                file.strip_suffix(path.as_str())
                    .is_some_and(|before| before.is_empty() || before.ends_with('/'))
            });
            if !used(bound) && !extends {
                let span = through_line_end(text, base, import.span);
                let diagnostic =
                    Diagnostic::new(format!("nothing uses `{bound}`"), import.span).with_fix(span, "");
                found.push(Lint::new("unused-import", diagnostic));
            }
            continue;
        }
        let bound: Vec<&str> = import.bound().map(|(_, bound)| bound).collect();
        let keep: Vec<usize> =
            (0..bound.len()).filter(|at| bound.get(*at).is_some_and(|name| used(name))).collect();
        if keep.len() == bound.len() {
            continue;
        }
        let unused: Vec<&str> = (0..bound.len())
            .filter(|at| !keep.contains(at))
            .filter_map(|at| bound.get(at).copied())
            .collect();
        let message = format!(
            "nothing uses {}",
            unused.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ")
        );
        let diagnostic = if keep.is_empty() {
            Diagnostic::new(message, import.span).with_fix(through_line_end(text, base, import.span), "")
        } else {
            Diagnostic::new(message, import.span).with_fix(import.span, written(import, &keep))
        };
        found.push(Lint::new("unused-import", diagnostic));
    }
}

/// How often each name is read in a body: every time it appears, less when it's only assigned.
pub(crate) fn reads(body: &[Stmt]) -> HashMap<String, i64> {
    let mut counts: HashMap<String, i64> = HashMap::new();
    fennec_syntax::read::in_stmts(body, &mut |expr| {
        if let ExprKind::Name(name) = &expr.kind {
            *counts.entry(name.clone()).or_default() += 1;
        }
    });
    assigned_only(body, &mut counts);
    counts
}

/// Takes away each plain assignment to a name, which writes it without reading it.
fn assigned_only(stmts: &[Stmt], counts: &mut HashMap<String, i64>) {
    for stmt in stmts {
        if let StmtKind::Assign { target, op: None, .. } = &stmt.kind
            && let ExprKind::Name(name) = &target.kind
        {
            *counts.entry(name.clone()).or_default() -= 1;
        }
        if let StmtKind::Def(def) = &stmt.kind {
            assigned_only(&def.body, counts);
        }
        for block in blocks(stmt) {
            assigned_only(block, counts);
        }
    }
}

/// The names in a body that stand for a place, by `ref`: giving one a new value changes the place,
/// as `row = 4` under `for ref row in rows:` does, so it isn't lost when nothing reads the name.
fn stand_for_places(stmts: &[Stmt], found: &mut HashSet<String>) {
    for stmt in stmts {
        match &stmt.kind {
            StmtKind::For { names, is_mut: true, .. } => found.extend(names.iter().cloned()),
            StmtKind::With { names, .. } => {
                found.extend(names.iter().filter(|name| name.is_mut).map(|name| name.name.clone()));
            }
            kind => found.extend(kind.local_ref().map(|(name, _)| name.to_owned())),
        }
        for block in blocks(stmt) {
            stand_for_places(block, found);
        }
    }
    fennec_syntax::read::in_stmts(stmts, &mut |expr| {
        if let ExprKind::Match { arms, .. } = &expr.kind {
            for arm in arms {
                arm.pattern.ref_names(found);
            }
        }
    });
}

/// The names a body gives a new value, other than where they're declared as a place's.
fn given_values(stmts: &[Stmt], found: &mut HashSet<String>) {
    for stmt in stmts {
        if let StmtKind::Assign { target, op: None, .. } = &stmt.kind
            && let ExprKind::Name(name) = &target.kind
            && stmt.kind.local_ref().is_none()
        {
            found.insert(name.clone());
        }
        for block in blocks(stmt) {
            given_values(block, found);
        }
    }
}

/// How often each name in a function's body is read, for `unused-name`: as [`reads`] counts, with
/// each given a new value that a place outside keeps counted as read.
fn reads_and_places(params: &[Param], body: &[Stmt]) -> HashMap<String, i64> {
    let mut counts = reads(body);
    let mut places: HashSet<String> =
        params.iter().filter(|param| param.is_mut).map(|param| param.name.clone()).collect();
    stand_for_places(body, &mut places);
    let mut given = HashSet::new();
    given_values(body, &mut given);
    counts.extend(places.intersection(&given).map(|name| (name.clone(), 1)));
    counts
}

/// Locals assigned and never read. A block's last statement is left alone, since its value may be
/// what the block gives back.
fn unused_names(stmts: &[Stmt], counts: &HashMap<String, i64>, found: &mut Vec<Lint>) {
    let last = stmts.len().saturating_sub(1);
    for (at, stmt) in stmts.iter().enumerate() {
        if let StmtKind::Assign { target, op: None, .. } = &stmt.kind
            && let ExprKind::Name(written) = &target.kind
            && at != last
            && !written.starts_with('_')
            && counts.get(written).is_some_and(|reads| *reads <= 0)
        {
            // The value is kept, as `_ = ...`: working it out may do something, as a call that
            // prints does, and a value that isn't used, left alone, doesn't compile.
            // A type written with the name stays, since the value may need it, as `{}` does.
            let name = Span { start: stmt.span.start, end: target.span.end };
            let diagnostic =
                Diagnostic::new(format!("nothing reads `{written}`"), target.span).with_fix(name, "_");
            found.push(Lint::new("unused-name", diagnostic));
        }
        for block in blocks(stmt) {
            unused_names(block, counts, found);
        }
    }
}

/// The local a place is in: `x` for `x`, `x.pos.y` and `x[i]`.
fn root(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name),
        ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } | ExprKind::Slice { object, .. } => {
            root(object)
        }
        _ => None,
    }
}

/// The places `mut` names stand for: `mut owl = world.units[1]` makes `owl` a name for part of
/// `world`, so changing `owl` changes `world`.
fn names_for(stmts: &[Stmt], found: &mut Vec<(String, String)>) {
    for stmt in stmts {
        if let StmtKind::Assign { target, op: None, declare_mut: true, value, .. } = &stmt.kind
            && let (ExprKind::Name(name), Some(place)) = (&target.kind, root(value))
        {
            found.push((name.clone(), place.to_owned()));
        }
        // `ref unit = units[at]` names a place in `units`.
        if let Some((name, value)) = stmt.kind.local_ref()
            && let Some(place) = root(value)
        {
            found.push((name.to_owned(), place.to_owned()));
        }
        if let StmtKind::Def(def) = &stmt.kind {
            names_for(&def.body, found);
        }
        for block in blocks(stmt) {
            names_for(block, found);
        }
    }
}

/// The locals a body may change: given a new value, written into, called a method on, or passed
/// as `ref`, directly or through a `mut` name for part of them. Any method call counts, since
/// which ones change their value isn't known here.
pub(crate) fn changed(body: &[Stmt]) -> HashSet<String> {
    changed_in(body, body)
}

/// The locals `part` of a function's `body` may change, as `changed` tells, counting a change
/// through a `mut` name the body gives anywhere.
pub(crate) fn changed_in(part: &[Stmt], body: &[Stmt]) -> HashSet<String> {
    with_what_its_part_of(changed_directly(part), body)
}

/// `found`, and what each `mut` name in it that `body` gives stands for part of.
fn with_what_its_part_of(mut found: HashSet<String>, body: &[Stmt]) -> HashSet<String> {
    let mut names = Vec::new();
    names_for(body, &mut names);
    loop {
        let more: Vec<String> = names
            .iter()
            .filter(|(name, place)| found.contains(name) && !found.contains(place))
            .map(|(_, place)| place.clone())
            .collect();
        if more.is_empty() {
            return found;
        }
        found.extend(more);
    }
}

fn changed_directly(body: &[Stmt]) -> HashSet<String> {
    let mut found = HashSet::new();
    changed_by_statements(body, &mut found);
    fennec_syntax::read::in_stmts(body, &mut |expr| {
        // `case .Button(ref clicks):` changes the field in what the `match` is over.
        if let ExprKind::Match { subject, arms, .. } = &expr.kind
            && arms.iter().any(|arm| arm.pattern.holds_ref())
        {
            found.extend(root(subject).map(str::to_owned));
        }
        if let ExprKind::Call { callee, args } = &expr.kind {
            // `src.next[Event]()` calls a method as `src.next()` does, with its type given.
            let method = match &callee.kind {
                ExprKind::Index { object, .. } => object,
                _ => callee,
            };
            if let ExprKind::Attr { object, .. } = &method.kind {
                found.extend(root(object).map(str::to_owned));
            }
            for arg in args.iter().filter(|arg| arg.is_mut) {
                found.extend(root(&arg.value).map(str::to_owned));
            }
        }
    });
    found
}

fn changed_by_statements(stmts: &[Stmt], found: &mut HashSet<String>) {
    for stmt in stmts {
        match &stmt.kind {
            StmtKind::Assign { target, op, declare_mut, .. } => {
                let declares = *declare_mut && op.is_none() && matches!(target.kind, ExprKind::Name(_));
                // `a, b = pair` gives each of them a new value.
                let targets = match &target.kind {
                    ExprKind::Tuple(items) => items.iter().collect(),
                    _ => vec![target],
                };
                if !declares {
                    found.extend(targets.into_iter().filter_map(root).map(str::to_owned));
                }
            }
            StmtKind::For { is_mut: true, iter, .. } => {
                found.extend(root(parallel_items(iter)).map(str::to_owned));
            }
            StmtKind::Def(def) => changed_by_statements(&def.body, found),
            _ => {}
        }
        for block in blocks(stmt) {
            changed_by_statements(block, found);
        }
    }
}

/// The locals `body` reads by position, as `ring[0]` or `game.ring[0]` does. A type whose only `[]`
/// is a `def [](ref self, ...)` gives that only from a `mut` value, and which locals hold one isn't
/// known here. One given a list, a dict or the like as it's written doesn't,
/// though what's in it may.
fn read_by_position(body: &[Stmt]) -> HashSet<String> {
    let mut plain = HashSet::new();
    given_plain(body, &mut plain);
    let mut found = HashSet::new();
    fennec_syntax::read::in_stmts(body, &mut |expr| {
        if let ExprKind::Index { object, .. } = &expr.kind
            && let Some(name) = root(object)
            && !(matches!(object.kind, ExprKind::Name(_)) && plain.contains(name))
        {
            found.insert(name.to_owned());
        }
    });
    found
}

/// The `mut` locals first given a list, a dict, a set or text as it's written.
fn given_plain(stmts: &[Stmt], found: &mut HashSet<String>) {
    for stmt in stmts {
        if let StmtKind::Assign { target, op: None, declare_mut: true, value, .. } = &stmt.kind
            && let ExprKind::Name(name) = &target.kind
            && matches!(
                value.kind,
                ExprKind::List(_)
                    | ExprKind::Dict(_)
                    | ExprKind::Set(_)
                    | ExprKind::Comprehension { .. }
                    | ExprKind::Str(_)
                    | ExprKind::FStr(_)
            )
        {
            found.insert(name.clone());
        }
        if let StmtKind::Def(def) = &stmt.kind {
            given_plain(&def.body, found);
        }
        for block in blocks(stmt) {
            given_plain(block, found);
        }
    }
}

/// Whether the program may hold a type whose items are read only from a `mut` value: one it
/// declares, or a standard library type its text names.
pub(crate) fn reads_items_by_ref(module: &Module, sources: &Sources) -> bool {
    // The parser names a `def [](ref self, ...)` `[]mut`. A type with a plain `[]` beside it, as a
    // `Grid` has, is read by that.
    let by_ref = |methods: &[FnDef]| {
        let has = |name: &str| methods.iter().any(|method| method.name == name);
        has("[]mut") && !has("[]")
    };
    let declared = module.items.iter().any(|item| match item {
        Item::Struct(def) | Item::Enum(def) | Item::Error(def) => by_ref(&def.methods),
        Item::Extend(extension) => by_ref(&extension.methods),
        _ => false,
    });
    let mut library =
        fennec_syntax::prelude_modules().unwrap_or_default().iter().flat_map(|part| &part.items);
    declared
        || library.any(|item| match item {
            Item::Struct(def) if by_ref(&def.methods) => {
                sources.files().any(|(_, text)| text.contains(&def.name))
            }
            _ => false,
        })
}

/// `mut` on a local nothing changes.
fn needless_mut(stmts: &[Stmt], changed: &HashSet<String>, sources: &Sources, found: &mut Vec<Lint>) {
    for stmt in stmts {
        if let StmtKind::Assign { target, op: None, declare_mut: true, .. } = &stmt.kind
            && let ExprKind::Name(name) = &target.kind
            && !changed.contains(name)
        {
            let word = Span { start: stmt.span.start, end: target.span.start };
            if crate::rewrites::raw(sources, word).is_some_and(|text| text.trim_end() == "mut") {
                let diagnostic =
                    Diagnostic::new(format!("nothing changes `{name}`, so it isn't `mut`"), target.span)
                        .with_fix(word, "");
                found.push(Lint::new("needless-mut", diagnostic));
            }
        }
        if let StmtKind::Def(def) = &stmt.kind {
            needless_mut(&def.body, changed, sources, found);
        }
        for block in blocks(stmt) {
            needless_mut(block, changed, sources, found);
        }
    }
}

/// The files of a program that extend a type, which are imported for that with nothing to name.
pub(crate) fn extending<'s>(module: &Module, sources: &'s Sources) -> Vec<&'s str> {
    module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Extend(extension) => sources.file_at(extension.span).map(|(file, ..)| file),
            _ => None,
        })
        .collect()
}

/// `extending` is which files of the whole program extend a type, which may be more than
/// `module` and `sources` hold.
///
/// `items_by_ref` is whether the program may hold a type that `reads_items_by_ref` tells of.
pub(crate) fn of(module: &Module, sources: &Sources, extending: &[&str], items_by_ref: bool) -> Vec<Lint> {
    let mut found = Vec::new();
    for (path, text) in sources.files() {
        if let Some((_, base)) = sources.by_path(path) {
            unused_imports(text, base, extending, &mut found);
        }
    }
    let tests = module
        .items
        .iter()
        .filter_map(|item| if let Item::Test(test) = item { Some((&[][..], &test.body)) } else { None });
    let defs = functions(module).into_iter().map(|def| (def.params.as_slice(), &def.body));
    for (params, body) in defs.chain(tests) {
        unused_names(body, &reads_and_places(params, body), &mut found);
        let mut needs_mut = changed(body);
        if items_by_ref {
            needs_mut.extend(with_what_its_part_of(read_by_position(body), body));
        }
        needless_mut(body, &needs_mut, sources, &mut found);
    }
    found
}

/// What `for ref` changes when it loops over `parallel(xs)`, `enumerate(xs)` or the two together,
/// `enumerate(parallel(xs))`: `xs`.
pub(crate) fn parallel_items(iter: &Expr) -> &Expr {
    match &iter.kind {
        ExprKind::Call { callee, args } if matches!(&callee.kind, ExprKind::Name(name) if name == "parallel" || name == "enumerate") => {
            args.first().map_or(iter, |first| parallel_items(&first.value))
        }
        _ => iter,
    }
}
