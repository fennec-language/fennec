//! `fennec-fuzz`: fuzzing Fennec with no help from outside, repeatably.
//!
//! ```text
//! fennec-fuzz run [--seed N] [--seconds N] [--inputs N] [--stuck SECONDS] [--found DIR] [target...]
//! fennec-fuzz one <target> <file>
//! fennec-fuzz show [llvm|programs|replay] <file>
//! fennec-fuzz worker <target> <seed> <first input> <input to stop at> <progress file>
//! fennec-fuzz input <target> <seed> <input> <file>
//! fennec-fuzz oracle [--seed N] [--inputs N]
//! ```
//!
//! Inputs run in a worker process, so a crash, a stack overflow or running out of memory can't
//! take the fuzzer down. The worker says which input it's on, and every input comes from the
//! seed and its number, so whatever it was doing can be made again. What's found is cut down to
//! the smallest input that still fails the same way, and kept in `found/<target>/`. The tests
//! run everything kept there, so a failure stays fixed. What a worker writes to standard error is
//! kept too: the first lines each failing input wrote are printed under its failure, and what the
//! kept input wrote is beside it, as `<input>.stderr`, so why it failed is there without running it
//! again.
//!
//! `llvm` and the targets in `targets::NATIVE` build what they run natively, so they need `fennec`
//! beside this program and LLVM's tools. Those that read outside input, `json-rules`, `toml-rules`,
//! `pack`, `csv`, `url`, `http-server`, `http-client`, `postgres`, `router`, `html`, `numbers`,
//! `time` and `base64`, hold what
//! they read to the format's own rules, each in its own module, not only to not crashing. Running with no targets
//! named runs every one but `llvm`, which builds every input twice and runs only when named, and
//! leaves out the other native ones, saying so, where nothing can be built. `programs` runs only
//! when named too: random, well-typed programs built both ways and checked against a reference
//! evaluator written here, which `fennec-fuzz show programs <file>` writes out. `replay` runs only
//! when named as well: tasks and a server's rounds that print and make way, recorded and replayed
//! on several thread counts, which `fennec-fuzz show replay <file>` writes out. `replay-reader`
//! replays one program's recording, changed where each input says, which has to end without a
//! crash, a panic or getting stuck, whatever it's changed to. `fault-writes` runs
//! only when named, with `FENNEC_FAULTED` naming a `fennec` beside a runtime built with the
//! `faults` feature: files written while the runtime fails its work on the disk partway, which
//! `fennec-fuzz show fault-writes <file>` writes out with each run's rules. `fennec-fuzz oracle`
//! runs the first of a run's random programs, 200 unless `--inputs` says, through the oracle
//! alone, and says how many it ran and why it refused the rest, since the builds are held to the
//! oracle only on the programs it runs.
#![expect(clippy::print_stdout, reason = "the fuzzer reports what it finds")]
#![expect(clippy::print_stderr, reason = "the fuzzer reports how it was misused")]

mod base64_rules;
mod csv_rules;
mod edits;
mod engines;
mod fault_writes;
mod generate;
mod html_rules;
mod http_audited;
mod http_client_scripts;
mod http_rules;
mod http_sessions;
mod json_rules;
mod killed_writes;
mod llvm;
mod minimize;
mod mutate;
mod numbers_rules;
mod owned;
mod pack_rules;
mod parked;
mod postgres_rules;
mod programs;
mod replay_reader;
mod replay_rules;
mod router_rules;
mod supervise;
mod targets;
mod time_rules;
mod toml_rules;
mod url_rules;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use supervise::Failure;
use targets::Target;

