//! `fennec lint [--json | --hints] [path]`: everything `fennec check` refuses, then what the
//! linter finds in a kit or a file, then hints. Hints flag correct code, so only errors fail it.
//! What may allocate or copy is only counted, in one line, unless `--hints` asks for each. The
//! last line says how it went.
//!
//! `fennec check [--json] [path]`: only what the checker finds, which is quicker.
//!
//! `--json` writes the same findings as JSON on standard output, as `report` describes, every
//! hint among them.

use std::collections::{HashMap, HashSet};
use std::process::ExitCode;

use crate::report::{self, Finding};

pub(crate) fn lint(path: &str) -> ExitCode {
    linted(path, false, false)
}

pub(crate) fn lint_hints(path: &str) -> ExitCode {
    linted(path, false, true)
}

pub(crate) fn lint_json(path: &str) -> ExitCode {
    linted(path, true, true)
}

pub(crate) fn check(path: &str) -> ExitCode {
    checked(path, false)
}

pub(crate) fn check_json(path: &str) -> ExitCode {
    checked(path, true)
}

/// The program at `path`, or, when it can't be loaded, `None` once that's shown as asked.
fn loaded(path: &str, json: bool) -> Option<fennec_kit::Program> {
    let overlay = fennec_kit::Overlay::new();
    match fennec_kit::load_with(std::path::Path::new(path), path, fennec_kit::Entry::Everything, &overlay) {
        Ok(program) => Some(program),
        Err(problems) if json => {
            print!("{}", report::unloaded(&problems));
            None
        }
        Err(problems) => {
            eprint!("{}", problems.render());
            None
        }
    }
}

