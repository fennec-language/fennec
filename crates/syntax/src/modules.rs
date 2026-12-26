//! Imports of the standard library's modules, which are listed in `stdlib`. The checker and
//! the compiler both read imports through here, so they agree on what an import brings in.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::ast::{Expr, ExprKind, Import, UnaryOp};
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use crate::stdlib::MODULES;

/// Whether this process's programs can import what std keeps for its own code, as std's code can.
/// Only `fennec-std-tests`, the repository's test build of the command, sets it, so std's private
/// parts can be tested from outside std. `fennec` itself never does.
static PRIVATE_IMPORTABLE: AtomicBool = AtomicBool::new(false);

/// Lets this process's programs import std's private names. Only `fennec-std-tests` calls it,
/// before anything's checked.
pub fn let_programs_import_std_private_names() {
    PRIVATE_IMPORTABLE.store(true, Ordering::Relaxed);
}

/// Names that a module provides but that are available everywhere too. `Clock`, `Env`, `Fs`,
/// `Net`, `Process`, `Signals`, `Stdout`, `Stdin` and `Stderr` are capabilities, which `main` names like `Stdout`. `ParseError` and
/// `Missing` are errors, like `IoError`, that code matches on without importing where they came
/// from.
const EVERYWHERE: [&str; 11] =
    ["Clock", "Env", "Fs", "Net", "Process", "Signals", "Stdout", "Stdin", "Stderr", "ParseError", "Missing"];

/// The module a type or constant that has to be imported comes from, like `collections`
/// for `Deque`. Functions are named `module.function` and are imported apart.
pub fn importable_type(name: &str) -> Option<&'static str> {
    if EVERYWHERE.contains(&name) || !name.starts_with(|c: char| c.is_ascii_uppercase()) {
        return None;
    }
    MODULES
        .iter()
        .find(|module| module.names.contains(&name) && !kept_inside(module.name, name))
        .map(|module| module.name)
}

/// Whether `name` is a type a std module keeps for its own code, like `std.postgres`'s `PgMessage`:
/// one a program can't import, so it's never offered to a program as what it meant.
pub fn std_private_type(name: &str) -> bool {
    !EVERYWHERE.contains(&name)
        && importable_type(name).is_none()
        && MODULES.iter().any(|module| module.names.contains(&name))
}

/// Whether `name` is one of a module's own top-level names, written in Fennec without `export`.
/// The standard library is one kit, so its other modules may import it, and a program may not.
fn kept_inside(module: &str, name: &str) -> bool {
    // A `_` name is the module's own, as a `_` field or method is.
    if name.starts_with('_') {
        return true;
    }
    let Some(source) = MODULES.iter().find(|known| known.name == module).map(|known| known.source) else {
        return false;
    };
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    source.lines().any(|line| {
        let declared = ["def ", "struct ", "enum ", "error ", "shared ", "interface ", "type "]
            .iter()
            .find_map(|keyword| line.strip_prefix(keyword))
            .unwrap_or(line);
        declared.strip_prefix(name).is_some_and(|after| after.starts_with(|c: char| !word(c)))
    })
}

