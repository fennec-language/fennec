//! What the modules share: building and running a program through LLVM and `fennec run`, folders, and the programs more than one module runs.

use std::path::Path;
use std::process::{Command, Output};

use crate::executables::{FENNEC_DEADLINE, Within, runtime_built};

pub(super) fn fennec(args: &[&str], home: &Path) -> std::io::Result<Output> {
    crate::executables::fennec_command().args(args).env("FENNEC_HOME", home).output_before(FENNEC_DEADLINE)
}

/// Whether this can run: LLVM's tools and the runtime library are there, and mutation testing
/// isn't under way, which would go past its time limit, as in `executables.rs`. Where
/// `FENNEC_EXPECT_LLVM` is set, as CI's Linux and Windows test jobs set it, LLVM is the backend
/// that has to work, so what's missing fails the test rather than skipping it.
///
/// While coverage is measured (`FENNEC_COVERAGE`), it's false, and nothing's built for it, not
/// even the runtime library: see `fennec_llvm::coverage_passes_over`.
pub(crate) fn ready() -> bool {
    if !coverage_lets_build() {
        return false;
    }
    let tools = fennec_llvm::Tools::find();
    if let Err(missing) = &tools {
        assert!(!llvm_expected(), "FENNEC_EXPECT_LLVM is set, but {missing}");
        return false;
    }
    let runtime = runtime_built();
    assert!(runtime || !llvm_expected(), "FENNEC_EXPECT_LLVM is set, but the runtime library didn't build");
    runtime
}

/// As [`ready`], for a program run with the runtime library with threads: false where that isn't
/// built, or while coverage is measured.
pub(crate) fn ready_with_threads() -> bool {
    coverage_lets_build() && crate::executables::threads_runtime_built()
}

/// Whether a test may build natively for coverage's sake: false while coverage is measured, when
/// `fennec_llvm::coverage_passes_over` says why and counts it, and where `FENNEC_EXPECT_LLVM` is
/// set too, the test fails, as a plain job must build it.
pub(crate) fn coverage_lets_build() -> bool {
    let Some(why) = fennec_llvm::coverage_passes_over() else { return true };
    assert!(!llvm_expected(), "FENNEC_EXPECT_LLVM is set, but {why}");
    false
}

/// Whether `FENNEC_EXPECT_LLVM` says LLVM is the backend that has to work here, as CI's Linux and
/// Windows test jobs say, so what's missing fails a test rather than skipping it.
pub(crate) fn llvm_expected() -> bool {
    std::env::var_os("FENNEC_EXPECT_LLVM").is_some_and(|expected| !expected.is_empty())
}

