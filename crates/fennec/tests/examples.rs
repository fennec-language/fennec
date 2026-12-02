//! Every program in `examples/errors/` that the checker catches fails with exactly its `.err`
//! file. `llvm.rs` holds every example to its `.out`, and `executables.rs` holds what fails while
//! running to its `.err`. The examples are the language's working specification, so the site and
//! the compiler can't drift apart.

use std::fs;
use std::path::{Path, PathBuf};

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

/// What the checker says of a program, rendered, or `None` when it passes.
fn check_errors(source: &str, shown_as: &str) -> Option<String> {
    let mut module = match fennec_syntax::parse(source) {
        Ok(module) => module,
        Err(diagnostic) => return Some(diagnostic.render(shown_as, source)),
    };
    let diagnostics = if let Err(diagnostics) = fennec_check::check_and_resolve(&mut module) {
        diagnostics
    } else {
        // Beside the checker's own, `fennec check` and a build hold a program to the rule on
        // same-typed arguments side by side (`copy_rule`), so an example that breaks it doesn't
        // build, whatever its `.err` says it does when it runs (fennec#2939).
        let mut sources = fennec_syntax::Sources::new();
        sources.add(shown_as, source);
        let refused: Vec<fennec_syntax::Diagnostic> = fennec_lint::positional_arguments(&module, &sources)
            .into_iter()
            .map(|lint| fennec_syntax::Diagnostic { message: lint.message().to_owned(), ..lint.diagnostic })
            .collect();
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
    let mut caught = 0;
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let source = fs::read_to_string(&path).unwrap();
        let expected = fs::read_to_string(path.with_extension("err")).unwrap();
        if let Some(actual) = check_errors(&source, &format!("examples/errors/{name}")) {
            assert_eq!(actual, expected, "{name} failed with a different message");
            caught += 1;
        }
    }
    assert!(caught > 100, "only {caught} error examples were caught by the checker");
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
            .args([
                "build",
                "--llvm",
                "--release",
                &path.to_string_lossy(),
                "-o",
                &executable.to_string_lossy(),
            ])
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

/// How many functions in each benchmark kernel LLVM doesn't take can only go down: a change that
/// adds one fails here, and one that removes some lowers the count in `bench/fallbacks.txt`.
#[test]
fn benchmark_kernels_only_lose_fallbacks() {
    let bench = examples_dir().join("../bench");
    let written = fs::read_to_string(bench.join("fallbacks.txt")).unwrap();
    let allowed: Vec<(String, usize)> = written
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| {
            let (kernel, count) = line.split_once(' ').unwrap();
            (kernel.to_owned(), count.parse().unwrap())
        })
        .collect();
    let mut wrong = Vec::new();
    let paths = programs(&bench.join("kernels")).unwrap();
    for path in &paths {
        let kernel = path.file_stem().unwrap().to_string_lossy().into_owned();
        let output = crate::executables::fennec_command()
            .args(["dev", "fallbacks", "--llvm", &path.to_string_lossy()])
            .output()
            .unwrap();
        assert!(output.status.success(), "{kernel}: {}", String::from_utf8_lossy(&output.stderr));
        let said = String::from_utf8_lossy(&output.stdout);
        let last = said.lines().last().unwrap_or("");
        let count = last.strip_suffix(" places aren't native").map_or(0, |count| count.parse().unwrap());
        match allowed.iter().find(|(name, _)| *name == kernel) {
            Some((_, limit)) if count == *limit => {}
            Some((_, limit)) => {
                wrong.push(format!("{kernel}: {count} fallbacks, the list says {limit}\n{said}"));
            }
            None => wrong.push(format!("{kernel}: {count} fallbacks, and it isn't on the list")),
        }
    }
    for (name, _) in &allowed {
        if !paths.iter().any(|path| path.file_stem().is_some_and(|stem| stem == name.as_str())) {
            wrong.push(format!("{name} is on the list, but isn't a kernel"));
        }
    }
    assert!(
        wrong.is_empty(),
        "bench/fallbacks.txt is out of date. A count that went up means LLVM stopped taking part of a \
         kernel; see `fennec dev fallbacks --llvm`. One that went down should be lowered there:\n{}",
        wrong.join("\n")
    );
}
