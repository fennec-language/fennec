//! `fennec fix`: makes the changes the type checker and the linter suggest, like writing in the
//! return type a `def` gives back, in a file or across a kit. It checks again after each round of changes,
//! since one fix can show the next, and then reports whatever it couldn't fix.

use fennec_daemon::{eprint, eprintln, println};
use fennec_syntax::visit::blocks_mut;
use fennec_syntax::{Diagnostic, Edit, Expr, ExprKind, Span, Stmt, StmtKind, read};
use std::collections::HashSet;
use std::path::Path;
use std::process::ExitCode;

/// How many rounds of fixes to make before giving up on reaching a program with none left.
const ROUNDS: usize = 8;

pub(crate) fn fix(path: &str) -> ExitCode {
    if let Err(code) = parse_fixes(path) {
        return code;
    }
    if let Err(code) = moved_imports(path) {
        return code;
    }
    if let Err(code) = loops_over_copies(path) {
        return code;
    }
    for _ in 0..ROUNDS {
        let Some(program) = crate::load(path, fennec_kit::Entry::Everything) else {
            return ExitCode::FAILURE;
        };
        // Checked as `fennec check` and a run check it, so what those refuse with a fix, like
        // same-typed arguments side by side, is fixed here too. What's left once the program
        // checks is the linter's. Some of its lints have no fix, and those are for `fennec lint`
        // to report.
        let checked = crate::copy_rule::check_to_run(&mut program.module.clone(), &program.sources);
        let Err(mut diagnostics) = checked.map(|_| ()) else {
            let mut lints = fennec_lint::lint(&program.module, &program.sources);
            lints.extend(fennec_lint::needless_conversions(&program.module, &program.sources));
            lints.extend(fennec_lint::double_lookups(&program.module, &program.sources));
            lints.extend(fennec_lint::self_compares(&program.module, &program.sources));
            lints.extend(fennec_lint::unused_elses(&program.module));
            let mut diagnostics: Vec<_> = lints.into_iter().map(|lint| lint.diagnostic).collect();
            program.no_fixes_in_dependencies(&mut diagnostics);
            diagnostics.retain(|diagnostic| !diagnostic.fixes.is_empty());
            let made = fixes_that_check(path, &program, &diagnostics);
            let changed = program.own_changes(program.sources.fixed(&made));
            if changed.is_empty() {
                return ExitCode::SUCCESS;
            }
            if let Err(code) = write_all(changed) {
                return code;
            }
            continue;
        };
        // A tool changes only the kit it's run in: a problem in a dependency has no fix here.
        program.no_fixes_in_dependencies(&mut diagnostics);
        only_fixes_that_parse(&program.sources, &mut diagnostics);
        let changed = program.own_changes(program.sources.fixed(&diagnostics));
        if changed.is_empty() {
            eprint!("{}", program.sources.render_all(&diagnostics));
            eprintln!("\nthese have no fix `fennec fix` can make");
            if diagnostics.iter().any(|diagnostic| diagnostic.hint.is_some()) {
                eprintln!("a `fix:` may change what the program does, so it's left to be made by hand");
            }
            return ExitCode::FAILURE;
        }
        if let Err(code) = write_all(changed) {
            return code;
        }
    }
    eprintln!("error: fixes kept showing more fixes; run `fennec fix` again to go on");
    ExitCode::FAILURE
}

/// Drops each fix that leaves a file that doesn't parse, as one that takes half of a pair of
/// brackets does. The program parsed as it was, and is left so.
fn only_fixes_that_parse(sources: &fennec_syntax::Sources, diagnostics: &mut [Diagnostic]) {
    let parse =
        |changed: &[(String, String)]| changed.iter().all(|(_, text)| fennec_syntax::parse(text).is_ok());
    if parse(&sources.fixed(diagnostics)) {
        return;
    }
    for diagnostic in diagnostics {
        if !parse(&sources.fixed(std::slice::from_ref(diagnostic))) {
            diagnostic.fixes.clear();
        }
    }
}

/// The lints whose fixes leave the program checking, or with errors that all have fixes of their
/// own. A program that checked is never left with an error to mend by hand: taking out an argument
/// can leave nothing reading the name it was, which is then an error. Halves are tried apart, so
/// one such fix keeps only itself from being made.
fn fixes_that_check(path: &str, program: &fennec_kit::Program, lints: &[Diagnostic]) -> Vec<Diagnostic> {
    if lints.is_empty() || still_checks(path, program, lints) {
        return lints.to_vec();
    }
    if lints.len() == 1 {
        return Vec::new();
    }
    let (first, second) = lints.split_at(lints.len() / 2);
    let first = fixes_that_check(path, program, first);
    let second = fixes_that_check(path, program, second);
    let both = [first.as_slice(), second.as_slice()].concat();
    // Each half is fine alone: together, they may leave nothing reading a name.
    if first.is_empty() || second.is_empty() || still_checks(path, program, &both) {
        return both;
    }
    first
}

