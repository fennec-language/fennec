//! `fennec fix`: makes the changes the type checker and the linter suggest, like writing in the
//! return type a `def` gives back, in a file or across a kit. It checks again after each round of changes,
//! since one fix can show the next, and then reports whatever it couldn't fix.

use std::path::Path;
use std::process::ExitCode;

/// How many rounds of fixes to make before giving up on reaching a program with none left.
const ROUNDS: usize = 8;

/// `fennec fix` on `path`, a kit or a `.fen` file.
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
        // What's left once the program checks is the linter's. Some of its lints have no fix,
        // and those are for `fennec lint` to report.
        let Err(mut diagnostics) = fennec_check::check(&program.module) else {
            let mut lints = fennec_lint::lint(&program.module, &program.sources);
            lints.extend(fennec_lint::needless_conversions(&program.module, &program.sources));
            lints.extend(fennec_lint::double_lookups(&program.module, &program.sources));
            lints.extend(fennec_lint::self_compares(&program.module, &program.sources));
            let mut diagnostics: Vec<_> = lints.into_iter().map(|lint| lint.diagnostic).collect();
            // `return` and `len(x)`, for any the check let through.
            diagnostics.extend(fennec_check::form_fixes(&program.module, &program.sources));
            program.no_fixes_in_dependencies(&mut diagnostics);
            let changed = program.own_changes(program.sources.fixed(&diagnostics));
            if changed.is_empty() {
                return ExitCode::SUCCESS;
            }
            if let Err(code) = write_all(changed) {
                return code;
            }
            continue;
        };
        fennec_check::add_rename_fixes(&mut diagnostics, &program.module, &program.sources);
        fennec_check::add_reserved_rename_fixes(&mut diagnostics, &program.module, &program.sources);
        fennec_check::add_pattern_fixes(&mut diagnostics, &program.sources);
        fennec_check::add_capability_fixes(&mut diagnostics, &program.module, &program.sources);
        // A `def`'s value with no `return`, and `x.len()`, are refused: the fix writes them in.
        diagnostics.extend(fennec_check::form_fixes(&program.module, &program.sources));
        // A tool changes only the kit it's run in: a problem in a dependency has no fix here.
        program.no_fixes_in_dependencies(&mut diagnostics);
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

/// Rewrites each loop that goes over `copy(xs)` to go over a name made the line before,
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
        let mut lines: Vec<String> = Vec::new();
        for line in source.split_inclusive('\n') {
            match loop_over_copy(line, &source) {
                Some((named, looped)) => {
                    lines.push(named);
                    lines.push(looped);
                }
                None => lines.push(line.to_owned()),
            }
        }
        let text = lines.concat();
        if text != source {
            changed.push((file.to_string_lossy().into_owned(), text));
        }
    }
    write_all(changed)
}

/// A line `for ... in ...copy(xs)...:` as the line that names `xs` first and the loop over that
/// name, or None for any other line, or a `copy` with fields to change, which stays.
fn loop_over_copy(line: &str, source: &str) -> Option<(String, String)> {
    let indent = line.get(..line.len() - line.trim_start().len())?;
    let rest = line.trim_start().strip_prefix("for ")?;
    let head = rest.find(" in ")? + " in ".len();
    let opened = rest.get(head..)?.find("copy(")? + head;
    let inside = opened + "copy(".len();
    let mut depth = 0_usize;
    let mut closed = None;
    for (at, ch) in rest.get(inside..)?.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' if depth == 0 => {
                closed = Some(inside + at);
                break;
            }
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' | '=' if depth == 0 => return None,
            _ => {}
        }
    }
    let closed = closed?;
    let copied = rest.get(inside..closed)?.trim();
    let last = copied.rsplit(['.', '[']).next()?.trim_end_matches(']');
    let stem: String = last.chars().filter(|ch| ch.is_alphanumeric() || *ch == '_').collect();
    if stem.is_empty() {
        return None;
    }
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
    while taken(&name) {
        name = format!("{stem}_before_{count}");
        count += 1;
    }
    let named = format!("{indent}{name} = {copied}\n");
    let looped = format!("{indent}for {}{name}{}", rest.get(..opened)?, rest.get(closed + 1..)?);
    Some((named, looped))
}

/// Writes each changed file, saying so, formatted when it was before.
fn write_all(changed: Vec<(String, String)>) -> Result<(), ExitCode> {
    let changed = changed.into_iter().map(|(file, text)| {
        let text = formatted_like_before(&file, text);
        (file, text)
    });
    write_rewritten(changed.collect())
}

/// Writes each changed file as it's given, saying so.
fn write_rewritten(changed: Vec<(String, String)>) -> Result<(), ExitCode> {
    for (file, text) in changed {
        if let Err(err) = std::fs::write(&file, text) {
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