/// The stack inputs run on, as much as `fennec` itself gives programs.
const STACK_BYTES: usize = 1 << 30;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let code = match args.as_slice() {
        ["one", name, file] => one(name, Path::new(file)),
        ["show", file] => show(Path::new(file), generate::program),
        ["show", "llvm", file] => show(Path::new(file), generate::printing_plainly),
        ["show", "programs", file] => show(Path::new(file), programs::written),
        ["show", "replay", file] => show(Path::new(file), replay_rules::written),
        ["show", "edits", file] => show(Path::new(file), edits::shown),
        ["show", "killed-writes", file] => show(Path::new(file), killed_writes::written),
        ["show", "fault-writes", file] => show(Path::new(file), fault_writes::written),
        ["show", "reader", name] => llvm::reader_source(name).map_or_else(
            || Err(format!("there's no reader for `{name}`; there are {}", llvm::reader_names().join(", "))),
            |source| {
                print!("{source}");
                Ok(ExitCode::SUCCESS)
            },
        ),
        ["worker", name, seed, first, end, progress] => worker(name, seed, (first, end), Path::new(progress)),
        ["input", name, seed, number, file] => input(name, (seed, number), Path::new(file)),
        ["run", rest @ ..] => run(rest),
        ["oracle", rest @ ..] => oracle_share(rest),
        _ => Err("usage: fennec-fuzz run [--seed N] [--seconds N] [--inputs N] [--stuck SECONDS] [--found DIR] [target...]"
            .to_owned()),
    };
    llvm::forget(std::process::id());
    match code {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}

/// The repository's top folder, for inputs to start from.
fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn target_named(name: &str) -> Result<&'static Target, String> {
    targets::find(name).ok_or_else(|| format!("there's no target called `{name}`"))
}

/// Runs a function on a big stack. If it panics, the panic ends the process.
fn on_big_stack(work: impl FnOnce() -> Result<(), String> + Send + 'static) -> ExitCode {
    let worker = std::thread::Builder::new().stack_size(STACK_BYTES).spawn(work);
    match worker.map(std::thread::JoinHandle::join) {
        Ok(Ok(Ok(()))) => ExitCode::SUCCESS,
        Ok(Ok(Err(wrong))) => {
            eprintln!("wrong: {wrong}");
            ExitCode::from(supervise::WRONG)
        }
        _ => ExitCode::from(supervise::PANICKED),
    }
}

/// Runs one input, for cutting a failure down and for keeping it fixed.
fn one(name: &str, file: &Path) -> Result<ExitCode, String> {
    let target = target_named(name)?;
    let input = std::fs::read(file).map_err(|err| format!("{}: {err}", file.display()))?;
    let planted = planted(target);
    Ok(on_big_stack(move || {
        (target.run)(&input)?;
        if planted {
            return Err(format!("the canary planted in `{}` by FENNEC_FUZZ_CANARY", target.name));
        }
        Ok(())
    }))
}

/// Prints the program an input writes, or with `llvm` the `llvm` target's, since
/// that input is only choices.
fn show(file: &Path, written: fn(&[u8]) -> String) -> Result<ExitCode, String> {
    let input = std::fs::read(file).map_err(|err| format!("{}: {err}", file.display()))?;
    print!("{}", written(&input));
    Ok(ExitCode::SUCCESS)
}

/// Writes input `number` of a run with `seed`, as it is before it's cut down, to look at it.
fn input(name: &str, (seed, number): (&str, &str), file: &Path) -> Result<ExitCode, String> {
    let target = target_named(name)?;
    let parsed = |text: &str| text.parse::<u64>().map_err(|_| format!("`{text}` isn't a number"));
    let corpus = target.corpus(&repository());
    let bytes = mutate::input(&corpus, target.tokens, parsed(seed)?, parsed(number)?);
    std::fs::write(file, bytes).map_err(|err| format!("{}: {err}", file.display()))?;
    Ok(ExitCode::SUCCESS)
}

