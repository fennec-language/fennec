//! `fennec-bench budgets`: how long the things done on every keystroke and save take on a big
//! kit, against the limits they must stay under. Writing, checking, testing and formatting have
//! to feel instant. Only warm numbers count, with the daemon running and the cache full; cold
//! ones are shown too.
//!
//! An edit's verdict is held to a count of instructions rather than to its time, because the
//! machines CI runs on differ by nearly a factor of two, and a pull request shouldn't fail for
//! landing on a slow one. The limit is what a second means on those machines, so the promise
//! stays one second. Its time is shown too, and warns.
//!
//! A budget that's met fails the run when it's exceeded. One that hasn't been met yet is a
//! warning, since it would fail every pull request; it starts failing runs once `enforced`
//! is set, which happens in the change that meets it. One not met yet that's counted is held
//! meanwhile to no more than it takes today, so it can't get further from its budget.

use std::fmt::Write as _;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use fennec_count::{Counter, Program};
use fennec_lsp::Json;

use crate::report::millis;

/// A limit on how long something may take, warm.
#[derive(Clone, Copy)]
struct Budget {
    name: &'static str,
    limit: Duration,
    enforced: bool,
}

const FORMAT: Budget = Budget { name: "format one file", limit: Duration::from_millis(50), enforced: true };
/// Not met yet: the linter checks all of the standard library before it lints, and that's most of
/// the time it takes.
const LINT: Budget = Budget { name: "lint one file", limit: Duration::from_millis(50), enforced: false };
const CHECK: Budget = Budget { name: "edit to checked", limit: Duration::from_millis(100), enforced: true };
/// After an edit is checked, hovering on a name in the file, which says its type: answered from
/// the files the edit reached, not all of a big kit checked again. It's held to a count of
/// instructions, as an edit is: its time on CI's machines was within a few milliseconds of its limit, so one reading on a
/// slow machine failed runs that changed nothing it does.
const HOVER: Budget = Budget { name: "then a hover", limit: Duration::from_millis(100), enforced: true };
const VERDICT: Budget =
    Budget { name: "edit to verdict, one function", limit: Duration::from_secs(1), enforced: true };
/// How many instructions CI's slower machines run in a second. An old verdict ran 6,658 million of
/// them in between 792 and 988 ms, depending on the machine, so 6.7 billion a second on the slow
/// end. Limits use that, so they mean what they say even on a slow machine.
///
/// A count far under its time's worth is held to about twice what it was when it was pinned
/// instead, so a change that doubles one fails then, rather than growing unseen until it's near
/// the time: what's asked after an edit ran 666 million, checking all of the standard library
/// again, which went unseen until its clock went over 100 ms; it needs 87 million (#2137).
const INSTRUCTIONS_A_SECOND: u64 = 6_700_000_000;

/// What an edit's verdict may run: about twice the 612 million it ran on CI on 2026-11-18, against
/// a second's 6,700 million.
const MOST_VERDICT_INSTRUCTIONS: u64 = 1_250_000_000;

/// After an edit, `fennec run` checks and lints only the files that changed, then compiles the
/// function, links a new executable and starts it. It's counted in every instruction that takes,
/// its own and those of LLVM's tools, the linker and the program, since its time on CI's machines
/// ranges from 315 to 970 ms from one run to the next.
///
/// Met on 2026-11-10: it ran 2,344 million instructions on CI, linked with LLD as an installed
/// Fennec links, against the 3,350 million of half a second.
const EDIT_RUN: Budget =
    Budget { name: "edit to run, one function", limit: Duration::from_millis(500), enforced: true };

/// What an edit's run may run: half a second.
const MOST_EDIT_RUN_INSTRUCTIONS: u64 = INSTRUCTIONS_A_SECOND / 2;

/// Where edit to run should get to, and isn't held to: once changed functions load into a running
/// program, rather than a new executable being linked and started, an edit should show in 50 ms.
const EDIT_RUN_GOAL: Duration = Duration::from_millis(50);

/// Linting a file with thousands of lint errors, each shown with its line. It holds showing them to
/// the same work for each, wherever in the file it points: finding a line by reading the file up
/// to it made that grow with the square of the file. Its count is held to well under twice what it
/// was when that was fixed, which a change that makes it grow that way again goes far past.
const MANY_ERRORS: Budget =
    Budget { name: "lint, 10,000 errors in one file", limit: Duration::from_secs(1), enforced: true };

/// What linting the file of `MANY_ERRORS` may run.
const MOST_MANY_ERRORS_INSTRUCTIONS: u64 = 3_000_000_000;

/// How many functions the file of `MANY_ERRORS` has, each with two lint errors: a local too short
/// to say what it is, and nothing that uses the function.
const ERRORED_FUNCTIONS: usize = 5000;

/// Linting a file with hundreds of needless conversions. Each fix is tried by checking the program
/// with it made, and they're all tried in one check: tried one at a time, a check each, a file of
/// 467 took 49 s (#2315). Its count is held to well under twice what it was when that was fixed,
/// which checking once for each conversion again goes far past.
const MANY_CONVERSIONS: Budget = Budget {
    name: "lint, 500 needless conversions in one file",
    limit: Duration::from_secs(2),
    enforced: true,
};

/// What linting the file of `MANY_CONVERSIONS` may run.
const MOST_MANY_CONVERSIONS_INSTRUCTIONS: u64 = 5_000_000_000;

/// How many functions the file of `MANY_CONVERSIONS` has, each converting an int to an int.
const CONVERTED_FUNCTIONS: usize = 500;