/// The checker's errors, shown as asked, failing if there are any.
fn rejected(
    program: &fennec_kit::Program,
    diagnostics: &[fennec_syntax::Diagnostic],
    json: bool,
) -> ExitCode {
    let diagnostics: Vec<_> =
        diagnostics.iter().map(|diagnostic| crate::run::with_extension(program, diagnostic)).collect();
    if json {
        let found: Vec<Finding<'_>> = diagnostics.iter().map(Finding::checked).collect();
        print!("{}", report::json(&program.sources, &found));
    } else {
        eprint!("{}", program.sources.render_all(&diagnostics));
    }
    if diagnostics.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// What a run would reject that loading all of a kit hides. All of a kit is checked, but a run loads
/// `main` and what it imports, so a method from a file only some other file imports is there for
/// one and not the other. Only an `extend` can do that, so a kit with none left out is checked once.
fn what_a_run_rejects(
    path: &str,
    whole: &fennec_kit::Program,
) -> Option<(fennec_kit::Program, Vec<fennec_syntax::Diagnostic>)> {
    whole.manifest.as_ref()?;
    // A kit with no `main` has no run to compare with.
    let run = fennec_kit::load(std::path::Path::new(path), path, fennec_kit::Entry::Main).ok()?;
    let loaded: HashSet<&str> = run.sources.files().map(|(file, _)| file).collect();
    let left_out = whole.module.items.iter().any(|item| match item {
        fennec_syntax::Item::Extend(extension) => {
            whole.sources.file_at(extension.span).is_some_and(|(file, ..)| !loaded.contains(file))
        }
        _ => false,
    });
    if !left_out {
        return None;
    }
    let diagnostics = crate::copy_rule::check_to_run(&mut run.module.clone(), &run.sources).err()?;
    Some((run, diagnostics))
}

fn checked(path: &str, json: bool) -> ExitCode {
    let Some(program) = loaded(path, json) else { return ExitCode::FAILURE };
    if let Some(refused) = refused_as_checked(path, &program, json) {
        return refused;
    }
    // One line when there's nothing to show, so a check that passed doesn't look like one that didn't
    // run.
    if !json {
        println!("no problems found in {path}");
    }
    // With `--json`, a report of nothing found.
    rejected(&program, &[], json)
}

/// What `fennec check` refuses, shown as asked, as how the command ends; or, when it refuses
/// nothing, `None`, once its warnings are shown. `fennec lint` runs it first, so a program lint
/// passes is one check passes too.
fn refused_as_checked(path: &str, program: &fennec_kit::Program, json: bool) -> Option<ExitCode> {
    // As a run checks it: all of the program, and of the standard library just what it reaches,
    // since the library's own tests check the rest.
    let mut diagnostics = crate::copy_rule::check_to_run(&mut program.module.clone(), &program.sources)
        .err()
        .unwrap_or_default();
    fennec_check::add_rename_fixes(&mut diagnostics, &program.module, &program.sources);
    fennec_check::add_pattern_fixes(&mut diagnostics, &program.sources);
    if !diagnostics.is_empty() {
        return Some(rejected(program, &diagnostics, json));
    }
    if let Some((run, diagnostics)) = what_a_run_rejects(path, program) {
        return Some(rejected(&run, &diagnostics, json));
    }
    if !json {
        for problem in locked_layout_problems(program) {
            eprintln!("warning: {problem}");
        }
    }
    None
}

/// Why a type the kit saves in `std.pack` can't load a layout `pack.lock` holds for it: data
/// saved that way before would fail to load now. A warning, since leaving that data behind can
/// be what's meant.
fn locked_layout_problems(program: &fennec_kit::Program) -> Vec<String> {
    let locked =
        program.module.items.iter().any(
            |item| matches!(item, fennec_syntax::Item::Const { name, .. } if name == fennec_kit::PACK_LOCK),
        );
    if !locked {
        return Vec::new();
    }
    let mut module = program.module.clone();
    let Ok(signatures) = fennec_check::check_and_resolve(&mut module) else { return Vec::new() };
    fennec_ir::lower(&module, &signatures).layout_problems
}

/// Every lint the linter finds in a program, in the order they're written. Without `trials`, it
/// leaves out the two that check the program again with their fixes made, `needless-conversion`
/// and `double-lookup`, as a run does: a run never waits on a fix being tried (#2315), and the
/// lints of a kit's files leave them out too.
fn lints_of(program: &fennec_kit::Program, trials: bool) -> Vec<fennec_lint::Lint> {
    let mut found = fennec_lint::lint(&program.module, &program.sources);
    found.extend(fennec_lint::typed_lints(&program.module, &program.sources, trials));
    if program.manifest.is_some() {
        found.extend(fennec_lint::kit_lints(&program.module));
    }
    found.retain(|lint| program.is_own(lint.diagnostic.span));
    found.sort_by_key(|lint| (lint.diagnostic.span.start, lint.rule));
    found
}

/// The lint errors in all of the program at `path`, rendered as `fennec lint` shows them, with a
/// line counting them: nothing when there are none, or when it doesn't load or check, which
/// whatever's running reports itself. Those whose fixes are tried by checking the program again
/// are `fennec lint`'s alone (see `lints_of`).
pub(crate) fn errors_shown(path: &str) -> String {
    let overlay = fennec_kit::Overlay::new();
    let Ok(program) =
        fennec_kit::load_with(std::path::Path::new(path), path, fennec_kit::Entry::Everything, &overlay)
    else {
        return String::new();
    };
    let errors: Vec<fennec_lint::Lint> = lints_of(&program, false)
        .into_iter()
        .filter(|lint| lint.severity == fennec_lint::Severity::Error)
        .collect();
    if errors.is_empty() {
        return String::new();
    }
    let diagnostics: Vec<_> = errors.iter().map(|lint| lint.diagnostic.clone()).collect();
    let fixable = errors.iter().filter(|lint| !lint.diagnostic.fixes.is_empty()).count();
    format!("{}{}\n", program.sources.render_all(&diagnostics), counted(errors.len(), fixable))
}

/// The line under lints shown: how many, and how many of them `fennec fix` can fix.
fn counted(lints: usize, fixable: usize) -> String {
    match (lints, fixable) {
        (1, 1) => "1 lint, which `fennec fix` can fix".to_owned(),
        (1, _) => "1 lint".to_owned(),
        (_, 0) => format!("{lints} lints"),
        _ => format!("{lints} lints, {fixable} of which `fennec fix` can fix"),
    }
}

/// Lint errors as a run or a test shows them: each a `lint:`, since the run goes on, saying that
/// `fennec lint` fails on it, so a check that runs it later surprises nobody. Every message in
/// `shown` is a lint error, and each starts a line with `error: `.
fn as_a_run_shows(shown: &str) -> String {
    let mut said = String::new();
    for line in shown.split_inclusive('\n') {
        match line.strip_prefix("error: ") {
            Some(message) => {
                said.push_str("lint: ");
                said.push_str(message.trim_end_matches('\n'));
                said.push_str(" (`fennec lint` fails on this)\n");
            }
            None => said.push_str(line),
        }
    }
    said
}

/// The lint errors in the program at `path`, as `errors_shown` gives them, from the cache when
/// its files haven't changed since they were last linted, so a run of unchanged code doesn't lint
/// it again. In a kit, only the files that changed are linted again, as `of_kit` says.
/// The lint errors of a run's program, being found on a thread of their own while it's built.
static FINDING: std::sync::Mutex<Option<std::thread::JoinHandle<String>>> = std::sync::Mutex::new(None);

/// Where a run hands the lint errors being found the program it loaded, so they're found from the
/// one load rather than a second: one parse, and one program both see, shared rather than copied.
static LENT: std::sync::Mutex<Option<std::sync::mpsc::Sender<std::sync::Arc<fennec_kit::Program>>>> =
    std::sync::Mutex::new(None);

/// The lint errors of a run's program as the build daemon held them, found with no thread.
static HELD_FOUND: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Starts finding the lint errors of the program at `path` beside whatever comes next, for
/// `show_errors_found` to show.
pub(crate) fn find_errors_beside(path: &str) {
    // The build daemon holds what they were with files the same as now.
    if let Some(shown) = crate::held::linted(path) {
        *HELD_FOUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(shown);
        return;
    }
    let owned = path.to_owned();
    let (sender, receiver) = std::sync::mpsc::channel();
    *LENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(sender);
    // It parses and walks the program as a run does, so it has a run's stack.
    let thread = std::thread::Builder::new().stack_size(crate::STACK_BYTES);
    if let Ok(finding) = thread.spawn(move || errors_remembered_with(&owned, &receiver)) {
        *FINDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(finding);
    } else {
        lend_loaded(None, path);
        eprint!("{}", as_a_run_shows(&errors_remembered(path)));
    }
}

/// Hands the lint errors being found the program the run loaded, when it's what they'd load
/// themselves: one with every file of its kit, before anything changes it. With `None`, or one
/// that isn't, they load it themselves. Either way only the first call does anything.
pub(crate) fn lend_loaded(program: Option<&std::sync::Arc<fennec_kit::Program>>, path: &str) {
    let Some(lend) = LENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() else { return };
    let whole =
        program.filter(|program| fennec_kit::holds_every_file(program, std::path::Path::new(path), path));
    if let Some(program) = whole {
        // Nobody waiting only means the errors were found without it.
        let _ = lend.send(std::sync::Arc::clone(program));
    }
}

/// Shows the lint errors `find_errors_beside` found, waiting for them if they aren't ready, the
/// first time it's called. A run calls it before anything else it says, so they come first.
pub(crate) fn show_errors_found() {
    // A run that ends before it loaded anything lets them load it themselves.
    lend_loaded(None, "");
    let held = HELD_FOUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    let finding = FINDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    if let Some(found) = held.or_else(|| finding.and_then(|finding| finding.join().ok())) {
        eprint!("{}", as_a_run_shows(&found));
    }
}

/// Lets go of the lint errors `find_errors_beside` is finding and nothing showed, once they're
/// found, unseen, as a command's own process does when it ends first. The build daemon calls it
/// after each command's work: they're found in that command's folder, and the next command's
/// must not find them.
#[cfg(unix)]
pub(crate) fn forget_errors_found() {
    lend_loaded(None, "");
    HELD_FOUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    let finding = FINDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    if let Some(finding) = finding {
        let _ = finding.join();
    }
}

pub(crate) fn errors_remembered(path: &str) -> String {
    errors_remembered_with(path, &std::sync::mpsc::channel().1)
}

/// `errors_remembered`, linting the program `lent` gives, if it gives one, rather than loading it.
fn errors_remembered_with(
    path: &str,
    lent: &std::sync::mpsc::Receiver<std::sync::Arc<fennec_kit::Program>>,
) -> String {
    let Some(cache) = crate::run::cache() else { return errors_shown(path) };
    let files = crate::image::files_now(path, &cache);
    // A single file's lint goes by its text, read once here.
    let single = match &files {
        Some(_) => None,
        None => match std::fs::read(path) {
            Ok(text) => Some(fennec_blake3::hash(&text)),
            Err(_) => return errors_shown(path),
        },
    };
    let key = files_key(files.as_deref(), single);
    let name = crate::run::passed_name(path);
    if let Some(kept) = cache.read("linted", &name)
        && let Some(shown) = kept.strip_prefix(key.as_bytes()).and_then(|rest| rest.strip_prefix(b"\n"))
    {
        let shown = String::from_utf8_lossy(shown).into_owned();
        // What the cache kept is what was found for that text, so it's held as found for it.
        match (&files, single) {
            (Some(files), _) => crate::held::note_linted(path, files, &shown),
            (None, Some(text)) => crate::held::note_linted_file(path, text, &shown),
            (None, None) => {}
        }
        return shown;
    }
    let shown = match &files {
        Some(files) => of_kit(path, &cache, files, lent),
        None => errors_shown(path),
    };
    // A cache that can't be written only means linting it again next time.
    fennec_build::kept(
        "keep what the lint found",
        cache.write("linted", &name, format!("{key}\n{shown}").as_bytes()),
    );
    match (&files, single) {
        (Some(files), _) => crate::held::note_linted(path, files, &shown),
        // A single file is linted from its own reading of it, so it's held only if the file still
        // has the text the key was made from.
        (None, Some(text)) => {
            if std::fs::read(path).is_ok_and(|now| fennec_blake3::hash(&now) == text) {
                crate::held::note_linted_file(path, text, &shown);
            }
        }
        (None, None) => {}
    }
    shown
}

/// What the files of a program hold, as a hash: a kit's files by their sizes and when they changed
/// where those say they're as last seen, or a single file's text, by its hash.
fn files_key(files: Option<&[fennec_build::KitFile]>, single: Option<fennec_blake3::Hash>) -> String {
    let mut hasher = fennec_blake3::Hasher::new_derive_key("fennec lints 2026-11-25");
    hasher.update(env!("FENNEC_BUILD").as_bytes());
    for file in files.into_iter().flatten() {
        hasher.update(file.module.as_bytes());
        hasher.update(file.text.to_hex().as_bytes());
    }
    if let Some(text) = single {
        hasher.update(text.to_hex().as_bytes());
    }
    hasher.finalize().to_hex()
}

/// A lint error as shown, kept with the file it's in.
#[derive(Clone)]
struct Shown {
    /// Where it starts, from the start of its file.
    at: u32,
    rule: String,
    fixable: bool,
    text: String,
}

/// What each of a kit's files was last linted as, by the lints that look at one file at a time.
struct Linted {
    /// What `fennec_lint::Facts` were then, as a hash.
    facts: String,
    /// Each file's module, the hash of its text, and its lint errors.
    files: Vec<(String, String, Vec<Shown>)>,
}

impl Linted {
    fn read(cache: &fennec_build::Cache, name: &str) -> Option<Linted> {
        use fennec_rt::embed::codec::{Decode, Reader};
        let bytes = cache.read("linted-files", name)?;
        let mut reader = Reader::new(&bytes);
        if String::decode(&mut reader)? != env!("FENNEC_BUILD") {
            return None;
        }
        let facts = String::decode(&mut reader)?;
        let mut files = Vec::new();
        for _ in 0..usize::decode(&mut reader)? {
            let (module, text) = (String::decode(&mut reader)?, String::decode(&mut reader)?);
            let mut shown = Vec::new();
            for _ in 0..usize::decode(&mut reader)? {
                shown.push(Shown {
                    at: u32::decode(&mut reader)?,
                    rule: String::decode(&mut reader)?,
                    fixable: bool::decode(&mut reader)?,
                    text: String::decode(&mut reader)?,
                });
            }
            files.push((module, text, shown));
        }
        Some(Linted { facts, files })
    }

    fn write(&self, cache: &fennec_build::Cache, name: &str) {
        use fennec_rt::embed::codec::{Encode, Writer};
        let mut writer = Writer::default();
        env!("FENNEC_BUILD").encode(&mut writer);
        self.facts.encode(&mut writer);
        self.files.len().encode(&mut writer);
        for (module, text, shown) in &self.files {
            module.encode(&mut writer);
            text.encode(&mut writer);
            shown.len().encode(&mut writer);
            for one in shown {
                one.at.encode(&mut writer);
                one.rule.encode(&mut writer);
                one.fixable.encode(&mut writer);
                one.text.encode(&mut writer);
            }
        }
        // A cache that can't be written only means linting every file again next time.
        fennec_build::kept(
            "keep what the lint found",
            cache.write("linted-files", name, &writer.into_bytes()),
        );
    }
}

/// The lint errors in the kit at `path`, as `errors_shown` gives them, linting again with the
/// lints of one file at a time only the files whose text changed since they were last linted.
/// What those find in a file depends only on its text and on `fennec_lint::Facts`, so when the
/// facts are as they were, the rest are as they were too. The lints that look across files, and
/// those that check the program, look at all of it each time.
fn of_kit(
    path: &str,
    cache: &fennec_build::Cache,
    files: &[fennec_build::KitFile],
    lent: &std::sync::mpsc::Receiver<std::sync::Arc<fennec_kit::Program>>,
) -> String {
    let overlay = fennec_kit::Overlay::new();
    let loaded =
        || fennec_kit::load_with(std::path::Path::new(path), path, fennec_kit::Entry::Everything, &overlay);
    let Some(program) = lent.recv().ok().or_else(|| loaded().ok().map(std::sync::Arc::new)) else {
        return String::new();
    };
    let (module, sources) = (&program.module, &program.sources);
    let loaded = loaded_files(sources, files);
    let facts = fennec_lint::Facts::of(module, sources);
    let facts = fennec_blake3::hash(format!("{facts:?}").as_bytes()).to_hex();
    let name = crate::run::passed_name(path);
    let last = Linted::read(cache, &name).filter(|last| last.facts == facts);
    let mut kept: HashMap<&str, &Vec<Shown>> = HashMap::new();
    for (module, text, shown) in last.iter().flat_map(|last| &last.files) {
        let unchanged = loaded.iter().find(|(_, now)| {
            now.as_ref().is_some_and(|(module_now, text_now)| module_now == module && text_now == text)
        });
        if let Some((file, _)) = unchanged {
            kept.insert(file, shown);
        }
    }
    let Some(mut by_file) = within(&program, &|file| !kept.contains_key(file)) else {
        // A lint with no file to keep it with is found again each time, so nothing's kept.
        return shown_errors(errors_of(&program, &within(&program, &|_| true).unwrap_or_default()));
    };
    by_file.extend(kept.into_iter().map(|(file, shown)| (file.to_owned(), shown.clone())));
    let errors = errors_of(&program, &by_file);
    let files = loaded
        .into_iter()
        .filter_map(|(file, now)| {
            let (module, text) = now?;
            Some((module.to_owned(), text, by_file.remove(file).unwrap_or_default()))
        })
        .collect();
    Linted { facts, files }.write(cache, &name);
    shown_errors(errors)
}

/// Each file of a loaded kit, by how it's shown, with its module and its text's hash, in the order
/// it was loaded. A file that isn't one of the kit's modules has neither.
fn loaded_files<'p>(
    sources: &'p fennec_syntax::Sources,
    files: &'p [fennec_build::KitFile],
) -> Vec<(&'p str, Option<(&'p str, String)>)> {
    let modules = crate::verdict::Modules::of(files);
    let texts: HashMap<&str, String> =
        files.iter().map(|file| (file.module.as_str(), file.text.to_hex())).collect();
    sources
        .files()
        .map(|(shown, _)| {
            let module = modules.of_file(shown);
            (shown, module.and_then(|module| Some((module, texts.get(module)?.clone()))))
        })
        .collect()
}

