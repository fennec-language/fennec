//! `fennec test`: checks a program, then runs its `test` blocks and the examples in its `##`
//! doc comments. For a kit, that's the tests in every file under `src`. It prints each failure and a line of totals, and lists the tests
//! that pass, unchanged ones too, only for `--verbose`, so that passing tests cost an agent nothing to read.
//!
//! A test that passed is run again only when something it depends on changed: the test
//! itself, the functions it ran and what those rely on (see `fennec_build::TestGraph`). What
//! each test that passed depends on is kept in the cache in `~/.fennec`, and CI reuses it like
//! anywhere else. `--all` runs every test, as do runs with `FENNEC_NO_CACHE` set. A test that
//! failed always runs again, and so does every test after Fennec itself changes.
//!
//! `fennec run` does this first, for the tests a change affects, unless told not to.
//!
//! Tests run through LLVM's cached dev build, in worker processes on every core (see
//! `llvm_tests`). A failing property test's input is shrunk there to the simplest that fails. A
//! test LLVM can't take yet fails, saying why.

use std::collections::HashMap;
use std::iter::Peekable;
use std::process::ExitCode;

use fennec_build::{Cache, TestGraph, TestRecord};

use crate::verdict::{Modules, Plan};

/// How `fennec test` was asked to run.
#[derive(Clone, Copy, Default)]
pub(crate) struct Options {
    /// Which tests run, and what they get.
    run: Run,
    /// List the tests that pass too.
    verbose: bool,
    /// Keep standard output for the program that runs next, and say nothing if all is well.
    before_a_run: bool,
}

/// Which tests run, and what they get.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Run {
    /// The tests a change affects.
    #[default]
    Affected,
    /// Every test.
    All,
    /// Every test, with the real capabilities rather than fakes. The world can change between
    /// runs, so passing says nothing about the next run.
    Real,
}

impl Options {
    /// The path and options in what follows `fennec test`: any order, and at most one path.
    pub(crate) fn of(args: &[&str]) -> Option<(String, Self)> {
        let mut options = Options::default();
        let mut path = None;
        for arg in args {
            match *arg {
                "--all" if options.run == Run::Affected => options.run = Run::All,
                "--all" => {}
                "--verbose" | "-v" => options.verbose = true,
                "--real" => options.run = Run::Real,
                flag if flag.starts_with("--") => return None,
                written if path.is_none() => path = Some(written),
                _ => return None,
            }
        }
        Some((path.unwrap_or(".").to_owned(), options))
    }

    /// The options, as the build daemon is asked to run the tests with them: which tests, and
    /// what's listed. None for `--real`, whose tests reach the terminal and this process's input,
    /// so they run here.
    pub(crate) fn words(self) -> Option<[&'static str; 2]> {
        let run = match self.run {
            Run::Affected => "affected",
            Run::All => "all",
            Run::Real => return None,
        };
        Some([run, if self.verbose { "verbose" } else { "quiet" }])
    }

    /// The options `words` gave.
    #[cfg(unix)]
    pub(crate) fn of_words([run, shown]: [&str; 2]) -> Option<Self> {
        let run = match run {
            "affected" => Run::Affected,
            "all" => Run::All,
            _ => return None,
        };
        let verbose = match shown {
            "verbose" => true,
            "quiet" => false,
            _ => return None,
        };
        Some(Options { run, verbose, before_a_run: false })
    }
}