/// A folder of its own, emptied when the test is done.
pub(super) fn folder(name: &str) -> std::io::Result<fennec_temp::Temp> {
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-llvm-{}-{name}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub(super) fn same_as_pinned(name: &str, source: &str) -> std::io::Result<()> {
    let (ours, wanted) = both(name, source)?;
    assert_eq!(ours, wanted);
    Ok(())
}

/// What the program printed, its errors and its exit code, as pinned in `tests/fixtures/outcomes`
/// before the engines were removed.
pub(super) fn pinned_outcome(name: &str, source: &str) -> std::io::Result<Outcome> {
    pinned_in("outcomes", name, source)
}

/// The outcome pinned as `name` for the program at `program` (see `pinned_outcome`).
pub(crate) fn pinned_outcome_of(program: &Path, name: &str) -> std::io::Result<Outcome> {
    pinned_in("outcomes", name, &std::fs::read_to_string(program)?)
}

/// What the program printed, its errors and its exit code, built with LLVM, and what was pinned.
pub(super) fn both(name: &str, source: &str) -> std::io::Result<(Outcome, Outcome)> {
    both_built(name, source, &[])
}

/// The same, built with these options.
pub(super) fn both_built(name: &str, source: &str, how: &[&str]) -> std::io::Result<(Outcome, Outcome)> {
    let dir = folder(name)?;
    let program = dir.join(format!("{name}.fen"));
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join(name));
    let output = executable.to_string_lossy().into_owned();
    let args: Vec<&str> =
        ["build"].into_iter().chain(how.iter().copied()).chain([program.as_str(), "-o", &output]).collect();
    let built = fennec(&args, &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ours = apart_from(&dir, outcome(&Command::new(&executable).output_within()?));
    let wanted = pinned(name, source, || Ok(ours.clone()))?;
    std::fs::remove_dir_all(&dir)?;
    Ok((ours, wanted))
}

/// The outcome pinned for program `name` in `tests/fixtures/pinned`, one file for each program,
/// named as the test names it. They were pinned before the engines were removed.
pub(super) fn pinned(
    name: &str,
    source: &str,
    reference: impl FnOnce() -> std::io::Result<Outcome>,
) -> std::io::Result<Outcome> {
    // With `FENNEC_PIN_OUTPUTS` set, it's written from `reference`, the build's own outcome, which
    // then has to be checked by reading it: a new test's expected outcome is decided before it's
    // built, not copied from it.
    if std::env::var_os("FENNEC_PIN_OUTPUTS").is_some() {
        let (out, err, code) = reference()?;
        let code = code.map_or_else(|| "none".to_owned(), |code| code.to_string());
        let hash = fennec_blake3::hash(source.as_bytes()).to_hex();
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pinned");
        std::fs::create_dir_all(&folder)?;
        let text =
            format!("source {hash}\ncode {code}\nstdout {}\n{out}stderr {}\n{err}", out.len(), err.len());
        std::fs::write(folder.join(format!("{name}.txt")), text)?;
    }
    pinned_in("pinned", name, source)
}

/// An outcome with the folder it ran in written as `<dir>`, so it reads the same wherever it ran.
/// A diagnostic gives a file's path as it was given, which on Windows goes on with `\`, so the
/// separator after `<dir>` is written as `/` there too.
pub(crate) fn apart_from(dir: &Path, (out, err, code): Outcome) -> Outcome {
    let mut folders = vec![dir.to_string_lossy().into_owned()];
    folders.extend(std::fs::canonicalize(dir).ok().map(|real| real.to_string_lossy().into_owned()));
    let plain = |text: String| {
        folders
            .iter()
            .fold(text, |text, folder| text.replace(folder.as_str(), "<dir>"))
            .replace("<dir>\\", "<dir>/")
    };
    (plain(out), plain(err), code)
}

/// The outcome pinned for program `name` in `tests/fixtures/{kind}`. One pinned for other source
/// than `source` is out of date, as is a missing one, and the test says so: what the program should
/// do is then checked by hand and written there.
pub(super) fn pinned_in(kind: &str, name: &str, source: &str) -> std::io::Result<Outcome> {
    if let Some(expected) = expected(name)? {
        return Ok(expected);
    }
    let file =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(kind).join(format!("{name}.txt"));
    let hash = fennec_blake3::hash(source.as_bytes()).to_hex();
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let read = read_pinned(&text).filter(|(pinned_for, _)| *pinned_for == hash);
    read.map(|(_, outcome)| outcome).ok_or_else(|| {
        std::io::Error::other(format!(
            "{} is missing or was pinned for other source: check what the program should do, and write it there, for source {hash}",
            file.display()
        ))
    })
}

/// What the program the test names `name` should do, written by hand in `tests/fixtures/expected`
/// from what the program says, and checked against the reference evaluator: `<name>.out` is what
/// it prints, and `<name>.err`, there only for a program that fails, what it says on standard
/// error as it ends with code 1. `None` where there's no `<name>.out`. Nothing writes these files:
/// a change to what a program should do is an edit to them, made by hand.
pub(super) fn expected(name: &str) -> std::io::Result<Option<Outcome>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected");
    let out = match std::fs::read_to_string(folder.join(format!("{name}.out"))) {
        Ok(out) => out,
        Err(missing) if missing.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(other) => return Err(other),
    };
    match std::fs::read_to_string(folder.join(format!("{name}.err"))) {
        Ok(err) => Ok(Some((out, err, Some(1)))),
        Err(missing) if missing.kind() == std::io::ErrorKind::NotFound => {
            Ok(Some((out, String::new(), Some(0))))
        }
        Err(other) => Err(other),
    }
}

/// A pinned file's source hash and outcome.
pub(super) fn read_pinned(text: &str) -> Option<(String, Outcome)> {
    let (hash, rest) = text.strip_prefix("source ")?.split_once('\n')?;
    let (code, rest) = rest.strip_prefix("code ")?.split_once('\n')?;
    let (length, rest) = rest.strip_prefix("stdout ")?.split_once('\n')?;
    let (out, rest) = rest.split_at_checked(length.parse().ok()?)?;
    let (length, err) = rest.strip_prefix("stderr ")?.split_once('\n')?;
    if err.len() != length.parse::<usize>().ok()? {
        return None;
    }
    Some((hash.to_owned(), (out.to_owned(), err.to_owned(), code.parse().ok())))
}