/// Runs the inputs from `first` up to `end`, noting each one's number first.
fn worker(name: &str, seed: &str, (first, end): (&str, &str), progress: &Path) -> Result<ExitCode, String> {
    let target = target_named(name)?;
    let number = |text: &str| text.parse::<u64>().map_err(|_| format!("`{text}` isn't a number"));
    let (seed, first, end) = (number(seed)?, number(first)?, number(end)?);
    let corpus = target.corpus(&repository());
    let mut progress = supervise::Progress::create(progress)?;
    let planted = planted(target);
    Ok(on_big_stack(move || {
        let mut growth = supervise::Growth::new(supervise::MOST_KILOBYTES / 2);
        for number in first..end {
            progress.note(number, targets::tally());
            // What it keeps from each input isn't this one's: another worker goes on from here.
            if number > first && growth.is_past() {
                return Ok(());
            }
            (target.run)(&mutate::input(&corpus, target.tokens, seed, number))?;
            if planted && number == 1 {
                return Err(format!("the canary planted in `{}` by FENNEC_FUZZ_CANARY", target.name));
            }
        }
        // Past the last, so the supervisor counts every one as done.
        progress.note(end, targets::tally());
        Ok(())
    }))
}

/// Whether `FENNEC_FUZZ_CANARY` names `target`, so its run has to find a failure: its input 1
/// fails, and any input run on its own, so cutting it down keeps one. The weekly canaries plant it
/// to show a run that finds a failure goes red and keeps what it found.
fn planted(target: &Target) -> bool {
    std::env::var("FENNEC_FUZZ_CANARY").is_ok_and(|named| named.split(',').any(|name| name == target.name))
}