const RUN: Budget =
    Budget { name: "`fennec run` startup", limit: Duration::from_millis(100), enforced: true };

/// What starting an unchanged program may run: about twice the 218 million it ran on CI on
/// 2026-11-18, against 100 ms's 670 million.
const MOST_RUN_INSTRUCTIONS: u64 = 450_000_000;

/// What an edit may cost the language server: half as much again as the 140 million it ran on CI on
/// 2026-12-26, against 100 ms's 670 million. A machine with an older system and Valgrind counts less for
/// the same edit: 102 million on Ubuntu 24.04, where CI has 26.04.
const MOST_CHECK_INSTRUCTIONS: u64 = 210_000_000;

/// What hovering on a name after an edit may cost the language server: about two fifths more than
/// the 172 million it ran on CI on 2026-12-26, against 100 ms's 670 million. Nearly all of it is
/// working out the types of what the file reaches.
const MOST_HOVER_INSTRUCTIONS: u64 = 240_000_000;

/// How many times the work an edit's verdict may be on the big kit, against one a tenth its size.
/// It shouldn't depend on the size of a project at all. Reading and hashing every file does, by
/// a little, and this fails the run if that stops being little.
const MOST_GROWTH: f64 = 1.5;

/// How big a kit to measure on: files, each with this many functions and a test for every tenth.
/// At eight lines a function and three a test, a file is 798 lines, under the 800 that
/// `long-file` allows, so the linter has nothing to say about it.
const FUNCTIONS_PER_FILE: usize = 96;

/// A budget and what was measured against it.
struct Measured {
    budget: Budget,
    warm: Duration,
    cold: Option<Duration>,
    /// What it's held to instead of its time, and what it counted, where that can be counted.
    counted: Option<Counted>,
    /// Where the instructions it counted went, by program, where that's known.
    programs: Vec<(String, u64)>,
}

/// A count of instructions and the most there may be.
#[derive(Clone, Copy)]
struct Counted {
    instructions: u64,
    most: u64,
}

impl Measured {
    fn over(&self) -> bool {
        self.warm > self.budget.limit
    }

    /// Whether this fails the run: an enforced budget that's over, by its count if it has one.
    fn fails(&self) -> bool {
        match self.counted {
            Some(Counted { instructions, most }) => instructions > most,
            None => self.budget.enforced && self.over(),
        }
    }

    fn verdict(&self) -> &'static str {
        match (self.fails(), self.over(), self.budget.enforced) {
            (true, ..) => "**over**",
            (false, false, _) => "met",
            (false, true, true) => "met by its count, over by the clock",
            (false, true, false) if self.counted.is_some() => "over, held to no more than today's count",
            (false, true, false) => "over, not enforced yet",
        }
    }
}