/// What an import brings in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Imported {
    /// A module, used under `alias`: `std.json` for `import std.json`, which binds `std` as
    /// in Python, `json` for `from std import json`, and `j` for `import std.json as j`.
    Module { alias: String, module: &'static str },
    /// One name from a module, bound under `alias`: `loads` from `from std.json import
    /// loads`, or `json_loads` with `as json_loads`.
    Name { name: String, alias: String, module: &'static str },
}

/// Checks an import names standard library modules and names that exist, and says what it
/// brings in.
pub fn std_import(import: &Import) -> Result<Vec<Imported>, Diagnostic> {
    let span = import.span;
    match import.module.as_slice() {
        [std] if std == "std" && import.names.is_empty() => {
            Err(Diagnostic::new("import a module from std, not std itself", span)
                .with_help("like `import std.json` or `from std import json`"))
        }
        [std] if std == "std" => import
            .bound()
            .map(|(name, alias)| {
                let module = module(name).ok_or_else(|| no_module(&format!("std.{name}"), span))?;
                Ok(Imported::Module { alias: alias.to_owned(), module })
            })
            .collect(),
        [std, name] if std == "std" => {
            let module = module(name).ok_or_else(|| no_module(&format!("std.{name}"), span))?;
            if import.names.is_empty() {
                let alias = import.alias.clone().unwrap_or_else(|| format!("std.{name}"));
                return Ok(vec![Imported::Module { alias, module }]);
            }
            import
                .bound()
                .map(|(name, alias)| {
                    member(module, name, span)?;
                    if alias != name && name.starts_with(|c: char| c.is_ascii_uppercase()) {
                        return Err(Diagnostic::new(
                            format!("`as` can't rename a type from the standard library yet, like `{name}`"),
                            span,
                        )
                        .with_help(format!("import it as `{name}`")));
                    }
                    Ok(Imported::Name { name: name.to_owned(), alias: alias.to_owned(), module })
                })
                .collect()
        }
        _ => Err(no_module(&import.module.join("."), span)),
    }
}

/// Checks `module.name` is something the module provides: to a program, what it exports, and to
/// the standard library's own code, any of its names, as to a program `fennec-std-tests` checks.
pub fn member(module: &str, name: &str, span: Span) -> Result<(), Diagnostic> {
    let names = names(module);
    let private_too = span.in_prelude() || PRIVATE_IMPORTABLE.load(Ordering::Relaxed);
    if names.contains(&name) && (private_too || !kept_inside(module, name)) {
        return Ok(());
    }
    // Looked for in the wrong place: `from std.fs import IoError`, `from std.io import Path`.
    // `std.intrinsics` is only for the standard library's own code.
    let elsewhere =
        MODULES.iter().find(|other| other.name != "intrinsics" && exported(other.name).contains(&name));
    let is_type = name.starts_with(|c: char| c.is_ascii_uppercase());
    // `launch` and `parallel` are built in, however much they look like `std.concurrent`'s.
    let help = if let Some(here) = crate::std_names::written_here(module, name) {
        here.to_owned()
    } else if matches!(name, "launch" | "parallel") || crate::stdlib::is_core(name) {
        format!("`{name}` is there without an import: use it as it is, and leave it out here")
    } else {
        let provides = format!("`std.{module}` provides {}", shown(module, names));
        match elsewhere {
            Some(other) if is_type => {
                format!("it's in `std.{0}`: write `from std.{0} import {name}`", other.name)
            }
            // Another module's function by that name does something else, as `url.parse` does
            // where `json.parse` was meant.
            Some(other) => format!("{provides}, and `{name}` is in `std.{}`", other.name),
            None => provides,
        }
    };
    Err(Diagnostic::new(format!("`std.{module}` has nothing called `{name}`"), span).with_help(help))
}

/// The mistake of using a module itself as a value, as in `stdout.print(json)`.
pub fn module_as_value(alias: &str, module: &str, span: Span) -> Diagnostic {
    let names = names(module);
    let example = names.first().copied().unwrap_or("name");
    Diagnostic::new(format!("`{alias}` is a module, so use one of its names, like `{alias}.{example}`"), span)
        .with_help(format!("`std.{module}` provides {}", shown(module, names)))
}

/// A written type as source text, as `dict[str, int]` or `(int) -> str`.
#[must_use]
pub fn written_type(ty: &crate::TypeExpr) -> String {
    let args: Vec<String> = ty.args.iter().map(written_type).collect();
    match ty.name.as_str() {
        "|" if ty.optional => return format!("({})?", args.join(" | ")),
        "|" => return args.join(" | "),
        "fails" => return args.join(" fails "),
        // The union inside is in brackets already, as `(A | B)??`.
        crate::OPTIONAL if ty.args.first().is_some_and(|held| held.name == "->" && !held.optional) => {
            return format!("({})?", args.join(""));
        }
        crate::OPTIONAL => return format!("{}?", args.join("")),
        _ => {}
    }
    if ty.name == "->" {
        let (ret, params) = args.split_last().map_or(("", &[][..]), |(ret, params)| (ret.as_str(), params));
        let whole = format!("({}) -> {ret}", params.join(", "));
        return if ty.optional { format!("({whole})?") } else { whole };
    }
    let base = if ty.name == "tuple" {
        format!("({})", args.join(", "))
    } else if args.is_empty() {
        ty.name.clone()
    } else {
        format!("{}[{}]", ty.name, args.join(", "))
    };
    if ty.optional { format!("{base}?") } else { base }
}

/// The declaration lowering makes for `shared T`: a generic one given `T`, whatever `T` is, so that
/// generic code's `shared list[T]` is the `shared list[int]` it's given. No program can write it.
pub const SHARED_DECLARATION: &str = "Shared__";

/// The method of a `shared` value's declaration that writes how it shows inside another value.
pub const SHARED_WITHIN: &str = "within";

/// `a.b.c` for a chain of names and attributes, like the module path in `std.json.loads`.
pub fn dotted(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name.clone()),
        ExprKind::Attr { object, name, optional: false } => Some(format!("{}.{name}", dotted(object)?)),
        _ => None,
    }
}

