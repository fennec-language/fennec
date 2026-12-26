//! What a build makes and keeps: whole programs and examples, release builds, traces, and the build cache.

use std::fmt::Write as _;
use std::path::Path;
#[cfg(not(windows))]
use std::path::PathBuf;
use std::process::Command;

#[cfg(not(windows))]
use crate::executables::Running;
use crate::executables::{FENNEC_DEADLINE, Within, runtime_built};

use super::common::{
    both_built, count, counts_of, fennec, folder, not_native_yet, outcome, printed_by,
    prints_holding_nothing, ready,
};

/// Every program in the repository builds as native code, with nothing LLVM refuses: each example, kit and benchmark, `examples/proof` and `selfhost`. The examples
/// that print something are run by the test above, and the rest by their own suites.
#[test]
fn every_program_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut programs = Vec::new();
    for entry in std::fs::read_dir(repo.join("examples"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "fen") {
            programs.push(path);
        }
    }
    for entry in std::fs::read_dir(repo.join("examples/projects"))? {
        let path = entry?.path();
        if path.join("kit.toml").is_file() {
            programs.push(path);
        }
    }
    programs.extend([repo.join("examples/proof"), repo.join("selfhost")]);
    let mut folders = vec![repo.join("bench")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|ext| ext == "fen") {
                programs.push(path);
            }
        }
    }
    programs.sort();
    let dir = folder("every_program")?;
    // What each said: nothing where it's all native code, or why it isn't.
    let said = crate::executables::at_once(&programs, |worker, program| {
        let said =
            fennec(&["dev", "fallbacks", &program.to_string_lossy()], &dir.join(format!("home-{worker}")))?;
        let told = String::from_utf8_lossy(&said.stdout);
        if said.status.success() && told.lines().last() == Some("everything compiles to native code") {
            return Ok(None);
        }
        Ok(Some(format!("{told}{}", String::from_utf8_lossy(&said.stderr))))
    })?;
    let mut not_native = Vec::new();
    for (program, why) in programs.iter().zip(said) {
        match why {
            None if not_native_yet(program) => {
                panic!("{} builds natively now: take it off NOT_NATIVE_YET", program.display())
            }
            Some(why) if !not_native_yet(program) => {
                not_native.push(format!("{}:\n  {}", program.display(), why.trim().replace('\n', "\n  ")));
            }
            _ => {}
        }
    }
    std::fs::remove_dir_all(&dir)?;
    assert!(programs.len() > 180, "found only {} programs", programs.len());
    assert!(not_native.is_empty(), "these aren't all native code:\n{}", not_native.join("\n"));
    Ok(())
}

/// A function too big to optimize in reasonable time, `long` of 400 lines that each make a list
/// and a string, is compiled as written: in a dev build on its own, and in a release apart from
/// the whole, which keeps what it calls, the runtime's formatting that only it uses included. Both
/// print what it adds up.
#[test]
fn a_huge_function_is_compiled_as_written_and_gives_the_same() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let lines = 400;
    let mut body = String::new();
    let mut total: i64 = 0;
    for line in 0..lines {
        let _ =
            writeln!(body, "    total += at_or_zero([{line}, {line} + 1], {line} % 2) + len(f\"{{total}}\")");
        let picked = if line % 2 == 0 { line } else { line + 1 };
        let written = i64::try_from(total.to_string().len()).unwrap_or(0);
        total += picked + written;
    }
    let source = format!(
        "def at_or_zero(items: list[int], at: int) -> int:\n    if len(items) == 0: return 0\n    return items[at % len(items)]\n\ndef long() -> int:\n    mut total = 0\n{body}    return total\n\ndef main(stdout: Stdout):\n    stdout.print(long())\n"
    );
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("huge_function")?;
        let (program, executable) = (dir.join("huge.fen"), dir.join("huge"));
        std::fs::write(&program, &source)?;
        let built = crate::executables::fennec_command()
            .arg("build")
            .args(how)
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .output_before(FENNEC_DEADLINE)?;
        let said = String::from_utf8_lossy(&built.stderr);
        assert!(built.status.success(), "{how:?}: {said}");
        // It runs slower, so the build says so.
        assert!(said.contains("hint: `long` is too big to optimize"), "{how:?}: {said}");
        let ran = Command::new(&executable).output_within()?;
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            format!("{total}\n"),
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