pub(crate) type Outcome = (String, String, Option<i32>);

pub(crate) fn outcome(output: &Output) -> Outcome {
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code(),
    )
}

/// `units[at].tags.append(x)` with the list in a local: the inner list goes on growing in place,
/// and what's shared with it, at any level, doesn't change.
/// What a program printed, how it ended and all it said on standard error, built with LLVM and
/// in dev and `--release` both, is what's expected. What the backend remembers about a local
/// has to end when something changes it, and only optimizing shows some of that.
pub(super) fn same_as_expected_in_both_builds(name: &str, source: &str) -> std::io::Result<()> {
    let dir = folder(name)?;
    let program = dir.join(format!("{name}.fen"));
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join(name));
    let output = executable.to_string_lossy().into_owned();
    let (wanted_out, wanted_err, wanted_code) = pinned_outcome(name, source)?;
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let (out, err, code) = apart_from(&dir, outcome(&Command::new(&executable).output_within()?));
        assert_eq!((&out, code), (&wanted_out, wanted_code), "{how:?}");
        // A release build names the files a failure shows from where it was given them, never
        // from the folder it was built in, so it says `x.fen` where a dev build says `<dir>/x.fen`.
        let wanted_err = if how.is_empty() { wanted_err.clone() } else { wanted_err.replace("<dir>/", "") };
        assert_eq!(err, wanted_err, "{how:?}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Built in dev and release, a program prints `wanted` each way and ends with nothing held.
pub(super) fn prints_holding_nothing(name: &str, source: &str, wanted: &str) -> std::io::Result<()> {
    for how in [&[][..], &["--release"][..]] {
        let dir = folder(name)?;
        let (program, executable) = (dir.join(format!("{name}.fen")), dir.join(name));
        std::fs::write(&program, source)?;
        let mut command = crate::executables::fennec_command();
        command.arg("build").args(how).arg(&program).arg("-o").arg(&executable).env("FENNEC_HOME", &dir);
        let built = command.output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).env("FENNEC_COUNTS", "1").output_within()?;
        std::fs::remove_dir_all(&dir)?;
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted, "{how:?}: {said}");
        assert!(said.lines().any(|line| line.ends_with(" live 0")), "{how:?}: {said}");
    }
    Ok(())
}

/// What a program prints, built in dev and `--release` both, is `wanted`.
pub(super) fn prints_in_both_builds(name: &str, source: &str, wanted: &str) -> std::io::Result<()> {
    prints_built(name, source, wanted, false)
}

/// What [`prints_in_both_builds`] checks, and the same of a dev build checking every proof, so a
/// proof the program breaks stops it in the gate rather than only in the nightly run. A lock's
/// programs are built this way: its end checks that nothing is still out of its place (#2516).
pub(super) fn prints_built_checking_proofs_too(
    name: &str,
    source: &str,
    wanted: &str,
) -> std::io::Result<()> {
    prints_built(name, source, wanted, true)
}

pub(super) fn prints_built(
    name: &str,
    source: &str,
    wanted: &str,
    checking_too: bool,
) -> std::io::Result<()> {
    let dir = folder(name)?;
    let program = dir.join(format!("{name}.fen"));
    std::fs::write(&program, source)?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join(name));
    let output = output.to_string_lossy().into_owned();
    let ways = [(&[][..], false), (&["--release"][..], false), (&[][..], true)];
    for (how, checking) in ways.into_iter().filter(|(_, checking)| checking_too || !checking) {
        let mut command = crate::executables::fennec_command();
        command.arg("build").args(how).args([program.as_str(), "-o", &output]).env("FENNEC_HOME", &dir);
        if checking {
            command.env("FENNEC_CHECK_PROOFS", "1");
        }
        let built = command.output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&output).output_within()?;
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            wanted,
            "{how:?}, checking proofs {checking}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Builds `program` in both builds and runs it at each count of `threads` under `FENNEC_COUNTS`:
/// it prints `wanted`, and has no block left live at the end, so nothing it holds was let go of
/// too soon or kept too long.
pub(super) fn prints_with_nothing_left(
    dir: &Path,
    program: &Path,
    wanted: &str,
    threads: &[&str],
) -> std::io::Result<()> {
    prints_with_nothing_left_within(dir, program, wanted, threads, crate::executables::PROGRAM_DEADLINE)
}