/// The errors the lints of one file at a time find in the files `wanted` takes, by file, or None if
/// one of them is in no file.
fn within(
    program: &fennec_kit::Program,
    wanted: &dyn Fn(&str) -> bool,
) -> Option<HashMap<String, Vec<Shown>>> {
    let (module, sources) = (&program.module, &program.sources);
    let mut by_file: HashMap<String, Vec<Shown>> = HashMap::new();
    let found = fennec_lint::within_files(module, sources, program.manifest.is_some(), wanted);
    let found = found.into_iter().filter(|lint| program.is_own(lint.diagnostic.span));
    for lint in found.filter(|lint| lint.severity == fennec_lint::Severity::Error) {
        let (file, _, base) = sources.file_at(lint.diagnostic.span)?;
        by_file.entry(file.to_owned()).or_default().push(Shown {
            at: lint.diagnostic.span.start.saturating_sub(base),
            rule: lint.rule.to_owned(),
            fixable: !lint.diagnostic.fixes.is_empty(),
            text: sources.render(&lint.diagnostic),
        });
    }
    Some(by_file)
}

/// Every error in a kit, with what the lints of one file at a time found in each file: where it
/// starts in all of the program, its rule, whether it has a fix, and how it's shown.
fn errors_of(
    program: &fennec_kit::Program,
    by_file: &HashMap<String, Vec<Shown>>,
) -> Vec<(u32, String, bool, String)> {
    let (module, sources) = (&program.module, &program.sources);
    let mut errors = Vec::new();
    for (file, found) in by_file {
        let base = sources.by_path(file).map_or(0, |(_, base)| base);
        errors
            .extend(found.iter().map(|one| (base + one.at, one.rule.clone(), one.fixable, one.text.clone())));
    }
    let mut whole = fennec_lint::across_files(module, sources);
    whole.extend(fennec_lint::needless_conversions(module, sources));
    whole.extend(fennec_lint::stale_copies(module, sources));
    whole.extend(fennec_lint::double_lookups(module, sources));
    whole.extend(fennec_lint::self_compares(module, sources));
    whole.retain(|lint| program.is_own(lint.diagnostic.span));
    for lint in whole.into_iter().filter(|lint| lint.severity == fennec_lint::Severity::Error) {
        let fixable = !lint.diagnostic.fixes.is_empty();
        errors.push((
            lint.diagnostic.span.start,
            lint.rule.to_owned(),
            fixable,
            sources.render(&lint.diagnostic),
        ));
    }
    errors
}