/// An index as it's written, where it's short: `at`, `-1`, `"key"` or `at + 1`.
pub fn short_index(index: &Expr) -> Option<String> {
    match &index.kind {
        ExprKind::Unary { op: UnaryOp::Neg, expr } if matches!(expr.kind, ExprKind::Int(_)) => {
            Some(format!("-{}", short_text(expr)?))
        }
        ExprKind::Binary { op, lhs, rhs } => {
            Some(format!("{} {} {}", short_text(lhs)?, op.symbol(), short_text(rhs)?))
        }
        _ => short_text(index),
    }
}

/// A short expression as it's written, for a help to show the code it's about: names, fields,
/// literals, indexes and calls of those, as `counts.get("b")`. `None` for anything else, or
/// anything longer than 40 characters, where a help says it in words.
pub fn short_text(expr: &Expr) -> Option<String> {
    let text = match &expr.kind {
        ExprKind::Name(name) => name.clone(),
        ExprKind::Attr { object, name, optional: false } => format!("{}.{name}", short_text(object)?),
        ExprKind::Int(n) => n.to_string(),
        ExprKind::Float(x) => format!("{x:?}"),
        ExprKind::Bool(truth) => if *truth { "True" } else { "False" }.to_owned(),
        ExprKind::None => "None".to_owned(),
        ExprKind::Str(text) if !text.contains(['"', '\\', '\n', '{', '}']) => format!("\"{text}\""),
        ExprKind::Index { object, index } => format!("{}[{}]", short_text(object)?, short_index(index)?),
        ExprKind::Call { callee, args } => {
            let mut given = Vec::new();
            for arg in args {
                let value = short_text(&arg.value)?;
                let value = if arg.is_mut { format!("ref {value}") } else { value };
                given.push(match &arg.name {
                    Some(name) => format!("{name}={value}"),
                    None => value,
                });
            }
            format!("{}({})", short_text(callee)?, given.join(", "))
        }
        ExprKind::Variant(name) => format!(".{name}"),
        ExprKind::Try { value, context: None } => format!("{}?", short_text(value)?),
        _ => return None,
    };
    (text.chars().count() <= 40).then_some(text)
}

/// `std.toml` written after `import std.json`, which binds `std` but not `std.toml`; or
/// `std.json` on its own, which is a module, not a value. `module` is the module `path`
/// names, if it's imported.
pub fn package_member(path: &str, module: Option<&str>, span: Span) -> Diagnostic {
    match module {
        Some(module) => module_as_value(path, module, span),
        None => Diagnostic::new(format!("`{path}` isn't imported here"), span)
            .with_help(format!("add `import {path}` at the top of this file")),
    }
}

