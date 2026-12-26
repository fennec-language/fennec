//! The `fennec` command.

/// What `fennec` allocates through, programs it runs included, counted, so the build daemon knows
/// what it holds (`kept::fit_budget`).
#[global_allocator]
static ALLOCATOR: cap::Cap<mimalloc::MiMalloc> = cap::Cap::new(mimalloc::MiMalloc, usize::MAX);

/// How many bytes this process holds allocated now. Only the build daemon, which is unix's alone,
/// asks.
#[cfg(unix)]
pub(crate) fn held_bytes() -> usize {
    ALLOCATOR.allocated()
}

mod aot;
mod bench;
mod built;
mod changes;
mod child;
mod copies;
mod copy_rule;
mod daemon;
mod dependencies;
mod fallbacks;
mod fix;
mod fmt;
mod held;
mod image;
mod kept;
mod lint;
mod llvm_tests;
mod lsp;
mod notices;
mod parsed;
mod report;
mod run;
mod test;
mod test_inputs;
mod toolchain;
mod trace;
mod upkeep;
mod verdict;

/// A path in Fennec's `work` folder for this command's own scratch work, named so that nothing
/// else can have it (`fennec_daemon::own_temp_in`).
pub(crate) fn own_temp(what: &str) -> std::path::PathBuf {
    fennec_daemon::own_temp_in(&fennec_build::work_folder(), what)
}

use fennec_daemon::{eprint, eprintln, print, println};
use std::process::ExitCode;

/// Which of std's names a command lets a program import.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StdNames {
    /// What std exports, for the `fennec` command.
    Exported,
    /// Its private names too, for `fennec-std-tests`, the repository's test build of the command,
    /// which tests std's private parts from outside std. It works alone, with no build daemon and
    /// no cache, so nothing it checks or builds is ever taken up by `fennec`.
    PrivateToo,
}

/// Set for `StdNames::PrivateToo`: the command works alone, with no daemon and no cache.
static ALONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether nothing is kept in the cache or read from it: with `FENNEC_NO_CACHE` set, or for
/// `fennec-std-tests`.
pub(crate) fn no_cache() -> bool {
    std::env::var_os("FENNEC_NO_CACHE").is_some() || ALONE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the build daemon is left alone and the work done here: with `FENNEC_NO_DAEMON` set,
/// or for `fennec-std-tests`, whose daemon would share `fennec`'s.
pub(crate) fn no_daemon() -> bool {
    std::env::var_os("FENNEC_NO_DAEMON").is_some() || ALONE.load(std::sync::atomic::Ordering::Relaxed)
}

/// What the environment asks of builds, to find the compiler's own mistakes with.
fn builds_checking() {
    let on = |name: &str| std::env::var_os(name).is_some_and(|value| value == "1");
    // A build that writes every check a proof left out as an assertion it held, to find false
    // proofs with: each says "proof broken" and which, if one didn't.
    fennec_llvm::check_proofs(on("FENNEC_CHECK_PROOFS"));
    // A build without the facts the compiler hands LLVM beside the code, which runs the same, only
    // slower: one printing otherwise was handed a wrong fact.
    fennec_llvm::strip_facts(on("FENNEC_STRIP_FACTS"));
    // A build claiming every list index is inside its list, for a test to show a build checking
    // proofs stops at a false one. A release compiler ignores it.
    fennec_llvm::plant_false_proof(
        std::env::var_os("FENNEC_PROOF_CANARY").is_some_and(|kind| kind == "bounds"),
    );
}

/// Each command: its line in `fennec --help`, and its lines of the usage, which
/// `fennec <command> --help` prints. Its options, those that take a value after them, and whether
/// what follows its path is the program's own, so a mistyped option is named rather than read as
/// a file.
struct Command {
    name: &'static str,
    /// Its one line in `fennec --help`: how it's written after `fennec`, and what it does, said
    /// plainly. Its options and the rest are in `lines`.
    short: (&'static str, &'static str),
    lines: &'static str,
    options: &'static [&'static str],
    valued: &'static [&'static str],
    /// What to say when it's used with nothing it can take, or none at all.
    needs: Option<&'static str>,
}