pub(crate) fn run(fennec: &Path, runs: usize, files: usize) -> Result<bool, String> {
    let fennec = std::fs::canonicalize(fennec).map_err(|err| format!("{}: {err}", fennec.display()))?;
    let dir =
        fennec_temp::Temp::at(std::env::temp_dir().join(format!("fennec-budgets-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir);
    let kit =
        Kit::write(&dir, fennec.clone(), files).map_err(|err| format!("couldn't write the kit: {err}"))?;
    let measured = measure(&kit, runs);
    let _ = kit.command(&["daemon", "stop"]).output();
    let _ = std::fs::remove_dir_all(&dir);
    let measured = measured?;
    let small = smaller_verdict(&dir, fennec, runs, files)?;
    let verdict = measured.iter().find(|measured| measured.budget.name == VERDICT.name);
    let growth = verdict.map(|verdict| Growth::between(verdict, &small));
    let lines = format!("{} files, {} functions", files + 1, files * FUNCTIONS_PER_FILE);
    let mut table = table(&measured, &lines);
    if let Some(growth) = growth {
        let _ = writeln!(table, "\n{}", growth.line());
    }
    if let Some(edit_run) = measured.iter().find(|measured| measured.budget.name == EDIT_RUN.name) {
        let _ = writeln!(table, "\n{}", goal_line(edit_run.warm));
        if !edit_run.programs.is_empty() {
            let _ = writeln!(table, "\n{}", programs_line(&edit_run.programs));
        }
    }
    print!("{table}");
    if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        crate::append(Path::new(&summary), &format!("## Instant-feedback budgets\n\n{table}"))
            .map_err(|err| format!("couldn't write the summary: {err}"))?;
    }
    for over in measured.iter().filter(|measured| measured.over() && !measured.fails()) {
        let Budget { name, limit, .. } = over.budget;
        println!("::warning title=Over budget::{name} took {}, over {}", millis(over.warm), millis(limit));
    }
    let grew = growth.is_some_and(|growth| growth.times > MOST_GROWTH);
    if let Some(growth) = growth.filter(|_| grew) {
        println!("::error title=Over budget::{}", growth.line());
    }
    Ok(passes(&measured) && !grew)
}

/// An edit's verdict on a kit a tenth the size of the big one.
fn smaller_verdict(dir: &Path, fennec: PathBuf, runs: usize, files: usize) -> Result<Measured, String> {
    let kit = Kit::write(dir, fennec, (files / 10).max(EDITED_FILE + 1))
        .map_err(|err| format!("couldn't write the kit: {err}"))?;
    kit.timed(&["fmt"])?;
    let verdict = kit.verdict(runs);
    let _ = kit.command(&["daemon", "stop"]).output();
    let _ = std::fs::remove_dir_all(dir);
    verdict
}

/// What growing a project tenfold does to an edit's verdict, which shouldn't depend on the size
/// of the project. It's worked out from counts of instructions where there are any, which the
/// machine doesn't change, and from time where there aren't.
#[derive(Clone, Copy)]
struct Growth {
    times: f64,
    by_count: bool,
}

impl Growth {
    #[expect(clippy::cast_precision_loss, reason = "a ratio doesn't need every digit of a count")]
    fn between(big: &Measured, small: &Measured) -> Growth {
        if let (Some(big), Some(small)) = (big.counted, small.counted) {
            let times = big.instructions as f64 / (small.instructions as f64).max(1.0);
            return Growth { times, by_count: true };
        }
        let times = big.warm.as_secs_f64() / small.warm.as_secs_f64().max(f64::MIN_POSITIVE);
        Growth { times, by_count: false }
    }

    fn line(self) -> String {
        let measure = if self.by_count { "instructions" } else { "time" };
        format!(
            "An edit's verdict takes {:.1} times the {measure} on the big kit as on one a tenth its size; it can take {MOST_GROWTH} times.",
            self.times
        )
    }
}

/// Where an edit's run spends its instructions, program by program.
fn programs_line(programs: &[(String, u64)]) -> String {
    let each: Vec<String> =
        programs.iter().map(|(name, count)| format!("`{name}` {} M", count / 1_000_000)).collect();
    format!("Edit to run's instructions by program: {}.", each.join(", "))
}

/// How far edit to run is from its goal, which nothing fails for.
fn goal_line(warm: Duration) -> String {
    format!(
        "Edit to run's goal, once changed functions load into a running program, is {}; it takes {} (not enforced).",
        millis(EDIT_RUN_GOAL),
        millis(warm)
    )
}

/// Whether every enforced budget is met.
fn passes(measured: &[Measured]) -> bool {
    !measured.iter().any(Measured::fails)
}

fn table(measured: &[Measured], size: &str) -> String {
    let mut table = format!("On a kit of {size}.\n\n| | limit | warm | cold | |\n|---|---:|---:|---:|---|\n");
    for measured in measured {
        let cold = measured.cold.map_or_else(String::new, millis);
        let Budget { name, limit, .. } = measured.budget;
        let (limit, warm, verdict) = (millis(limit), millis(measured.warm), measured.verdict());
        let counted = measured.counted.map_or_else(String::new, |Counted { instructions, most }| {
            format!("{} of at most {} M instructions: ", instructions / 1_000_000, most / 1_000_000)
        });
        let _ = writeln!(table, "| {name} | {limit} | {warm} | {cold} | {counted}{verdict} |");
    }
    table
}

fn measure(kit: &Kit, runs: usize) -> Result<Vec<Measured>, String> {
    kit.timed(&["fmt"])?;
    let (check_warm, check_cold, hover) = edit_to_checked(kit, runs)?;
    let counted = kit.counted_edit();
    let check =
        Measured { budget: CHECK, warm: check_warm, cold: Some(check_cold), counted, programs: Vec::new() };
    let counted = kit.counted_hover();
    let hover = Measured { budget: HOVER, warm: hover, cold: None, counted, programs: Vec::new() };
    let mut measured = vec![check, hover, kit.format(runs)?, kit.lint(runs)?];
    measured.push(kit.verdict(runs)?);
    let mut run = kit.repeated(RUN, &["run"], runs)?;
    run.counted = kit.counted_run(&["run"], MOST_RUN_INSTRUCTIONS)?;
    measured.push(run);
    measured.push(kit.edit_to_run(runs)?);
    measured.push(kit.many_errors(runs)?);
    measured.push(kit.many_conversions(runs)?);
    Ok(measured)
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times.get(times.len() / 2).copied().unwrap_or_default()
}

/// A big kit on disk, with a Fennec folder of its own.
struct Kit {
    dir: PathBuf,
    fennec: PathBuf,
}

/// The file edits are made to, and the line in it that changes: in its first function, which
/// `main` calls and a test runs.
const EDITED: &str = "src/m3.fen";
const EDITED_FILE: usize = 3;
const EDITED_LINE: &str = "    bigger = number + 288\n";

/// The edited line, as the `edit`th edit leaves it.
fn edited_line(edit: usize) -> String {
    format!("    bigger = number + 288 + {edit}\n")
}

/// A function that checks and runs natively, and that nothing else depends on. The kit has nothing
/// for the linter to say, as a kit someone works on wouldn't: its functions are exported, so one
/// nothing in it calls is still used, and documented, as what's exported must be.
fn function(number: usize) -> String {
    format!(
        "## Step {number} of the kit.\nexport def step_{number}(number: int) -> int:\n    \
         bigger = number + {number}\n    if bigger > 100:\n        return bigger - 1\n    \
         doubled = bigger * 2\n    return doubled + 1\n\n"
    )
}

impl Kit {
    fn write(dir: &Path, fennec: PathBuf, files: usize) -> std::io::Result<Kit> {
        std::fs::create_dir_all(dir.join("src"))?;
        let manifest =
            format!("name = \"big\"\nversion = \"0.1.0\"\nfennec = \"{}\"\n", env!("CARGO_PKG_VERSION"));
        std::fs::write(dir.join("kit.toml"), manifest)?;
        let mut imports: Vec<String> = Vec::new();
        for file in 0..files {
            let first = file * FUNCTIONS_PER_FILE;
            let mut text = String::new();
            for number in first..first + FUNCTIONS_PER_FILE {
                text.push_str(&function(number));
            }
            for number in (first..first + FUNCTIONS_PER_FILE).step_by(10) {
                let _ = write!(text, "test \"step {number}\":\n    assert step_{number}(1) > 0\n\n");
            }
            std::fs::write(dir.join(format!("src/m{file}.fen")), text)?;
            imports.push(format!("from m{file} import step_{first}\n"));
        }
        imports.sort();
        // `main` calls the first function of each file, through a function for every ten files, so
        // no function is longer than the linter allows.
        let mut main = imports.concat();
        let totals: Vec<String> = (0..files.div_ceil(10)).map(|total| format!("total_{total}()")).collect();
        for (total, chunk) in (0..files).collect::<Vec<_>>().chunks(10).enumerate() {
            let calls: Vec<String> =
                chunk.iter().map(|file| format!("step_{}(1)", file * FUNCTIONS_PER_FILE)).collect();
            let _ = write!(main, "\ndef total_{total}() -> int:\n    return {}\n", calls.join(" + "));
        }
        let _ = write!(main, "\ndef main(stdout: Stdout):\n    stdout.print({})\n", totals.join(" + "));
        std::fs::write(dir.join("src/main.fen"), main)?;
        Ok(Kit { dir: dir.to_path_buf(), fennec })
    }

    /// `fennec` in this kit, with the environment of a person's machine rather than CI's.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.fennec);
        command.args(args);
        self.set_up(&mut command);
        command
    }

    fn set_up(&self, command: &mut Command) {
        command
            .current_dir(&self.dir)
            .env("FENNEC_HOME", self.dir.join("home"))
            .env_remove("CI")
            .env_remove("FENNEC_NO_CACHE")
            .env_remove("FENNEC_NO_DAEMON")
            // A daemon of its own, which may start though its Fennec folder is in the temp folder,
            // and is stopped when the budgets are measured.
            .env("FENNEC_DAEMONS", self.dir.join("noted-daemons"));
    }

    /// How long a command takes, and what it prints. It has to succeed.
    fn timed(&self, args: &[&str]) -> Result<(Duration, String), String> {
        let start = Instant::now();
        let output = self.command(args).output().map_err(|err| format!("couldn't run fennec: {err}"))?;
        let took = start.elapsed();
        if !output.status.success() {
            let why = String::from_utf8_lossy(&output.stderr);
            return Err(format!("`fennec {}` failed:\n{why}", args.join(" ")));
        }
        Ok((took, String::from_utf8_lossy(&output.stdout).into_owned()))
    }

    /// The median of running a command `runs` times, after a first run that fills the cache.
    fn repeated(&self, budget: Budget, args: &[&str], runs: usize) -> Result<Measured, String> {
        let (cold, _) = self.timed(args)?;
        let mut times = Vec::with_capacity(runs);
        for _ in 0..runs {
            times.push(self.timed(args)?.0);
        }
        Ok(Measured { budget, warm: median(times), cold: Some(cold), counted: None, programs: Vec::new() })
    }

    fn format(&self, runs: usize) -> Result<Measured, String> {
        let mut measured = self.repeated(FORMAT, &["fmt", "--check", EDITED], runs)?;
        measured.cold = None;
        Ok(measured)
    }

    /// Linting the edited file, which has to find nothing: a kit someone works on is kept
    /// lint-clean, and every lint found is work the other budgets would pay for too.
    fn lint(&self, runs: usize) -> Result<Measured, String> {
        let linted = || -> Result<Duration, String> {
            let start = Instant::now();
            let output = self
                .command(&["lint", EDITED])
                .output()
                .map_err(|err| format!("couldn't run fennec: {err}"))?;
            let took = start.elapsed();
            if !output.status.success() {
                return Err(format!(
                    "`fennec lint {EDITED}` should find nothing in the kit, but:\n{}{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            Ok(took)
        };
        let cold = linted()?;
        let times = (0..runs).map(|_| linted()).collect::<Result<Vec<_>, _>>()?;
        Ok(Measured {
            budget: LINT,
            warm: median(times),
            cold: Some(cold),
            counted: None,
            programs: Vec::new(),
        })
    }

    /// From changing a function `main` calls to `fennec run --no-test` having run the program
    /// with the change, each time: what the build cache has to make quick.
    fn edit_to_run(&self, runs: usize) -> Result<Measured, String> {
        let path = self.dir.join(EDITED);
        let original = std::fs::read_to_string(&path).map_err(|err| err.to_string())?;
        let (_, before) = self.timed(&["run", "--no-test"])?;
        let mut times = Vec::with_capacity(runs + 1);
        for run in 0..=runs {
            let edited = original.replace(EDITED_LINE, &edited_line(2000 + run));
            std::fs::write(&path, edited).map_err(|err| err.to_string())?;
            let (took, printed) = self.timed(&["run", "--no-test"])?;
            if printed == before {
                return Err(format!(
                    "an edit to a function `main` calls should change what it prints, but it printed {printed}"
                ));
            }
            times.push(took);
        }
        let edited = original.replace(EDITED_LINE, &edited_line(2000 + runs + 1));
        std::fs::write(&path, edited).map_err(|err| err.to_string())?;
        let counted = self.counted_run(&["run", "--no-test"], MOST_EDIT_RUN_INSTRUCTIONS);
        let programs = fennec_count::counted_programs(&self.dir.join("counting"));
        std::fs::write(&path, original).map_err(|err| err.to_string())?;
        let cold = times.remove(0);
        Ok(Measured { budget: EDIT_RUN, warm: median(times), cold: Some(cold), counted: counted?, programs })
    }

    /// From changing one function to `fennec test` having a pass or fail, each time, which must
    /// run exactly one test.
    fn verdict(&self, runs: usize) -> Result<Measured, String> {
        let path = self.dir.join(EDITED);
        let original = std::fs::read_to_string(&path).map_err(|err| err.to_string())?;
        let (cold, _) = self.timed(&["test"])?;
        let mut times = Vec::with_capacity(runs);
        for run in 1..=runs {
            let edited = original.replace(EDITED_LINE, &edited_line(run));
            std::fs::write(&path, edited).map_err(|err| err.to_string())?;
            let (took, printed) = self.timed(&["test"])?;
            if !ran_one_test(&printed) {
                return Err(format!("an edit to one function should run one test, but:\n{printed}"));
            }
            times.push(took);
        }
        let edited = original.replace(EDITED_LINE, &edited_line(1000));
        std::fs::write(&path, edited).map_err(|err| err.to_string())?;
        let counted = self.counted(&["test"], MOST_VERDICT_INSTRUCTIONS);
        std::fs::write(&path, original).map_err(|err| err.to_string())?;
        Ok(Measured { budget: VERDICT, warm: median(times), cold: Some(cold), counted, programs: Vec::new() })
    }
}

impl Kit {
    /// `fennec lint` on a file of its own with thousands of lint errors, which it shows, so it exits
    /// with 1.
    fn many_errors(&self, runs: usize) -> Result<Measured, String> {
        let mut text = String::new();
        for number in 0..ERRORED_FUNCTIONS {
            let _ = write!(text, "def short_{number}() -> int:\n    qz = {number}\n    return qz\n\n");
        }
        let errors = |said: &str| said.lines().filter(|line| line.starts_with("error: ")).count();
        let expected = Expected { at_least: 2 * ERRORED_FUNCTIONS, what: "errors", count: &errors };
        self.linted_file(runs, (MANY_ERRORS, MOST_MANY_ERRORS_INSTRUCTIONS), ("many.fen", &text), &expected)
    }

    /// `fennec lint` on a file of its own with hundreds of needless conversions, which it finds
    /// trying every fix in one check.
    fn many_conversions(&self, runs: usize) -> Result<Measured, String> {
        let mut text = String::new();
        for number in 0..CONVERTED_FUNCTIONS {
            let _ =
                write!(text, "def kept_{number}(count: int) -> int:\n    return int(count) + {number}\n\n");
        }
        let found = |said: &str| said.lines().filter(|line| line.contains("this is an int already")).count();
        let expected =
            Expected { at_least: CONVERTED_FUNCTIONS, what: "needless conversions", count: &found };
        let budget = (MANY_CONVERSIONS, MOST_MANY_CONVERSIONS_INSTRUCTIONS);
        self.linted_file(runs, budget, ("conversions.fen", &text), &expected)
    }

    /// `fennec lint` on a file of its own, `text`, which it should find lint errors in and so exit
    /// with 1: at least as many as `expected` says, by what it counts in what's shown.
    fn linted_file(
        &self,
        runs: usize,
        (budget, most): (Budget, u64),
        (name, text): (&str, &str),
        expected: &Expected<'_>,
    ) -> Result<Measured, String> {
        let folder = self.dir.join("errors");
        std::fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
        let file = folder.join(name);
        std::fs::write(&file, text).map_err(|err| err.to_string())?;
        let path = file.to_string_lossy().into_owned();
        let linted = || -> Result<(Duration, String), String> {
            let start = Instant::now();
            let output = self
                .command(&["lint", &path])
                .output()
                .map_err(|err| format!("couldn't run fennec: {err}"))?;
            let took = start.elapsed();
            match output.status.code() {
                Some(1) => Ok((took, String::from_utf8_lossy(&output.stderr).into_owned())),
                _ => Err(format!(
                    "`fennec lint` on {path} should find its errors:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                )),
            }
        };
        let (cold, said) = linted()?;
        let found = (expected.count)(&said);
        if found < expected.at_least {
            let (at_least, what) = (expected.at_least, expected.what);
            return Err(format!("`fennec lint` should show {at_least} {what}, but showed {found}"));
        }
        let times = (0..runs).map(|_| linted().map(|(took, _)| took)).collect::<Result<Vec<_>, _>>()?;
        let counting = self.dir.join("counting");
        std::fs::create_dir_all(&counting).map_err(|err| err.to_string())?;
        let counted = Counter::find(&counting).and_then(|counter| {
            let program = Program {
                command: self.fennec.clone(),
                args: vec!["lint".to_owned(), path.clone()],
                stdin: None,
            };
            counter.count_exiting(&program, 1, |command| self.set_up(command))
        });
        let counted = counted.map(|instructions| Counted { instructions, most });
        Ok(Measured { budget, warm: median(times), cold: Some(cold), counted, programs: Vec::new() })
    }
}

/// What a lint of a file of its own should show: at least `at_least` of `what`, by what `count`
/// counts in what it said.
struct Expected<'a> {
    at_least: usize,
    what: &'a str,
    count: &'a dyn Fn(&str) -> usize,
}

/// Whether `fennec test` says it ran exactly one test and left the rest unchanged.
fn ran_one_test(printed: &str) -> bool {
    printed.contains("(1 run,")
}

impl Kit {
    /// How many instructions a command runs, against the most it may, where they can be counted.
    fn counted(&self, args: &[&str], most: u64) -> Option<Counted> {
        let folder = self.dir.join("counting");
        std::fs::create_dir_all(&folder).ok()?;
        let counter = Counter::find(&folder)?;
        let args = args.iter().map(|arg| (*arg).to_owned()).collect();
        let program = Program { command: self.fennec.clone(), args, stdin: None };
        let instructions = counter.count_set_up(&program, |command| self.set_up(command))?;
        Some(Counted { instructions, most })
    }
}

impl Kit {
    /// How many instructions a `fennec run` runs, with every program it starts, against the most
    /// it may. It waits for the program rather than becoming it, so what it did first is counted
    /// too. None where they can't be counted, and an error where they should be and weren't, so
    /// the budget never falls back to the clock on a machine that counts.
    fn counted_run(&self, args: &[&str], most: u64) -> Result<Option<Counted>, String> {
        let folder = self.dir.join("counting");
        std::fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
        let Some(counter) = Counter::find(&folder).filter(Counter::counts_every_process) else {
            return Ok(None);
        };
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let program = Program { command: self.fennec.clone(), args: args.clone(), stdin: None };
        let instructions = counter.count_every_process(&program, &folder, |command| {
            self.set_up(command);
            command.env("FENNEC_RUN_WAITS", "1");
        });
        let instructions = instructions
            .ok_or_else(|| format!("couldn't count the instructions of `fennec {}`", args.join(" ")))?;
        Ok(Some(Counted { instructions, most }))
    }
}

impl Kit {
    /// How many instructions one edit costs a language server of its own, where they can be
    /// counted: a session with an edit, less the same session without it.
    fn counted_edit(&self) -> Option<Counted> {
        let without = self.counted_session("without an edit", 1, false)?;
        let with = self.counted_session("with an edit", 2, false)?;
        Some(Counted { instructions: with.saturating_sub(without), most: MOST_CHECK_INSTRUCTIONS })
    }

    /// How many instructions hovering on a name after an edit costs a language server of its
    /// own, where they can be counted: a session that asks after its edit, less the same session
    /// that doesn't.
    fn counted_hover(&self) -> Option<Counted> {
        let without = self.counted_session("without a hover", 1, false)?;
        let with = self.counted_session("with a hover", 1, true)?;
        Some(Counted { instructions: with.saturating_sub(without), most: MOST_HOVER_INSTRUCTIONS })
    }

    /// How many instructions a language server of its own runs for a session of `edits` edits to
    /// the edited file, each followed by hovering on a name if `hovers`.
    fn counted_session(&self, name: &str, edits: usize, hovers: bool) -> Option<u64> {
        let path = std::fs::canonicalize(self.dir.join(EDITED)).ok()?;
        let uri = fennec_lsp::uri_of(&path);
        let text = std::fs::read_to_string(&path).ok()?;
        let folder = self.dir.join("counting");
        std::fs::create_dir_all(&folder).ok()?;
        let counter = Counter::find(&folder)?;
        let script = folder.join(name);
        std::fs::write(&script, session_script(&uri, &text, edits, hovers).ok()?).ok()?;
        let program =
            Program { command: self.fennec.clone(), args: vec!["lsp".to_owned()], stdin: Some(script) };
        counter.count_set_up(&program, |command| {
            self.set_up(command);
            command.env("FENNEC_NO_DAEMON", "1");
        })
    }
}

/// Asking what `number` in the edited line is, which takes its type.
fn hover_request(uri: &str, text: &str, id: usize) -> Json {
    let line =
        text.get(..text.find(EDITED_LINE).unwrap_or(0)).map_or(0, |before| before.matches('\n').count());
    // At `number`.
    let place = Json::object([("line", Json::number(line)), ("character", Json::number(13))]);
    let document = Json::object([("uri", Json::string(uri))]);
    let params = Json::object([("textDocument", document), ("position", place)]);
    Json::object([
        ("id", Json::number(id)),
        ("method", Json::string("textDocument/hover")),
        ("params", params),
    ])
}

/// The first number a counted session asks the server to settle by, past those of its hovers.
const SETTLED: usize = 200;

/// What an editor sends a language server: opening a document, then `edits` edits to it, each
/// followed by hovering on a name in it if `hovers`. The server is asked to settle after each,
/// so each session does the same work every time: it skips a change that the next one replaces, and
/// puts off lints while messages wait, so what a session did depended on how soon it read them.
fn session_script(uri: &str, text: &str, edits: usize, hovers: bool) -> std::io::Result<Vec<u8>> {
    let mut script = Vec::new();
    let document = Json::object([
        ("uri", Json::string(uri)),
        ("languageId", Json::string("fennec")),
        ("version", Json::number(1)),
        ("text", Json::string(text)),
    ]);
    let open = Json::object([("textDocument", document)]);
    let message =
        |method: &str, params: Json| Json::object([("method", Json::string(method)), ("params", params)]);
    let settled =
        |id: usize| Json::object([("id", Json::number(id)), ("method", Json::string("fennec/settled"))]);
    fennec_lsp::write(&mut script, &message("textDocument/didOpen", open))?;
    fennec_lsp::write(&mut script, &settled(SETTLED))?;
    for edit in 1..=edits {
        let edited = text.replace(EDITED_LINE, &edited_line(edit));
        let document = Json::object([("uri", Json::string(uri)), ("version", Json::number(edit + 1))]);
        let changes = Json::Array(vec![Json::object([("text", Json::string(edited))])]);
        let params = Json::object([("textDocument", document), ("contentChanges", changes)]);
        fennec_lsp::write(&mut script, &message("textDocument/didChange", params))?;
        if hovers {
            fennec_lsp::write(&mut script, &hover_request(uri, text, 100 + edit))?;
        }
        fennec_lsp::write(&mut script, &settled(SETTLED + edit))?;
    }
    let shutdown = Json::object([("id", Json::number(1)), ("method", Json::string("shutdown"))]);
    fennec_lsp::write(&mut script, &shutdown)?;
    fennec_lsp::write(&mut script, &Json::object([("method", Json::string("exit"))]))?;
    Ok(script)
}

/// A language server session, which is how an edit gets checked.
struct Editor {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Editor {
    fn send(&mut self, message: &Json) -> Result<(), String> {
        fennec_lsp::write(&mut self.input, message).map_err(|err| err.to_string())
    }

    /// Sends a request, and waits for its answer.
    fn answered(&mut self, request: &Json) -> Result<Duration, String> {
        let id = request.get("id").ok_or("a request has an id")?.clone();
        let start = Instant::now();
        self.send(request)?;
        loop {
            let message = fennec_lsp::read(&mut self.output).map_err(|err| err.to_string())?;
            let message = message.ok_or("the language server stopped")?;
            if message.get("id") == Some(&id) {
                return Ok(start.elapsed());
            }
        }
    }

    /// Sends a notification, then waits until the server has finished with it: `fennec/settled`
    /// is answered once everything it asked for is published, lints and costs too.
    fn settled(&mut self, method: &str, params: Json) -> Result<Duration, String> {
        let start = Instant::now();
        self.send(&Json::object([("method", Json::string(method)), ("params", params)]))?;
        self.send(&Json::object([("id", Json::number(1)), ("method", Json::string("fennec/settled"))]))?;
        loop {
            let message = fennec_lsp::read(&mut self.output).map_err(|err| err.to_string())?;
            let message = message.ok_or("the language server stopped")?;
            if message.get("id").is_some() {
                return Ok(start.elapsed());
            }
        }
    }
}

/// From sending a document's new text to having all of the program's diagnostics, warm and
/// cold, and then from asking where a name in the edited line is declared to the answer.
fn edit_to_checked(kit: &Kit, runs: usize) -> Result<(Duration, Duration, Duration), String> {
    let mut child = kit
        .command(&["lsp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("couldn't start the language server: {err}"))?;
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("the language server has no pipes".to_owned());
    };
    let mut editor = Editor { child, input, output: BufReader::new(output) };
    let path = std::fs::canonicalize(kit.dir.join(EDITED)).map_err(|err| err.to_string())?;
    let uri = fennec_lsp::uri_of(&path);
    let text = std::fs::read_to_string(&path).map_err(|err| err.to_string())?;
    let document = Json::object([
        ("uri", Json::string(uri.as_str())),
        ("languageId", Json::string("fennec")),
        ("version", Json::number(1)),
        ("text", Json::string(text.as_str())),
    ]);
    let cold = editor.settled("textDocument/didOpen", Json::object([("textDocument", document)]))?;
    let mut times = Vec::with_capacity(runs);
    let mut hovers = Vec::with_capacity(runs);
    for run in 1..=runs {
        let edited = text.replace(EDITED_LINE, &edited_line(run));
        let document =
            Json::object([("uri", Json::string(uri.as_str())), ("version", Json::number(run + 1))]);
        let changes = Json::Array(vec![Json::object([("text", Json::string(edited))])]);
        let params = Json::object([("textDocument", document), ("contentChanges", changes)]);
        times.push(editor.settled("textDocument/didChange", params)?);
        hovers.push(editor.answered(&hover_request(&uri, &text, 100 + run))?);
    }
    editor.send(&Json::object([("id", Json::number(2)), ("method", Json::string("shutdown"))]))?;
    editor.send(&Json::object([("method", Json::string("exit"))]))?;
    drop(editor.input);
    let _ = editor.child.wait();
    Ok((median(times), cold, median(hovers)))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Budget, Measured, median, passes, table};

    fn measured(enforced: bool, warm: u64) -> Measured {
        let budget = Budget { name: "this", limit: Duration::from_millis(100), enforced };
        Measured {
            budget,
            warm: Duration::from_millis(warm),
            cold: None,
            counted: None,
            programs: Vec::new(),
        }
    }

    #[test]
    fn only_an_enforced_budget_fails_the_run() {
        assert!(passes(&[measured(true, 100), measured(false, 900)]));
        assert!(!passes(&[measured(true, 101), measured(false, 1)]));
    }

    #[test]
    fn the_table_says_where_each_budget_stands() {
        let table = table(&[measured(true, 1), measured(true, 200), measured(false, 200)], "a size");
        assert!(table.contains("| met |") && table.contains("| **over** |"), "{table}");
        assert!(table.contains("| over, not enforced yet |"), "{table}");
    }

    #[test]
    fn growth_goes_by_counts_when_both_runs_have_them() {
        let counted = |warm, instructions| Measured {
            counted: Some(super::Counted { instructions, most: 100 }),
            ..measured(true, warm)
        };
        let growth = super::Growth::between(&counted(900, 150), &counted(1, 100));
        assert!((growth.times - 1.5).abs() < 1e-9 && growth.by_count);
        assert!(growth.line().contains("1.5 times the instructions"), "{}", growth.line());
        let growth = super::Growth::between(&measured(true, 300), &measured(true, 100));
        assert!((growth.times - 3.0).abs() < 1e-9 && !growth.by_count);
        assert!(growth.line().contains("3.0 times the time"), "{}", growth.line());
    }

    #[test]
    fn one_edit_should_run_one_test() {
        assert!(super::ran_one_test("10 passed, 0 failed (1 run, 9 unchanged)\n"));
        assert!(!super::ran_one_test("10 passed, 0 failed (2 run, 8 unchanged)\n"));
        assert!(!super::ran_one_test("10 passed, 0 failed\n"));
    }

    #[test]
    fn a_count_decides_rather_than_the_clock_when_theres_a_count() {
        let counted = |warm, instructions| Measured {
            counted: Some(super::Counted { instructions, most: 100 }),
            ..measured(true, warm)
        };
        assert!(passes(&[counted(900, 100)]), "a slow machine doesn't fail it");
        assert!(!passes(&[counted(1, 101)]), "a fast machine doesn't hide it");
        let table = table(&[counted(900, 100), counted(1, 101)], "a size");
        assert!(table.contains("met by its count, over by the clock"), "{table}");
        assert!(table.contains("**over**"), "{table}");
    }

    #[test]
    fn the_edited_line_is_in_a_function_main_calls_and_a_test_runs() {
        let dir = fennec_temp::Temp::at(
            std::env::temp_dir().join(format!("fennec-budgets-kit-{}", std::process::id())),
        );
        let kit = super::Kit::write(&dir, "fennec".into(), super::EDITED_FILE + 1).unwrap();
        let read = |file: &str| std::fs::read_to_string(kit.dir.join(file)).unwrap();
        let edited = super::EDITED_FILE * super::FUNCTIONS_PER_FILE;
        let text = read(super::EDITED);
        assert!(text.contains(&format!("def step_{edited}(number: int) -> int:\n{}", super::EDITED_LINE)));
        assert!(text.contains(&format!("assert step_{edited}(1)")), "a test runs it");
        assert!(read("src/main.fen").contains(&format!("step_{edited}(1)")), "main calls it");
        // Under the 800 lines `long-file` allows.
        assert!(text.lines().count() <= 800, "{} lines", text.lines().count());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_script_is_framed_messages_ending_in_exit() {
        let script = super::session_script("file:///a.fen", super::EDITED_LINE, 2, false).unwrap();
        let text = String::from_utf8_lossy(&script);
        assert_eq!(text.matches("Content-Length").count(), 8, "{text}");
        assert!(
            text.contains("didOpen") && text.contains("288 + 2") && text.ends_with("{\"method\":\"exit\"}"),
            "{text}"
        );
        assert!(!text.contains("hover"), "{text}");
        let settled: Vec<usize> = text.match_indices("fennec/settled").map(|(at, _)| at).collect();
        let edited: Vec<usize> = text.match_indices("didChange").map(|(at, _)| at).collect();
        assert_eq!(settled.len(), 3, "{text}");
        assert!(
            settled.iter().zip(&edited).all(|(settle, edit)| settle < edit),
            "one before each edit: {text}"
        );
        assert!(settled.last() > edited.last(), "one after the last: {text}");
    }

    #[test]
    fn a_session_that_hovers_asks_after_each_edit() {
        let script = super::session_script("file:///a.fen", super::EDITED_LINE, 2, true).unwrap();
        let text = String::from_utf8_lossy(&script);
        assert_eq!(text.matches("Content-Length").count(), 10, "{text}");
        let asked: Vec<usize> = text.match_indices("textDocument/hover").map(|(at, _)| at).collect();
        let edited: Vec<usize> = text.match_indices("didChange").map(|(at, _)| at).collect();
        assert_eq!(asked.len(), 2, "{text}");
        assert!(edited.iter().zip(&asked).all(|(edit, ask)| edit < ask), "each after its edit: {text}");
        assert!(text.contains("\"id\":101") && text.contains("\"id\":102"), "{text}");
    }

    #[test]
    fn a_budget_not_met_yet_with_a_count_is_held_to_that_count() {
        let held = |instructions| Measured {
            counted: Some(super::Counted { instructions, most: 100 }),
            ..measured(false, 900)
        };
        assert!(passes(&[held(100)]), "no more than the count passes, over the clock or not");
        assert!(!passes(&[held(101)]), "more than the count fails, though it isn't enforced");
        let table = table(&[held(100)], "a size");
        assert!(table.contains("over, held to no more than today's count"), "{table}");
    }

    #[test]
    fn edit_to_runs_goal_is_shown_and_not_held_to() {
        let line = super::goal_line(Duration::from_millis(340));
        assert!(
            line.contains("50.0 ms") && line.contains("340.0 ms") && line.contains("not enforced"),
            "{line}"
        );
    }

    #[test]
    fn edit_to_runs_instructions_are_shown_by_program() {
        let line =
            super::programs_line(&[("llc".to_owned(), 3_000_000_000), ("fennec".to_owned(), 900_000_000)]);
        assert_eq!(line, "Edit to run's instructions by program: `llc` 3000 M, `fennec` 900 M.");
    }

    #[test]
    fn the_median_is_the_middle_time() {
        let times = [5, 1, 3].map(Duration::from_millis).to_vec();
        assert_eq!(median(times), Duration::from_millis(3));
    }
}
