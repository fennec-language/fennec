//! The names an import gives with `as`, as `blend` in `from std.math import lerp as blend`. Loading
//! a program puts the real name in place of each, so they're looked up in the file as it's written,
//! where nothing but the import declares them. Such a name is its file's own: renaming it changes
//! that file, and leaves what it stands for as it was.

use fennec_syntax::{Import, Item, Module, Sources, Span};

use crate::analysis::Analysis;
use crate::definition::{Target, listed_name, target};
use crate::references::words;

/// A name given with `as`.
pub(crate) struct Alias {
    pub(crate) name: String,
    /// What it stands for, when that's something with a declaration to go to: none is for a
    /// module of the standard library.
    pub(crate) stands_for: Option<Target>,
}

/// The name given with `as` that's written at `at`, where it's given or used.
pub(crate) fn alias_at(analysis: &Analysis, at: u32) -> Option<Alias> {
    let sources = &analysis.sources;
    let (_, text, base) = sources.file_at(Span { start: at, end: at })?;
    let module = fennec_syntax::parse_at(text, base).ok()?;
    let mut given = imports(&module).flat_map(given);
    given.find(|alias| is_at(&module, sources, &alias.name, at))
}

/// Every place `alias` is written in the file that `at` is in: after its `as`, and each use.
pub(crate) fn alias_places(analysis: &Analysis, alias: &Alias, at: u32) -> Vec<Span> {
    written(analysis, &alias.name, at, |module, place| is_at(module, &analysis.sources, &alias.name, place))
}

/// Whether the file that `at` is in uses `name` for a top-level name or a local already, which an
/// alias given that name would be merged with.
pub(crate) fn alias_taken(analysis: &Analysis, name: &str, at: u32) -> bool {
    let sources = &analysis.sources;
    let names = |module: &Module, place: u32| {
        let found = target(module, sources, place);
        matches!(found, Some(Target::Global(_) | Target::Library { .. } | Target::Local { .. }))
            || is_at(module, sources, name, place)
    };
    !written(analysis, name, at, names).is_empty()
}

/// Where `name` is written in the file that `at` is in, at the places `keep` says.
fn written(analysis: &Analysis, name: &str, at: u32, keep: impl Fn(&Module, u32) -> bool) -> Vec<Span> {
    let Some((_, text, base)) = analysis.sources.file_at(Span { start: at, end: at }) else {
        return Vec::new();
    };
    let Ok(module) = fennec_syntax::parse_at(text, base) else { return Vec::new() };
    words(text, name)
        .filter_map(|offset| {
            let start = base.checked_add(u32::try_from(offset).ok()?)?;
            let end = start.checked_add(u32::try_from(name.len()).ok()?)?;
            keep(&module, start).then_some(Span { start, end })
        })
        .collect()
}

/// Whether the alias `name` is what's written at `at`, in `module`, a file as it's written: after
/// the `as` that gives it, or where a top-level name of the program's would be used.
fn is_at(module: &Module, sources: &Sources, name: &str, at: u32) -> bool {
    match imports(module).find(|import| import.span.start <= at && at <= import.span.end) {
        Some(import) => {
            given_at(sources, import, name).is_some_and(|span| span.start <= at && at <= span.end)
        }
        None => target(module, sources, at) == Some(Target::Global(name.to_owned())),
    }
}

fn imports(module: &Module) -> impl Iterator<Item = &Import> {
    module.items.iter().filter_map(|item| match item {
        Item::Import(import) => Some(import),
        _ => None,
    })
}

/// The names `import` gives with `as`.
fn given(import: &Import) -> Vec<Alias> {
    let from_std = import.module.first().is_some_and(|first| first == "std");
    let whole = import.alias.iter().map(|alias| Alias {
        name: alias.clone(),
        stands_for: (!from_std).then(|| Target::Module(import.module.join("."))),
    });
    let listed = import.bound().filter(|(name, bound)| name != bound).map(|(name, bound)| Alias {
        name: bound.to_owned(),
        // `from std import json as data` names a module.
        stands_for: (import.module != ["std"]).then(|| listed_name(import, name)),
    });
    whole.chain(listed).collect()
}

/// Where `import` gives `name` with `as`.
fn given_at(sources: &Sources, import: &Import, name: &str) -> Option<Span> {
    let (_, text, base) = sources.file_at(import.span)?;
    let local = |at: u32| usize::try_from(at.saturating_sub(base)).ok();
    let line = text.get(local(import.span.start)?..local(import.span.end)?.min(text.len()))?;
    let after_as = |at: &usize| {
        let before = line.get(..*at).unwrap_or_default();
        before.ends_with(char::is_whitespace) && before.split_whitespace().next_back() == Some("as")
    };
    let start = import.span.start.checked_add(u32::try_from(words(line, name).find(after_as)?).ok()?)?;
    Some(Span { start, end: start.checked_add(u32::try_from(name.len()).ok()?)? })
}