const COMMANDS: &[Command] = &[
    Command {
        name: "run",
        short: ("run [path]", "run a program, after the tests a change affects"),
        lines: "  fennec run [path] [args]  run the tests a change affects, then a kit's main or a single .fen file's,
      built through LLVM a function at a time
  fennec run --no-test [path] [args]  run it without running the tests first
  fennec run --record <recording> [path] [args]  run it, recording every input it takes for
      `fennec replay`: secrets and the environment it read are in the file in the clear, so it's
      made for its owner alone to read",
        options: &["--no-test", "--record"],
        valued: &["--record"],
        needs: None,
    },
    Command {
        name: "build",
        short: ("build [path]", "compile a program you can hand to someone"),
        lines: "  fennec build [--release [--symbols]] [--cpu baseline] [path] [-o out]  compile it to a native program through LLVM;
                                     --release optimizes the whole program as one, and leaves out its symbols;
                                     --symbols keeps them, for a profiler or a debugger to name its functions;
                                     --cpu baseline builds for x86-64 machines older than AVX2",
        options: &["--release", "-o"],
        valued: &["-o"],
        needs: None,
    },
    Command {
        name: "test",
        short: ("test [path]", "run the tests"),
        lines: "  fennec test [path]        run a kit's tests, or a single file's, skipping unchanged ones that passed
  fennec test --all [path]  run every test
  fennec test --real [path]  run every test with real capabilities rather than fakes
  fennec test --verbose [path]  list the tests that pass too, unchanged ones included",
        options: &["--all", "--real", "--verbose", "-v"],
        valued: &[],
        needs: None,
    },
    Command {
        name: "bench",
        short: ("bench [path]", "time the `bench` blocks, against the last run"),
        lines: "  fennec bench [path]       run its `bench` blocks: instructions and times, against the last run",
        options: &[],
        valued: &[],
        needs: None,
    },
    Command {
        name: "new",
        short: ("new <name>", "start a kit in a new folder"),
        lines: "  fennec new <name>         start a kit in a new folder",
        options: &[],
        valued: &[],
        needs: Some("`fennec new` needs a name for the kit, like `fennec new hello`"),
    },
    Command {
        name: "update",
        short: ("update", "pin the kit's dependencies, and say what changed"),
        lines: "  fennec update             pin the kit's dependencies from git to the commits kit.toml names,
                            fetching the ones not fetched yet, narrow in kit.lock what each
                            dependency is handed, which a build stops at more of, and say what changed
  fennec update --accept    the same, and accept what each dependency would now hold, which update alone refuses
  fennec update --check     whether kit.lock's holds are what the program hands each dependency, for CI
  fennec update --latest    the launcher's: pin the kit to the newest release first, then the same",
        options: &["--accept", "--check"],
        valued: &[],
        needs: None,
    },
    Command {
        name: "fetch",
        short: ("fetch", "download the dependencies kit.lock pins"),
        lines: "  fennec fetch              fetch the kits kit.lock pins that this machine hasn't got, or that
                            changed since; no other command reaches the network",
        options: &[],
        valued: &[],
        needs: None,
    },
    Command {
        name: "init",
        short: ("init", "set up this folder as a kit, with guidance for agents in AGENTS.md"),
        lines: "  fennec init               set up this folder: a kit if it's new, and Fennec's guidance in AGENTS.md",
        options: &[],
        valued: &[],
        needs: Some("`fennec init` takes nothing after it: it sets up the folder it's run in"),
    },
    Command {
        name: "fmt",
        short: ("fmt [path...]", "format the code"),
        lines: "  fennec fmt [path...]      format files in place: a kit, a folder or a .fen file
  fennec fmt --check        show the first change in each file that isn't formatted, and fail if any isn't or doesn't parse",
        options: &["--check"],
        valued: &[],
        needs: None,
    },
    Command {
        name: "check",
        short: ("check [path]", "find the mistakes, without running anything"),
        lines: "  fennec check [path]       what the type checker finds, without running anything",
        options: &["--json"],
        valued: &[],
        needs: None,
    },
    Command {
        name: "lint",
        short: ("lint [path]", "check's findings, and the linter's"),
        lines: "  fennec lint [path]        what check refuses and the linter finds, counting what may allocate or copy;
                            --hints shows each; add --json to check or lint for JSON on standard output",
        options: &["--json", "--hints"],
        valued: &[],
        needs: None,
    },
    Command {
        name: "fix",
        short: ("fix [path]", "make the fixes check and lint suggest"),
        lines: "  fennec fix [path]         make the fixes the type checker and linter suggest, in a kit or a .fen file",
        options: &[],
        valued: &[],
        needs: None,
    },
    Command {
        name: "lsp",
        short: ("lsp", "the language server, which an editor starts"),
        lines: "  fennec lsp                the language server, for editors, over standard input and output",
        options: &[],
        valued: &[],
        needs: Some("`fennec lsp` takes nothing after it: an editor starts it and talks to it over standard input"),
    },
    Command {
        name: "notices",
        short: ("notices <program>", "the third-party notices in a program `fennec build` made"),
        lines: "  fennec notices <program>  the third-party notices a program built by `fennec build` holds",
        options: &[],
        valued: &[],
        needs: Some("`fennec notices` needs a program `fennec build` made, like `fennec notices ./hello`"),
    },
    Command {
        name: "replay",
        short: ("replay <recording>", "run again what `fennec run --record` recorded"),
        lines: "  fennec replay <recording>  run again what `fennec run --record <recording>` recorded, with the inputs it took",
        options: &[],
        valued: &[],
        needs: Some("`fennec replay` needs a recording `fennec run --record <recording>` made"),
    },
    Command {
        name: "daemon",
        short: ("daemon <action>", "the build daemon's `status`, or `stop` it"),
        lines: "  fennec daemon <action>    the build daemon: `status` or `stop`; commands start it",
        options: &[],
        valued: &[],
        needs: Some("`fennec daemon` takes `status` or `stop`"),
    },
    Command {
        name: "cache",
        short: ("cache clean", "trim the cache now, as commands do hourly"),
        lines: "  fennec cache clean        keep the cache under its cap now; commands do it by themselves hourly",
        options: &["--quiet"],
        valued: &[],
        needs: Some("`fennec cache` takes `clean`"),
    },
];