/// Runs the tests a change affects before a program runs, giving back how to stop if one fails.
/// When no file has changed since they last passed, this reads little or nothing.
pub(crate) fn before_a_run(path: &str) -> Option<ExitCode> {
    // The build daemon holds that they passed with files the same as now.
    if crate::held::tested(path) {
        return None;
    }
    // A kit whose files are as they were when all its tests passed needs nothing read at all.
    if let Some(cache) = &crate::run::cache() {
        let name = crate::run::absolute(path);
        if let Some(state) = crate::verdict::last_state((cache, &name))
            && let Some(files) = crate::verdict::kit_files(path, Some(&state))
            && crate::verdict::same_files(&state, &files)
        {
            crate::held::note_tested(path, &files);
            return None;
        }
    }
    let texts = fennec_kit::all_texts(std::path::Path::new(path))?;
    if !texts.iter().any(|(_, text)| text.contains("test \"")) {
        note_no_tests(path, &texts);
        return None;
    }
    let passed = crate::run::fingerprint(
        texts.iter().map(|(path, text)| (path.as_str(), fennec_blake3::hash(text.as_bytes()))),
    );
    let cache = crate::run::cache();
    let name = crate::run::passed_name(path);
    if let Some(cache) = &cache
        && cache.read("tested", &name).is_some_and(|last| last == passed.as_bytes())
    {
        return None;
    }
    let code = test_here(path, Options { before_a_run: true, ..Options::default() });
    if code != ExitCode::SUCCESS {
        return Some(code);
    }
    if let Some(cache) = &cache {
        // A cache that can't be written only means looking at the tests again next time.
        fennec_build::kept("keep which tests passed", cache.write("tested", &name, passed.as_bytes()));
    }
    None
}

/// Notes that a kit with no tests passes them all, as `fennec test` notes a kit whose tests passed,
/// so the next run with no file changed reads nothing to find there's nothing to run. A kit that
/// reads files through `embed` isn't noted: which files it reads is only known by loading it, which
/// `fennec test` does when it notes one. Nothing is noted for a single file, which isn't a kit.
fn note_no_tests(path: &str, texts: &[(String, String)]) {
    let embeds = texts.iter().any(|(_, text)| text.contains("embed_file(") || text.contains("embed_folder("));
    let Some(cache) = crate::run::cache().filter(|_| !embeds) else { return };
    if let Some(files) = crate::verdict::kit_files(path, None) {
        // A cache that can't be written only means reading the kit again next time.
        let noted = crate::verdict::note_no_tests((&cache, &crate::run::absolute(path)), &files);
        fennec_build::kept("keep that the kit has no tests", noted);
    }
}

/// `fennec test`: run by the build daemon when there's one to be had, as `fennec build` is, or
/// else here.
pub(crate) fn test(path: &str, options: Options) -> ExitCode {
    crate::daemon::test(path, options).unwrap_or_else(|| test_here(path, options))
}

/// `fennec test` in this process.
pub(crate) fn test_here(path: &str, options: Options) -> ExitCode {
    crate::kept::say_analyses_notice();
    // What its tests pass with is taken back if the build daemon finds an analysis it used wrong.
    #[cfg(unix)]
    crate::kept::built_while_keeping(crate::kept::TakenBack::Tests(crate::run::absolute(path)));
    // What the build daemon holds of the kit's runs is found again once `fennec test` has run its
    // tests, whatever they found.
    if !options.before_a_run {
        crate::held::forget(&crate::run::absolute(path));
    }
    let results = Results::open(path, options.run != Run::Affected);
    let cached = results.cache.as_ref().map(|(cache, name)| (cache, name.as_str()));
    let state = cached.and_then(crate::verdict::last_state);
    let files = crate::verdict::kit_files(path, state.as_ref());
    let planned = match (cached, &state, &files) {
        (Some(cached), Some(state), Some(files)) if options.run == Run::Affected => {
            crate::verdict::plan(path, cached, (state, files), &results.passed)
        }
        _ => None,
    };
    let plan = match planned {
        Some(plan) => plan,
        None => match whole_program(path, &results, files.as_deref()) {
            Ok(plan) => plan,
            Err(code) => return code,
        },
    };
    run_plan(path, options, &results, files.as_deref(), plan)
}