/// The mistake of writing `json.loads` after `import std.json`, which binds `std`.
pub fn short_module(name: &str, span: Span) -> Diagnostic {
    let example = names(name).first().copied().unwrap_or("name");
    Diagnostic::new(format!("`{name}` doesn't exist"), span).with_help(format!(
        "`import std.{name}` binds `std`, so write `std.{name}.{example}`, or import it with `from std import {name}`"
    ))
}

/// A module's names as help lists them: not those only other std modules and native code use.
fn shown(module: &str, names: &[&str]) -> String {
    let public: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| !kept_inside(module, name) && !name.starts_with("native_"))
        .collect();
    public.join(", ")
}

/// What a program can take from `std.<module>`, as `from std.json import dumps` does: its names,
/// less those kept for the standard library's own code. For completion after `json.`.
#[must_use]
pub fn exported(module: &str) -> Vec<&'static str> {
    names(module).iter().copied().filter(|name| !kept_inside(module, name)).collect()
}

/// The standard library module called `name`, as `json` for `std.json`, if there's one.
#[must_use]
pub fn std_module(name: &str) -> Option<&'static str> {
    module(name)
}

pub(crate) fn names(module: &str) -> &'static [&'static str] {
    MODULES.iter().find(|known| known.name == module).map_or(&[], |known| known.names)
}

fn module(name: &str) -> Option<&'static str> {
    MODULES.iter().map(|module| module.name).find(|module| *module == name)
}

fn no_module(name: &str, span: Span) -> Diagnostic {
    if name == "std.game" {
        return Diagnostic::new("there's no module called `std.game` any more", span).with_help(
            "`Table` and `Id` are in `std.collections`, like `from std.collections import Id, Table`",
        );
    }
    let modules: Vec<String> = MODULES
        .iter()
        .filter(|module| module.name != "intrinsics")
        .map(|module| format!("std.{}", module.name))
        .collect();
    let diagnostic = Diagnostic::new(format!("there's no module called `{name}`"), span);
    if let Some(help) = python_module(name) {
        return diagnostic.with_help(help);
    }
    // A slip of a letter or two, like `std.compres`, is most likely the module it nearly spells.
    match modules
        .iter()
        .filter(|module| letters_apart(module, name) <= 2)
        .min_by_key(|module| letters_apart(module, name))
    {
        Some(meant) => diagnostic.with_help(format!("did you mean `{meant}`?")),
        None => diagnostic.with_help(format!("the standard library so far has {}", modules.join(", "))),
    }
}

/// How many letters it takes to change one name into the other: added, removed or changed.
fn letters_apart(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = row.first().copied().unwrap_or(0);
        if let Some(first) = row.first_mut() {
            *first = i + 1;
        }
        for (j, y) in b.iter().enumerate() {
            let above = row.get(j + 1).copied().unwrap_or(0);
            let left = row.get(j).copied().unwrap_or(0);
            let best = (diagonal + usize::from(x != *y)).min(above + 1).min(left + 1);
            diagonal = above;
            if let Some(cell) = row.get_mut(j + 1) {
                *cell = best;
            }
        }
    }
    row.last().copied().unwrap_or(0)
}