/// What `path` means, under the usage of a command that takes one.
const PATH_NOTE: &str = "  path is a .fen file, or a kit's folder; it defaults to the current folder";

/// The commands a newcomer uses in their first hour, in the order `fennec --help` shows them, before
/// the rest.
const START_HERE: [&str; 7] = ["new", "run", "test", "check", "fix", "fmt", "build"];

/// The order `fennec --help` shows the rest in. A command in neither list comes last, so none is
/// left out.
const MORE: [&str; 10] =
    ["lint", "bench", "init", "update", "fetch", "replay", "notices", "lsp", "daemon", "cache"];

/// The whole usage, as `fennec --help` prints it: the first hour's commands, then the rest, each
/// in a plain line. `fennec <command> --help` has its options.
fn usage_text() -> String {
    let first = START_HERE.iter().filter_map(|name| command_named(name));
    let unlisted = COMMANDS
        .iter()
        .filter(|command| !START_HERE.contains(&command.name) && !MORE.contains(&command.name));
    let rest = MORE.iter().filter_map(|name| command_named(name)).chain(unlisted);
    let width = COMMANDS.iter().map(|command| command.short.0.len()).max().unwrap_or(0);
    let line = |form: &str, said: &str| format!("  fennec {form:width$}  {said}\n");
    let mut text = String::from("usage: fennec <command> ...\n\nStart here:\n");
    for command in first {
        text.push_str(&line(command.short.0, command.short.1));
    }
    text.push_str("\nMore:\n");
    for command in rest {
        text.push_str(&line(command.short.0, command.short.1));
    }
    text.push_str(&line("--version", "show the version"));
    text.push('\n');
    text.push_str(PATH_NOTE);
    text.push_str("\n  `fennec <command> --help` says more of one command, with its options\n\n");
    text.push_str(LAUNCHER_USAGE);
    text
}

/// How `fennec version` and `fennec --version` are used.
const VERSION_USAGE: &str = "usage:\n  fennec --version          show the version";

/// The launcher's own commands and options, which come before a command: Fennec as it's installed
/// is the launcher, which hands every other command to the toolchain a kit pins, so `fennec --help`
/// lists them too. `fennec-setup` does them (crates/launcher/src/bin/fennec-setup/main.rs).
const LAUNCHER_USAGE: &str = "The launcher, which runs each kit with the version of Fennec its kit.toml pins:
  fennec +<version> <command>...  run a command with that version of Fennec, this once
  fennec --version <version> <command>...  run it with that version, for a script outside a kit;
                            `fennec --version` alone shows the version
  fennec --offline <command>...  run it without fetching anything
  fennec default [<version>]  say or set the version for scripts outside a kit
  fennec toolchain list     the versions installed, the one for scripts, and this kit's
  fennec toolchain install <version>  install a version, or `--latest` for the newest release
  fennec toolchain remove <version>  remove a version, or unlink a linked build
  fennec toolchain link <name> <path>  run the `fennec` in a folder of your own as <name>
  fennec update --latest    pin the kit to the newest release, then update its dependencies
  fennec self update        replace the launcher with the newest launcher release";

/// One command's usage, as `fennec <command> --help` prints it.
fn command_usage(command: &Command) -> String {
    let path = if command.lines.contains("[path") { format!("\n\n{PATH_NOTE}") } else { String::new() };
    format!("usage:\n{}{path}", command.lines)
}

/// The checker and the lowering recurse for each nested expression, so they get a generous stack.
pub(crate) const STACK_BYTES: usize = 512 * 1024 * 1024;