/// A release builds a huge function apart and keeps what it calls seen from outside the rest, by
/// name. A generic's instance, `f_twice[int]`, has brackets, which the list of names kept read as
/// a pattern: it was made internal, and linking said "Undefined symbols".
#[test]
fn a_huge_function_calling_a_generic_links_in_a_release() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let lines = 400;
    let mut body = String::new();
    let mut total: i64 = 0;
    for line in 0..lines {
        let _ = writeln!(body, "    total += at_or_zero(twice({line}), {line} % 2) + len(f\"{{total}}\")");
        let written = i64::try_from(total.to_string().len()).unwrap_or(0);
        total += line + written;
    }
    let source = format!(
        "def twice[T](value: T) -> list[T]:\n    return [value, value]\n\ndef at_or_zero(items: list[int], at: int) -> int:\n    if len(items) == 0: return 0\n    return items[at % len(items)]\n\ndef long() -> int:\n    mut total = 0\n{body}    return total\n\ndef main(stdout: Stdout):\n    stdout.print(long())\n"
    );
    let dir = folder("huge_generic")?;
    let (program, executable) = (dir.join("huge.fen"), dir.join("huge"));
    std::fs::write(&program, &source)?;
    let built = crate::executables::fennec_command()
        .args(["build", "--release"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .output_before(FENNEC_DEADLINE)?;
    let said = String::from_utf8_lossy(&built.stderr).into_owned();
    assert!(built.status.success(), "{said}");
    assert!(said.contains("hint: `long` is too big to optimize"), "{said}");
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        format!("{total}\n"),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    Ok(())
}

/// `fennec dev trace` says each place that allocated or copied in a run, with how often and why,
/// and agrees with what the run counted altogether.
#[test]
fn a_trace_names_each_line_that_cost_something_and_why() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "\
def main(stdout: Stdout):
    mut total = 0
    for i in range(50):
        pair = [i, i + 1]
        total += pair[0]
    mut first = [1, 2, 3]
    second = first
    first.append(4)
    stdout.print(total, len(first), len(second))
";
    let dir = folder("trace")?;
    let program = dir.join("trace.fen");
    std::fs::write(&program, source)?;
    let path = program.to_string_lossy().into_owned();
    let traced = fennec(&["dev", "trace", &path], &dir)?;
    let (said, errors) = (String::from_utf8_lossy(&traced.stdout), String::from_utf8_lossy(&traced.stderr));
    assert!(traced.status.success(), "{errors}");
    let list_line = said.lines().find(|line| line.contains(".fen:4:")).unwrap_or_default();
    assert!(list_line.contains("50 allocations") && list_line.contains("allocated"), "{said}");
    assert!(list_line.contains("(in a loop)"), "{said}");
    let copy_line = said.lines().find(|line| line.contains(".fen:8:")).unwrap_or_default();
    assert!(copy_line.contains("1 copy") && copy_line.contains("`first` is copied here"), "{said}");
    assert!(!said.contains(".fen:2:") && !said.contains(".fen:5:"), "{said}");

    // The hottest place comes first, and what it printed is left out.
    assert!(said.lines().next().is_some_and(|line| line.contains(".fen:4:")), "{said}");
    assert!(!said.lines().any(|line| line.starts_with("1225 ")), "{said}");

    let json = fennec(&["dev", "trace", "--json", &path], &dir)?;
    let json = String::from_utf8_lossy(&json.stdout);
    assert!(json.contains("\"allocations\":50"), "{json}");
    assert!(json.contains("\"failed\":false"), "{json}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What a trace found matches what the same program counts without it: tracing changes nothing
/// about what a run costs.
#[test]
fn a_trace_counts_what_a_plain_build_counts() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "def main(stdout: Stdout):\n    mut items = [1]\n    for i in range(200):\n        items.append(i)\n    other = items\n    items.append(1)\n    stdout.print(len(other), f\"{len(items)} long\")\n";
    let plain = counts_of("trace_plain", source)?;
    let dir = folder("trace_counts")?;
    let program = dir.join("counts.fen");
    std::fs::write(&program, source)?;
    let path = program.to_string_lossy().into_owned();
    let traced = fennec(&["dev", "trace", &path], &dir)?;
    let said = String::from_utf8_lossy(&traced.stdout);
    std::fs::remove_dir_all(&dir)?;
    assert!(traced.status.success());
    let allocations = count(&plain, "allocations").unwrap_or(0);
    let copies = count(&plain, "copies").unwrap_or(0);
    let last = said.lines().last().unwrap_or_default();
    assert!(last.contains(&format!("{allocations} allocation")), "{plain} / {said}");
    assert!(last.contains(&format!("{copies} cop")), "{plain} / {said}");
    Ok(())
}

/// A program started with its standard files closed, as by `program >&-`, keeps what it prints out
/// of the files it writes: the system gives the next file opened the lowest number that's free, and
/// with nothing in standard output's place that was the first file the program made.
#[cfg(unix)]
#[test]
fn a_closed_standard_file_never_becomes_one_the_program_opens() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("closed_standard_files")?;
    let program = dir.join("prints.fen");
    std::fs::write(
        &program,
        "def main(stdin: Stdin, stdout: Stdout, stderr: Stderr, fs: Fs) fails IoError:
    with fs.create(\"first.txt\")? as first, fs.create(\"second.txt\")? as second:
        stdout.print(\"printed\", stdin.read_line()?)
        stderr.write_line(\"an error\")?
        first.write(\"one\\n\")?
        second.write(\"two\\n\")?
",
    )?;
    let executable = dir.join("prints");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    for (closed, out, err) in [
        (">&-", "", "an error\n"),
        ("2>&-", "printed None\n", ""),
        ("<&-", "printed None\n", "an error\n"),
        ("<&- >&- 2>&-", "", ""),
    ] {
        let ran = Command::new("sh")
            .args(["-c", &format!("exec \"$0\" {closed}")])
            .arg(&executable)
            .current_dir(&dir)
            .stdin(std::process::Stdio::null())
            .output_before(FENNEC_DEADLINE)?;
        let said = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert!(ran.status.success(), "{closed}: {}", ran.status);
        assert_eq!((&*said.0, &*said.1), (out, err), "{closed}");
        assert_eq!(std::fs::read_to_string(dir.join("first.txt"))?, "one\n", "{closed}");
        assert_eq!(std::fs::read_to_string(dir.join("second.txt"))?, "two\n", "{closed}");
    }
    Ok(())
}

/// A program given `Signals` catches SIGTERM, SIGINT and SIGHUP, so it can finish what it's doing:
/// it sees `stopping()` turn true, says so and exits 0. A second signal, once a stop's been asked
/// for, ends it at once, as it would have without Fennec, so a stuck program can still be stopped.
#[cfg(unix)]
#[test]
fn a_program_given_signals_stops_cleanly_and_a_second_signal_ends_it() -> std::io::Result<()> {
    use std::os::unix::process::ExitStatusExt;
    if !ready() {
        return Ok(());
    }
    let dir = folder("signals_stop")?;
    let build = |name: &str, source: &str| -> std::io::Result<PathBuf> {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let executable = dir.join(name);
        let built =
            fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        Ok(executable)
    };
    let cleanly = build(
        "cleanly",
        "def main(signals: Signals, clock: Clock, stdout: Stdout):
    stdout.print(\"ready\")
    while not signals.stopping():
        clock.sleep(10ms)
    stdout.print(\"stopped cleanly\")
",
    )?;
    let stuck = build(
        "stuck",
        "def main(signals: Signals, clock: Clock, stdout: Stdout):
    stdout.print(\"ready\")
    signals.wait()
    stdout.print(\"asked\")
    # It goes on as though nothing asked, as a stuck program would.
    while True:
        clock.sleep(10ms)
",
    )?;
    // Starts `executable`, and gives it with a way to read each line it prints as it comes.
    let start = |executable: &Path| -> std::io::Result<(Running, std::sync::mpsc::Receiver<String>)> {
        use std::io::BufRead;
        let mut running = Running(Command::new(executable).stdout(std::process::Stdio::piped()).spawn()?);
        let stdout = running.0.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
        let (says, said) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = says.send(line);
            }
        });
        Ok((running, said))
    };
    let line =
        |said: &std::sync::mpsc::Receiver<String>| said.recv_timeout(crate::executables::WALL_DEADLINE);
    let send = |running: &Running, signal: &str| -> std::io::Result<()> {
        let sent =
            Command::new("kill").args([&format!("-{signal}"), &running.0.id().to_string()]).status()?;
        assert!(sent.success(), "couldn't send SIG{signal}");
        Ok(())
    };
    let wait = |running: &mut Running| -> std::io::Result<std::process::ExitStatus> {
        let started = std::time::Instant::now();
        loop {
            if let Some(status) = running.0.try_wait()? {
                return Ok(status);
            }
            assert!(started.elapsed() < crate::executables::WALL_DEADLINE, "it didn't end");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    for signal in ["TERM", "INT", "HUP"] {
        let (mut running, said) = start(&cleanly)?;
        assert_eq!(line(&said).as_deref(), Ok("ready"));
        send(&running, signal)?;
        assert_eq!(line(&said).as_deref(), Ok("stopped cleanly"), "SIG{signal}");
        assert_eq!(wait(&mut running)?.code(), Some(0), "SIG{signal}");
    }
    let (mut running, said) = start(&stuck)?;
    assert_eq!(line(&said).as_deref(), Ok("ready"));
    send(&running, "TERM")?;
    assert_eq!(line(&said).as_deref(), Ok("asked"));
    send(&running, "TERM")?;
    assert_eq!(wait(&mut running)?.signal(), Some(15));
    drop(running);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A runtime that ships has no fault hook: `FENNEC_FAULTS`, which a test build's runtime reads to
/// fail `std.fs`'s work partway, is never read, so every step of a write is done, and rules that
/// can't be read don't stop the run either.
#[test]
fn a_shipped_runtime_never_reads_fennec_faults() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("faults-ignored")?;
    let program = dir.join("program.fen");
    std::fs::write(
        &program,
        "\
## Writes a file whole, and one a piece at a time, then reads both back.
def written(fs: Fs) -> str fails IoError:
    fs.write_text(\"whole.txt\", \"whole\")?
    with fs.create(\"pieces.txt\")? as file:
        file.write_text(\"one \")?
        file.write_text(\"two\")?
    return fs.read_text(\"whole.txt\")? + \" \" + fs.read_text(\"pieces.txt\")?

def main(fs: Fs, stdout: Stdout):
    both = written(fs) except problem:
        stdout.print(\"failed:\", problem.message())
        return
    stdout.print(both)
",
    )?;
    let executable = dir.join("program");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    for rules in [
        "create:1:io,write:1:nospace,write:2:nospace:1,flush:1:io,sync:1:io,sync:2:io,rename:1:io",
        "nonsense",
    ] {
        let ran = Command::new(&executable).current_dir(&dir).env("FENNEC_FAULTS", rules).output_within()?;
        let said = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert_eq!(
            (said.0.as_ref(), said.1.as_ref(), ran.status.code()),
            ("whole one two\n", "", Some(0)),
            "{rules}"
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A release keeps LLVM's tools in `llvm/bin` beside `fennec`, and builds with them where there's
/// no Rust toolchain to ask: here, a copy of `fennec` and its runtimes with nothing but the
/// system's own folders on `PATH`. Without that folder, the same build can't find them.
#[test]
#[cfg(unix)]
fn a_build_finds_llvm_s_tools_beside_fennec() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("shipped")?;
    let fennec = Path::new(env!("CARGO_BIN_EXE_fennec"));
    let beside = fennec.parent().unwrap_or_else(|| Path::new("."));
    // Only what a one-thread program needs, by name. Other tests put libraries beside `fennec` as
    // they run, through a `.copying` file renamed into place, and take away a threads library from
    // other source, so a file listed in the folder can be gone before it's copied.
    std::fs::copy(fennec, dir.join("fennec"))?;
    std::fs::copy(beside.join("libfennec_runtime.a"), dir.join("libfennec_runtime.a"))?;
    // The audit's library, for a run under `FENNEC_AUDIT=1`, when there's one.
    let audit = "libfennec_runtime_audit.a";
    if beside.join(audit).exists() {
        std::fs::copy(beside.join(audit), dir.join(audit))?;
    }
    let tools = fennec_llvm::Tools::find().map_err(std::io::Error::other)?;
    let program = dir.join("hello.fen");
    std::fs::write(&program, "def main(stdout: Stdout):\n    stdout.print(\"built with what ships\")\n")?;
    let build = |home: &str| {
        Command::new(dir.join("fennec"))
            .args(["build", &program.to_string_lossy(), "-o", &dir.join("hello").to_string_lossy()])
            .env("PATH", "/usr/bin:/bin")
            .env("FENNEC_HOME", dir.join(home))
            .env_remove("FENNEC_LLVM_BIN")
            .output_before(FENNEC_DEADLINE)
    };
    let without = build("home-without")?;
    std::fs::create_dir_all(dir.join("llvm/bin"))?;
    for tool in ["opt", "llc", "llvm-link"] {
        std::os::unix::fs::symlink(tools.folder().join(tool), dir.join("llvm/bin").join(tool))?;
    }
    let with = build("home-with")?;
    let ran = Command::new(dir.join("hello")).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert!(!without.status.success(), "it built with no tools beside it and no toolchain");
    assert!(with.status.success(), "{}", String::from_utf8_lossy(&with.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "built with what ships\n");
    Ok(())
}

/// A `fennec` built by a toolchain rustup named uses that toolchain's tools, run from any folder.
/// `rustc` in a folder outside the repository is the machine's default toolchain, which may have
/// no `llvm-tools`, as CI's and a Mac's `stable` have none. Run from such a folder, with a home
/// that remembers no tools, `fennec` found none: the nightly runs each of the tests' programs in
/// an empty folder of its own, and the first two it ran failed so.
#[test]
fn a_run_from_any_folder_uses_the_tools_of_the_toolchain_fennec_was_built_with() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("any-folder")?;
    let elsewhere = dir.join("elsewhere");
    std::fs::create_dir_all(&elsewhere)?;
    let program = dir.join("hello.fen");
    std::fs::write(&program, "def main(stdout: Stdout):\n    stdout.print(\"found them\")\n")?;
    let ran = Command::new(env!("CARGO_BIN_EXE_fennec"))
        .args(["run", "--no-test", &program.to_string_lossy()])
        .current_dir(&elsewhere)
        .env("FENNEC_HOME", dir.join("home"))
        .env("FENNEC_NO_DAEMON", "1")
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("FENNEC_LLVM_BIN")
        .output_before(FENNEC_DEADLINE)?;
    std::fs::remove_dir_all(&dir)?;
    let said = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    assert_eq!((said.0.as_ref(), said.1.as_ref(), ran.status.code()), ("found them\n", "", Some(0)));
    Ok(())
}

/// A release build by a `fennec` whose runtime bitcode is from another build, or stamped with no
/// build, fails saying so, before the store is looked in: such bitcode once linked without a word
/// and gave wrong answers, or a program built with other bitcode was handed back from the store.
/// The stamp in bitcode is in a static's name, which bitcode keeps as written.
#[test]
fn release_bitcode_from_another_build_is_refused_before_the_store() -> std::io::Result<()> {
    if !ready() || !runtime_built() || !crate::executables::runtime_beside_fennec() {
        return Ok(());
    }
    let dir = folder("bitcode-stale")?;
    let fennec = Path::new(env!("CARGO_BIN_EXE_fennec"));
    let mine = dir.join("bin");
    std::fs::create_dir_all(&mine)?;
    let fennec_here = mine.join(fennec.file_name().unwrap_or_default());
    if std::fs::hard_link(fennec, &fennec_here).is_err() {
        std::fs::copy(fennec, &fennec_here)?;
    }
    let plain = fennec.with_file_name(crate::executables::runtime_file());
    std::fs::copy(&plain, mine.join(crate::executables::runtime_file()))?;
    let program = dir.join("hello.fen");
    std::fs::write(&program, "def main(stdout: Stdout):\n    stdout.print(\"hello\")\n")?;
    let release = || {
        Command::new(&fennec_here)
            .args([
                "build",
                "--release",
                &program.to_string_lossy(),
                "-o",
                &dir.join("hello").to_string_lossy(),
            ])
            .env("FENNEC_HOME", &dir)
            .output_before(FENNEC_DEADLINE)
    };
    // With no bitcode, a release links the runtime library, and the program is kept in the store.
    let first = release()?;
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    let bitcode = mine.join("libfennec_runtime.bc");
    let stale =
        [b"BC\xc0\xde_RNvCs0_14fennec_runtime84".as_slice(), b"RUNTIME_BUILD_", b"STAMP_", &[b'0'; 64]]
            .concat();
    let unstamped = b"BC\xc0\xde bitcode from before stamps".to_vec();
    let mut said = Vec::new();
    for (bytes, why) in
        [(stale, "is from another build of Fennec"), (unstamped, "is stamped with no build of Fennec")]
    {
        std::fs::write(&bitcode, bytes)?;
        let built = release()?;
        said.push((built.status.success(), String::from_utf8_lossy(&built.stderr).into_owned(), why));
    }
    std::fs::remove_dir_all(&dir)?;
    for (built, said, why) in said {
        assert!(!built, "built with stale bitcode: {said}");
        assert!(said.contains("libfennec_runtime.bc") && said.contains(why), "{said}");
    }
    Ok(())
}

/// A type's own function, like `Unpacker.of`, can be called through its module's name.
#[test]
fn a_static_method_through_a_module_name_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "module_static",
        r"from std import pack

def main(stdout: Stdout) fails ParseError:
    mut packer = pack.Packer()
    packer.add(3)
    packer.add(4)
    mut values = pack.Unpacker.of(packer.bytes())
    stdout.print(values.next[int]()?, values.next[int]()?, values.next[int]()?)
",
    )?;
    assert_eq!(printed, "3 4 None\n");
    Ok(())
}

/// Replacing a file keeps what was true of it: who can read it, and that a link stays a link to
/// the file it points at. What's being written is never readable by more than the file was.
#[cfg(unix)]
#[test]
fn replacing_a_file_keeps_its_mode_and_goes_through_a_link() -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    if !ready() {
        return Ok(());
    }
    let place =
        fennec_temp::Temp::at(std::env::temp_dir().join(format!("fennec-fs-safety-{}", std::process::id())));
    std::fs::create_dir_all(&place)?;
    let mode_of = |name: &str| -> std::io::Result<u32> {
        Ok(std::fs::metadata(place.join(name))?.permissions().mode() & 0o777)
    };
    let set_mode = |name: &str, mode: u32| {
        std::fs::set_permissions(place.join(name), std::fs::Permissions::from_mode(mode))
    };
    std::fs::write(place.join("secret.txt"), "old")?;
    set_mode("secret.txt", 0o600)?;
    std::fs::write(place.join("shared.txt"), "old")?;
    set_mode("shared.txt", 0o664)?;
    std::fs::write(place.join("real.txt"), "old")?;
    std::os::unix::fs::symlink(place.join("real.txt"), place.join("link.txt"))?;
    let folder = place.to_string_lossy().into_owned();
    let source = format!(
        "def main(fs: Fs) fails IoError:\n    with fs.create(\"{folder}/secret.txt\")? as file:\n        file.write_text(\"new\")?\n    with fs.create(\"{folder}/link.txt\")? as file:\n        file.write_text(\"new\")?\n    fs.write_text(\"{folder}/shared.txt\", \"new\")?\n"
    );
    printed_by("fs_safety", &source)?;
    let (secret, shared) = (mode_of("secret.txt")?, mode_of("shared.txt")?);
    let real = std::fs::read_to_string(place.join("real.txt"))?;
    let still_a_link = std::fs::symlink_metadata(place.join("link.txt"))?.file_type().is_symlink();
    let contents = std::fs::read_to_string(place.join("secret.txt"))?;
    let left: Vec<_> =
        std::fs::read_dir(&place)?.filter_map(Result::ok).map(|entry| entry.file_name()).collect();
    std::fs::remove_dir_all(&place)?;
    assert_eq!(secret, 0o600, "the mode of a file fs.create replaced");
    assert_eq!(shared, 0o664, "the mode of a file fs.write_text replaced");
    assert!(still_a_link, "a link fs.create wrote through");
    assert_eq!((real.as_str(), contents.as_str()), ("new", "new"));
    assert_eq!(left.len(), 4, "something was left behind: {left:?}");
    Ok(())
}

/// A finished program goes in the store under its build's root hash, with its functions' hashes
/// beside it, so building it again unchanged compiles and links nothing and gives the same bytes. A
/// change to the program, or a release build of it, is a build of its own. See `docs/store.md`.
#[test]
fn an_unchanged_build_takes_its_program_from_the_store() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("stored")?;
    let home = dir.join("home");
    let source = "def main(stdout: Stdout):\n    stdout.print(\"stored\")\n";
    std::fs::write(dir.join("main.fen"), source)?;
    let build = |args: &[&str]| -> std::io::Result<(String, Vec<u8>)> {
        let output = crate::executables::fennec_command_with_empty_store()
            .args(args)
            .current_dir(&dir)
            .env("FENNEC_HOME", &home)
            .env_remove("FENNEC_NO_CACHE")
            .output()?;
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        Ok((String::from_utf8_lossy(&output.stdout).into_owned(), std::fs::read(dir.join("built"))?))
    };
    let (first, program) = build(&["build", "main.fen", "-o", "built"])?;
    let (again, same) = build(&["build", "main.fen", "-o", "built"])?;
    assert!(first.contains("compiled 1 of 1"), "{first}");
    assert!(again.contains("compiled 0 of 1") && again.contains("linked in 0 ms"), "{again}");
    // Said in words, as "compiled 0 of 1" alone reads as if nothing was built.
    assert!(
        again.contains("(nothing changed since an earlier build, so its program was used again)"),
        "{again}"
    );
    assert_eq!(program, same, "the program from the store is the one built");
    let ran = Command::new(dir.join("built")).output()?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "stored\n");
    let stored: Vec<String> =
        std::fs::read_dir(home.join("cache").join(fennec_build::FOLDER).join("programs"))?
            .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
            .collect::<Result<_, _>>()?;
    assert_eq!(stored.len(), 2, "the program and its functions' hashes: {stored:?}");
    std::fs::write(dir.join("main.fen"), source.replace("stored", "changed"))?;
    let (changed, _) = build(&["build", "main.fen", "-o", "built"])?;
    assert!(changed.contains("compiled 1 of 1"), "a changed program is built: {changed}");
    let (released, _) = build(&["build", "--release", "main.fen", "-o", "built"])?;
    assert!(!released.contains("linked in 0 ms"), "a release build is a build of its own: {released}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn a_release_build_optimized_as_a_whole_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "struct Point:\n    x: int\n    y: int\n\n    def moved(self, by: int) -> Point:\n        return Point(x=self.x + by, y=self.y - by)\n\ndef count_up(limit: int) -> Iterator[int]:\n    mut at = 0\n    while at < limit:\n        yield at\n        at += 1\n\ndef main(stdout: Stdout):\n    mut points = [Point(x=i, y=i * 2) for i in range(5)]\n    mut seen: dict[str, int] = {}\n    for point in points:\n        moved = point.moved(3)\n        seen[f\"{moved.x}\"] = moved.y\n    stdout.print(len(seen), sum(n for n in count_up(10)), points[4].moved(1).y)\n    stdout.print([1, 2][5])\n";
    let (ours, wanted) = both_built("release", source, &["--release"])?;
    assert_eq!((ours.0, ours.2), (wanted.0, wanted.2));
    // A release build names the file a failure shows as it was given, without the folder.
    assert_eq!(ours.1, wanted.1.replace("<dir>/", ""));
    Ok(())
}

/// A release program leaves its symbols out, and `--symbols` keeps them, for a profiler or a
/// debugger to name its functions with. Either way a failure, and the calls it came through, says
/// the same: each is named from the program's own table of where in its source each call is, not
/// from a symbol. The two builds are kept apart, and `--symbols` is for a release only.
#[test]
fn a_release_leaves_its_symbols_out_and_fails_saying_the_same() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("release_symbols")?;
    let source = "def pick(items: list[int], at: int) -> int:\n    return items[at]\n\ndef deeper(at: int) -> int:\n    return pick([1, 2, 3], at)\n\ndef main(stdout: Stdout):\n    stdout.print(deeper(1))\n    stdout.print(deeper(7))\n";
    std::fs::write(dir.join("main.fen"), source)?;
    let home = dir.join("home");
    let mut ran = Vec::new();
    for (how, name) in [(&["--release"][..], "stripped"), (&["--release", "--symbols"][..], "kept")] {
        let built = crate::executables::fennec_command()
            .arg("build")
            .args(how)
            .args(["main.fen", "-o", name])
            .current_dir(&dir)
            .env("FENNEC_HOME", &home)
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{how:?}: {}", String::from_utf8_lossy(&built.stderr));
        let output = Command::new(dir.join(name)).output_within()?;
        let said = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        ran.push((output.status.code(), said.0.into_owned(), said.1.into_owned()));
    }
    let (stripped, kept) = (&ran[0], &ran[1]);
    assert_eq!(stripped, kept, "a release says what one with its symbols does");
    assert_eq!(stripped.1, "2\n");
    assert!(
        stripped.2.contains("main.fen:2:12") && stripped.2.contains("called from `main`"),
        "{}",
        stripped.2
    );
    // Where there's an `nm` to read them, the runtime's symbols are in the one that kept them, and
    // not in the other. A sanitizer build keeps them both ways, as its runtime reads them.
    if !cfg!(windows) {
        let runtime_symbols = |name: &str| -> std::io::Result<Option<usize>> {
            let Ok(listed) = Command::new("nm").arg(dir.join(name)).output() else { return Ok(None) };
            Ok(Some(String::from_utf8_lossy(&listed.stdout).matches("fennec_rt").count()))
        };
        let sanitized = std::env::var_os("FENNEC_SANITIZE").is_some_and(|sanitizer| !sanitizer.is_empty());
        if let (Some(stripped), Some(kept)) = (runtime_symbols("stripped")?, runtime_symbols("kept")?) {
            if sanitized {
                assert!(stripped > 100, "a sanitizer's release keeps the runtime's symbols: {stripped}");
            } else {
                assert_eq!(stripped, 0, "a release leaves the runtime's symbols out");
            }
            assert!(kept > 100, "`--symbols` keeps the runtime's symbols: {kept}");
        }
    }
    let dev = fennec(&["build", "--symbols", "main.fen"], &home)?;
    std::fs::remove_dir_all(&dir)?;
    assert!(!dev.status.success());
    assert_eq!(
        String::from_utf8_lossy(&dev.stderr),
        "error: `--symbols` keeps a release build's symbols, as `fennec build --release --symbols`: a dev build keeps them already\n"
    );
    Ok(())
}

/// On Linux, with the `musl` folder beside `fennec`, a release build is a program on its own: it
/// asks for no loader and no shared library, so it runs in an empty container. Where that folder
/// isn't there, nothing is checked, unless `FENNEC_EXPECT_STATIC` says it has to be.
#[test]
fn a_release_build_on_linux_needs_nothing_from_the_machine() -> std::io::Result<()> {
    let musl = Path::new(env!("CARGO_BIN_EXE_fennec")).with_file_name("musl");
    let here = cfg!(target_os = "linux") && musl.join("self-contained/crt1.o").is_file();
    if std::env::var_os("FENNEC_EXPECT_STATIC").is_some_and(|expected| !expected.is_empty()) {
        assert!(here, "FENNEC_EXPECT_STATIC is set, but there's no `musl` folder at {}", musl.display());
    }
    if !here || !ready() {
        return Ok(());
    }
    let dir = folder("static")?;
    let source = "def main(stdout: Stdout):\n    counts = {word: len(word) for word in \"a fox ran\".split()}\n    total = sum(n * 2 for n in parallel([1, 2, 3]))\n    stdout.print(counts, total)\n";
    std::fs::write(dir.join("main.fen"), source)?;
    let built = crate::executables::fennec_command()
        .args(["build", "--release", "main.fen", "-o", "main"])
        .current_dir(&dir)
        .env("FENNEC_HOME", dir.join("home"))
        .output()?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    // It holds musl's notices, which its license asks to go with every copy.
    let notices =
        crate::executables::fennec_command().args(["notices", "main"]).current_dir(&dir).output()?;
    let notices = String::from_utf8_lossy(&notices.stdout);
    assert!(notices.starts_with("musl libc") && notices.contains("Rich Felker"), "{notices}");
    let program = std::fs::read(dir.join("main"))?;
    // The kinds of segment that ask for a loader and for shared libraries.
    let (interp, dynamic) = (3, 2);
    let kinds = segment_kinds(&program);
    assert!(!kinds.is_empty(), "the program isn't a 64-bit ELF file");
    assert!(!kinds.contains(&interp) && !kinds.contains(&dynamic), "segment kinds {kinds:?}");
    let empty = dir.join("empty");
    std::fs::create_dir_all(&empty)?;
    let ran = Command::new(dir.join("main")).env_clear().current_dir(&empty).output()?;
    std::fs::remove_dir_all(&dir)?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "{\"a\": 1, \"fox\": 3, \"ran\": 3} 12\n");
    Ok(())
}

/// The kind of each segment a little-endian 64-bit ELF file's program header names, or nothing
/// when it isn't one.
fn segment_kinds(elf: &[u8]) -> Vec<u32> {
    let read = |at: usize, size: usize| -> Option<u64> {
        let bytes = elf.get(at..at + size)?;
        Some(bytes.iter().rev().fold(0, |value, byte| value << 8 | u64::from(*byte)))
    };
    let (Some(start), Some(each), Some(count)) = (read(0x20, 8), read(0x36, 2), read(0x38, 2)) else {
        return Vec::new();
    };
    if elf.get(..5) != Some(b"\x7fELF\x02") {
        return Vec::new();
    }
    (0..count)
        .filter_map(|at| read(usize::try_from(start + at * each).ok()?, 4))
        .filter_map(|kind| u32::try_from(kind).ok())
        .collect()
}

#[test]
fn an_edit_recompiles_only_the_function_it_touches() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("edit")?;
    let program = dir.join("edit.fen");
    let source = |line: &str| {
        format!(
            "{line}def big(n: int) -> int:\n    mut total = n\n    for i in range(n):\n        total = total + i * 2 + 1\n        total = total + big_two(i)\n    return total\n\ndef big_two(n: int) -> int:\n    if n > 1: return big_two(n - 1) + 3\n    return n * 3 + 5 + n * 7 + n * 9 + n * 11 + n * 13 + n * 15 + n * 17 + n * 19 + n * 21 + n * 23 + n * 25 + n * 27 + n * 29 + n * 31 + n * 33\n\ndef main(stdout: Stdout):\n    stdout.print(big(3))\n"
        )
    };
    let (path, out) =
        (program.to_string_lossy().into_owned(), dir.join("edit").to_string_lossy().into_owned());
    // What a build printed and, after it, what it said on standard error, where the cache says
    // why it couldn't read or keep something.
    let build = |text: String| -> std::io::Result<String> {
        std::fs::write(&program, text)?;
        let built = fennec(&["build", &path, "-o", &out], &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        Ok(format!("{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr)))
    };
    let said = build(source(""))?;
    assert!(said.contains("compiled 3 of 3"), "{said}");
    let said = build(source("## nothing here\n\n"))?;
    assert!(said.contains("compiled 0 of 3") && said.contains("changed since an earlier build"), "{said}");
    let said = build(source("").replace("n * 33", "n * 34"))?;
    assert!(said.contains("compiled 1 of 3"), "{said}");
    std::fs::remove_dir_all(&dir)
}

/// Whose Fennec folder it is, which decides whether its cache is used, comes from the user this
/// process runs as. It once came from a file made in the temp folder, and a build that couldn't
/// make one, as under heavy load, left the cache unused and compiled everything again. Here the
/// temp folder isn't there at all, and the second build compiles nothing.
#[test]
fn the_cache_is_used_where_no_file_can_be_made_in_the_temp_folder() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("no_temp")?;
    let program = dir.join("no_temp.fen");
    std::fs::write(
        &program,
        "def twice(n: int) -> int:\n    return n * 2\n\ndef main(stdout: Stdout):\n    stdout.print(twice(4))\n",
    )?;
    let (path, out) =
        (program.to_string_lossy().into_owned(), dir.join("no_temp").to_string_lossy().into_owned());
    let build = || -> std::io::Result<String> {
        let built = crate::executables::fennec_command_with_empty_store()
            .args(["build", &path, "-o", &out])
            .env("FENNEC_HOME", &dir)
            .env("TMPDIR", dir.join("not-there"))
            .output_before(FENNEC_DEADLINE)?;
        let said =
            format!("{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
        assert!(built.status.success(), "{said}");
        Ok(said)
    };
    let first = build()?;
    assert!(!first.contains("compiled 0 of"), "{first}");
    let again = build()?;
    assert!(again.contains("compiled 0 of"), "{again}");
    assert!(!again.contains("warning"), "{again}");
    std::fs::remove_dir_all(&dir)
}

/// A line added above everything in a kit's first file, or in the file after it, compiles nothing
/// again: no function's text says where it is among all the files. Each function lifted out of
/// another, here a `parallel` comprehension's body, a generator and the loops over `zip` and
/// `enumerate`, is named by its number in the function it's lifted from, not by where it starts,
/// which a line added above it moved, and every function that names it with it. A failure still
/// says the right line of its file.
#[test]
fn a_line_added_above_a_kit_s_files_compiles_nothing_again() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("lines-above-kit")?;
    std::fs::create_dir_all(dir.join("src"))?;
    std::fs::write(dir.join("kit.toml"), "name = \"lines\"\nversion = \"0.1.0\"\nfennec = \"0.0.1\"\n")?;
    let out = dir.join("lines").to_string_lossy().into_owned();
    let kit = dir.to_string_lossy().into_owned();
    // Builds the kit as `main` and `work` are, runs it, and says how many functions it compiled
    // and the line of `work.fen` it failed at.
    let build = |main: &str, work: &str| -> std::io::Result<(usize, String)> {
        std::fs::write(dir.join("src/main.fen"), main)?;
        std::fs::write(dir.join("src/work.fen"), work)?;
        let built = fennec(&["build", &kit, "-o", &out], &dir)?;
        let said =
            format!("{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
        assert!(built.status.success(), "{said}");
        let ran = Command::new(&out).output_within()?;
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "[2, 4, 6, 8] 30 20 [2, 4]\n", "{said}");
        let failed = String::from_utf8_lossy(&ran.stderr).into_owned();
        let line =
            failed.split("work.fen:").nth(1).and_then(|rest| rest.split(':').next()).unwrap_or_default();
        let compiled = said.split("compiled ").nth(1).and_then(|rest| rest.split(' ').next());
        Ok((compiled.and_then(|count| count.parse().ok()).unwrap_or(usize::MAX), line.to_owned()))
    };
    let line_of = |text: &str| {
        text.lines().position(|line| line.contains("return values[at]")).map_or(0, |at| at + 1).to_string()
    };
    let above = "## a line above everything\n";
    let (compiled, line) = build(LINES_ABOVE_MAIN, LINES_ABOVE_WORK)?;
    assert!(compiled > 5, "the first build compiles everything: {compiled}");
    assert_eq!(line, line_of(LINES_ABOVE_WORK));
    let main = format!("{above}{LINES_ABOVE_MAIN}");
    let (compiled, line) = build(&main, LINES_ABOVE_WORK)?;
    assert_eq!(compiled, 0, "a line added at the top of the first file");
    assert_eq!(line, line_of(LINES_ABOVE_WORK));
    let work = format!("{above}{LINES_ABOVE_WORK}");
    let (compiled, line) = build(&main, &work)?;
    assert_eq!(compiled, 0, "a line added at the top of the second file");
    assert_eq!(line, line_of(&work), "the failure is a line further down its file");
    std::fs::remove_dir_all(&dir)
}

const LINES_ABOVE_MAIN: &str = "import work

def main(stdout: Stdout):
    values = [1, 2, 3, 4]
    stdout.print(work.doubled(values), work.paired(values, second=values), work.numbered(values), work.evens(values))
    stdout.print(work.picked(values, 9))
";

const LINES_ABOVE_WORK: &str = "export def doubled(values: list[int]) -> list[int]:
    return [value * 2 for value in parallel(values)]

export def paired(first: list[int], second: list[int]) -> int:
    mut total = 0
    for one, other in zip(first, second):
        total += one * other
    return total

export def numbered(values: list[int]) -> int:
    mut total = 0
    for at, value in enumerate(values):
        total += at * value
    return total

export def evens(values: list[int]) -> list[int]:
    picked = (value for value in values if value % 2 == 0)
    return [value for value in picked]

export def picked(values: list[int], at: int) -> int:
    return values[at]
";

/// A constant that isn't written out is worked out once. Reading it this often would take minutes
/// if each read worked it out again.
#[test]
fn a_constant_is_worked_out_once() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "def slow() -> int:\n    mut total = 0\n    for i in range(2000000):\n        total += i\n    return total\n\n\
                  SLOW = slow()\n\ndef main(stdout: Stdout):\n    mut seen = 0\n    for i in range(300000):\n        \
                  seen += SLOW + i\n    stdout.print(seen)\n";
    let dir = folder("constant_once")?;
    let program = dir.join("once.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("once"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ours = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(ours.0, "599999744999850000\n");
    Ok(())
}

/// A test that names capabilities gets fakes through LLVM, in a world of its own, whether its body
/// passes failures up or not. A failure of `net`, which is an error with cases, comes back as its
/// case.
#[test]
fn tests_that_take_capabilities_run_through_llvm() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("test_capabilities")?;
    let program = dir.join("fakes.fen");
    std::fs::write(
        &program,
        "\
from std.net import NetError

test \"files are its own\"(fs: Fs):
    assert not fs.exists(\"a\")?
    fs.write_text(\"a\", \"one\")?
    assert fs.read_text(\"a\")? == \"one\"

test \"files are its own, again\"(fs: Fs):
    assert not fs.exists(\"a\")?
    fs.write_text(\"a\", \"two\")?

test \"what it prints is kept\"(stdout: Stdout, clock: Clock):
    stdout.print(\"at\", clock.now().nanos)
    assert stdout.captured() == \"at 0\\n\"

## Connects and hangs up, to see how connecting goes.
def connecting(net: Net, host: str, port: int) fails NetError:
    with net.connect(host, port)? as _:
        pass

test \"a failure comes back as its case\"(net: Net):
    assert connecting(net, host=\"localhost\", port=9001) fails .Refused(host=\"localhost\", port=9001)
",
    )?;
    let path = program.to_string_lossy().into_owned();
    let ran = fennec(&["test", "--all", "--verbose", &path], &dir)?;
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
    assert!(!said.contains("LLVM can't build"), "{said}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A property test runs through LLVM with each input, and one that fails there shrinks what it
/// failed for there too.
#[test]
fn property_tests_run_through_llvm() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("test_properties")?;
    let program = dir.join("properties.fen");
    std::fs::write(
        &program,
        "\
struct Point:
    x: int
    y: float

test \"ints stay small\" for value: int:
    assert value >= -1000 and value <= 1000

test \"points too\" for point: Point, count: int:
    assert point.x <= 1000 and count <= 1000

test \"this one goes too far\" for value: int:
    assert value < 500
",
    )?;
    let path = program.to_string_lossy().into_owned();
    let ran = fennec(&["test", "--all", "--verbose", &path], &dir)?;
    let (out, said) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    assert!(!ran.status.success(), "{said}");
    assert!(!said.contains("LLVM can't build"), "{said}");
    assert!(out.contains("ints stay small (100 inputs)"), "{out}");
    assert!(said.contains("it failed for value = 500"), "{said}");
    assert!(!said.contains("through LLVM and passes"), "{said}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// The build takes what a call gives a function's type parameters from the check, so one worked out
/// inside a union's member, as `T` from a `list[int]` where a `list[T] | int` goes, builds.
#[test]
fn a_type_parameter_in_a_unions_member_is_built() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"
struct Box[T]:
    items: list[T] | int

struct Pair[T]:
    left: T
    right: T

def size[T](items: list[T] | int) -> int:
    if items is int: return items
    return len(items)

def first[T](held: Pair[T] | str, other: T) -> T:
    match held:
        case Pair(left, _): return left
        case _: return other

def called[T](by: ((T) -> int) | int, item: T) -> int:
    if by is int: return by
    return by(item)

def either[T](held: (list[T] | int)?) -> int:
    if held is None: return -1
    return size(held)

def inner[T](items: list[T]) -> int: return size(items) + either(items)

def main(stdout: Stdout):
    some: list[str] | int = ["b"]
    maybe: list[str]? = ["x", "y"]
    stdout.print(Box([1]), Box(["a"]))
    stdout.print(size([1, 2]), size(["a"]), size([None, 2]), size(some))
    stdout.print(first(Pair(1, 2), 3), first(Pair("a", "b"), "c"), first("a", 4.5))
    stdout.print(called((n) => n + 1, 4), called(9, "a"))
    stdout.print(inner([1.5]), either(maybe))
"#;
    let wanted = "Box(items=[1]) Box(items=[\"a\"])\n2 1 2 1\n1 a 4.5\n5 9\n2 2\n";
    prints_holding_nothing("a_unions_type_parameter", source, wanted)
}