/// Whether a program with the fixes of `lints` made checks, or has only errors with fixes.
fn still_checks(path: &str, program: &fennec_kit::Program, lints: &[Diagnostic]) -> bool {
    let changed = program.own_changes(program.sources.fixed(lints));
    let overlay = changed.into_iter().map(|(file, text)| (file.into(), text)).collect();
    let Ok(fixed) = fennec_kit::load_with(Path::new(path), path, fennec_kit::Entry::Everything, &overlay)
    else {
        return false;
    };
    match crate::copy_rule::check_to_run(&mut fixed.module.clone(), &fixed.sources) {
        Ok(_) => true,
        Err(problems) => problems.iter().all(|problem| !problem.fixes.is_empty()),
    }
}

/// Makes the fixes a file's parse error carries, like writing `ref` for each `mut` on a
/// parameter, before anything else, since a file that doesn't parse can't be checked. The
/// examples in its doc comments are parsed on their own, so they're asked too.
fn parse_fixes(path: &str) -> Result<(), ExitCode> {
    let mut files = Vec::new();
    if crate::fmt::collect(Path::new(path), true, &mut files).is_err() {
        // Loading says what's wrong with the path.
        return Ok(());
    }
    let mut changed = Vec::new();
    for file in files {
        let Ok(source) = std::fs::read_to_string(&file) else { continue };
        let mut text = source.clone();
        // Each round fixes everything up to the first mistake without a fix, so a round can
        // only show more when it changed something.
        for _ in 0..ROUNDS {
            let problem = match fennec_syntax::parse(&text) {
                Ok(_) => fennec_syntax::doc_examples(&text, 0, "").err(),
                Err(diagnostic) => Some(diagnostic),
            };
            let Some(diagnostic) = problem else { break };
            let Some(fixed) = fennec_syntax::apply_fixes(&text, 0, &[diagnostic]) else { break };
            text = fixed;
        }
        if text != source {
            changed.push((file.to_string_lossy().into_owned(), text));
        }
    }
    write_all(changed)
}

/// Rewrites each `from std.game import ...` under `path`, which can't load, to the module those
/// names moved to, with `IdMap` as `Table`. It comes first, since a module that's gone stops the
/// program loading before any other fix can be made. The checker's own fixes do the rest.
fn moved_imports(path: &str) -> Result<(), ExitCode> {
    let mut files = Vec::new();
    if crate::fmt::collect(Path::new(path), true, &mut files).is_err() {
        // Loading says what's wrong with the path.
        return Ok(());
    }
    let mut changed = Vec::new();
    for file in files {
        let Ok(source) = std::fs::read_to_string(&file) else { continue };
        let Ok(module) = fennec_syntax::parse(&source) else { continue };
        let mut text = source.clone();
        // From the end, so each import's place is still where it was.
        for item in module.items.iter().rev() {
            let fennec_syntax::Item::Import(import) = item else { continue };
            if import.module != ["std", "game"] || import.names.is_empty() {
                continue;
            }
            let names: Vec<String> = import
                .names
                .iter()
                .zip(&import.aliases)
                .map(|(name, alias)| {
                    let name = if name == "IdMap" { "Table" } else { name.as_str() };
                    alias.as_ref().map_or_else(|| name.to_owned(), |alias| format!("{name} as {alias}"))
                })
                .collect();
            let (start, end) = (import.span.start as usize, import.span.end as usize);
            let written = format!("from std.collections import {}", names.join(", "));
            if text.get(start..end).is_some_and(|old| old.starts_with("from")) {
                text.replace_range(start..end, &written);
            }
        }
        if text != source {
            changed.push((file.to_string_lossy().into_owned(), text));
        }
    }
    write_all(changed)
}

/// Rewrites each loop that goes over a copy of a place, `copy(xs)`, to go over a name made the line before,
/// `xs_before = xs`, as the loop rule says to. It comes before the checker's own fix for a plain
/// `copy(...)`, which takes the call off: a loop over `xs` itself couldn't change `xs`, which is
/// what the copy was there for.
fn loops_over_copies(path: &str) -> Result<(), ExitCode> {
    let mut files = Vec::new();
    if crate::fmt::collect(Path::new(path), true, &mut files).is_err() {
        // Loading says what's wrong with the path.
        return Ok(());
    }
    let mut changed = Vec::new();
    for file in files {
        let Ok(source) = std::fs::read_to_string(&file) else { continue };
        let Ok(mut module) = fennec_syntax::parse(&source) else { continue };
        let mut named = NamedCopies { source: &source, names: HashSet::new(), edits: Vec::new() };
        blocks_mut(&mut module, &mut |body| named.in_block(body));
        let mut fix = Diagnostic::new("", Span { start: 0, end: 0 });
        fix.fixes = named.edits;
        let Some(text) = fennec_syntax::apply_fixes(&source, 0, &[fix]) else { continue };
        if text != source {
            changed.push((file.to_string_lossy().into_owned(), text));
        }
    }
    write_all(changed)
}