/// [`prints_with_nothing_left`], each run with `cpu` of CPU time.
pub(super) fn prints_with_nothing_left_within(
    dir: &Path,
    program: &Path,
    wanted: &str,
    threads: &[&str],
    cpu: std::time::Duration,
) -> std::io::Result<()> {
    let output = program.with_extension("");
    let (program, output) = (program.to_string_lossy().into_owned(), output.to_string_lossy().into_owned());
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for count in threads {
            let ran = Command::new(&output)
                .env("FENNEC_THREADS", count)
                .env("FENNEC_COUNTS", "1")
                .output_before(cpu)?;
            let said = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
            assert_eq!(said.0, wanted, "{how:?} on {count} threads: {}", said.1);
            assert!(said.1.contains(" live 0"), "{how:?} on {count} threads left blocks live: {}", said.1);
        }
    }
    std::fs::remove_dir_all(dir)
}

/// What a program prints through LLVM is what was pinned for it before the engines were removed.
pub(super) fn same_as_expected(name: &str, source: &str) -> std::io::Result<()> {
    let dir = folder(name)?;
    let program = dir.join(format!("{name}.fen"));
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join(name));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ours = apart_from(&dir, outcome(&Command::new(&executable).output_within()?));
    let pinned_outcome = pinned_outcome(name, source)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(ours, pinned_outcome);
    Ok(())
}

/// Programs that don't build natively yet, each waiting on named backend work. A listed program
/// that does build natively fails the tests below, so the list only ever shrinks.
pub(super) const NOT_NATIVE_YET: &[&str] = &[];

pub(super) fn not_native_yet(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()).is_some_and(|name| NOT_NATIVE_YET.contains(&name))
}

/// A program that reads a value where letting go of it too soon is easiest to get wrong prints the
/// same in a dev build and a release, built as written and checking proofs, and holds as many
/// blocks at its end after 30 rounds as after 3. Too soon would read what's freed, which the
/// sanitizer's job sees; too late adds up.
pub(super) fn read_until_its_last_use(name: &str, source: &str, wanted: &str) -> std::io::Result<()> {
    prints_in_both_builds(name, source, wanted)?;
    for how in [&[][..], &["--release"][..]] {
        let dir = folder(&format!("{name}_checked"))?;
        let (program, executable) = (dir.join(format!("{name}.fen")), dir.join(name));
        std::fs::write(&program, source)?;
        let built = crate::executables::fennec_command()
            .arg("build")
            .args(how)
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .env("FENNEC_CHECK_PROOFS", "1")
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{how:?}: {}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).output_within()?;
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            wanted,
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    let live = |rounds: u32| -> std::io::Result<Option<u64>> {
        let source = source.replace("rounds = 3", &format!("rounds = {rounds}"));
        Ok(count(&counts_of(&format!("{name}_{rounds}"), &source)?, "live"))
    };
    let (few, many) = (live(3)?, live(30)?);
    assert!(few.is_some(), "the run says how many blocks it still held");
    assert_eq!(few, many, "blocks still held after 3 rounds and after 30");
    Ok(())
}

/// What a built program says it copied and allocated, and how many blocks it still held at the
/// end, as `FENNEC_COUNTS` has it report.
pub(super) fn counts_of(name: &str, source: &str) -> std::io::Result<String> {
    let dir = folder(name)?;
    let program = dir.join(format!("{name}.fen"));
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join(name));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).env("FENNEC_COUNTS", "1").output_within()?;
    std::fs::remove_dir_all(&dir)?;
    let errors = String::from_utf8_lossy(&ran.stderr).into_owned();
    Ok(errors.lines().find(|line| line.starts_with("copies ")).unwrap_or_default().to_owned())
}

/// One number from a `counts_of` line, like `copies`.
pub(super) fn count(counts: &str, name: &str) -> Option<u64> {
    counts.split_whitespace().skip_while(|word| *word != name).nth(1).and_then(|number| number.parse().ok())
}