/// Runs the first programs of a run of `programs` with `--seed`, 200 unless `--inputs` says,
/// through the oracle alone, and says how many it ran and why it refused the rest.
fn oracle_share(args: &[&str]) -> Result<ExitCode, String> {
    let options = options(args)?;
    if let Some(name) = options.names.first() {
        return Err(format!("`oracle` runs only the random programs, and takes no target like `{name}`"));
    }
    let target = &targets::RANDOM_PROGRAMS;
    let corpus = target.corpus(&repository());
    let count = if options.inputs == u64::MAX { 200 } else { options.inputs };
    let inputs = (0..count).map(|number| mutate::input(&corpus, target.tokens, options.seed, number));
    let mut share = programs::oracle_share(inputs);
    println!("{}: {share}", target.name);
    // Writing a program is quick and running it isn't, and this runs few, so it looks far.
    let further = count..count.saturating_mul(50);
    let broken = share.broken.len();
    share.look_for_uncompared(
        further.map(|number| mutate::input(&corpus, target.tokens, options.seed, number)),
    );
    if share.broken.len() > broken {
        println!("{}: with the programs run to look for a form, {share}", target.name);
    }
    // A form only refused programs used: its programs are built and run, but nothing holds what
    // they print to the oracle, and the newest forms are the likeliest to be both wrong and
    // refused. The share's floor counts programs, so it can't see this.
    let uncompared = share.uncompared_forms();
    if uncompared.is_empty() {
        println!(
            "{}: the oracle ran a program with each of the {} forms used",
            target.name,
            share.forms_used()
        );
    } else {
        let said: Vec<String> = uncompared.iter().map(|(form, used)| format!("{form} ({used})")).collect();
        println!(
            "{}: of the {} forms used, the oracle ran no program with {}: {}",
            target.name,
            share.forms_used(),
            uncompared.len(),
            said.join(", ")
        );
    }
    // The oracle stopping, a written program that doesn't check, or a form it ran no program
    // with, fails the count.
    Ok(if share.broken.is_empty() && uncompared.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// What `run` was asked to do.
struct Options {
    seed: u64,
    /// How long each target runs. A run asked for a number of inputs and no time runs them all,
    /// however long the machine takes, so it finds the same thing on a busy machine.
    seconds: Option<u64>,
    inputs: u64,
    /// How much CPU time one input may take before it counts as stuck, in place of each target's
    /// own, with no allowance for a sanitizer.
    stuck: Option<u64>,
    found: PathBuf,
    names: Vec<String>,
}

fn options(args: &[&str]) -> Result<Options, String> {
    let mut options = Options {
        seed: 1,
        seconds: None,
        inputs: u64::MAX,
        stuck: None,
        found: repository().join("crates/fuzz/found"),
        names: Vec::new(),
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("`{arg}` needs a value"));
        match *arg {
            "--seed" => options.seed = value()?.parse().map_err(|_| "--seed needs a number")?,
            "--seconds" => options.seconds = Some(value()?.parse().map_err(|_| "--seconds needs a number")?),
            "--inputs" => options.inputs = value()?.parse().map_err(|_| "--inputs needs a number")?,
            "--stuck" => options.stuck = Some(value()?.parse().map_err(|_| "--stuck needs a number")?),
            "--found" => options.found = PathBuf::from(value()?),
            name => options.names.push(name.to_owned()),
        }
    }
    if options.seconds.is_none() && options.inputs == u64::MAX {
        options.seconds = Some(10);
    }
    Ok(options)
}

/// Fuzzes each target for its share of the time, and fails if anything new turned up.
fn run(args: &[&str]) -> Result<ExitCode, String> {
    let options = options(args)?;
    let everything = targets::TARGETS.iter().chain(std::iter::once(&targets::UTF8));
    let chosen: Vec<&Target> = if options.names.is_empty() {
        let built = llvm::can_build()?;
        if !built {
            println!("{}: left out, since nothing can be built natively here", targets::NATIVE.join(", "));
        }
        everything.filter(|target| built || !targets::NATIVE.contains(&target.name)).collect()
    } else {
        options.names.iter().map(|name| target_named(name)).collect::<Result<_, _>>()?
    };
    let native = |target: &&Target| {
        targets::NAMED.iter().any(|named| named.name == target.name) || targets::NATIVE.contains(&target.name)
    };
    if chosen.iter().any(native) {
        llvm::ready()?;
    }
    // A target that reads its inputs through a Fennec program has that built first. One that can't
    // be, like the `postgres` reader with no `fennec-std-tests` from this build beside `fennec`,
    // is a setup to fix, said once here: each input would fail with it otherwise, and read as a
    // finding.
    let readers = llvm::reader_names();
    for target in &chosen {
        if readers.contains(&target.name) {
            llvm::built_reader(target.name).map_err(|err| format!("{}: {err}", target.name))?;
        }
    }
    let fennec_fuzz = std::env::current_exe().map_err(|err| err.to_string())?;
    let mut found_any = false;
    for target in chosen {
        // Said before it starts, so a run stopped from outside, or ended by a crash of its own,
        // still says which target it was in.
        println!("{}: starting", target.name);
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let stuck = options.stuck.map_or(target.stuck * supervise::SANITIZER_ALLOWANCE, Duration::from_secs);
        let run = supervise::Run { fennec_fuzz: &fennec_fuzz, target, seed: options.seed, stuck };
        let outcome =
            run.until(options.seconds, options.inputs).map_err(|err| format!("{}: {err}", target.name))?;
        let tally = targets::tally_of(target.name)
            .map(|what| format!(", {} {what}", outcome.tally))
            .unwrap_or_default();
        println!("{}: {} inputs, {} failures{tally}", target.name, outcome.inputs, outcome.failures.len());
        for failed in outcome.failures {
            found_any = true;
            println!("{} {}: {}", target.name, failed.failure, how_many(&failed.inputs, outcome.inputs));
            for (&input, said) in failed.inputs.iter().zip(&failed.said) {
                print!("{}", opening(input, said));
            }
            if let Some(&first) = failed.inputs.first() {
                let said = failed.said.first().map(Vec::as_slice).unwrap_or_default();
                keep(&fennec_fuzz, target, &options, (failed.failure, first), said)
                    .map_err(|err| format!("{}: keeping what failed: {err}", target.name))?;
            }
        }
    }
    Ok(if found_any { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

/// How many of the inputs run failed one way, and the first few: `37 of 400 inputs (2, 5, 9, …)`.
fn how_many(failing: &[u64], run: u64) -> String {
    const SHOWN: usize = 8;
    let mut first: Vec<String> = failing.iter().take(SHOWN).map(u64::to_string).collect();
    if failing.len() > SHOWN {
        first.push("…".to_owned());
    }
    format!("{} of {run} inputs ({})", failing.len(), first.join(", "))
}

/// How many of the lines a failing input wrote to standard error are printed under its failure.
const OPENING_LINES: usize = 6;
/// How much of each of those lines is printed.
const OPENING_CHARS: usize = 200;

/// The first lines input `number` wrote to standard error, to print under its failure, each
/// indented: why it failed, which a run once found 48 times without saying.
fn opening(number: u64, said: &[u8]) -> String {
    let text = String::from_utf8_lossy(said);
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    if lines.is_empty() {
        return format!("  input {number} said nothing on standard error\n");
    }
    let mut shown = format!("  input {number} said:\n");
    for line in lines.iter().take(OPENING_LINES) {
        let cut: String = line.chars().take(OPENING_CHARS).collect();
        let more = if line.chars().nth(OPENING_CHARS).is_some() { " ..." } else { "" };
        let _ = writeln!(shown, "    {cut}{more}");
    }
    if let Some(left) = lines.len().checked_sub(OPENING_LINES).filter(|&left| left > 0) {
        let _ = writeln!(shown, "    and {left} more lines");
    }
    shown
}

/// Cuts a failure's input down and keeps it, named by its contents, with what it wrote to
/// standard error beside it, if anything: the cut-down input's own, or where that didn't fail
/// alone, `said`, what the worker wrote around the input that failed.
fn keep(
    fennec_fuzz: &Path,
    target: &Target,
    options: &Options,
    (failure, number): (Failure, u64),
    said: &[u8],
) -> Result<(), String> {
    let corpus = target.corpus(&repository());
    let input = mutate::input(&corpus, target.tokens, options.seed, number);
    let (small, said_alone) = minimize::minimize(fennec_fuzz, target.name, input, failure);
    let folder = options.found.join(target.name);
    std::fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
    let name = fennec_blake3::hash(&small).to_hex();
    let name = name.get(..16).unwrap_or(&name).to_owned();
    let path = folder.join(name);
    std::fs::write(&path, &small).map_err(|err| err.to_string())?;
    println!("{} {failure}: seed {}, input {number}, kept in {}", target.name, options.seed, path.display());
    let said = said_alone.as_deref().unwrap_or(said);
    if said.is_empty() {
        println!("  it said nothing on standard error");
    } else {
        let beside = path.with_extension("stderr");
        std::fs::write(&beside, said).map_err(|err| err.to_string())?;
        println!("  what it said on standard error is in {}", beside.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{how_many, opening};

    /// A failing input's first lines on standard error are printed under it, blank ones left out,
    /// cut short where long, and one that said nothing says so.
    #[test]
    fn a_failing_input_prints_its_first_lines() {
        assert_eq!(opening(3, b""), "  input 3 said nothing on standard error\n");
        assert_eq!(
            opening(3, b"\nwrong: a data race\n\n  at main\n"),
            "  input 3 said:\n    wrong: a data race\n      at main\n"
        );
        let many = (1..=9).map(|line| format!("line {line}")).collect::<Vec<_>>().join("\n");
        let shown = opening(5, many.as_bytes());
        assert!(shown.ends_with("    line 6\n    and 3 more lines\n"), "{shown}");
        let long = "x".repeat(300);
        assert_eq!(opening(5, long.as_bytes()), format!("  input 5 said:\n    {} ...\n", "x".repeat(200)));
    }

    /// A kind of failure says how many inputs failed that way, of how many run, and the first few.
    #[test]
    fn how_many_failed_says_the_count_and_the_first_few() {
        assert_eq!(how_many(&[2], 40), "1 of 40 inputs (2)");
        let many: Vec<u64> = (1..=10).collect();
        assert_eq!(how_many(&many, 400), "10 of 400 inputs (1, 2, 3, 4, 5, 6, 7, 8, …)");
    }
}