/// What to run, from all of a program: what has changed since each test last passed.
fn whole_program(
    path: &str,
    results: &Results,
    files: Option<&[fennec_build::KitFile]>,
) -> Result<Plan, ExitCode> {
    let Some(mut program) = crate::load(path, fennec_kit::Entry::Tests) else {
        return Err(ExitCode::FAILURE);
    };
    let rows = match (&results.cache, files) {
        (Some((cache, _)), Some(files)) => crate::verdict::new_rows(cache, files, &program),
        _ => HashMap::new(),
    };
    // The standard library as a run checks it: just what the tests reach.
    let facts = match crate::copy_rule::check_to_run(&mut program.module, &program.sources) {
        Ok(signatures) => {
            crate::verdict::KitFacts::of(crate::verdict::KitNames::of(&program.module.items), &signatures)
        }
        Err(diagnostics) => {
            eprint!("{}", program.render(&diagnostics));
            return Err(ExitCode::FAILURE);
        }
    };
    let graph = TestGraph::of(&program.module, env!("FENNEC_BUILD"));
    let unchanged: Vec<TestRecord> = graph
        .tests()
        .filter_map(|name| results.passed.get(name))
        .filter(|record| graph.key(&record.test, record.ran.as_deref()) == Some(record.key))
        .cloned()
        .collect();
    let is_unchanged = |name: &str| unchanged.iter().any(|record| record.test == name);
    let wanted = graph.tests().filter(|name| !is_unchanged(name)).map(str::to_owned).collect();
    Ok(Plan { program, rows, wanted, unchanged, facts })
}

/// A test as it's kept once it has passed.
fn record_of(
    (graph, program, modules): (&TestGraph, &fennec_kit::Program, &Modules<'_>),
    test: &str,
    ran: Option<Vec<String>>,
) -> Option<TestRecord> {
    let key = graph.key(test, ran.as_deref())?;
    let span = program.module.items.iter().find_map(|item| match item {
        fennec_syntax::Item::Test(found) if found.name == test => Some(found.span),
        _ => None,
    });
    let shown = span.and_then(|span| program.sources.file_at(span)).map(|(shown, ..)| shown);
    let module = shown.and_then(|shown| modules.of_file(shown)).unwrap_or_default().to_owned();
    let reach = if ran.is_some() { Vec::new() } else { graph.reach(test) };
    Some(TestRecord { test: test.to_owned(), module, key, ran, reach })
}

fn run_plan(
    path: &str,
    options: Options,
    results: &Results,
    files: Option<&[fennec_build::KitFile]>,
    plan: Plan,
) -> ExitCode {
    let Plan { program, rows, wanted, unchanged, facts } = plan;
    let graph = TestGraph::of(&program.module, env!("FENNEC_BUILD"));
    if let Some(why) = crate::aot::not_ready() {
        eprintln!("error: {why}");
        return ExitCode::FAILURE;
    }
    let real = options.run == Run::Real;
    let through_llvm = crate::llvm_tests::run(&program.module, &wanted, &|name| graph.defines(name), real);
    let mut outcomes = through_llvm.outcomes;
    let mut ran_through_llvm = through_llvm.ran;
    // A test LLVM can't build yet fails, saying why, as `fennec build` would.
    let why = through_llvm.refused.as_deref().unwrap_or("LLVM couldn't build it");
    for name in through_llvm.left {
        let span = program.module.items.iter().find_map(|item| match item {
            fennec_syntax::Item::Test(found) if found.name == name => Some(found.span),
            _ => None,
        });
        let failure = fennec_syntax::Diagnostic::new(
            format!("LLVM can't build what this test reaches yet: {why}"),
            span.unwrap_or_default(),
        );
        let trace = fennec_syntax::Trace::default();
        outcomes.push(fennec_rt::TestOutcome { name, failure: Some(failure), trace, cases: 1 });
    }
    // Workers finish in any order, and a report reads in the order the tests are written.
    let place = |name: &str| graph.tests().position(|test| test == name);
    outcomes.sort_by_key(|outcome| place(&outcome.name));
    if outcomes.is_empty() && unchanged.is_empty() {
        // With no tests, all of them pass, and that's kept as when they do: otherwise each run
        // before this kit changes would load all of it again, to find nothing to run.
        if options.run != Run::Real {
            remember_passed(results, files, (&program, &rows), &facts);
        }
        if !options.before_a_run {
            println!("no tests in {path}");
        }
        return ExitCode::SUCCESS;
    }
    let modules = Modules::of(files.unwrap_or_default());
    let mut failed_names: Vec<&str> = Vec::new();
    let mut passing: Vec<TestRecord> = unchanged.clone();
    let mut unchanged_left = listed_unchanged(options, &unchanged, &place).into_iter().peekable();
    for outcome in &outcomes {
        list_unchanged_before(&mut unchanged_left, place(&outcome.name));
        let cases = if outcome.cases > 1 { format!(" ({} inputs)", outcome.cases) } else { String::new() };
        match &outcome.failure {
            None => {
                if options.verbose {
                    println!("  ✓ {}{cases}", outcome.name);
                }
                let ran = ran_through_llvm.remove(&outcome.name);
                passing.extend(record_of((&graph, &program, &modules), &outcome.name, ran));
            }
            Some(diagnostic) => {
                say_failure(options, &program.sources, outcome, diagnostic, !failed_names.is_empty());
                failed_names.push(outcome.name.as_str());
            }
        }
    }
    list_unchanged_before(&mut unchanged_left, None);
    let failed = failed_names.len();
    // A run with real capabilities says nothing about the next one, so none of it is kept.
    if options.run != Run::Real {
        results.store(&passing);
        if let (Some((cache, name)), Some(files)) = (&results.cache, files) {
            if failed == 0 {
                remember_passed(results, Some(files), (&program, &rows), &facts);
            } else {
                crate::verdict::forget((cache, name));
            }
        }
    }
    let passed = outcomes.len() + unchanged.len() - failed;
    say_totals(options, (passed, failed), (outcomes.len(), unchanged.len()));
    say_failed(options, &failed_names);
    if failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// The tests that passed before and haven't changed, as `--verbose` lists them, with where each
/// is written: they pass too, so they're listed among the ones that ran. A test of a module this
/// run didn't load has no place, and goes after them all, by its module and name.
fn listed_unchanged<'r>(
    options: Options,
    unchanged: &'r [TestRecord],
    place: &impl Fn(&str) -> Option<usize>,
) -> Vec<(usize, &'r str)> {
    if !options.verbose {
        return Vec::new();
    }
    let mut listed: Vec<(usize, &TestRecord)> =
        unchanged.iter().map(|record| (place(&record.test).unwrap_or(usize::MAX), record)).collect();
    listed.sort_by(|(at, record), (other_at, other)| {
        (at, &record.module, &record.test).cmp(&(other_at, &other.module, &other.test))
    });
    listed.into_iter().map(|(at, record)| (at, record.test.as_str())).collect()
}

/// Lists the unchanged tests `listed_unchanged` gave that are written before `at`, or all that are
/// left for `None`.
fn list_unchanged_before<'t>(left: &mut Peekable<impl Iterator<Item = (usize, &'t str)>>, at: Option<usize>) {
    while let Some((_, test)) = left.next_if(|(written, _)| at.is_none_or(|at| *written < at)) {
        println!("  ✓ {test} (unchanged)");
    }
}