/// The names given to what a file's loops copy, and the edits that write them.
struct NamedCopies<'s> {
    source: &'s str,
    names: HashSet<String>,
    edits: Vec<Edit>,
}

impl NamedCopies<'_> {
    /// Names what each loop in some statements copies, and those in the blocks inside them.
    fn in_block(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            if let StmtKind::For { iter, .. } = &stmt.kind
                && let Some((copied, of)) = place_copied(iter)
            {
                self.name_it(stmt.span, copied, of);
            }
            if let StmtKind::Def(def) = &stmt.kind {
                self.in_block(&def.body);
            }
            for block in read::blocks_under(stmt) {
                self.in_block(block);
            }
            for block in read::stmt_exprs(stmt).into_iter().flat_map(read::all_cases) {
                self.in_block(block);
            }
        }
    }

    /// Names what the `copy(...)` at `copied` copies, `of`, on a line above the loop.
    fn name_it(&mut self, stmt: Span, copied: Span, of: &Expr) -> Option<()> {
        let source = self.source;
        let text = |from: u32, to: u32| source.get(usize::try_from(from).ok()?..usize::try_from(to).ok()?);
        let line = text(0, stmt.start)?.rfind('\n').map_or(0, |newline| newline + 1);
        let indent = text(0, stmt.start)?.get(line..)?;
        if !indent.trim().is_empty() {
            return None;
        }
        let stem = name_of_place(of)?;
        let of = text(of.span.start, of.span.end)?.trim();
        // A name the file doesn't use already.
        let word = |ch: char| ch.is_alphanumeric() || ch == '_';
        let taken = |name: &str| {
            source.match_indices(name).any(|(at, _)| {
                let before = source.get(..at).and_then(|text| text.chars().next_back());
                let after = source.get(at + name.len()..).and_then(|text| text.chars().next());
                !before.is_some_and(word) && !after.is_some_and(word)
            })
        };
        let mut name = format!("{stem}_before");
        let mut count = 2;
        while taken(&name) || !self.names.insert(name.clone()) {
            name = format!("{stem}_before_{count}");
            count += 1;
        }
        let above = Span { start: stmt.start, end: stmt.start };
        self.edits.push(Edit { span: above, text: format!("{name} = {of}\n{indent}") });
        self.edits.push(Edit { span: copied, text: name });
        Some(())
    }
}

/// Where what a loop goes over copies a place, as `copy(xs)`, `copy(xs).items()` and
/// `enumerate(copy(xs))` do, and the place, or None. What a call gives back is its own already,
/// and a copy with fields to change stays.
fn place_copied(over: &Expr) -> Option<(Span, &Expr)> {
    match &over.kind {
        ExprKind::Call { callee, args } => match (&callee.kind, args.as_slice()) {
            (ExprKind::Name(called), [arg]) if called == "copy" && arg.name.is_none() => {
                name_of_place(&arg.value).map(|_| (over.span, &arg.value))
            }
            _ => place_copied(callee).or_else(|| args.iter().find_map(|arg| place_copied(&arg.value))),
        },
        ExprKind::Attr { object, .. } => place_copied(object),
        _ => None,
    }
}

/// The last name a place is written with: `units` for `units`, `world.units` and `units[0]`. None
/// for what isn't a place.
fn name_of_place(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name),
        ExprKind::Attr { object, name, optional: false } => name_of_place(object).and(Some(name)),
        ExprKind::Index { object, .. } => name_of_place(object),
        _ => None,
    }
}

/// Writes each changed file, saying so, formatted when it was before.
fn write_all(changed: Vec<(String, String)>) -> Result<(), ExitCode> {
    for (file, text) in changed {
        let text = formatted_like_before(&file, text);
        if let Err(err) = crate::fmt::write_over(Path::new(&file), &text) {
            eprintln!("error: couldn't write {file}: {err}");
            return Err(ExitCode::FAILURE);
        }
        println!("fixed {file}");
    }
    Ok(())
}

/// A file's fixed text, formatted if the file was formatted before, since removing `-> None`
/// leaves a space behind.
fn formatted_like_before(file: &str, fixed: String) -> String {
    let was_formatted = std::fs::read_to_string(file)
        .is_ok_and(|before| fennec_fmt::format(&before).is_ok_and(|formatted| formatted == before));
    if !was_formatted {
        return fixed;
    }
    fennec_fmt::format(&fixed).unwrap_or(fixed)
}