/// Waits until the live count a program writes to `report`, as `FENNEC_LIVE_REPORT` asks, says it's
/// serving at least `at_least` connections, so a test acts once the server has taken them rather
/// than after a guess at how long that takes. Fails if it never does.
#[cfg(unix)]
pub(crate) fn serving(report: &Path, at_least: usize) {
    let started = std::time::Instant::now();
    loop {
        let counts = std::fs::read_to_string(report).unwrap_or_default();
        let connections = counts
            .lines()
            .find_map(|line| line.strip_prefix("connections "))
            .and_then(|count| count.parse::<usize>().ok())
            .unwrap_or(0);
        if connections >= at_least {
            return;
        }
        assert!(
            started.elapsed() < crate::executables::WALL_DEADLINE,
            "the server took {connections} of {at_least} connections:\n{counts}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The peak `with_peak_memory` read, which only Windows, with no `/usr/bin/time`, goes without.
/// Anywhere else a peak that wasn't read fails, so a memory limit is never passed unchecked.
pub(super) fn measured(peak: Option<u64>) -> Option<u64> {
    assert!(
        peak.is_some() || cfg!(windows),
        "no peak memory was read: /usr/bin/time is missing, or what it printed has changed"
    );
    peak
}

/// What a command printed, given `args` and run with `dir` as its folder and its Fennec home,
/// and the most memory it held, where `/usr/bin/time` can say.
pub(super) fn peak_memory_of(
    program: &Path,
    args: &[&str],
    dir: &Path,
) -> std::io::Result<(Output, Option<u64>)> {
    peak_memory_with(program, args, &[], dir)
}

/// [`peak_memory_of`], with these set in the command's environment.
pub(super) fn peak_memory_with(
    program: &Path,
    args: &[&str],
    set: &[(&str, &str)],
    dir: &Path,
) -> std::io::Result<(Output, Option<u64>)> {
    let time = Path::new("/usr/bin/time");
    let flag = if cfg!(target_os = "macos") { "-l" } else { "-v" };
    if cfg!(windows) || !time.exists() {
        let ran = Command::new(program)
            .args(args)
            .current_dir(dir)
            .env("FENNEC_HOME", dir)
            .envs(measured_asan_options())
            .envs(set.iter().copied())
            .output_within()?;
        return Ok((ran, None));
    }
    let ran = Command::new(time)
        .arg(flag)
        .arg(program)
        .args(args)
        .current_dir(dir)
        .env("FENNEC_HOME", dir)
        .envs(measured_asan_options())
        .envs(set.iter().copied())
        .output_within()?;
    let said = String::from_utf8_lossy(&ran.stderr);
    let peak = said.lines().find_map(|line| {
        let line = line.trim();
        if let Some(bytes) = line.strip_suffix("maximum resident set size") {
            return bytes.trim().parse::<u64>().ok();
        }
        let kilobytes = line.strip_prefix("Maximum resident set size (kbytes):")?;
        kilobytes.trim().parse::<u64>().ok().map(|kilobytes| kilobytes * 1024)
    });
    Ok((ran, peak))
}

/// What a run whose memory is measured has for `ASAN_OPTIONS` under `AddressSanitizer`, which only
/// CI's sanitizer jobs run: the job's own, with no quarantine and no stacks of the sanitizer's own.
/// The sanitizer keeps each block freed, up to 256 MB of them, to catch a read of one, so once the
/// runtime gave the blocks its table frees back for it to watch, a bound on what the program holds
/// measured the quarantine instead. It also keeps each call's locals on a stack it makes, to catch
/// a read of one after the call returns, and a server's crashing tasks left theirs: 10,000 rounds
/// grew a server by 2.9 GB. These runs still catch an overflow, and every other run a read of a
/// freed block or a returned call's local.
pub(super) fn measured_asan_options() -> Option<(&'static str, String)> {
    if std::env::var_os("FENNEC_SANITIZE").is_none_or(|kind| kind != "address") {
        return None;
    }
    let options = std::env::var("ASAN_OPTIONS").unwrap_or_default();
    let none_kept = "quarantine_size_mb=0:detect_stack_use_after_return=0";
    Some((
        "ASAN_OPTIONS",
        if options.is_empty() { none_kept.to_owned() } else { format!("{options}:{none_kept}") },
    ))
}

/// The CPU time a program gets that was measured to need more under `AddressSanitizer`: five
/// minutes there, which only CI's sanitizer jobs run, as the sanitizer checks every read and write
/// of the program and its runtime. Everywhere else it's the minute every program gets.
pub(super) fn cpu_with_the_sanitizers_cost() -> std::time::Duration {
    if std::env::var_os("FENNEC_SANITIZE").is_some_and(|kind| kind == "address") {
        std::time::Duration::from_mins(5)
    } else {
        crate::executables::PROGRAM_DEADLINE
    }
}

/// The server `http_requests_go_through_native_code` asks: it answers three requests with the
/// first line of each, and a 200 only for `/a`. It starts once the program is built, and gives up
/// a minute later, so a program that stops asking fails the test rather than leaving it waiting.
/// The next connection to a nonblocking listener, waiting until `deadline`.
pub(super) fn next_connection(
    listener: &std::net::TcpListener,
    deadline: std::time::Instant,
) -> std::io::Result<std::net::TcpStream> {
    let conn = loop {
        match listener.accept() {
            Ok((conn, _)) => break conn,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if std::time::Instant::now() > deadline {
                    return Err(std::io::Error::other("the program stopped asking"));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(e) => return Err(e),
        }
    };
    conn.set_nonblocking(false)?;
    conn.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
    Ok(conn)
}

/// The whole request, its body too: closing a connection with some of it unread resets it, and
/// on Windows the program can lose the answer to that.
pub(super) fn whole_request(conn: &mut std::net::TcpStream) -> std::io::Result<String> {
    let mut asked = Vec::new();
    let mut chunk = [0; 4096];
    let mut wanted = None;
    while wanted.is_none_or(|wanted| asked.len() < wanted) {
        let read = std::io::Read::read(conn, &mut chunk)?;
        if read == 0 {
            return Err(std::io::Error::other("the program closed a request part-way"));
        }
        asked.extend_from_slice(chunk.get(..read).unwrap_or_default());
        let text = String::from_utf8_lossy(&asked);
        if let Some(end) = text.find("\r\n\r\n") {
            let length = text
                .get(..end)
                .unwrap_or_default()
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, length)| length.trim().parse::<usize>().ok());
            wanted = Some(end + 4 + length.unwrap_or(0));
        }
    }
    Ok(String::from_utf8_lossy(&asked).into_owned())
}

/// A chat hub, launched from `main`, writing each line a round hands it to every member's
/// connection itself, on whichever worker it runs. It counts the writes that went out.
pub(crate) const HUB_WRITES_TO_EVERY_MEMBER: &str = r#"from std.concurrent import Closed, Crashed, Inbox, Sender
from std.net import Connection, NetError

## How many lines the hub's writes delivered.
struct Count:
    n = 0

    def add(ref self):
        self.n += 1

## What the hub hears from the rounds.
enum Note:
    Joined(conn: Connection)
    Said(line: str)

## The hub writes to every member's connection itself, on whichever worker it runs, which is most
## often not the worker serving that connection.
def hub(inbox: Inbox[Note], delivered: shared Count) fails NetError:
    mut members = list[Connection]()
    for note in inbox:
        match note:
            case .Joined(conn):
                members.append(conn)
                conn.write("JOINED\n")?
            case .Said(line):
                for member in members:
                    member.write(line)?
                    lock delivered as ref count:
                        count.add()
    return

## A round: it joins, then hands the hub each line its client sends, until the client hangs up.
def attend(conn: Connection, to_hub: Sender[Note]) fails NetError | Closed:
    to_hub.send(.Joined(conn=conn))?
    for line in conn.lines()?:
        to_hub.send(.Said(line=f"{line}\n"))?
    return

def main(net: Net, stdout: Stdout, stderr: Stderr) fails NetError | Crashed | IoError:
    shared delivered = Count()
    with net.listen(0)? as server:
        stdout.print(server.port)
        with launch((inbox) => hub(inbox, delivered)?, inbox_size=256)? as to_hub:
            for conn in parallel(server):
                first = conn.read_line()? else ""
                if first == "stop":
                    break
                attend(conn, to_hub) except why:
                    stderr.write_line(f"{conn}: {why}")?
    lock delivered as held:
        stdout.print(held.n, "delivered")
    return
"#;

/// Joins `members` clients to `HUB_WRITES_TO_EVERY_MEMBER`'s server at `port`, has each say a
/// line, and checks every member hears every line, then hangs them all up and says stop.
pub(crate) fn every_member_hears_every_line(port: u16, members: usize, threads: &str) -> std::io::Result<()> {
    use std::io::{BufRead as _, Write as _};
    let mut joined = Vec::new();
    for n in 0..members {
        let stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
        (&stream).write_all(format!("JOIN {n}\n").as_bytes())?;
        let mut reader = std::io::BufReader::new(stream.try_clone()?);
        let mut first = String::new();
        reader.read_line(&mut first)?;
        assert_eq!(first, "JOINED\n", "member {n} joining, on {threads} threads");
        joined.push((stream, reader));
    }
    for (n, (stream, _)) in joined.iter().enumerate() {
        (&*stream).write_all(format!("line from {n}\n").as_bytes())?;
    }
    let mut wanted: Vec<String> = (0..members).map(|m| format!("line from {m}\n")).collect();
    wanted.sort();
    for (n, (_, reader)) in joined.iter_mut().enumerate() {
        let mut heard = Vec::new();
        for _ in 0..members {
            let mut line = String::new();
            reader.read_line(&mut line)?;
            heard.push(line);
        }
        heard.sort();
        assert_eq!(heard, wanted, "what member {n} heard, on {threads} threads");
    }
    drop(joined);
    let mut stop = std::net::TcpStream::connect(("127.0.0.1", port))?;
    stop.write_all(b"stop\n")?;
    Ok(())
}

/// Builds and runs a program through LLVM, giving back what it printed.
pub(super) fn printed_by(name: &str, source: &str) -> std::io::Result<String> {
    let dir = folder(name)?;
    let program = dir.join(format!("{name}.fen"));
    std::fs::write(&program, source)?;
    let executable = dir.join(name);
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    // How it ended goes in too: a program that stops with nothing said, as a crash of the process
    // itself does on Windows, says only its code.
    assert!(ran.status.success(), "{}: {}", ran.status, String::from_utf8_lossy(&ran.stderr));
    Ok(String::from_utf8_lossy(&ran.stdout).into_owned())
}

/// Builds `source` with these options and runs it under `FENNEC_COUNTS`: what it printed, and
/// the line saying what it copied and what it still held at the end.
pub(super) fn printed_and_counts(dir: &Path, name: &str, how: &[&str]) -> std::io::Result<(String, String)> {
    let (program, executable) = (dir.join(format!("{name}.fen")), dir.join(name));
    let (program, output) =
        (program.to_string_lossy().into_owned(), executable.to_string_lossy().into_owned());
    let args: Vec<&str> =
        ["build"].into_iter().chain(how.iter().copied()).chain([program.as_str(), "-o", &output]).collect();
    let built = fennec(&args, dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).env("FENNEC_COUNTS", "1").output_within()?;
    let said = String::from_utf8_lossy(&ran.stderr).into_owned();
    let counts = said.lines().find(|line| line.starts_with("copies ")).unwrap_or_default().to_owned();
    Ok((String::from_utf8_lossy(&ran.stdout).into_owned(), counts))
}

/// What a program built with these options printed, said and gave back, with its folder written as
/// `<dir>`, held to nothing pinned.
pub(super) fn both_built_unpinned(name: &str, source: &str, how: &[&str]) -> std::io::Result<Outcome> {
    let dir = folder(name)?;
    let program = dir.join(format!("{name}.fen"));
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join(name));
    let output = executable.to_string_lossy().into_owned();
    let args: Vec<&str> =
        ["build"].into_iter().chain(how.iter().copied()).chain([program.as_str(), "-o", &output]).collect();
    let built = fennec(&args, &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = apart_from(&dir, outcome(&Command::new(&executable).output_within()?));
    std::fs::remove_dir_all(&dir)?;
    Ok(ran)
}

/// A Fennec string literal of `text`.
pub(super) fn fennec_literal(text: &str) -> String {
    let escaped: String = text
        .chars()
        .map(|character| match character {
            '"' => "\\\"".to_owned(),
            '\\' => "\\\\".to_owned(),
            '\n' => "\\n".to_owned(),
            '\t' => "\\t".to_owned(),
            '\r' => "\\r".to_owned(),
            other => other.to_string(),
        })
        .collect();
    format!("\"{escaped}\"")
}

pub(super) const SHARED_LEAVES_TREE: &str = "enum Tree:
    Leaf
    Node(left: Tree, right: Tree)

def build(depth: int) -> Tree:
    if depth == 0: return .Leaf
    return .Node(left=build(depth - 1), right=build(depth - 1))

def count(tree: Tree) -> int:
    match tree:
        case .Leaf:
            return 1
        case .Node(left, right):
            return 1 + count(left) + count(right)

";