/// Remembers that all of a kit's tests passed, with what they depend on, if it's a kit and there's
/// a cache. A cache that can't be written only means looking at all of it next time.
fn remember_passed(
    results: &Results,
    files: Option<&[fennec_build::KitFile]>,
    (program, rows): (&fennec_kit::Program, &HashMap<String, Vec<fennec_build::Row>>),
    facts: &crate::verdict::KitFacts,
) {
    if let (Some((cache, name)), Some(files)) = (&results.cache, files) {
        let remembered = crate::verdict::remember((cache, name), (files, program, rows), facts);
        fennec_build::kept("keep what the tests depend on", remembered);
    }
}

/// The line of totals, or when a program runs next, nothing unless a test failed.
fn say_totals(options: Options, (passed, failed): (usize, usize), (ran, unchanged): (usize, usize)) {
    let totals = if unchanged == 0 {
        format!("{passed} passed, {failed} failed")
    } else {
        format!("{passed} passed, {failed} failed ({ran} run, {unchanged} unchanged)")
    };
    if !options.before_a_run {
        println!("{totals}");
    } else if failed > 0 {
        eprintln!("{totals}");
        eprintln!("the program didn't run; `fennec run --no-test` runs it anyway");
    }
}

/// A test that failed: its name, after a blank line when another failed before it, so one test's
/// report ends before the next test's name, then its report.
fn say_failure(
    options: Options,
    sources: &fennec_syntax::Sources,
    outcome: &fennec_rt::TestOutcome,
    diagnostic: &fennec_syntax::Diagnostic,
    after_another: bool,
) {
    let gap = if after_another { "\n" } else { "" };
    if options.before_a_run {
        eprintln!("{gap}  ✗ {}", outcome.name);
    } else {
        println!("{gap}  ✗ {}", outcome.name);
    }
    eprint!("{}", sources.render(diagnostic));
    // Past a call outside the program's own files, the chain is what runs the test, a property
    // test's shrinking say, which says nothing of the test's own failure. The report ends naming
    // the test, so it says which on standard error alone.
    let own = outcome.trace.until(|span| sources.locate(span).is_none());
    eprint!("{}", sources.render_test_trace(diagnostic, &own, &outcome.name));
}