/// Where what other languages' modules do is in Fennec: the names they're imported by, and what to
/// write.
const ELSEWHERE: &[(&[&str], &str)] = &[
    (&["datetime"], "dates and times are in `std.time`, as `from std.time import Time`"),
    (
        &["typing"],
        "Fennec's types are built in: `str?` for `Optional[str]` and `list[int]` for `List[int]`, so take out the import",
    ),
    (&["dataclasses"], "a `struct` is a data class already, so take out the import"),
    (&["abc"], "an `interface` says which methods a type has, so take out the import"),
    (&["copy"], "a value given another name is a copy already, so take out the import"),
    (
        &["pathlib"],
        "`Path` is in `std.path`, as `Path(\"data\") / \"scores.txt\"`, and `fs: Fs` in `main`'s parameters reads and writes files",
    ),
    (
        &["itertools", "functools", "operator", "more_itertools"],
        "a loop, a comprehension or a `def` that uses `yield` says what these do, as `[pair for pair in pairs if pair[0] > 1]`, so take out the import",
    ),
    (&["enum"], "write `enum Color:`, with a case on each line under it, so take out the import"),
    (
        &["os", "sys", "shutil", "subprocess", "glob"],
        "Fennec reaches the system through what `main` is given, as `fs: Fs`, `env: Env`, `args: Args` or `process: Process`, so take out the import",
    ),
    (
        &["http", "requests", "urllib", "urllib3", "httpx", "aiohttp"],
        "Fennec reaches the network through what `main` is given, as `net: Net`: write `net.get(\"https://example.com\")?`, and take out the import",
    ),
    (
        &["socket"],
        "Fennec reaches the network through what `main` is given, as `net: Net` with its `connect`, `listen` and `udp`, so take out the import",
    ),
    (
        &["asyncio", "threading", "multiprocessing", "tasks", "sync", "task", "thread", "threads"],
        "tasks are built in: `for page in parallel(pages):` runs its rounds at once, and `with launch(...)` runs a task beside its block, so take out the import",
    ),
    (
        &["queue"],
        "`Deque` and `PriorityQueue` are in `std.collections`, and tasks hand values on through a `channel`, in `std.concurrent`",
    ),
    (&["heapq"], "`Heap` and `PriorityQueue` are in `std.collections`"),
    (&["logging"], "`Log` is in `std.log`, as `log = Log(out=stdout)` and `log.info(\"saved\")`"),
    (&["argparse", "optparse", "getopt", "click"], "`Cli` is in `std.cli`, and reads a program's arguments"),
    (&["hashlib", "hmac"], "`sha256`, `hmac_sha256` and `blake3` are in `std.crypto`"),
    (&["gzip", "zlib"], "`gzip`, `gunzip`, `zlib` and `unzlib` are in `std.compress`"),
    (
        &["pickle"],
        "`std.pack` keeps a value as bytes: `pack.dumps(value)`, and `pack.loads[Player](data)?` with the type to read",
    ),
    (&["sqlite3"], "`std.sqlite` opens a database: `from std import sqlite`"),
    (&["tomllib"], "`std.toml` reads TOML: `toml.loads[Config](text)?`, with the type to read"),
    (&["textwrap"], "`wrap`, `fill`, `dedent` and `indent` are in `std.string`"),
    (&["regex"], "`std.re` matches patterns: `from std import re`"),
    (
        &["signal"],
        "`main` is told when the program is asked to stop through `signals: Signals`, so take out the import",
    ),
    (
        &["unittest", "pytest", "doctest"],
        "tests are built in: write `test \"adds up\":` with `assert`s under it, and run `fennec test`, so take out the import",
    ),
    (&["decimal"], "count in the smallest part with an `int`, as `pence: int`"),
];

/// Where a Python programmer's import of one of Python's own modules, or of one everyone adds to
/// it, is in Fennec, for a program with no module of that name: in `std`, built in, or reached
/// through what `main` is given. The kit loader and the checker both say it, so `fennec check` and
/// an editor agree.
#[must_use]
pub fn python_module(name: &str) -> Option<String> {
    if module(name).is_some() {
        return Some(format!(
            "it's `std.{name}`: write `from std import {name}`, or `from std.{name} import ...` with the names it uses"
        ));
    }
    let name = name.strip_prefix("std.").unwrap_or(name);
    // `urllib.request` and `os.path` are in what their first name says.
    let first = name.split('.').next().unwrap_or(name);
    let (_, help) = ELSEWHERE.iter().find(|(names, _)| names.contains(&first))?;
    Some((*help).to_owned())
}
