//! Every program in `examples/errors/` that the checker catches fails with exactly its `.err`
//! file. `llvm.rs` holds every example to its `.out`, and `executables.rs` holds what fails while
//! running to its `.err`. The examples are the language's working specification, so the site and
//! the compiler can't drift apart.

use std::fs;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

fn examples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn programs(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "fen") {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

/// What `found` gives for each of `paths`, in order, on as many threads as there are CPUs.
fn of_each<T: Send>(paths: &[PathBuf], found: impl Fn(&Path) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, NonZero::get);
    let mut all: Vec<(usize, T)> = std::thread::scope(|scope| {
        let work = || {
            let turns = std::iter::repeat_with(|| next.fetch_add(1, Ordering::Relaxed));
            turns.map_while(|at| Some((at, found(paths.get(at)?)))).collect::<Vec<_>>()
        };
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        let done = workers.into_iter().map(std::thread::ScopedJoinHandle::join);
        done.flat_map(|done| done.unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
    });
    all.sort_by_key(|(at, _)| *at);
    all.into_iter().map(|(_, one)| one).collect()
}

/// What the checker says of a program, rendered, or `None` when it passes.
fn check_errors(source: &str, shown_as: &str) -> Option<String> {
    let mut module = match fennec_syntax::parse(source) {
        Ok(module) => module,
        Err(first) => {
            let mut sources = fennec_syntax::Sources::new();
            let base = sources.add(shown_as, source);
            return Some(sources.render_all(&fennec_syntax::all_mistakes(source, base, first)));
        }
    };
    let diagnostics = if let Err(diagnostics) = fennec_check::check_and_resolve(&mut module) {
        diagnostics
    } else {
        // Beside the checker's own, `fennec check` and a build hold a program to the rule on
        // same-typed arguments side by side (`copy_rule`), so an example that breaks it doesn't
        // build, whatever its `.err` says it does when it runs (fennec#2939).
        let mut sources = fennec_syntax::Sources::new();
        sources.add(shown_as, source);
        let refused = fennec_lint::positional_argument_errors(&module, &sources);
        if refused.is_empty() {
            return None;
        }
        refused
    };
    let rendered: Vec<String> =
        diagnostics.iter().map(|diagnostic| diagnostic.render(shown_as, source)).collect();
    Some(rendered.join("\n"))
}

/// One a program can only make at run time is `executables.rs`'s to compare.
#[test]
fn error_examples_the_checker_catches_fail_with_their_expected_message() {
    let paths = programs(&examples_dir().join("errors")).unwrap();
    assert!(!paths.is_empty(), "no error examples found");
    let caught = of_each(&paths, |path| {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let source = fs::read_to_string(path).unwrap();
        let expected = fs::read_to_string(path.with_extension("err")).unwrap();
        let actual = check_errors(&source, &format!("examples/errors/{name}"));
        if let Some(actual) = &actual {
            assert_eq!(*actual, expected, "{name} failed with a different message");
        }
        actual
    });
    let caught = caught.iter().flatten().count();
    assert!(caught > 100, "only {caught} error examples were caught by the checker");
}

/// The error examples whose changes, made as they're given, don't yet give a program that
/// checks. Each is a newcomer told something that leads to another error. The list only shrinks:
/// one that starts working has to come off it.
const CHANGES_THAT_DONT_WORK_YET: &[&str] = &[];

/// Every change an error example's errors offer, the `fixes` `fennec fix` makes and the change
/// to make by hand shown as `= change:` (both are in `--json`), gives a program `fennec check`
/// passes once each is made (#2938), round by round as `fennec fix` makes them: a failure passed
/// up gives its callers one each, with its own change. A change that leads to another error, or to a program that
/// checks and does the wrong thing, teaches a newcomer the wrong thing, so a help that offers
/// code is a change built from the code it's about, which this checks.
#[test]
fn every_error_examples_changes_give_a_program_that_checks() {
    let dir = std::env::temp_dir().join(format!("fennec-error-changes-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let paths = programs(&examples_dir().join("errors")).unwrap();
    let changed = of_each(&paths, |path| {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let source = fs::read_to_string(path).unwrap();
        let mut changed = changes_made(&source)?;
        // A failure passed up leaves each caller with a failure of its own, whose change passes
        // it up again: made round by round, as `fennec fix` makes them, up to its eight.
        for _ in 1..8 {
            match changes_made(&changed) {
                Some(next) if next != changed => changed = next,
                _ => break,
            }
        }
        let changed_path = dir.join(format!("{name}.fen"));
        fs::write(&changed_path, &changed).unwrap();
        let checked = std::process::Command::new(env!("CARGO_BIN_EXE_fennec"))
            .env("FENNEC_NO_DAEMON", "1")
            .arg("check")
            .arg(&changed_path)
            .output()
            .unwrap();
        Some((name, changed, checked))
    });
    let (mut tried, mut failing, mut working_now) = (0, Vec::new(), Vec::new());
    for (name, changed, checked) in changed.into_iter().flatten() {
        tried += 1;
        let listed = CHANGES_THAT_DONT_WORK_YET.contains(&name.as_str());
        if checked.status.success() && listed {
            working_now.push(name);
        } else if !checked.status.success() && !listed {
            let said = String::from_utf8_lossy(&checked.stderr);
            let first = said.lines().find(|line| line.starts_with("error")).unwrap_or("").to_owned();
            failing.push(format!("{name}: {first}\n{changed}"));
        }
    }
    let _ = fs::remove_dir_all(&dir);
    assert!(failing.is_empty(), "these changes give a program that doesn't check:\n{}", failing.join("\n"));
    assert!(working_now.is_empty(), "these work now, so take them off the list: {working_now:?}");
    // A change to how changes are found that found none would pass with nothing tried.
    assert!(tried > 15, "only {tried} error examples offered a change");
}

/// `source` with every change its errors offer made, the `fixes` and the changes to make by hand,
/// or `None` when they offer none.
fn changes_made(source: &str) -> Option<String> {
    let diagnostics = match fennec_syntax::parse(source) {
        Ok(mut module) => fennec_check::check_and_resolve(&mut module).err().unwrap_or_default(),
        Err(diagnostic) => vec![diagnostic],
    };
    let mut edits: Vec<&fennec_syntax::Edit> = diagnostics
        .iter()
        .flat_map(|diagnostic| {
            let by_hand = diagnostic.hint.iter().flat_map(|hint| &hint.edits);
            diagnostic.fixes.iter().chain(by_hand)
        })
        .filter(|edit| !edit.span.in_prelude())
        .collect();
    if edits.is_empty() {
        return None;
    }
    // Made from the last, so each earlier place is where it was; one that overlaps another
    // is left out, as an editor would refuse it.
    edits.sort_by_key(|edit| (edit.span.start, edit.span.end));
    let mut changed = source.to_owned();
    let mut before = u32::MAX;
    for edit in edits.iter().rev() {
        if edit.span.end > before {
            continue;
        }
        let (start, end) = (edit.span.start as usize, edit.span.end as usize);
        changed.replace_range(start..end, &edit.text);
        before = edit.span.start;
    }
    Some(changed)
}

#[test]
fn a_run_checking_only_what_it_reaches_finds_the_same_mistakes() {
    let mut compared = 0;
    for path in programs(&examples_dir().join("errors")).unwrap() {
        let source = fs::read_to_string(&path).unwrap();
        // An example of a mistake the parser finds has nothing for either check to look at.
        let Ok(mut module) = fennec_syntax::parse(&source) else { continue };
        let whole = fennec_check::check(&module).err();
        let reached = fennec_check::check_to_run(&mut module).err();
        assert_eq!(reached, whole, "{} found different mistakes", path.display());
        compared += 1;
    }
    // Skipping every example, as a parser change could make it, would pass with nothing compared.
    assert!(compared > 200, "only {compared} error examples parsed, so only they were compared");
}

/// How many copies each benchmark kernel's run makes is what `bench/copies.txt` says, exactly:
/// a count that goes up is a copy the code generator started making, as when a `Table`'s
/// `for ref` copied every item, which no time measured on a busy machine would show for sure.
/// One that goes down is lowered there. Each is built for release and run on one thread.
#[test]
fn benchmark_kernels_copy_what_was_pinned() {
    if !crate::llvm::ready() {
        return;
    }
    let bench = examples_dir().join("../bench");
    let written = fs::read_to_string(bench.join("copies.txt")).unwrap();
    let pinned: Vec<(String, u64)> = written
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| {
            let (kernel, count) = line.split_once(' ').unwrap();
            (kernel.to_owned(), count.parse().unwrap())
        })
        .collect();
    let dir = std::env::temp_dir().join(format!("fennec-kernel-copies-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut wrong = Vec::new();
    let paths = programs(&bench.join("kernels")).unwrap();
    for path in &paths {
        let kernel = path.file_stem().unwrap().to_string_lossy().into_owned();
        let executable = dir.join(&kernel);
        // A Fennec folder of its own, so no other command's sweep or cleanup reaches its work.
        let built = crate::executables::fennec_command()
            .args(["build", "--release", &path.to_string_lossy(), "-o", &executable.to_string_lossy()])
            .env("FENNEC_HOME", dir.join("home"))
            .output()
            .unwrap();
        assert!(built.status.success(), "{kernel}: {}", String::from_utf8_lossy(&built.stderr));
        let ran = std::process::Command::new(&executable)
            .current_dir(&dir)
            .env("FENNEC_COUNTS", "1")
            .env("FENNEC_THREADS", "1")
            .output()
            .unwrap();
        assert!(ran.status.success(), "{kernel}: {}", String::from_utf8_lossy(&ran.stderr));
        let said = String::from_utf8_lossy(&ran.stderr);
        let copies: u64 = said
            .lines()
            .find_map(|line| line.strip_prefix("copies "))
            .and_then(|rest| rest.split(' ').next())
            .and_then(|count| count.parse().ok())
            .unwrap_or_else(|| panic!("{kernel} didn't say what it copied: {said}"));
        match pinned.iter().find(|(name, _)| *name == kernel) {
            Some((_, count)) if copies == *count => {}
            Some((_, count)) => wrong.push(format!("{kernel}: {copies} copies, the list says {count}")),
            None => wrong.push(format!("{kernel}: {copies} copies, and it isn't on the list")),
        }
    }
    fs::remove_dir_all(&dir).unwrap();
    for (name, _) in &pinned {
        if !paths.iter().any(|path| path.file_stem().is_some_and(|stem| stem == name.as_str())) {
            wrong.push(format!("{name} is on the list, but isn't a kernel"));
        }
    }
    assert!(
        wrong.is_empty(),
        "bench/copies.txt is out of date. A count that went up is a copy the native code started \
         making; see `fennec dev copies --run`. One that went down should be lowered there:\n{}",
        wrong.join("\n")
    );
}