/// The tests that failed, one a line, after the totals, when more than three did: their reports
/// can run to hundreds of lines, with each name somewhere among them (fennec#3001). On the stream
/// the totals went to.
fn say_failed(options: Options, failed: &[&str]) {
    if failed.len() <= 3 {
        return;
    }
    for name in failed {
        if options.before_a_run {
            eprintln!("  ✗ {name}");
        } else {
            println!("  ✗ {name}");
        }
    }
}

/// Forgets which of the tests of the program at `path`, absolute, passed, and that all of them did,
/// so they all run again: the build daemon found an analysis that building them may have used
/// wrong. It says nothing if it can't, as it's done on the daemon's own thread.
#[cfg(unix)]
pub(crate) fn forget_passed(path: &str) {
    let Some(cache) = crate::run::cache() else { return };
    crate::verdict::forget((&cache, path));
    let _ = cache.store_test_records(path, &[]);
    if let Some(named) = kit_named(path) {
        let _ = cache.store_test_records(&named, &[]);
    }
    let _ = std::fs::remove_file(cache.path("tested", &crate::run::passed_name(path)));
}

/// What names a kit wherever it is: its name in `kit.toml`. `None` for a program that isn't a kit.
fn kit_named(path: &str) -> Option<String> {
    let manifest = std::fs::read_to_string(std::path::Path::new(path).join("kit.toml")).ok()?;
    let manifest = fennec_kit::Manifest::parse(&manifest).ok()?;
    Some(format!("kit {}", manifest.name))
}

/// Which tests of a program passed last time, and where to keep this run's.
struct Results {
    cache: Option<(Cache, String)>,
    /// Empty when every test runs.
    passed: HashMap<String, TestRecord>,
}

impl Results {
    fn open(path: &str, all: bool) -> Self {
        let program =
            std::fs::canonicalize(path).map_or_else(|_| path.to_owned(), |path| path.display().to_string());
        let cache = fennec_build::fennec_home()
            .filter(|_| !crate::no_cache())
            .map(|home| (Cache::new(&home), program));
        let passed = match &cache {
            Some((cache, program)) if !all => {
                let here = cache.test_records(program);
                // A kit that's moved has no results where it is now, so they're taken from what
                // it's called. A result only counts when its key matches the test as it is, so a
                // kit of the same name elsewhere can't pass a test for this one.
                match kit_named(path) {
                    Some(named) if here.is_empty() => cache.test_records(&named),
                    _ => here,
                }
            }
            _ => HashMap::new(),
        };
        Results { cache, passed }
    }

    /// Where machine code for this program's tests is kept: apart from its `main`'s, since
    /// tests reach other functions.
    fn store(&self, passing: &[TestRecord]) {
        if let Some((cache, program)) = &self.cache {
            // A cache that can't be written only means running these tests again next time.
            fennec_build::kept("keep what the tests ran", cache.store_test_records(program, passing));
            if let Some(named) = kit_named(program) {
                fennec_build::kept("keep what the tests ran", cache.store_test_records(&named, passing));
            }
        }
    }
}