/// Errors shown as `errors_shown` shows them: in the order they're written, with a line counting
/// them, or nothing when there are none.
fn shown_errors(mut errors: Vec<(u32, String, bool, String)>) -> String {
    errors.sort_by(|one, other| (one.0, &one.1).cmp(&(other.0, &other.1)));
    if errors.is_empty() {
        return String::new();
    }
    let fixable = errors.iter().filter(|error| error.2).count();
    let shown: Vec<String> = errors.into_iter().map(|error| error.3).collect();
    format!("{}{}\n", shown.join("\n"), counted(shown.len(), fixable))
}

fn linted(path: &str, json: bool, costs_shown: bool) -> ExitCode {
    let Some(program) = loaded(path, json) else { return ExitCode::FAILURE };
    // Everything `fennec check` refuses fails a lint too, as errors: the rules a run holds a
    // program to, `@hot`'s and the copy rule's among them, which checking to lower doesn't.
    if let Some(refused) = refused_as_checked(path, &program, json) {
        return refused;
    }
    // Lowering takes the module with what checking works out written in, and the linter the
    // module as it's written, so checking writes into a copy. Of the standard library, only what
    // the program reaches is checked, with every type's fields for lowering: checking all of it
    // would take most of the time a lint has.
    let mut resolved = program.module.clone();
    let signatures = match fennec_check::check_to_lower(&mut resolved) {
        Ok(signatures) => signatures,
        Err(diagnostics) => return rejected(&program, &diagnostics, json),
    };
    let found = lints_of(&program, true);
    let costs = own_costs(&resolved, &signatures);
    // A lint that's a hint flags correct code, so it's shown as a hint and fails nothing.
    let (found, hints): (Vec<_>, Vec<_>) =
        found.into_iter().partition(|lint| lint.severity == fennec_lint::Severity::Error);
    if json {
        let shown: Vec<Finding<'_>> = found.iter().chain(&hints).chain(&costs).map(Finding::linted).collect();
        print!("{}", report::json(&program.sources, &shown));
    } else {
        let diagnostics: Vec<_> = found.iter().map(|lint| lint.diagnostic.clone()).collect();
        eprint!("{}", program.render(&diagnostics));
        // What allocates or copies is for when speed matters, so a plain lint only counts it: a
        // first program has a few, and a page of them buried what the lint said.
        let shown_costs = if costs_shown { costs.as_slice() } else { &[] };
        for hint in hints.iter().chain(shown_costs) {
            println!("{}", report::hint_line(&program.sources, &Finding::linted(hint)));
        }
        if !costs_shown && !costs.is_empty() {
            println!("{}", costs_counted(costs.len()));
        }
        // The last line says how it went.
        if found.is_empty() {
            println!("no problems found in {path}");
        } else {
            let fixable = found.iter().filter(|lint| !lint.diagnostic.fixes.is_empty()).count();
            eprintln!("{}", counted(found.len(), fixable));
        }
    }
    if found.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// What may allocate or copy in the program's own text. Lowering places some of it in copies
/// checking wrote in, as of a function for each place it's called from, so each is moved back to
/// the text it was copied from. What the compiler writes in itself, as for a `with`, has no text
/// to show and isn't the program's to change, so like the standard library's it's left out.
fn own_costs(
    resolved: &fennec_syntax::Module,
    signatures: &fennec_check::Signatures,
) -> Vec<fennec_lint::Lint> {
    fennec_lint::costs(&fennec_ir::costs(&fennec_ir::lower(resolved, signatures)))
        .into_iter()
        .map(|cost| fennec_lint::Lint { diagnostic: cost.diagnostic.copied_from(&resolved.copied), ..cost })
        .filter(|cost| cost.diagnostic.span.start < fennec_syntax::Span::WRITTEN)
        .collect()
}

/// The line a plain lint ends its hints with, counting what allocates or copies.
fn costs_counted(count: usize) -> String {
    let hints = if count == 1 { "hint" } else { "hints" };
    format!("{count} allocation {hints}: `fennec lint --hints` shows them")
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    /// Every kit in the repository: the projects among the examples, and the self-hosted compiler.
    fn kits() -> Vec<PathBuf> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut found = vec![root.join("selfhost"), root.join("examples/proof")];
        for folder in ["examples/projects", "examples/projects/errors"] {
            let Ok(entries) = std::fs::read_dir(root.join(folder)) else { continue };
            found.extend(
                entries.flatten().map(|entry| entry.path()).filter(|path| path.join("kit.toml").is_file()),
            );
        }
        found.sort();
        found
    }

    /// What a lint says and where, to compare lints found two ways.
    fn said(lints: &[fennec_lint::Lint]) -> Vec<(u32, u32, &'static str, String)> {
        let mut said: Vec<_> = lints
            .iter()
            .map(|lint| {
                (
                    lint.diagnostic.span.start,
                    lint.diagnostic.span.end,
                    lint.rule,
                    lint.diagnostic.message.clone(),
                )
            })
            .collect();
        said.sort();
        said
    }

    /// Whether linting each file on its own, and then across them, finds what linting all of a
    /// program finds.
    fn alone_as_together(module: &fennec_syntax::Module, sources: &fennec_syntax::Sources) -> usize {
        let mut whole = fennec_lint::lint(module, sources);
        whole.extend(fennec_lint::kit_lints(module));
        let mut parts = fennec_lint::across_files(module, sources);
        for (file, _) in sources.files() {
            parts.extend(fennec_lint::within_files(module, sources, true, &|wanted| wanted == file));
        }
        assert_eq!(said(&parts), said(&whole));
        whole.len()
    }

    /// Every example in the repository as a file of one program: many files of every kind of code.
    /// The lint tests have the lints, each beside another file.
    #[test]
    fn each_example_linted_on_its_own_finds_what_linting_them_together_finds() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "fen"))
            .collect();
        paths.sort();
        let mut sources = fennec_syntax::Sources::new();
        let mut module = fennec_syntax::Module::default();
        for path in &paths {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            let base = sources.add(path.display().to_string(), text.as_str());
            if let Ok(parsed) = fennec_syntax::parse_at(&text, base) {
                module.items.extend(parsed.items);
            }
        }
        alone_as_together(&module, &sources);
        assert!(paths.len() > 100, "only {} examples", paths.len());
    }

    #[test]
    fn each_file_linted_on_its_own_finds_what_linting_all_of_a_kit_finds_there() {
        let mut linted = 0;
        for kit in kits() {
            let shown = kit.display().to_string();
            let overlay = fennec_kit::Overlay::new();
            let Ok(program) = fennec_kit::load_with(&kit, &shown, fennec_kit::Entry::Everything, &overlay)
            else {
                continue;
            };
            alone_as_together(&program.module, &program.sources);
            linted += 1;
        }
        assert!(linted > 10, "only {linted} kits loaded");
    }
}