/// The command's arguments, with `--cpu baseline` taken out of the command's own words: it builds
/// for the first processors of the architecture. And `--symbols`, which keeps a release build's
/// symbols. Nothing when `--cpu` is given something else, or `--symbols` isn't for a release
/// build. In `fennec run`, the words after the program's path are the program's, so either one
/// written there is handed to the program, as `asked_or_misused` says.
fn arguments() -> Option<Vec<String>> {
    let mut args = fennec_daemon::arguments();
    let own =
        |args: &[String], option: &str| args.get(..own_words(args))?.iter().position(|arg| arg == option);
    if let Some(at) = own(&args, "--cpu") {
        if args.get(at + 1).map(String::as_str) != Some("baseline") {
            eprintln!("error: `--cpu` takes `baseline`, for older machines");
            return None;
        }
        args.drain(at..at + 2);
        aot::BASELINE.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if let Some(at) = own(&args, "--symbols") {
        if args.first().map(String::as_str) != Some("build") || !args.iter().any(|arg| arg == "--release") {
            eprintln!(
                "error: `--symbols` keeps a release build's symbols, as `fennec build --release --symbols`: a dev build keeps them already"
            );
            return None;
        }
        args.remove(at);
        aot::SYMBOLS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Some(args)
}

/// How many of the command's first words are the command's own: all of them, but in `fennec run`
/// only those before the program's path, the first word after `run` that isn't an option or what
/// `--record` or `--cpu` is given.
fn own_words(args: &[String]) -> usize {
    let Some(("run", rest)) = args.split_first().map(|(first, rest)| (first.as_str(), rest)) else {
        return args.len();
    };
    let mut at = 0;
    while let Some(word) = rest.get(at) {
        match word.as_str() {
            "--record" | "--cpu" => at += 2,
            word if word.starts_with('-') && word != "-" => at += 1,
            _ => return at + 1,
        }
    }
    args.len()
}

/// Runs the `fennec` command on this process's arguments.
pub fn main() -> ExitCode {
    main_with(StdNames::Exported)
}

/// The build of Fennec this command is from, after a marker, so a tool can read it out of the
/// command's file without running it: `fennec-fuzz` refuses a `fennec-std-tests` from another
/// build than the `fennec` beside it. `main_with` reads it, so the linker keeps it.
static BUILD_STAMP: &str = concat!("fennec-command-build:", env!("FENNEC_BUILD"));

/// Runs the command on this process's arguments, letting a program import std's `names`.
pub fn main_with(names: StdNames) -> ExitCode {
    std::hint::black_box(BUILD_STAMP);
    if names == StdNames::PrivateToo {
        fennec_syntax::let_programs_import_std_private_names();
        ALONE.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    fennec_daemon::printed::ended(command())
}

/// Loading a kit parses only the files that changed since a parse of them was kept, and the
/// standard library is parsed by the first process of a build, and read by the rest.
fn keep_parses() {
    if let Some(cache) = run::cache() {
        fennec_kit::keep_parses_in(Box::new(parsed::Kept::new(cache.clone())));
        fennec_syntax::keep_prelude_in(Box::new(parsed::Kept::new(cache)));
    }
}

/// The command, on this process's arguments.
fn command() -> ExitCode {
    keep_parses();
    builds_checking();
    let Some(args) = arguments() else {
        return ExitCode::FAILURE;
    };
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Some(code) = asked_or_misused(&words) {
        return code;
    }
    if !matches!(words.as_slice(), ["cache" | "daemon" | "build-child", ..]) {
        upkeep::start_if_due();
    }
    match words.as_slice() {
        ["cache", "clean"] => upkeep::clean(false),
        ["cache", "clean", "--quiet"] => upkeep::clean(true),
        ["run", rest @ ..] => run_command(rest),
        ["replay", log] => replay(log),
        ["build", rest @ ..] => build_command(rest),
        ["test", rest @ ..] => test(rest),
        ["bench"] => bench::bench("."),
        ["bench", path] => bench::bench(path),
        ["new", path] => new(path),
        [which @ ("update" | "fetch"), rest @ ..] => dependencies::named(which, rest),
        ["init"] => init(),
        ["fmt", rest @ ..] => fmt_on_big_stack(rest),
        [which @ ("lint" | "check"), rest @ ..] => checking_command(which, rest),
        ["fix"] => fix::fix("."),
        ["fix", path] => fix::fix(path),
        ["dev", "tokens", path] => dev(fennec_syntax::dump::tokens, path),
        ["dev", "tree", path] => dev(fennec_syntax::dump::tree, path),
        ["dev", "check", path] => dev(check_dump, path),
        ["daemon", action] => daemon::command(action),
        ["build-child"] => child::serve(),
        ["lsp"] => lsp::lsp(),
        ["notices", program] => notices::command(program),
        ["dev", "checks"] => on_big_stack(fallbacks::checks, "."),
        ["dev", "checks", path] => on_big_stack(fallbacks::checks, path),
        ["dev", "waits"] => on_big_stack(fallbacks::waits, "."),
        ["dev", "waits", path] => on_big_stack(fallbacks::waits, path),
        ["dev", "fallbacks"] => on_big_stack(fallbacks::not_lowered, "."),
        ["dev", "fallbacks", path] => on_big_stack(fallbacks::not_lowered, path),
        ["dev", "copies"] => on_big_stack(copies::copies, "."),
        ["dev", "copies", "--run"] => on_big_stack(copies::copies_in_a_run, "."),
        ["dev", "copies", "--run", path] => on_big_stack(copies::copies_in_a_run, path),
        ["dev", "copies", path] => on_big_stack(copies::copies, path),
        ["dev", "trace", rest @ ..] => trace::command(rest),
        ["dev", "reference"] => reference(false),
        ["dev", "reference", "--check"] => reference(true),
        ["dev", "changes"] => changes::changes("."),
        ["dev", "changes", path] => changes::changes(path),
        ["--version" | "-V" | "version"] => {
            println!("🦊 fennec {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        // Asked for, how it's used is the answer, not a mistake.
        ["--help" | "-h" | "help"] => {
            println!("{}", usage_text());
            ExitCode::SUCCESS
        }
        _ => wrong_use(&words),
    }
}

/// `fennec build ...`: `--release` and `-o out` on either side of the path.
fn build_command(words: &[&str]) -> ExitCode {
    match options_and_path(words, &["-o"]) {
        Some((options, path)) => {
            built::build(path, options.get("-o").copied(), options.contains_key("--release"))
        }
        None => wrong_use(&[&["build"][..], words].concat()),
    }
}

/// `fennec lint ...` or `fennec check ...`, as `which` says: `--json`, or lint's `--hints`, on
/// either side of the path, and never both.
fn checking_command(which: &str, words: &[&str]) -> ExitCode {
    let Some((options, path)) = options_and_path(words, &[]) else {
        return wrong_use(&[&[which][..], words].concat());
    };
    let option = options.keys().next().copied();
    let command: fn(&str) -> ExitCode = match (which, options.len(), option) {
        ("lint", 0, _) => lint::lint,
        ("lint", 1, Some("--json")) => lint::lint_json,
        ("lint", 1, Some("--hints")) => lint::lint_hints,
        ("check", 0, _) => lint::check,
        ("check", 1, Some("--json")) => lint::check_json,
        _ => return wrong_use(&[&[which][..], words].concat()),
    };
    on_big_stack(command, path)
}

/// A command's options and its one path, with the options on either side of the path, as `test`
/// and `fmt` take theirs: `check hello.fen --json` is `check --json hello.fen`, and `build -o out
/// hello.fen` is `build hello.fen -o out`. Each option's value is what follows it for those in
/// `valued`, and empty for the rest. The path is the current folder when none is written. `None`
/// for two paths, or an option written twice. `asked_or_misused` has refused any option the command
/// doesn't have, and a valued one with nothing after it, already.
fn options_and_path<'a>(
    words: &[&'a str],
    valued: &[&str],
) -> Option<(std::collections::BTreeMap<&'a str, &'a str>, &'a str)> {
    let mut options = std::collections::BTreeMap::new();
    let mut path = None;
    let mut rest = words;
    while let [word, others @ ..] = rest {
        rest = others;
        if word.starts_with('-') && *word != "-" {
            let value = match rest {
                [value, others @ ..] if valued.contains(word) => {
                    rest = others;
                    *value
                }
                _ => "",
            };
            if options.insert(*word, value).is_some() {
                return None;
            }
        } else if path.replace(*word).is_some() {
            return None;
        }
    }
    Some((options, path.unwrap_or(".")))
}

/// The command named `name`, if there is one.
fn command_named(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// `--help` asked of a command, or `fennec help <command>`: that command's usage, which is no
/// failure. An option a command doesn't have, or one with nothing after it that needs something:
/// a mistake, said as one, with how it's used. Otherwise nothing, and the command runs. What
/// follows a program's path in `fennec run` is the program's own, and isn't looked at.
fn asked_or_misused(words: &[&str]) -> Option<ExitCode> {
    let (first, rest) = words.split_first()?;
    if *first == "help" {
        return Some(match rest {
            [] | ["--help" | "-h" | "help"] => {
                println!("{}", usage_text());
                ExitCode::SUCCESS
            }
            ["version"] => {
                println!("{VERSION_USAGE}");
                ExitCode::SUCCESS
            }
            [name] => match command_named(name) {
                Some(command) => {
                    println!("{}", command_usage(command));
                    ExitCode::SUCCESS
                }
                None => unknown_command(name),
            },
            _ => wrong_use(words),
        });
    }
    let command = command_named(first)?;
    let mut at = 0;
    while let Some(word) = rest.get(at) {
        if matches!(*word, "--help" | "-h") {
            println!("{}", command_usage(command));
            return Some(ExitCode::SUCCESS);
        }
        if word.starts_with('-') && *word != "-" {
            if !command.options.contains(word) {
                let nearest = nearest(word, command.options.iter().copied());
                let hint = match nearest {
                    Some(option) => format!(": did you mean `{option}`?"),
                    None if command.name == "run" && *word == "--release" => {
                        ": `fennec build --release` makes an optimized program".to_owned()
                    }
                    None => String::new(),
                };
                eprintln!("error: `fennec {}` has no option `{word}`{hint}\n", command.name);
                eprintln!("{}", command_usage(command));
                return Some(ExitCode::from(2));
            }
            if command.valued.contains(word) {
                if rest.get(at + 1).is_none() {
                    eprintln!("error: `{word}` needs something after it, in `fennec {}`\n", command.name);
                    eprintln!("{}", command_usage(command));
                    return Some(ExitCode::from(2));
                }
                at += 1;
            }
            // What follows is a list of files.
            if *word == "--rust-strings" {
                return None;
            }
        } else if command.name == "run" {
            // The program's path: what comes after it is the program's.
            return None;
        }
        at += 1;
    }
    None
}

/// What `fennec` says to a command used in a way it isn't, or to one it doesn't have: what's
/// wrong, then how that command is used, or for none at all, the whole usage.
fn wrong_use(words: &[&str]) -> ExitCode {
    let Some((first, _)) = words.split_first() else {
        eprintln!("{}", usage_text());
        return ExitCode::from(2);
    };
    if *first == "version" {
        if matches!(words, [_, "--help" | "-h"]) {
            println!("{VERSION_USAGE}");
            return ExitCode::SUCCESS;
        }
        eprintln!("error: `fennec version` takes nothing after it");
        return ExitCode::from(2);
    }
    let Some(command) = command_named(first) else {
        return unknown_command(first);
    };
    let said = command.needs.map_or_else(
        || format!("that isn't how `fennec {}` is used: `{}`", command.name, words.join(" ")),
        str::to_owned,
    );
    eprintln!("error: {said}\n");
    eprintln!("{}", command_usage(command));
    ExitCode::from(2)
}

/// A command there isn't, with the nearest one there is, as a misspelling would be.
fn unknown_command(name: &str) -> ExitCode {
    // Never the word itself: one that's a command has its own answer before this.
    let names =
        COMMANDS.iter().map(|command| command.name).chain(["help", "version"]).filter(|known| *known != name);
    let hint = nearest(name, names).map(|command| format!(": did you mean `{command}`?")).unwrap_or_default();
    eprintln!("error: `{name}` isn't a command{hint}");
    match name {
        "add" | "install" | "remove" | "uninstall" => {
            eprintln!(
                "a kit's dependencies are listed in its kit.toml, under `[dependencies]`: `fennec update` pins them"
            );
        }
        _ if std::path::Path::new(name).extension().is_some_and(|ext| ext == "fen") => {
            eprintln!("`fennec run {name}` runs it");
        }
        _ => {}
    }
    eprintln!("`fennec --help` lists them");
    ExitCode::from(2)
}

/// The one of `candidates` that `word` most likely misspells: within two letters added, taken out
/// or changed, and closer than any other.
fn nearest<'a>(word: &str, candidates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    // How many letters added, taken out or changed make `one` into `other`, a row at a time.
    let distance = |one: &str, other: &str| {
        let other: Vec<char> = other.chars().collect();
        let mut previous: Vec<usize> = (0..=other.len()).collect();
        for (at, letter) in one.chars().enumerate() {
            let mut current = Vec::with_capacity(previous.len());
            current.push(at + 1);
            for ((theirs, diagonal), above) in other.iter().zip(&previous).zip(previous.iter().skip(1)) {
                let left = current.last().copied().unwrap_or(0);
                current.push((diagonal + usize::from(letter != *theirs)).min(above + 1).min(left + 1));
            }
            previous = current;
        }
        previous.last().copied().unwrap_or(0)
    };
    let (best, far) =
        candidates.map(|candidate| (candidate, distance(word, candidate))).min_by_key(|(_, far)| *far)?;
    (far <= 2 && far < word.chars().count()).then_some(best)
}

/// `fennec dev reference [--check]`: writes the language reference, or checks it can be.
fn reference(check: bool) -> ExitCode {
    match fennec_reference::write(check) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn on_big_stack(command: fn(&str) -> ExitCode, path: &str) -> ExitCode {
    let path = path.to_owned();
    big_stack(move || command(&path))
}

/// `fennec fmt`, on the big stack, as the formatter recurses for each bracket and block, as
/// checking does.
fn fmt_on_big_stack(args: &[&str]) -> ExitCode {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    big_stack(move || fmt::fmt(&args.iter().map(String::as_str).collect::<Vec<_>>()))
}

/// `fennec test [--all] [--real] [--verbose] [path]`, on a big stack for the checker.
fn test(args: &[&str]) -> ExitCode {
    let Some((path, options)) = test::Options::of(args) else {
        return wrong_use(&[["test"].as_slice(), args].concat());
    };
    big_stack(move || test::test(&path, options))
}

/// `fennec run [path] [args]`: runs a program, handing it the arguments after its path.
fn run(engine: run::Engine, path: &str, arguments: &[&str]) -> ExitCode {
    let path = path.to_owned();
    let arguments: Vec<String> = arguments.iter().map(|arg| (*arg).to_owned()).collect();
    big_stack(move || run::run(&path, engine, &arguments))
}

/// `fennec run ...`, by what follows `run`.
fn run_command(words: &[&str]) -> ExitCode {
    match words {
        [] => run(run::Engine::Native, ".", &[]),
        ["--no-test", "--record", log, rest @ ..] | ["--record", log, "--no-test", rest @ ..] => {
            record(log, rest, run::Engine::Untested)
        }
        ["--no-test"] => run(run::Engine::Untested, ".", &[]),
        ["--no-test", path, arguments @ ..] => run(run::Engine::Untested, path, arguments),
        ["--record", log, rest @ ..] => record(log, rest, run::Engine::Native),
        [path, arguments @ ..] => run(run::Engine::Native, path, arguments),
    }
}

/// `fennec run --record log ...`: runs the program as `fennec run ...` does, logging every outside
/// input it takes into `log`, with what it was run with, for `fennec replay` (see
/// `fennec_rt::replay`). `fennec run --no-test --record log ...` runs it as `--no-test` does,
/// without its tests first, which a replay never runs either.
fn record(log: &str, rest: &[&str], engine: run::Engine) -> ExitCode {
    let (path, arguments) = match rest {
        [path, arguments @ ..] => {
            ((*path).to_owned(), arguments.iter().map(|arg| (*arg).to_owned()).collect())
        }
        [] => (".".to_owned(), Vec::new()),
    };
    // The first part names what ran it: native code, which `replay` checks for.
    let header =
        ["native".to_owned(), path.clone()].into_iter().chain(arguments.iter().cloned()).collect::<Vec<_>>();
    let log = std::path::PathBuf::from(log);
    if !takes_a_recording(&log) {
        let log = log.display();
        eprintln!("error: the recording can't go at {log}, which holds something else, so it would be lost");
        eprintln!(
            "  = help: `--record` takes a new file's name first, as `fennec run --record run.log {path}`"
        );
        return ExitCode::FAILURE;
    }
    if let Err(err) = fennec_rt::replay::start_log(&log, header.join("\0").as_bytes()) {
        eprintln!("error: couldn't start the recording at {}: {err}", log.display());
        return ExitCode::FAILURE;
    }
    big_stack(move || run::run_logged(&path, engine, &arguments, Some(&run::Logged::Recording(log))))
}

/// Whether a recording may be written at `log`: where there's no file, an empty one or another
/// recording. `fennec run --record src/main.fen` means that program, and was given its file to
/// write over.
fn takes_a_recording(log: &std::path::Path) -> bool {
    use std::io::Read as _;
    if log.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("fen")) {
        return false;
    }
    let mut start = Vec::new();
    match std::fs::File::open(log) {
        Ok(file) if log.is_file() => {
            file.take(6).read_to_end(&mut start).is_ok() && (start.is_empty() || start == b"FENREP")
        }
        // What's wrong with the place is said when the recording starts.
        _ => true,
    }
}

/// `fennec replay log`: runs the program `fennec run --record` recorded into `log` again, with what
/// it was run with, giving it the logged inputs in place of the outside world's.
fn replay(log: &str) -> ExitCode {
    let log = std::path::PathBuf::from(log);
    let header = match fennec_rt::replay::header_of(&log) {
        Ok(header) => String::from_utf8_lossy(&header).into_owned(),
        Err(err) => {
            eprintln!(
                "error: couldn't read the recording at {}: {}",
                log.display(),
                fennec_kit::io_said(&err)
            );
            return ExitCode::FAILURE;
        }
    };
    let mut parts = header.split('\0').map(str::to_owned);
    if parts.next().as_deref() != Some("native") {
        eprintln!(
            "error: {} wasn't recorded by this version of Fennec, so it can't be replayed",
            log.display()
        );
        return ExitCode::FAILURE;
    }
    let path = parts.next().unwrap_or_else(|| ".".to_owned());
    let arguments: Vec<String> = parts.collect();
    if let Err(why) = fennec_dist::program_trusted(std::path::Path::new(&path)) {
        eprintln!(
            "error: {} names {} to build and replay, which isn't taken, as {}",
            log.display(),
            from_a_recording(&path),
            from_a_recording(&why)
        );
        return ExitCode::FAILURE;
    }
    // Said to a person, who may not know what a recording they were sent runs. Not to a script: a
    // replay's output is its recording's, line for line.
    if std::io::IsTerminal::is_terminal(&std::io::stderr()) {
        eprintln!("{}", replaying(&path, &arguments));
    }
    big_stack(move || {
        run::run_logged(&path, run::Engine::Native, &arguments, Some(&run::Logged::Replaying(log)))
    })
}

/// What `fennec replay` says first: the program a recording names, and what it was run with.
fn replaying(path: &str, arguments: &[String]) -> String {
    let given: Vec<String> =
        arguments.iter().map(|argument| format!("`{}`", from_a_recording(argument))).collect();
    let with = if given.is_empty() { String::new() } else { format!(", given {}", given.join(" ")) };
    format!("note: replaying {}{with}", from_a_recording(path))
}

/// Text a recording's header holds, as `fennec replay` says it: each control character escaped, so
/// a recording can't move, clear or color the terminal, or start a line of its own.
fn from_a_recording(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() {
                character.escape_default().to_string()
            } else {
                character.to_string()
            }
        })
        .collect()
}

fn big_stack(command: impl FnOnce() -> ExitCode + Send + 'static) -> ExitCode {
    match std::thread::Builder::new().stack_size(STACK_BYTES).spawn(command) {
        Ok(worker) => worker.join().unwrap_or_else(|_| {
            eprintln!("error: fennec stopped unexpectedly");
            ExitCode::FAILURE
        }),
        Err(why) => {
            eprintln!("error: the system wouldn't start the thread fennec works on: {why}");
            ExitCode::FAILURE
        }
    }
}

/// `fennec dev tokens|tree|check <file>`: hidden commands that print a dump of the front end's
/// work, for comparing with the self-hosted front end in `selfhost/`.
fn dev(dump: fn(&str) -> String, path: &str) -> ExitCode {
    match std::fs::read_to_string(path) {
        Ok(source) => {
            print!("{}", dump(&source));
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: couldn't read {path}: {}", fennec_kit::io_said(&err));
            ExitCode::FAILURE
        }
    }
}

/// What the type checker finds in a file, in the dumps' text: every diagnostic, or the
/// parse error that stopped it first. Nothing when the file checks.
fn check_dump(source: &str) -> String {
    match fennec_syntax::parse(source) {
        Ok(module) => match fennec_check::check(&module) {
            Ok(_) => String::new(),
            Err(diagnostics) => diagnostics.iter().map(fennec_syntax::dump::error).collect(),
        },
        Err(diagnostic) => fennec_syntax::dump::error(&diagnostic),
    }
}

/// `fennec new`: makes a starter kit.
fn new(path: &str) -> ExitCode {
    match fennec_kit::create(std::path::Path::new(path)) {
        Ok(name) => {
            println!("🦊 made the kit `{name}` in {path}");
            let folder = std::path::Path::new(path).file_name().map(|folder| folder.to_string_lossy());
            if folder.is_some_and(|folder| folder != name) {
                println!("   a kit's name is lowercase, with `_` where the folder's has `-`");
            }
            println!("   run it with: cd {path} && fennec run");
            println!("   test it with: fennec test");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn init() -> ExitCode {
    let done = match fennec_kit::init(std::path::Path::new(".")) {
        Ok(done) => done,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(name) = &done.kit {
        println!("🦊 made the kit `{name}` here");
        println!("   run it with: fennec run");
    }
    println!(
        "{}",
        match done.guidance {
            fennec_kit::Guidance::Added => "added Fennec's guidance to AGENTS.md",
            fennec_kit::Guidance::Refreshed => "refreshed Fennec's guidance in AGENTS.md",
            fennec_kit::Guidance::AlreadyCurrent => "Fennec's guidance in AGENTS.md is already current",
        }
    );
    ExitCode::SUCCESS
}

/// Loads a program from a file or a kit's folder, printing the problem if there is one.
fn load(path: &str, entry: fennec_kit::Entry) -> Option<fennec_kit::Program> {
    match fennec_kit::load(std::path::Path::new(path), path, entry) {
        Ok(program) => Some(program),
        Err(rendered) => {
            eprint!("{rendered}");
            None
        }
    }
}

#[cfg(test)]
mod replay_tests {
    use super::replaying;

    /// `fennec replay` names the program its recording runs, and what it's given, with any control
    /// character in them escaped.
    #[test]
    fn a_replay_says_which_program_it_runs_and_with_what() {
        assert_eq!(replaying("hello.fen", &[]), "note: replaying hello.fen");
        assert_eq!(
            replaying("../tools/x.fen", &["--all".to_owned(), "a b".to_owned()]),
            "note: replaying ../tools/x.fen, given `--all` `a b`"
        );
        assert_eq!(
            replaying("x.fen\u{1b}[2K", &["\nerror: fine".to_owned()]),
            "note: replaying x.fen\\u{1b}[2K, given `\\nerror: fine`"
        );
    }
}
