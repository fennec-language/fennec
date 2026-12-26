//! Memory: what a program lets go of, what it allocates, and what the heap audit finds as it ends.

use std::fmt::Write as _;
use std::path::Path;
use std::process::{Command, Output};

use crate::executables::{FENNEC_DEADLINE, Within};

use super::common::{
    SHARED_LEAVES_TREE, count, counts_of, fennec, folder, measured, outcome, peak_memory_of,
    peak_memory_with, printed_and_counts, printed_by, prints_holding_nothing, prints_in_both_builds,
    prints_with_nothing_left, ready, same_as_pinned,
};

/// A dict's string value read only to be looked at is let go of (#1986). A value held as a block
/// was read into a borrowed local, which nothing lets go of, with an owner of its own: `d[k] ==
/// "x"`, `!=`, `<`, `len`, `startswith`, a local holding it, and `d[k] += "!"` each left one block
/// for every value. Values long enough for blocks of their own and short ones held inline, and a
/// dict changed after a read and before what was read is used again. It prints what the
/// reference evaluator prints, with nothing left.
#[test]
fn a_dicts_string_read_only_to_look_at_is_let_go_of() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "dict_text_reads_let_go",
        include_str!("../fixtures/dict_text_reads_let_go.fen"),
        include_str!("../fixtures/dict_text_reads_let_go.out"),
    )
}

/// Each read of a program's argument makes a new string, which is let go of like any other. It was
/// taken as one held inside `args`, so a long one was kept for good: 902 blocks here.
#[test]
fn an_argument_read_again_and_again_leaves_nothing_behind() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Said:
    word: str
    at: int

def longest(args: Args) -> str:
    mut best = ""
    for i in range(len(args)):
        if len(args[i]) > len(best): best = args[i]
    return best

def main(args: Args, stdout: Stdout):
    mut said: list[Said] = []
    for n in range(300):
        first = args[0]
        said.append(Said(args[0], n))
        if args[0] == first: said[0].word = args[len(args) - 1]
        for word in args: said[0].at += len(word)
        match args[0]:
            case "no": stdout.print("no")
            case other: said[0].at += len(other)
    stdout.print(len(longest(args)), len(said), said[0].at, len(args.program) > 0, args[0][:3])
"#;
    let dir = folder("arguments_let_go")?;
    let program = dir.join("arguments_let_go.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("arguments_let_go"));
    let output = executable.to_string_lossy().into_owned();
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> =
            ["build"].iter().chain(how).copied().chain([program.as_str(), "-o", &output]).collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable)
            .args(["a".repeat(100), "short".to_owned(), "b".repeat(200)])
            .env("FENNEC_COUNTS", "1")
            .output_within()?;
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "200 300 121500 True aaa\n", "{how:?}: {said}");
        assert!(said.lines().any(|line| line.ends_with(" live 0")), "{how:?}: {said}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// `repr` of a string gives it quoted and lets go of what it made to show it: an inline string's
/// block, made for the call, and nothing of a long one's, which it only reads. Short, long and
/// optional strings, shown 200 times each, leave nothing behind. Each call left a block before.
#[test]
fn repr_of_a_string_leaves_nothing_behind() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "def main(stdout: Stdout, args: Args):\n    extra = args[0] if len(args) > 0 else \"\"\n    texts = [\"short\" + extra, \"a text long enough to need a block of its own\" + extra, \"\"]\n    maybe: str? = texts[0] if len(extra) == 0 else None\n    mut total = 0\n    for _ in range(200):\n        for text in texts:\n            total += len(repr(text))\n        total += len(repr(maybe))\n    stdout.print(total, repr(texts[0]), repr(maybe))\n    return\n";
    let counts = counts_of("repr_lets_go", source)?;
    assert!(counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

/// Tasks that stop with a message made as they run: an `expect` that fails, with and without notes
/// under its error, a number that doesn't fit its size, and a pick from a range given backwards.
/// Each ends its task as a crash and the program goes on, with nothing left of the messages. The
/// blocks made for them once outlived the task: 11 of them (#2170).
#[test]
fn a_task_that_stops_with_a_message_made_as_it_ran_leaves_nothing() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("stops_in_tasks_let_go_of_their_messages")?;
    let program = dir.join("stops_in_tasks_let_go_of_their_messages.fen");
    std::fs::write(
        &program,
        include_str!("../fixtures/workers/stops_in_tasks_let_go_of_their_messages.fen"),
    )?;
    let (program, executable) =
        (program.to_string_lossy().into_owned(), dir.join("stops_in_tasks_let_go_of_their_messages"));
    let output = executable.to_string_lossy().into_owned();
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for threads in ["1", "4"] {
            let ran = Command::new(&executable)
                .env("FENNEC_COUNTS", "1")
                .env("FENNEC_THREADS", threads)
                .output_within()?;
            let printed = String::from_utf8_lossy(&ran.stdout).into_owned();
            let wanted = include_str!("../fixtures/workers/stops_in_tasks_let_go_of_their_messages.out");
            let errors = String::from_utf8_lossy(&ran.stderr).into_owned();
            assert_eq!(printed, wanted, "{how:?}, {threads} threads: {errors}");
            assert!(ran.status.success(), "{how:?}, {threads} threads: {errors}");
            for said in [
                "this was expected to succeed (a short word), but it failed",
                "note: while reading a long word",
                "it doesn't fit in u8, which holds 0 to 255: 300",
                "can't pick a number from 22 to 11",
            ] {
                assert!(errors.contains(said), "{how:?}, {threads} threads: {errors}");
            }
            let counts = errors.lines().find(|line| line.starts_with("copies ")).unwrap_or_default();
            assert!(counts.ends_with(" live 0"), "{how:?}, {threads} threads: {counts}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// An array of numbers is kept where it is, so math on one in a loop allocates nothing.
#[test]
fn an_array_of_numbers_allocates_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let counts = counts_of(
        "array_math",
        "struct Mat2:
    m: array[float, 4] = [1.0, 0.0, 0.0, 1.0]

    def times(self, other: Mat2) -> Mat2:
        mut out = Mat2()
        for row in range(2):
            for col in range(2):
                out.m[row * 2 + col] = self.m[row * 2] * other.m[col] + self.m[row * 2 + 1] * other.m[2 + col]
        return out

def main(stdout: Stdout):
    mut product = Mat2()
    step = Mat2(m=[1.0, 0.001, 0.0, 1.0])
    mut counts = array[int, 8]()
    for i in range(1000):
        product = product.times(step)
        counts[i % 8] += 1
    stdout.print(product.m[1], counts[7])
",
    )?;
    assert_eq!(count(&counts, "allocations"), Some(0), "{counts}");
    Ok(())
}

/// An array past about 64 KiB is kept in a block of its own, so it can't overflow the stack: 8192
/// ints are kept in place and allocate nothing, and 8193 allocate the one block that holds them.
#[test]
fn an_array_past_64_kib_is_one_block() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for (size, blocks) in [(8192, 0), (8193, 1)] {
        let source = format!(
            "def main(stdout: Stdout):
    mut cells = array[int, {size}]()
    cells[-1] = 7
    stdout.print(cells[-1], len(cells))
"
        );
        let counts = counts_of(&format!("array_of_{size}"), &source)?;
        assert_eq!(count(&counts, "allocations"), Some(blocks), "{size}: {counts}");
    }
    Ok(())
}

/// A program built for a heap audit, under `FENNEC_AUDIT=1`, links a runtime with the audit in it
/// and is checked as it ends. One whose heap is right says nothing and exits with 0. With the
/// runtime told to leave a block that nothing holds, `FENNEC_AUDIT_SELFTEST`, the audit names it
/// and the program exits with 87: so whatever runs every program audited can tell an audit that
/// found nothing from one that didn't run. A program with a task links the threads runtime's.
#[test]
fn a_program_built_for_a_heap_audit_is_checked_as_it_ends() -> std::io::Result<()> {
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let plain = "def main(stdout: Stdout):\n    stdout.print(\"ran\")\n    return\n";
    let with_a_task = "from std.concurrent import Crashed\n\ndef works() -> int:\n    return 1\n\n\
                       def main(stdout: Stdout) fails Crashed:\n    with launch(() => works())?:\n        pass\n    \
                       stdout.print(\"ran\")\n    return\n";
    let dir = folder("audited_as_it_ends")?;
    for (name, source) in [("plain", plain), ("with_a_task", with_a_task)] {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let executable = dir.join(name);
        let built = crate::executables::fennec_command()
            .args(["build"])
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_NO_DAEMON", "1")
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{name}: {}", String::from_utf8_lossy(&built.stderr));
        let clean = Command::new(&executable).env("FENNEC_AUDIT", "1").output_within()?;
        assert_eq!(clean.status.code(), Some(0), "{name}: {}", String::from_utf8_lossy(&clean.stderr));
        assert_eq!(String::from_utf8_lossy(&clean.stdout), "ran\n", "{name}");
        assert_eq!(String::from_utf8_lossy(&clean.stderr), "", "{name}");
        let left = Command::new(&executable)
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_AUDIT_SELFTEST", "1")
            .output_within()?;
        let said = String::from_utf8_lossy(&left.stderr);
        assert_eq!(left.status.code(), Some(87), "{name}: {said}");
        assert!(said.contains("heap audit: leaked: str at "), "{name}: {said}");
        assert!(said.contains(" is counted 1 and nothing holds it"), "{name}: {said}");
    }
    std::fs::remove_dir_all(&dir)
}

/// A program whose `main` fails ends as it should under a heap audit, with nothing left: the
/// message it stops with is let go of once the runtime has its text, and so is what the error's
/// `message()` gave. Both were left counted once and held by nothing (#2577). It's checked for an
/// error shown as its raw value, one that says a long string it holds, one whose message is made,
/// and one that comes up through a call, which says its call chain. A `main` that gives an exit code
/// ends in its own way, so it's checked too, for one error and for one of two: the block its result
/// was put in for the runtime to read was never let go of.
#[test]
fn a_failing_main_leaves_nothing_for_the_heap_audit() -> std::io::Result<()> {
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let small = "error Small:\n    value: int\n\n";
    let shapes = [
        ("raw", format!("{small}def main() fails Small:\n    fail Small(value=1)\n"), "Small(value=1)"),
        (
            "held",
            "error Small:\n    why: str\n\n    def message(self) -> str:\n        return self.why\n\n\
             def main() fails Small:\n    fail Small(why=\"a reason long enough to need a block of its own\")\n"
                .to_owned(),
            "a reason long enough to need a block of its own",
        ),
        (
            "made",
            "error Small:\n    value: int\n\n    def message(self) -> str:\n        return f\"too small: {self.value}\"\n\n\
             def main() fails Small:\n    fail Small(value=1)\n"
                .to_owned(),
            "too small: 1",
        ),
        (
            "called",
            format!(
                "{small}def checked(value: int) -> int fails Small:\n    if value < 0: fail Small(value=value)\n    \
                 return value * 2\n\ndef main(stdout: Stdout) fails Small:\n    stdout.print(checked(-2)?)\n"
            ),
            "Small(value=-2)",
        ),
        (
            "with_a_code",
            "error Small:\n    why: str\n\ndef checked(why: str) -> int fails Small:\n    if len(why) > 0: fail Small(why)\n    \
             return 2\n\ndef main(stdout: Stdout) -> int:\n    \
             stdout.print(checked(\"a reason long enough to need a block of its own\")?)\n    return 0\n"
                .to_owned(),
            "Small(why=\"a reason long enough to need a block of its own\")",
        ),
        (
            "one_of_two_with_a_code",
            format!(
                "{small}error Big:\n    value: int\n\n    def message(self) -> str:\n        return f\"too big: {{self.value}}\"\n\n\
                 def checked(value: int) -> int fails Small | Big:\n    if value < 0: fail Small(value=value)\n    \
                 if value > 9: fail Big(value=value)\n    return value\n\n\
                 def main(stdout: Stdout) -> int fails Small | Big:\n    stdout.print(checked(12)?)\n    return 0\n"
            ),
            "too big: 12",
        ),
    ];
    let dir = folder("failing_main_audited")?;
    for (name, source, shown) in shapes {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let executable = dir.join(name);
        let built = crate::executables::fennec_command()
            .args(["build"])
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_NO_DAEMON", "1")
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{name}: {}", String::from_utf8_lossy(&built.stderr));
        let ended = Command::new(&executable).env("FENNEC_AUDIT", "1").output_within()?;
        let said = String::from_utf8_lossy(&ended.stderr);
        assert_eq!(ended.status.code(), Some(1), "{name}: {said}");
        assert!(said.contains(&format!("error: `main` failed: {shown}")), "{name}: {said}");
        assert!(!said.contains("heap audit"), "{name}: {said}");
    }
    std::fs::remove_dir_all(&dir)
}

/// A call that fails lets go of what was made for it. A block made for one call, which no local
/// holds, was let go of only once the call's result was read, so a call that failed and left the
/// function left the block for good. A sweep of the runtime found these two with an audited
/// build: `text[i]` past the end of a short string, which left the block made for the text, and
/// `max` with `key=` of an empty list, which left the list of keys. Each stops a task whose
/// launcher carries on, and the program ends with nothing left.
#[test]
fn a_call_that_fails_lets_go_of_what_was_made_for_it() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    for (name, source) in [("failed_index", FAILED_INDEX), ("failed_max_key", FAILED_MAX_KEY)] {
        prints_in_both_builds(
            name, source, "1
",
        )?;
        assert!(counts_of(&format!("{name}_counts"), source)?.ends_with(" live 0"), "{name}");
    }
    Ok(())
}

const FAILED_INDEX: &str = r#"# `text[i]` past the end of a short string stops its task.
def does(which: int) -> int:
    text = f"ab{which}"
    return len(text[which + 7])

from std.concurrent import Channel, Closed, Crashed, channel

def taking(out: Channel[int], which: int):
    out.send(does(which)) except Closed():
        return
    return

def one(which: int) fails Crashed:
    with channel[int](size=1) as out:
        with launch(() => taking(out=out, which=which))?:
            pass
    return

def main(stdout: Stdout):
    mut crashed = 0
    for which in range(1):
        one(which) except Crashed():
            crashed += 1
    stdout.print(crashed)
    return
"#;

const FAILED_MAX_KEY: &str = r#"# `max` with `key=` of an empty list stops its task.
def size(text: str) -> int:
    return len(text)

def does(which: int) -> int:
    mut names: list[str] = []
    if which > 5:
        names.append("never")
    return len(max(names, key=size))

from std.concurrent import Channel, Closed, Crashed, channel

def taking(out: Channel[int], which: int):
    out.send(does(which)) except Closed():
        return
    return

def one(which: int) fails Crashed:
    with channel[int](size=1) as out:
        with launch(() => taking(out=out, which=which))?:
            pass
    return

def main(stdout: Stdout):
    mut crashed = 0
    for which in range(1):
        one(which) except Crashed():
            crashed += 1
    stdout.print(crashed)
    return
"#;

/// A `pop` of a key that isn't there fails and changes nothing, and a set's `remove` of an item
/// that isn't there gives `None` and changes nothing. Generated code stored the failed `pop`'s
/// result, nothing, over the dict before it looked at whether the call had failed, and the runtime
/// had already copied a dict with two owners and moved the caller's owner to the copy. So a task
/// that crashed on one left the dict and what it held behind: 5 blocks here. Now the dict is
/// written only once the call has worked, and a shared one without the key is left alone. Alone
/// and with two owners, each `pop` fails in a task that crashes, each `remove` finds nothing, and
/// then each works on a key that's there. The counts are pinned: nothing left, and no copy for a
/// take that fails or a `remove` or `discard` that finds nothing.
#[test]
fn a_pop_or_a_remove_of_nothing_changes_nothing_and_leaves_nothing() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds("failed_takes", FAILED_TAKES, FAILED_TAKES_PRINTS)?;
    assert_eq!(
        counts_of("failed_takes_counts", FAILED_TAKES)?,
        // Eight blocks are the results the crashes' cleanups give back, one each.
        "copies 20 copied_bytes 1136 largest_copy 80 allocations 78 allocated_bytes 10400 live 0"
    );
    Ok(())
}

const FAILED_TAKES: &str = r#"# A `pop` of a key that isn't there gives `None` and changes nothing: the dict is as it was, alone
# or with another owner, and a task that does it leaves nothing behind. A `remove` of an item that
# isn't there does the same. Each then works on a key that is there.

from std.concurrent import Crashed

def popped(key: int, two_owners: bool) -> int:
    mut local = {1: "one, long enough for a block of its own", 2: "two"}
    other = local if two_owners else {9: "nine"}
    _ = local.pop(key)
    return len(local) * 10 + len(other)

def removed(key: str, two_owners: bool) -> int:
    mut local = {"one, long enough for a block of its own", "two"}
    other = local if two_owners else {"nine"}
    _ = local.remove(key)
    return len(local) * 10 + len(other)

def discarded(key: str, two_owners: bool) -> int:
    mut local = {"one, long enough for a block of its own", "two"}
    other = local if two_owners else {"nine"}
    local.discard(key)
    return len(local) * 10 + len(other)

def note(out: shared list[int], value: int):
    lock out as ref held:
        held.append(value)
    return

def try_pop(out: shared list[int], key: int, two_owners: bool):
    note(out, popped(key, two_owners))

def try_remove(out: shared list[int], key: str, two_owners: bool):
    note(out, removed(key, two_owners))

def pops(out: shared list[int], key: int, two_owners: bool) fails Crashed:
    with launch(() => try_pop(out, key, two_owners))?:
        pass

def removes(out: shared list[int], key: str, two_owners: bool) fails Crashed:
    with launch(() => try_remove(out, key, two_owners))?:
        pass

def main(stdout: Stdout):
    shared out = list[int]()
    for two_owners in [False, True]:
        for key in [5, 2]:
            _ = pops(out, key, two_owners) except Crashed():
                stdout.print(f"pop({key}) crashed, two owners: {two_owners}")
        for key in ["missing", "two"]:
            _ = removes(out, key, two_owners) except Crashed():
                stdout.print(f"remove({key}) crashed, two owners: {two_owners}")
        stdout.print(discarded("missing", two_owners), discarded("two", two_owners))
    lock out as held:
        stdout.print(held)
    return
"#;

const FAILED_TAKES_PRINTS: &str = r"21 11
22 12
[21, 11, 21, 11, 22, 12, 22, 12]
";

/// A closure that captures a struct holding blocks lets go of them when it's let go of: an arrow
/// reading a struct's list, and the `else:` a `with` source's crash runs, which captures a `ref`
/// argument. Each round left the struct's blocks behind.
#[test]
fn a_closure_lets_go_of_a_struct_it_captured() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let live = |rounds: u32| -> std::io::Result<(Option<u64>, String)> {
        let source = STRUCT_CAPTURED.replace("rounds = 3", &format!("rounds = {rounds}"));
        let counts = counts_of(&format!("struct_captured_{rounds}"), &source)?;
        let printed = printed_by(&format!("struct_captured_printed_{rounds}"), &source)?;
        Ok((count(&counts, "live"), printed))
    };
    let (few, many) = (live(3)?, live(30)?);
    assert_eq!(few.1, "129 3\n");
    assert_eq!(many.1, "1310 30\n");
    assert!(few.0.is_some(), "the run says how many blocks it still held");
    assert_eq!(few.0, many.0, "blocks still held after 3 rounds and after 30");
    Ok(())
}

const STRUCT_CAPTURED: &str = r#"struct Bag:
    items: list[str]

struct Ledger:
    lines = list[str]()

def apply(run: () -> int) -> int:
    return run()

def entry(ref ledger: Ledger) -> with str:
    lend "x" except:
        ledger.lines.append("undo")

def once() -> int:
    mut ledger = Ledger()
    ledger.lines.append("first line, long enough for a block of its own")
    with entry(ref ledger) as label:
        assert label == "x"
    return len(ledger.lines)

def main(stdout: Stdout):
    rounds = 3
    mut total = 0
    mut lines = 0
    for round in range(rounds):
        bag = Bag(items=[f"item {round}, long enough for a block of its own"])
        total += apply(() => len(bag.items) + len(bag.items[0]))
        lines += once()
    stdout.print(total, lines)
"#;

/// What a function value or an arrow gives back held in place, an enum holding a text or a struct
/// holding one, is the caller's, as a direct call's is: kept, read and let go of, or thrown away,
/// with nothing left held. Each call once kept a second owner of its text.
#[test]
fn a_result_held_in_place_through_a_function_value_is_let_go_of() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("in_place_through_values")?;
    std::fs::write(dir.join("in_place_through_values.fen"), IN_PLACE_THROUGH_VALUES)?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "in_place_through_values", how)?;
        assert_eq!(printed, "185 185 185 55\n", "{how:?}");
        assert!(counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const IN_PLACE_THROUGH_VALUES: &str = r#"enum Outcome:
    Good(value: int)
    Bad(reason: str)

struct Said:
    text: str
    count: int

def judge(n: int) -> Outcome:
    if n % 2 == 0:
        return .Good(value=n)
    return .Bad(reason="this failed for a reason number " + str(n))

def said(n: int) -> Said:
    return Said(text="a text long enough for a block, number " + str(n), count=n)

def use(got: Outcome) -> int:
    match got:
        case .Bad(reason):
            return len(reason)
        case .Good(value):
            return value

def apply(run: (int) -> Outcome, n: int) -> int:
    got = run(n)
    return use(got)

def thrown(run: (int) -> Outcome, n: int) -> int:
    _ = run(n)
    return 1

def counted(make: (int) -> Said, n: int) -> int:
    kept = make(n)
    return kept.count + len(kept.text) - 40

def main(stdout: Stdout):
    mut direct = 0
    mut valued = 0
    mut arrowed = 0
    mut other = 0
    for n in range(10):
        direct += use(judge(n))
        valued += apply(judge, n=n)
        arrowed += apply((k) => judge(k), n=n)
        other += thrown(judge, n=n) + counted(said, n=n)
    stdout.print(direct, valued, arrowed, other)
    return
"#;

/// A generator that fails lets go of what it failed with when it's let go of. The header's slot
/// for the failure was laid out as a number, so the generator's free left its block behind: an
/// error, its notes and what it holds, for every failure. A generator holding a `with` is one of
/// its own, not written into its loop, so these are. Each fails as it closes or inside the
/// `with`, stopped where one can be: run to its end, with nothing given, left partway, made and
/// never started, and in a task. Then a thousand fail one after another. The counts are pinned:
/// nothing left. On main this ends with 10,023 blocks.
#[test]
fn a_generator_that_fails_lets_go_of_its_failure_wherever_its_stopped() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds("failed_generators", FAILED_GENERATORS, FAILED_GENERATORS_PRINTS)?;
    assert_eq!(
        counts_of("failed_generators_counts", FAILED_GENERATORS)?,
        // One block, the result its crash's cleanup gives back, is for the crash in a task.
        "copies 2 copied_bytes 80 largest_copy 40 allocations 12045 allocated_bytes 1147488 live 0"
    );
    Ok(())
}

const FAILED_GENERATORS: &str = r#"# A generator that fails lets go of what it failed with when it's let go of. Each of these holds a
# `with`, so it's a generator of its own and not written into its loop. It fails as it closes, or
# in the `with`'s body, and is stopped at every point one can be: run to its end, left partway,
# made and never started, and in a task. Then a thousand of them fail one after another.

from std.concurrent import Crashed

struct Tally:
    count: int

error Shut:
    code: int
    why: str

def shutting(code: int) -> with Tally fails Shut:
    lend Tally(count=code)
    fail Shut(code=code, why=f"closing {code}, in words long enough for a block")

def lending(code: int) -> with Tally:
    lend Tally(count=code)

def closes_badly(limit: int) -> Iterator[int] fails Shut:
    with shutting(limit)? as tally:
        for at in range(limit):
            yield at + tally.count

def fails_inside(limit: int) -> Iterator[int] fails Shut:
    with lending(limit) as tally:
        for at in range(limit):
            yield at + tally.count
        fail Shut(code=limit + 100, why=f"inside {limit}, in words long enough for a block")

def to_the_end(limit: int) -> int fails Shut:
    mut running = 0
    for value in closes_badly(limit)?:
        running += value
    return running

def left_partway(limit: int) -> int fails Shut:
    mut running = 0
    for value in closes_badly(limit)?:
        running += value
        if value > limit:
            break
    return running

def never_started(limit: int) -> int fails Shut:
    made = closes_badly(limit)?
    return limit

def inside(limit: int) -> int fails Shut:
    mut running = 0
    for value in fails_inside(limit)?:
        running += value
    return running

def show(stdout: Stdout, name: str, run: () -> int fails Shut):
    got = run() except why:
        case Shut():
            stdout.print(name, "shut", why.code, why.why)
            return
    stdout.print(name, got)
    return

def quietly(limit: int) -> int:
    ended = to_the_end(limit) except Shut(): -1
    partway = left_partway(limit) except Shut(): -2
    within = inside(limit) except Shut(): -3
    return ended + partway + within

def in_a_task(limit: int):
    _ = quietly(limit)

def tasked(limit: int) fails Crashed:
    with launch(() => in_a_task(limit))?:
        pass

def main(stdout: Stdout):
    show(stdout, "to the end:", () => to_the_end(3)?)
    show(stdout, "nothing given:", () => to_the_end(0)?)
    show(stdout, "left partway:", () => left_partway(3)?)
    show(stdout, "never started:", () => never_started(3)?)
    show(stdout, "inside:", () => inside(3)?)
    _ = tasked(3) except Crashed():
        stdout.print("the task crashed")
    mut failed = 0
    for round in range(1_000):
        failed += quietly(round % 4)
    stdout.print("a thousand:", failed)
    return
"#;

const FAILED_GENERATORS_PRINTS: &str = r"to the end: shut 3 closing 3, in words long enough for a block
nothing given: shut 0 closing 0, in words long enough for a block
left partway: shut 3 closing 3, in words long enough for a block
never started: 3
inside: shut 103 inside 3, in words long enough for a block
a thousand: -6000
";

/// A generator that can fail, held in a name and let go partway in a launched task, closes its
/// open source as it does in `main`. What closes a generator is said once, on the thread `main`
/// runs on, and the task's worker started its runtime before that, so it once let the generator go
/// with its source left open. What's printed is compared line by line, sorted, as the task's lines
/// and `main`'s may come in either order.
#[test]
fn a_generator_let_go_in_a_task_closes_what_it_has_open() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("generator_closed_in_a_task")?;
    let program = dir.join("closed.fen");
    std::fs::write(&program, include_str!("../fixtures/workers/generator_closed_in_a_task.fen"))?;
    let executable = dir.join("closed");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    let printed = String::from_utf8_lossy(&ran.stdout).into_owned();
    let mut lines: Vec<&str> = printed.lines().collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        [
            "after looped in a task",
            "after named in a task",
            "after named in main",
            "closing looped in a task",
            "closing named in a task",
            "closing named in main",
            "main goes on",
        ],
        "{printed}"
    );
    Ok(())
}

/// A source's cleanup that fails while a generator for a loop is let go fails the loop, as a
/// failure while it gives an item does: at a `break` and at a `return` out of the loop. A failure
/// already leaving through it is the one that leaves, an error with cases here, carrying the
/// cleanup's as a note.
#[test]
fn a_cleanup_failing_as_a_generator_is_let_go_fails_the_loop() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("cleanup_failing_let_go", CLEANUP_FAILING)?;
    assert_eq!(
        printed,
        "closing broke\nbroke failed Shut.Stuck(name=\"broke\")\nclosing returned\n\
         returned failed Shut.Stuck(name=\"returned\")\nclosing failing\n\
         failing failed Other.Inside(why=\"in the loop\") [\"Shut.Stuck(name=\\\"failing\\\")\"]\n"
    );
    Ok(())
}

/// A loop over a generator that can fail, `for x in made()?:`, inside a `with` block or a `ref`
/// case owns the generator, as it does anywhere: a failure leaving the block lets go of it before
/// the block's cleanup runs, and a failure of the generator's own cleanup is a note on the one
/// leaving. Before, the checker held the generator in a name: it closed after the block's cleanup,
/// and its cleanup's failure ended the program.
#[test]
fn a_generator_loop_inside_a_with_is_let_go_before_the_with_s_cleanup() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "generator_loop_in_a_with",
        GENERATOR_LOOP_IN_A_WITH,
        "closed inner\nfailed outer\nOops(code=91) []\n\
         closing noted\nfailed outer\nOops(code=91) [\"Shut(name=\\\"noted\\\")\"]\n\
         closing tried\nfailed outer\nOops(code=94) [\"Shut(name=\\\"tried\\\")\"]\n",
    )?;
    prints_in_both_builds(
        "generator_loop_in_a_ref_case",
        GENERATOR_LOOP_IN_A_REF_CASE,
        "closed let go\nOops(code=82)\nclosing noted\nOops(code=92) [\"Shut(name=\\\"noted\\\")\"]\n\
         Bag.Full(counts=[82, 2]) Bag.Full(counts=[92, 2])\n",
    )
}

const GENERATOR_LOOP_IN_A_WITH: &str = r#"error Oops:
    code: int

error Shut:
    name: str

struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door except:
        stdout.print("failed", name)
    stdout.print("closed", name)

def kept(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    if name == "":
        fail Shut(name=name)
    with opened(name, stdout) as door:
        yield 1
        yield 2

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def risky(code: int) -> int fails Oops:
    if code > 5:
        fail Oops(code=code)
    return code

def ordered(stdout: Stdout) fails Oops | Shut:
    with opened("outer", stdout) as door:
        for step in kept("inner", stdout)?:
            fail Oops(code=90 + step)

def noted(stdout: Stdout) fails Oops | Shut:
    with opened("outer", stdout) as door:
        for step in held_stuck("noted", stdout)?:
            fail Oops(code=90 + step)

def noted_by_try(stdout: Stdout) fails Oops | Shut:
    with opened("outer", stdout) as door:
        for step in held_stuck("tried", stdout)?:
            _ = risky(93 + step)?

def main(stdout: Stdout):
    ordered(stdout) except why:
        stdout.print(why, why.notes())
    noted(stdout) except why:
        stdout.print(why, why.notes())
    noted_by_try(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_LOOP_IN_A_REF_CASE: &str = r#"error Oops:
    code: int

error Shut:
    name: str

enum Bag:
    Full(counts: list[int])
    Empty

struct Door:
    name: str

def small(count: int) -> bool fails Oops:
    if count > 5:
        fail Oops(code=count)
    return count < 0

def opened(name: str, stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door except:
        stdout.print("failed", name)
    stdout.print("closed", name)

def held(name: str, stdout: Stdout) -> Iterator[int]:
    with opened(name, stdout) as door:
        yield 1
        yield 2

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def let_go(ref bag: Bag, stdout: Stdout) fails Oops:
    match bag:
        case .Full(ref counts):
            for ref count in counts:
                for step in held("let go", stdout):
                    count += 80 + step
                    while small(count)?:
                        pass
        case _:
            pass

def noted(ref bag: Bag, stdout: Stdout) fails Oops | Shut:
    match bag:
        case .Full(ref counts):
            for ref count in counts:
                for step in held_stuck("noted", stdout)?:
                    count += 90 + step
                    while small(count)?:
                        pass
        case _:
            pass

def main(stdout: Stdout):
    mut first = Bag.Full(counts=[1, 2])
    let_go(ref first, stdout) except why:
        stdout.print(why)
    mut second = Bag.Full(counts=[1, 2])
    noted(ref second, stdout) except why:
        stdout.print(why, why.notes())
    stdout.print(first, second)
"#;

const CLEANUP_FAILING: &str = r#"error Shut:
    Stuck(name: str)

error Other:
    Inside(why: str)

struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail .Stuck(name=name)

def held(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with opened(name, stdout)? as door:
        yield 1
        yield 2

def broke(stdout: Stdout) fails Shut:
    for n in held("broke", stdout)?:
        break
    stdout.print("not here")

def returned(stdout: Stdout) -> int fails Shut:
    for n in held("returned", stdout)?:
        return n
    return 0

def failing(stdout: Stdout) fails Shut | Other:
    for n in held("failing", stdout)?:
        fail Other.Inside(why="in the loop")

def tell_broke(stdout: Stdout):
    broke(stdout) except why:
        stdout.print("broke failed", why)
        return
    stdout.print("broke worked")

def tell_returned(stdout: Stdout):
    n = returned(stdout) except why:
        stdout.print("returned failed", why)
        return
    stdout.print("returned", n)

def main(stdout: Stdout):
    tell_broke(stdout)
    tell_returned(stdout)
    failing(stdout) except why:
        stdout.print("failing failed", why, why.notes())
        return
    stdout.print("failing worked")
"#;

/// A generator held in a name, let go by its last owner, has nothing there to take its cleanup's
/// failure: the task stops with it, saying so, as for a crash, where the loop over a call it's
/// made for would fail. It's got with `?` and let go as its function ends. Got with `except`, as
/// this program once did first, it's refused now (#2097): `except` on making one never runs.
#[test]
fn a_cleanup_failing_as_a_named_generator_is_let_go_stops_the_task() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("named_generator_failing")?;
    let program = dir.join("named.fen");
    std::fs::write(&program, NAMED_GENERATOR_FAILING)?;
    let executable = dir.join("named");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let (out, err, code) = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(code, Some(1), "{err}");
    assert_eq!(out, "after kept\nclosing kept\n");
    assert!(
        err.contains(
            "a generator's cleanup failed as it was let go by its last owner: Shut.Stuck(name=\"kept\")"
        ),
        "{err}"
    );
    assert!(err.contains("help: loop over the call itself"), "{err}");
    Ok(())
}

const NAMED_GENERATOR_FAILING: &str = r#"error Shut:
    Stuck(name: str)

error Other:
    Inside(why: str)

struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail .Stuck(name=name)

def held(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with opened(name, stdout)? as door:
        yield 1
        yield 2


def kept(stdout: Stdout) fails Shut:
    walk = held("kept", stdout)?
    for n in walk:
        break
    stdout.print("after kept")

def main(stdout: Stdout):
    kept(stdout) except why:
        stdout.print("kept failed", why)
        return
    stdout.print("kept worked")
"#;

/// A list cleared in the runtime only queues the generators it lets go of: one let go partway,
/// whose cleanup crashes, is closed at the line that cleared it, which stops there, rather than
/// at whatever free came next (#2127).
#[test]
fn a_generator_let_go_by_clearing_its_list_is_closed_at_that_line() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("cleared_generators")?;
    let program = dir.join("cleared.fen");
    std::fs::write(&program, CLEARED_GENERATORS)?;
    let executable = dir.join("cleared");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let (out, err, code) = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(code, Some(1), "{err}");
    assert_eq!(out, "closing listed\n", "{err}");
    assert!(err.contains("index 6 is out of range for length 1"), "{err}");
    Ok(())
}

const CLEARED_GENERATORS: &str = r#"struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    stuck = [0]
    stdout.print(stuck[len(name)])

def held(name: str, stdout: Stdout) -> Iterator[int]:
    with opened(name, stdout) as door:
        yield 1
        yield 2

def advanced(stdout: Stdout) -> Iterator[int]:
    walk = held("listed", stdout)
    for n in walk:
        break
    return walk

def listed(stdout: Stdout):
    mut walks = [advanced(stdout)]
    walks.clear()
    stdout.print("ran on past the stop", len(walks))

def main(stdout: Stdout):
    listed(stdout)
    stdout.print("listed ended")
"#;

/// A generator over a file, let go by `break`, closes the file: one written takes its path's
/// place right then, and 200 read and let go stay under a limit of 64 open files.
#[cfg(unix)]
#[test]
fn a_generator_over_a_file_let_go_by_break_closes_the_file() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("generator_files")?;
    let program = dir.join("files.fen");
    std::fs::write(
        &program,
        r#"def numbered(fs: Fs, path: str) -> Iterator[int] fails IoError:
    with fs.create(path)? as file:
        for n in range(10):
            file.write_line(str(n))?
            yield n

def first_lines(fs: Fs, path: str) -> Iterator[str] fails IoError:
    with fs.open(path)? as file:
        for line in file.lines()?:
            yield line

def main(stdout: Stdout, fs: Fs) fails IoError:
    for n in numbered(fs, "numbers.txt")?:
        if n == 2:
            break
    with fs.open("numbers.txt")? as file:
        stdout.print(file.read_text()?.split("\n"))
    # Each loop lets go of a generator holding a file open: 200 of them run out of file
    # handles under a limit of 64 if any stays open.
    mut read = 0
    for _ in range(200):
        for line in first_lines(fs, "numbers.txt")?:
            read += 1
            break
    stdout.print(read)
"#,
    )?;
    let executable = dir.join("files");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new("/bin/sh")
        .args(["-c", "ulimit -n 64 && exec \"$0\"", &executable.to_string_lossy()])
        .current_dir(&dir)
        .output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "[\"0\", \"1\", \"2\", \"\"]\n200\n");
    Ok(())
}

/// A task that crashes partway through filling a list lets go of what it made so far: a
/// comprehension whose length is kept aside while it runs, and the keys `sorted(key=)` makes
/// before a key crashes. What a task leaves comes back to the code that launched it, so a leak
/// shows in the blocks still held at the end, which would grow with the rounds.
#[test]
fn a_task_crashing_partway_through_a_list_leaves_nothing_behind() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let live = |rounds: u32| -> std::io::Result<Option<u64>> {
        let source = CRASHING_PARTWAY.replace("rounds = 3", &format!("rounds = {rounds}"));
        let counts = counts_of(&format!("crashing_partway_{rounds}"), &source)?;
        Ok(count(&counts, "live"))
    };
    let (few, many) = (live(3)?, live(30)?);
    assert!(few.is_some(), "the run says how many blocks it still held");
    assert_eq!(few, many, "blocks still held after 3 crashed rounds and after 30");
    Ok(())
}

/// A failure partway through a line lets go of what the line made so far and of what the
/// function holds: a failure lets go of a value held only briefly where it leaves, and `prop`
/// of the rest. Checking proofs, each way out checks that what it leaves is empty, as worked
/// out before writing; and a value left behind would show in the blocks still held at the end,
/// which would grow with the rounds.
#[test]
fn a_failure_partway_through_a_line_leaves_nothing_behind() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let live = |rounds: u32| -> std::io::Result<Option<u64>> {
        let source = failing_partway().replace("rounds = 3", &format!("rounds = {rounds}"));
        let counts = counts_of(&format!("failing_partway_{rounds}"), &source)?;
        Ok(count(&counts, "live"))
    };
    let (few, many) = (live(3)?, live(30)?);
    assert!(few.is_some(), "the run says how many blocks it still held");
    assert_eq!(few, many, "blocks still held after 3 failed rounds and after 30");
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("failing_partway_checked")?;
        let (program, executable) = (dir.join("checked.fen"), dir.join("checked"));
        std::fs::write(&program, failing_partway())?;
        let built = crate::executables::fennec_command()
            .arg("build")
            .args(how)
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .env("FENNEC_CHECK_PROOFS", "1")
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).output_within()?;
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "2 3\n",
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

/// A crash partway through filling one of many lists a function keeps to its end lets go of them
/// all: in a function with many, each goes in a block of its own on the way out, the last filled
/// first, and one whose length is kept aside while its loop runs has it written back there. Round
/// `at` crashes in line `39 - at`, on its third item. A list left behind, or let go of holding
/// items its length doesn't say, would show in the blocks still held, which would grow with the
/// rounds, and one let go of twice in a build that checks proofs.
#[test]
fn a_crash_filling_one_of_many_lists_leaves_none_of_them_behind() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let live = |rounds: u32| -> std::io::Result<Option<u64>> {
        let source = crashing_among_many().replace("rounds = 3", &format!("rounds = {rounds}"));
        Ok(count(&counts_of(&format!("crashing_among_many_{rounds}"), &source)?, "live"))
    };
    let (few, many) = (live(3)?, live(40)?);
    assert!(few.is_some(), "the run says how many blocks it still held");
    assert_eq!(few, many, "blocks still held after 3 crashed rounds and after 40");
    let dir = folder("crashing_among_many_checked")?;
    let (program, executable) = (dir.join("checked.fen"), dir.join("checked"));
    std::fs::write(&program, crashing_among_many())?;
    let built = crate::executables::fennec_command()
        .arg("build")
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_CHECK_PROOFS", "1")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "3 160\n", "{said}");
    Ok(())
}

/// A task that runs `many`, a function of 40 lists a comprehension each fills, read again once
/// all are made. The last call, with `at` past every line, crashes nowhere.
fn crashing_among_many() -> String {
    let (mut fills, mut reads) = (String::new(), String::new());
    for line in 0..40 {
        let _ = writeln!(
            fills,
            "    kept{line} = [f\"item {{i}} of {{100 // ((at + {line} - 39) * 10 + i - 2)}}, long enough to need a block of its own\" for i in range(4)]"
        );
        let _ = writeln!(reads, "    total += len(kept{line})");
    }
    format!(
        "from std.concurrent import Crashed\n\ndef many(at: int) -> int:\n{fills}    mut total = 0\n{reads}    return total\n\ndef crashing(at: int) -> int fails Crashed:\n    with launch(() => many(at))?:\n        pass\n    return 0\n\ndef main(stdout: Stdout):\n    rounds = 3\n    mut crashed = 0\n    for at in range(rounds):\n        got = crashing(at) except Crashed(): -1\n        if got < 0:\n            crashed += 1\n    stdout.print(crashed, many(40))\n"
    )
}

const FAILING_PARTWAY: &str = r#"error Refused:
    at: int

def checked(items: list[str], at: int) -> str fails Refused:
    if at >= len(items): fail Refused(at=at)
    return items[at]

def round(at: int) -> int fails Refused:
    mut held = [f"held through the round {at}, long enough to need a block of its own"]
    held.append(f"and {at}, long enough to need a block of its own")
    first = checked(held, at % 3)?
    both = checked([f"left {at}, long enough to need a block of its own"], 0)? + checked([f"right {at}, long enough to need a block of its own"], at % 2)?
    return len(first) + len(both) + len(held)

def main(stdout: Stdout):
    rounds = 3
    mut failed = 0
    mut failed_many = 0
    for at in range(rounds):
        got = round(at) except Refused(): -1
        if got < 0:
            failed += 1
        made = many(at) except Refused(): -1
        if made < 0:
            failed_many += 1
    stdout.print(failed, failed_many)
"#;

/// [`FAILING_PARTWAY`] with `many`, a function of 50 lines that each make a list and a string
/// held only for the line, enough short-lived values for each failure to let go of its own where
/// it leaves. Round `at` fails at line `49 - at`.
fn failing_partway() -> String {
    let lines = (0..50).fold(String::new(), |mut lines, line| {
        let _ = writeln!(
            lines,
            "    total += len(checked([f\"line {line} of {{at}}, long enough to need a block of its own\"], (at + {line}) % 50 // 49)?)"
        );
        lines
    });
    format!(
        "{FAILING_PARTWAY}\ndef many(at: int) -> int fails Refused:\n    mut total = 0\n{lines}    return total\n"
    )
}

const CRASHING_PARTWAY: &str = r#"from std.concurrent import Crashed

def kept_then_crash(at: int):
    out = [f"item {i} of {100 // (10 - i)}, long enough to need a block of its own" for i in range(20)]
    print_nothing(out)

def keys_then_crash(at: int):
    words = [f"word {i}, long enough to need a block of its own" for i in range(20)]
    print_nothing(sorted(words, key=(word) => f"{word} {100 // (len(word) - 46)}"))

def print_nothing(words: list[str]):
    if len(words) == 12345:
        pass

def crashing(which: int) -> int fails Crashed:
    if which == 0:
        with launch(() => kept_then_crash(which))?:
            pass
    else:
        with launch(() => keys_then_crash(which))?:
            pass
    return 0

def main(stdout: Stdout):
    rounds = 3
    mut crashed = 0
    for _ in range(rounds):
        crashing_value = crashing(0) except Crashed(): 1
        crashed += crashing_value
        crashing_value2 = crashing(1) except Crashed(): 1
        crashed += crashing_value2
    stdout.print(crashed)
"#;

/// A run asked to audit its heap, by a runtime built without the audit, says that it checked
/// nothing and exits as a failed audit does. It used to say nothing and exit with 0, which reads
/// as a heap found right: a probe of a leak was misled that way. The tests' runtime has no audit,
/// as a release's hasn't.
#[test]
fn a_run_asked_to_audit_by_a_runtime_without_the_audit_says_so_and_fails() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("audit_not_built")?;
    let program = dir.join("audit_not_built.fen");
    std::fs::write(&program, "def main(stdout: Stdout):\n    stdout.print(\"ran\")\n    return\n")?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("audit_not_built"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let asked = Command::new(&executable).env("FENNEC_AUDIT", "1").output_within()?;
    let plain = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(asked.status.code(), Some(87));
    assert_eq!(String::from_utf8_lossy(&asked.stdout), "ran\n");
    assert_eq!(
        String::from_utf8_lossy(&asked.stderr),
        "heap audit: FENNEC_AUDIT is set, but this program's runtime was built without the heap audit, so \
         nothing was checked\n"
    );
    // Not asked, it runs as ever.
    assert_eq!(plain.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&plain.stderr), "");
    Ok(())
}

/// A key held in a block, a tuple's or a struct's, is let go of by every dict and set operation
/// it's given to: `in`, `get`, reading, setting, `+=`, `setdefault`, `update`, `remove`, `pop` and
/// iteration on a dict, and `add`, `in`, `remove`, `discard`, `update` and the set operations on a
/// set, for keys that are there and keys that aren't, on the main thread, in a launched task and
/// in `parallel`. And where a key that isn't there fails, in reading it, `+=`, `pop` and a set's
/// `remove`, each in a task it stops: the key goes, and so does the dict the task held. No block
/// is left.
///
/// Three things left blocks behind. `pop`, `remove` and `discard` never let go of the key they
/// were handed, a block a call: `dicts_large` ended with 1 live and `struct_keys_native` with 4.
/// Reading a key that isn't there left the key its failure was told of. And `pop` of one gave
/// back no dict with its failure, which native code stored over the dict before looking, losing
/// it and all it held.
#[test]
fn a_key_given_to_a_dict_or_a_set_is_let_go_of_whatever_comes_of_it() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("keys_let_go")?;
    let program = dir.join("keys_let_go.fen");
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/keys_let_go.fen"), &program)?;
    prints_with_nothing_left(&dir, &program, "3065\n3065\n4400\n3\n", &["1", "4"])
}

/// A task stopped while it waits in a call to the runtime leaves nothing behind. The call here is a
/// read with `timeout=`, whose `Duration` is a block made for the call: native code holds one
/// owner of it and the runtime's temporaries another. The task is stopped by its launcher leaving
/// through a failure, from `main` and from inside a task.
///
/// Both owners used to be left. Native code let go of what it made for a call's arguments only
/// after it had looked at whether the call failed, and a stopped task leaves there. And a task's
/// leftover temporaries were dropped after its blocks were handed over, when letting go of what
/// they held reached nothing. A pool's reset of a Postgres connection, cut short as its pool
/// ended, left the `Duration` this way.
///
/// A dict's read of a key it doesn't have had the same order: it stops its task, which left the
/// block made to pass the key. It's read in a task here, whose crash its launcher handles.
#[test]
fn a_task_stopped_in_a_call_to_the_runtime_lets_go_of_what_the_call_was_given() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("stopped_in_a_wait")?;
    let program = dir.join("stopped_in_a_wait.fen");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stopped_in_a_wait.fen"),
        &program,
    )?;
    let stopped = "Refused(why=\"leaving this way stops the task\")\n";
    prints_with_nothing_left(&dir, &program, &format!("{}1\n", stopped.repeat(2)), &["1", "4"])
}

/// The same stop, reaching the pieces of a comprehension the stopped task was parked in: each
/// piece waits in a read with `timeout=` on a worker of its own choosing, the task's stop is passed
/// on to it, and it lets go of what its call was given before what it made is handed back to the
/// task. Nothing's left live, from `main` and from inside a task.
#[test]
fn pieces_stopped_in_calls_to_the_runtime_let_go_of_what_the_calls_were_given() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("pieces_stopped_in_a_wait")?;
    let program = dir.join("pieces_stopped_in_a_wait.fen");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pieces_stopped_in_a_wait.fen"),
        &program,
    )?;
    let stopped = "Refused(why=\"leaving this way stops the task\")\n";
    prints_with_nothing_left(&dir, &program, &stopped.repeat(2), &["1", "4"])
}

/// Writes `megabytes` through `fs.create`, a megabyte at a time. The file takes its name only
/// when the block ends, synced, and what's written goes straight to the disk, so the program
/// holds next to nothing however big the file grows.
fn big_write(megabytes: usize) -> String {
    format!(
        "\
def write_big(fs: Fs) -> int fails IoError:
    chunk = \"fennec \" * 142857 + \"fox\"
    with fs.create(\"big.txt\")? as file:
        for _ in range({megabytes}):
            file.write_text(chunk)?
    return fs.metadata(\"big.txt\")?.size

def main(stdout: Stdout, fs: Fs):
    write_big_value = write_big(fs) except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other(): -1
    stdout.print(write_big_value)
"
    )
}

/// Builds and runs `big_write(megabytes)`, checking the file came out whole, nothing was left
/// beside it, and the program never held `most` bytes.
fn writes_in_little_memory(name: &str, megabytes: usize, most: u64) -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder(name)?;
    let program = dir.join("big.fen");
    std::fs::write(&program, big_write(megabytes))?;
    let executable = dir.join("big");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let (ran, peak) = with_peak_memory(&executable, &dir)?;
    let partial = std::fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .any(|entry| entry.file_name().to_string_lossy().ends_with(".fennec-partial"));
    std::fs::remove_dir_all(&dir)?;
    let size = megabytes * 1_000_002;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        format!("{size}\n"),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert!(!partial, "the file written beside big.txt was left behind");
    // What the program holds, which a sanitizer's own share is no part of: AddressSanitizer adds
    // about 20 MB to every run, and keeps back what's freed to catch a use after it, so under it
    // the bound measured the sanitizer. The builds without one hold every program to it.
    if let Some(peak) = measured(peak)
        && std::env::var_os("FENNEC_SANITIZE").is_none()
    {
        assert!(peak < most, "writing {megabytes} MB held {} MB", peak / (1024 * 1024));
    }
    Ok(())
}

/// 64 MB, where a program starts at about 5 MB: one that held its chunks would show at once.
#[test]
fn a_big_file_written_a_chunk_at_a_time_holds_little_memory() -> std::io::Result<()> {
    writes_in_little_memory("big-file", 64, 32 * 1024 * 1024)
}

/// The same with a gigabyte, run by hand: `cargo test -p fennec --test fennec -- --ignored
/// a_gigabyte`. It's too much time and disk for every gate.
#[test]
#[ignore = "writes a gigabyte"]
fn a_gigabyte_written_a_chunk_at_a_time_holds_little_memory() -> std::io::Result<()> {
    writes_in_little_memory("gigabyte-file", 1024, 200 * 1024 * 1024)
}

/// Writes 64 MB, then hashes it as it's read, a megabyte at a time, with `blake3` and `sha256`
/// of the file's chunks. The hashes are those of the whole text, and the program never holds
/// more than a few chunks.
const HASH_BIG_FILE: &str = "\
from std.crypto import blake3, sha256

def hashes(fs: Fs) -> list[str] fails IoError:
    chunk = \"fennec \" * 142857 + \"fox\"
    with fs.create(\"big.txt\")? as file:
        for _ in range(64):
            file.write_text(chunk)?
    mut found = list[str]()
    with fs.open(\"big.txt\")? as file:
        found.append(blake3(file.chunks(1000000)?))
    with fs.open(\"big.txt\")? as file:
        found.append(sha256(file.chunks(1000000)?))
    return found

def main(stdout: Stdout, fs: Fs):
    hashes_value = hashes(fs) except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other(): []
    for found in hashes_value:
        stdout.print(found)
";

/// The BLAKE3 and SHA-256 of `HASH_BIG_FILE`'s text, as the whole text hashed elsewhere gives
/// them.
const BIG_FILE_HASHES: &str = "\
b90b9707076bbeb116e530ba67192a831f21a039eaba115c14e0f3cac0b23586
e37d10b0cfad1de842e395ddc89deef2c86d9abe99d363ad67bd21b919128e69
";

/// 64 MB hashed as it's read holds next to nothing, as writing it does.
#[test]
fn a_big_file_hashed_a_chunk_at_a_time_holds_little_memory() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("hash-big-file")?;
    let program = dir.join("hash.fen");
    std::fs::write(&program, HASH_BIG_FILE)?;
    let executable = dir.join("hash");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let (ran, peak) = with_peak_memory(&executable, &dir)?;
    // The same program hashing a file of one chunk, a megabyte, for what any run holds anyway.
    let small = dir.join("hash_small.fen");
    std::fs::write(&small, HASH_BIG_FILE.replace("range(64)", "range(1)"))?;
    let small_executable = dir.join("hash_small");
    let built = fennec(&["build", &path(&small), "-o", &path(&small_executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let (_, small_peak) = with_peak_memory(&small_executable, &dir)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        BIG_FILE_HASHES,
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let (Some(peak), Some(small_peak)) = (measured(peak), measured(small_peak)) else { return Ok(()) };
    let mb = |bytes: u64| bytes / (1024 * 1024);
    // Hashing 64 MB a chunk at a time holds hardly more than hashing one chunk. Measured as what
    // it adds, since AddressSanitizer adds a share of its own to every run, which isn't what the
    // program holds: 13 MB hashing 64 MB here, and 21 MB under the sanitizer, 35 MB in CI's.
    assert!(
        peak.saturating_sub(small_peak) < 16 * 1024 * 1024,
        "hashing 64 MB held {} MB, against {} MB for one",
        mb(peak),
        mb(small_peak)
    );
    if std::env::var_os("FENNEC_SANITIZE").is_none() {
        assert!(peak < 32 * 1024 * 1024, "hashing 64 MB held {} MB", mb(peak));
    }
    Ok(())
}

/// A program that does next to nothing holds next to nothing: its first memory comes from Linux in
/// small pages. In huge ones, of 2 MB each, it held 6.5 MB, and Linux clearing them took half a
/// millisecond of every start.
#[test]
#[cfg(target_os = "linux")]
fn a_small_program_holds_little_memory() -> std::io::Result<()> {
    if !ready() || std::env::var_os("FENNEC_SANITIZE").is_some() {
        return Ok(());
    }
    let dir = folder("small_program_holds_little")?;
    let program = dir.join("hello.fen");
    std::fs::write(&program, "def main(stdout: Stdout):\n    stdout.print(\"hello\")\n")?;
    let executable = dir.join("hello");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let (ran, peak) = with_peak_memory(&executable, &dir)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "hello\n");
    if let Some(peak) = measured(peak) {
        assert!(peak < 5 * 1024 * 1024, "printing one line held {} KB", peak / 1024);
    }
    Ok(())
}

/// What a program printed, and the most memory it held, where `/usr/bin/time` can say.
fn with_peak_memory(executable: &Path, dir: &Path) -> std::io::Result<(Output, Option<u64>)> {
    peak_memory_of(executable, &[], dir)
}

/// What a `shared` value holds is freed when its last holder lets go, and what a write lock takes
/// out of one when the lock's block ends: 250 lists of 4 MB, a gigabyte in all, made one after
/// another in one function each way, hold a few of them at most, and leave nothing at the end.
#[test]
fn a_shared_value_goes_with_its_last_holder_and_what_a_lock_took_out_with_its_block() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = include_str!("../fixtures/shared_freed_with_its_last_holder.fen");
    prints_holding_nothing("shared_let_go", source, "9801\n")?;
    let dir = folder("shared_let_go_peak")?;
    let (program, executable) = (dir.join("let_go.fen"), dir.join("let_go"));
    std::fs::write(&program, source)?;
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let (ran, peak) = with_peak_memory(&executable, &dir)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "9801\n");
    if let Some(peak) = measured(peak) {
        assert!(peak < 100 * 1024 * 1024, "it held {} MB at once", peak / (1024 * 1024));
    }
    Ok(())
}

#[test]
fn an_optional_of_a_block_allocates_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "def find(names: list[str], wanted: str) -> str?:\n    for name in names:\n        if name == wanted: return name\n    return None\n\nstruct Seen:\n    last: str?\n\ndef main(stdout: Stdout):\n    names = [\"fox\", \"kit\", \"den\"]\n    mut seen = Seen(last=None)\n    mut hits = 0\n    for at in range(1000):\n        found = find(names, names[at % 3])\n        if found is not None:\n            hits += 1\n        seen.last = found\n    stdout.print(hits, seen.last, find(names, \"owl\"))\n";
    same_as_pinned("optional", source)?;
    let counts = counts_of("optional", source)?;
    let allocations = counts
        .split_whitespace()
        .skip_while(|word| *word != "allocations")
        .nth(1)
        .and_then(|number| number.parse::<u64>().ok());
    assert!(allocations.is_some_and(|count| count < 100), "{counts}");
    Ok(())
}

/// A struct, a tuple or an optional held in place in a local is let go of where it's read for
/// the last time, as a list or a string in one is, so what changes the same value further down
/// the function finds its lists with one owner. It was kept to the function's end: a struct
/// taken out of a field, changed and put back in an `if` was still an owner when the next call
/// took it out again, which copied its list each time. `json.loads` does exactly that to say why
/// a read failed. Each of the four shapes here copied a list a call, 350 copies in all.
#[test]
fn a_value_held_in_place_is_let_go_of_at_its_last_read() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("let_go_at_the_last_read")?;
    std::fs::write(
        dir.join("let_go_at_the_last_read.fen"),
        include_str!("../fixtures/let_go_at_the_last_read.fen"),
    )?;
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "let_go_at_the_last_read", how)?;
        assert_eq!(printed, "21250\n", "{how:?}");
        assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What the next test builds: std's `Heap` checked against a sorted list.
const HEAP_ORDER: &str = r#"from std.collections import Heap

struct Job:
    cost: int
    name: str

    def <(self, other: Job) -> bool:
        if self.cost != other.cost: return self.cost < other.cost
        return self.name < other.name

## The next state of a small generator, the same on every machine.
def next(seed: int) -> int:
    return (seed * 1_103_515_245 + 12_345) % 2_147_483_648

def main(stdout: Stdout):
    mut seed = 7
    mut wrong = 0
    mut popped = 0
    # Pushes and pops mixed, against a sorted list doing the same, at every size up to 60.
    for size in range(60):
        mut heap = Heap[int]()
        mut model = list[int]()
        for _ in range(size * 3):
            seed = next(seed)
            if seed % 3 == 0:
                got = heap.pop() else -1
                expected = model.pop(0) else -1
                if got != expected:
                    wrong += 1
                popped += 1
            else:
                item = seed // 65_536 % 50
                heap.push(item)
                model.append(item)
                model = sorted(model)
            if len(heap) != len(model):
                wrong += 1
        # What's left comes out in order.
        while len(model) > 0:
            if (heap.pop() else -1) != (model.pop(0) else -2):
                wrong += 1
        if heap.pop() is not None:
            wrong += 1
    # A heap made from a list gives it back sorted.
    mut items = list[int]()
    for _ in range(301):
        seed = next(seed)
        items.append(seed // 65_536 % 1000 - 500)
    mut made = Heap.of(items)
    mut drained = list[int]()
    while True:
        item = made.pop() else break
        drained.append(item)
    stdout.print(wrong, popped, drained == sorted(items), (made.peek() else 0))
    # Structs with a `<` of their own, and tuples, many of them equal in their first field.
    mut jobs = Heap[Job]()
    mut pairs = Heap[(int, str)]()
    for number in range(200):
        seed = next(seed)
        cost = seed // 65_536 % 10
        jobs.push(Job(cost=cost, name=f"j{number}"))
        pairs.push((cost, f"p{number}"))
    mut names = list[str]()
    mut last = Job(cost=-1, name="")
    mut ordered = True
    while True:
        job = jobs.pop() else break
        if job < last:
            ordered = False
        last = job
        names.append(job.name)
    mut first = (-1, "")
    while True:
        pair = pairs.pop() else break
        if pair < first:
            ordered = False
        first = pair
    stdout.print(len(names), ordered, names[0], names[199])
    return
"#;

/// std's `Heap` gives its items back smallest first: pushes and pops mixed at every size up to
/// 60 against a sorted list doing the same, a heap made from a list, and structs with a `<` of
/// their own and tuples, many of them equal in their first field. Everything's let go.
#[test]
fn a_heap_gives_its_items_back_smallest_first() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(printed_by("heap_order", HEAP_ORDER)?, "0 1768 True 0\n200 True j1 j93\n");
    assert!(counts_of("heap_order_counts", HEAP_ORDER)?.ends_with(" live 0"));
    Ok(())
}

/// A program that runs out of memory says so in Fennec's words, after what it printed, and ends
/// with 1, where Rust's allocator said "memory allocation of N bytes failed", a note about
/// `RUST_BACKTRACE`, and dumped core with exit code 134, the program's output lost. Linux only: an
/// address-space limit (`ulimit -v`) makes an allocation fail there, where macOS gives it and lets
/// the program fill memory. Once at once, a string doubling past the limit, and once a megabyte at
/// a time, in a task too.
#[cfg(target_os = "linux")]
#[test]
fn a_program_that_runs_out_of_memory_says_so_after_what_it_printed() -> std::io::Result<()> {
    // Not under a sanitizer: its runtime allocates through the system's allocator, which the
    // sanitizer replaces, and leaves mimalloc out, so there's no mimalloc to call the error handler
    // this checks. AddressSanitizer's own allocator stops the program in its words instead.
    if !ready()
        || !crate::executables::threads_runtime_built()
        || std::env::var_os("FENNEC_SANITIZE").is_some()
    {
        return Ok(());
    }
    let dir = folder("out_of_memory")?;
    let program = dir.join("out_of_memory.fen");
    std::fs::write(
        &program,
        "\
from std.concurrent import Crashed

## Holds a megabyte more each time round, until memory runs out.
def grow(stdout: Stdout):
    mut held: list[str] = []
    chunk = \"fennec \" * 149796
    for round in range(1000000):
        held.append(chunk + str(round))
    stdout.print(len(held))

def main(stdout: Stdout, args: Args) fails Crashed:
    stdout.print(\"started\")
    asked = args[0] if len(args) > 0 else \"\"
    match asked:
        case \"huge\":
            stdout.print(len(\"x\" * (1 << 40)))
        case \"task\":
            with launch(() => grow(stdout))?:
                pass
        case _:
            grow(stdout)
",
    )?;
    let executable = dir.join("out_of_memory");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    for how in ["huge", "grow", "task"] {
        // Three gigabytes of address space: room for the runtime, not for what the program asks.
        let ran = Command::new("sh")
            .args(["-c", "ulimit -v 3000000 && exec \"$0\" \"$1\"", &path(&executable), how])
            .env("FENNEC_THREADS", "4")
            .output_within()?;
        let (printed, said) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert_eq!((printed.as_ref(), ran.status.code()), ("started\n", Some(1)), "{how}: {said}");
        assert_eq!(said, "error: out of memory\n", "{how}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Eight ranges of a `parallel` call run out of memory at once, each doubling a string past an
/// address-space limit they share: the first to run out stops the program, and the others wait
/// for it, so it's said once and after what was printed. Each said it too, and the first's stop
/// could be cut short by another's, which ended the program while it was still writing (Fable 5.2's
/// review of #2278: the words came 2 to 4 times in 31 runs of 150). Run 20 times. Linux only, as
/// for one thread above: macOS gives what's asked and lets the program fill memory.
#[cfg(target_os = "linux")]
#[test]
fn ranges_running_out_of_memory_at_once_say_so_once() -> std::io::Result<()> {
    // Not under a sanitizer: its runtime allocates through the system's allocator, which the
    // sanitizer replaces, and leaves mimalloc out, so there's no mimalloc to call the error handler
    // this checks. AddressSanitizer's own allocator stops the program in its words instead.
    if !ready()
        || !crate::executables::threads_runtime_built()
        || std::env::var_os("FENNEC_SANITIZE").is_some()
    {
        return Ok(());
    }
    let dir = folder("out_of_memory_at_once")?;
    let program = dir.join("at_once.fen");
    std::fs::write(
        &program,
        "\
def asked(at: int) -> int:
    return len(\"x\" * (1 << 40)) + at

def main(stdout: Stdout):
    stdout.print(\"started\")
    lengths = [asked(at) for at in parallel(range(8))]
    stdout.print(sum(lengths))
",
    )?;
    let executable = dir.join("at_once");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    for run in 0..20 {
        // Three gigabytes of address space, as above.
        let ran = Command::new("sh")
            .args(["-c", "ulimit -v 3000000 && exec \"$0\"", &path(&executable)])
            .env("FENNEC_THREADS", "8")
            .output_within()?;
        let (printed, said) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert_eq!((printed.as_ref(), ran.status.code()), ("started\n", Some(1)), "run {run}: {said}");
        assert_eq!(said.matches("error: out of memory").count(), 1, "run {run}: {said}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Strings let go of where nothing takes them, and a `str?` from a dict of strings.
#[test]
fn strings_let_go_of_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "strings_let_go_of",
        r#"def main(stdout: Stdout):
    mut parts = ["a", "a much longer string than a header holds", "b", "c"]
    _ = parts.pop()
    _ = parts.pop(0)
    parts.remove_where((s) => len(s) > 10)
    stdout.print(parts)
    names: dict[str, str] = {"one": "uno", "long": "a value longer than twenty-three bytes"}
    for key in ["one", "long", "none"]:
        found: str? = names.get(key)
        stdout.print(found else "missing")
"#,
    )
}

/// What's in place goes with the block holding it, so freeing a deep one needs no stack of its
/// own and leaves nothing behind.
#[test]
fn a_type_holding_itself_through_a_list_allocates_no_block_of_its_own() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "enum Json:\n    Number(value: int)\n    Items(values: list[Json])\n\ndef main(stdout: Stdout):\n    mut items = []\n    for n in range(1000):\n        items.append(Json.Number(n))\n    stdout.print(Json.Items(items) == .Number(0))\n";
    let counts = counts_of("through_lists_blocks", source)?;
    assert!(count(&counts, "allocations") < Some(30), "{counts}");
    Ok(())
}

/// A boxed enum's case with no fields is one block for the whole run, so making it allocates
/// nothing.
#[test]
fn a_case_with_no_fields_allocates_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = format!(
        "{SHARED_LEAVES_TREE}def main(stdout: Stdout):\n    mut leaves = []\n    for _ in range(1000):\n        leaves.append(Tree.Leaf)\n    stdout.print(len(leaves), count(build(0)))\n"
    );
    let counts = counts_of("shared_leaves_counted", &source)?;
    assert!(count(&counts, "allocations") < Some(30), "{counts}");
    Ok(())
}

/// A boxed enum only generated code meets is made outside the runtime's table, and a run that
/// counts what it allocates still counts each one: a tree of 31 nodes is 31 allocations at least.
#[test]
fn native_blocks_are_counted() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source =
        format!("{SHARED_LEAVES_TREE}def main(stdout: Stdout):\n    stdout.print(count(build(5)))\n");
    let counts = counts_of("native_blocks_counted", &source)?;
    assert!(count(&counts, "allocations") >= Some(31), "{counts}");
    assert!(count(&counts, "allocations") < Some(60), "{counts}");
    Ok(())
}

/// Ordinary lines that make nothing, in `@hot` functions: each was refused, as what the source says
/// may allocate, though the native code never makes it, or allocated and needn't have.
const HOT_AND_FREE: &str = r#"from std.collections import Table

enum Shape:
    Round(radius: float)
    Named(name: str)

struct Unit:
    name: str
    hp: int

@hot
def letters(text: str) -> int:
    mut found = 0
    for letter in text:
        if letter == "a":
            found += 1
    return found

@hot
def walks(units: list[Unit], ages: dict[str, int], tags: set[str], table: Table[Unit]) -> int:
    mut total = 0
    for at, unit in enumerate(units):
        total += unit.hp * at
    for name, age in ages.items():
        total += len(name) + age
    for name in ages:
        total += len(name)
    for age in ages.values():
        total += age
    for tag in tags:
        total += len(tag)
    for unit in table:
        total += unit.hp
    return total + sum(age for age in ages.values())

@hot
def picks(names: list[str], units: list[Unit]) -> int:
    first = max(names)
    last = min(names, key=(name) => len(name))
    weakest = min(units, key=(unit) => unit.hp)
    return len(first) + len(last) + weakest.hp

@hot
def orders(short: str, long: str, n: int) -> int:
    pair = (n, long)
    shape = Shape.Named(long) if n > 3 else Shape.Round(1.5)
    match shape:
        case .Named(name):
            return pair[0] + len(name)
        case .Round(radius):
            return 1 if short < long else 2

@hot
def pops(ref names: list[str], ref ages: dict[str, int]) -> int:
    name = names.pop() else return 0
    age = ages.pop(name) else return 0
    return age

@hot
def empties(ref seen: set[str], ref ages: dict[str, int]) -> int:
    seen.clear()
    ages.clear()
    return len(seen) + len(ages)

def main(stdout: Stdout):
    long = "a text too long to be held inline é"
    names = [f"a name too long to be held inline, {at}" for at in range(2000)]
    units = [Unit(name, hp=at) for at, name in enumerate(names[:20])]
    ages = {name: at for at, name in enumerate(names[:20])}
    tags = set(names[:20])
    mut table = Table[Unit]()
    for unit in units:
        _ = table.add(unit)
    mut left = names
    mut left_ages = {name: 1 for name in names}
    mut seen = tags
    mut old = ages
    mut total = 0
    for n in range(ROUNDS):
        total += letters(long) + walks(units, ages, tags, table) + picks(names[0:20], units)
        total += orders("abc", long, n) + pops(ref left, ref left_ages) + empties(ref seen, ref old)
    stdout.print(total)
"#;

/// What `@hot` lets through allocates and copies nothing: the rounds past the first few add only
/// `main`'s own slice of the names.
#[test]
fn what_hot_code_may_do_makes_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let made = |rounds: &str| -> std::io::Result<[u64; 2]> {
        let source = HOT_AND_FREE.replace("ROUNDS", rounds);
        let counts = counts_of(&format!("hot_and_free_{rounds}"), &source)?;
        Ok(["allocations", "copies"].map(|what| count(&counts, what).unwrap_or_default()))
    };
    let ([few, few_copied], [many, many_copied]) = (made("10")?, made("1010")?);
    assert_eq!(many, few + 1000, "allocations in 10 rounds and in 1010");
    assert_eq!(many_copied, few_copied, "copies in 10 rounds and in 1010");
    Ok(())
}

/// Native blocks come from the allocator the runtime they're linked with uses: mimalloc in a plain
/// build, and the system's under either sanitizer, whose runtime leaves mimalloc out. Under the
/// thread sanitizer they once still asked for mimalloc, and such a program didn't link. A build's
/// LLVM text is kept and read, so this holds wherever the sanitized link itself can't run.
#[test]
fn native_blocks_come_from_the_allocator_each_sanitizer_links() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("native_allocator")?;
    let program = dir.join("tree.fen");
    std::fs::write(
        &program,
        format!("{SHARED_LEAVES_TREE}def main(stdout: Stdout):\n    stdout.print(count(build(5)))\n"),
    )?;
    for (sanitize, wanted, not) in [
        (None, "@mi_malloc(", "@malloc("),
        (Some("address"), "@malloc(", "@mi_malloc("),
        (Some("thread"), "@malloc(", "@mi_malloc("),
    ] {
        let home = dir.join(format!("home-{}", sanitize.unwrap_or("plain")));
        let mut command = crate::executables::fennec_command();
        command
            .args(["build", &program.to_string_lossy(), "-o", &dir.join("tree").to_string_lossy()])
            .env("FENNEC_HOME", &home)
            .env("FENNEC_LLVM_KEEP", "1")
            .env("FENNEC_NO_CACHE", "1")
            .env_remove("FENNEC_SANITIZE");
        if let Some(sanitize) = sanitize {
            command.env("FENNEC_SANITIZE", sanitize);
        }
        // Linking may fail where the sanitizer's runtime isn't there; the text is what's read.
        command.output_before(FENNEC_DEADLINE)?;
        let mut declared = String::new();
        let mut folders = vec![home.join("work")];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|ext| ext == "ll") {
                    let text = std::fs::read_to_string(&path)?;
                    declared.extend(
                        text.lines()
                            .filter(|line| line.starts_with("declare"))
                            .map(|line| format!("{line}\n")),
                    );
                }
            }
        }
        let shown = sanitize.unwrap_or("no sanitizer");
        assert!(declared.contains(wanted), "{shown}: native blocks don't come from {wanted}\n{declared}");
        assert!(!declared.contains(not), "{shown}: native blocks come from {not}\n{declared}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A program built for a heap audit, with `FENNEC_AUDIT=1`, keeps no native blocks: the audit
/// walks what the runtime holds, and can't see what a native block does. An enum of numbers and
/// itself gets a drop of its own in a plain build and none in an audited one, where its blocks
/// are the runtime's, and both print the same.
#[test]
fn a_program_built_for_a_heap_audit_keeps_no_native_blocks() -> std::io::Result<()> {
    // An audited build links the runtime with the audit in it.
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let mut drops = Vec::new();
    for audited in [false, true] {
        let dir = folder("audit_no_native")?;
        let (program, executable) = (dir.join("audit_no_native.fen"), dir.join("audit_no_native"));
        std::fs::write(&program, AUDIT_NO_NATIVE)?;
        let mut command = crate::executables::fennec_command();
        command.arg("build").arg(&program).arg("-o").arg(&executable);
        command.env("FENNEC_HOME", &dir).env("FENNEC_LLVM_KEEP", "1").env("FENNEC_NO_CACHE", "1");
        if audited {
            command.env("FENNEC_AUDIT", "1");
        } else {
            command.env_remove("FENNEC_AUDIT");
        }
        let built = command.output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).env_remove("FENNEC_AUDIT").output_within()?;
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "99
",
            "audited {audited}"
        );
        // The text of every function it built, kept under its home.
        let mut with_a_drop = 0;
        for work in std::fs::read_dir(dir.join("work"))?.flatten() {
            for kept in std::fs::read_dir(work.path())?.flatten() {
                if kept.path().extension().is_some_and(|ext| ext == "ll")
                    && std::fs::read_to_string(kept.path())?.contains("@\"fen_drop_")
                {
                    with_a_drop += 1;
                }
            }
        }
        drops.push(with_a_drop);
        std::fs::remove_dir_all(&dir)?;
    }
    let [plain, audited] = drops.as_slice() else { unreachable!("two builds") };
    assert!(*plain > 0, "a plain build's enum should be native");
    assert_eq!(*audited, 0, "an audited build kept a native drop");
    Ok(())
}

const AUDIT_NO_NATIVE: &str = r"enum Plain:
    End
    Two(left: Plain, right: Plain, n: int)

def chain(depth: int) -> Plain:
    mut made = Plain.End
    for at in range(depth):
        made = .Two(left=made, right=.End, n=at)
    return made

def top(depth: int) -> int:
    plain = chain(depth)
    match plain:
        case .Two(_, _, n):
            return n
        case _:
            return 0

def main(stdout: Stdout):
    stdout.print(top(100))
    return
";

/// Native blocks made in a launched task and in `parallel`'s workers are freed there: chains
/// through the first field, a block holding the one below it twice, and one subtree under two
/// roots, at 1, 4 and 18 threads, each printing the same with nothing left held, native blocks
/// counted, and holding little memory. A native block's shape word carries no thread's number, so
/// on any thread but the first each let-go was handed to the runtime, which knows no such block,
/// and none was ever freed: 80 chains of 100,000 held over a gigabyte.
#[test]
fn native_blocks_made_in_tasks_and_workers_are_freed_there() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    for (name, source, wanted, how) in [
        ("native_in_tasks", NATIVE_IN_TASKS, "done 1999980 999\n", &["--release"][..]),
        ("native_shared", NATIVE_SHARED, "done 3600000 3000\n", &[][..]),
        ("native_shared", NATIVE_SHARED, "done 3600000 3000\n", &["--release"][..]),
    ] {
        let dir = folder(name)?;
        let (program, executable) = (dir.join(format!("{name}.fen")), dir.join(name));
        std::fs::write(&program, source)?;
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.to_str().unwrap_or_default(), "-o", executable.to_str().unwrap_or_default()])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for threads in ["1", "4", "18"] {
            let set = [("FENNEC_COUNTS", "1"), ("FENNEC_THREADS", threads)];
            let (ran, peak) = peak_memory_with(&executable, &[], &set, &dir)?;
            let said = String::from_utf8_lossy(&ran.stderr).into_owned();
            assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted, "{name} {how:?} at {threads}: {said}");
            assert!(
                said.lines().any(|line| line.ends_with(" live 0")),
                "{name} {how:?} at {threads}: {said}"
            );
            // Freed as they go, the chains hold 6 to 74 MB here, by how many threads hold one at
            // once; never freed, 600 MB to 1.5 GB. A sanitizer's own share is no part of that.
            if let Some(peak) = measured(peak)
                && std::env::var_os("FENNEC_SANITIZE").is_none()
            {
                assert!(
                    peak < 300 * 1024 * 1024,
                    "{name} {how:?} at {threads} held {} MB",
                    peak / (1024 * 1024)
                );
            }
        }
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

const NATIVE_IN_TASKS: &str = r#"from std.concurrent import Crashed

enum Plain:
    End
    Two(left: Plain, right: Plain, n: int)

def plain_chain(depth: int) -> Plain:
    mut made = Plain.End
    for at in range(depth):
        made = .Two(left=made, right=.End, n=at)
    return made

def dropped(depth: int) -> int:
    plain = plain_chain(depth)
    match plain:
        case .Two(_, _, n):
            return n
        case _:
            return 0

def in_a_task(depth: int) fails Crashed:
    with launch(() => dropped(depth))?:
        pass

def main(stdout: Stdout):
    for round in range(60):
        in_a_task(100_000) except Crashed():
            stdout.print("the task crashed")
    mut sizes = [100_000 for _ in range(20)]
    for ref size in parallel(sizes):
        size = dropped(size)
    stdout.print("done", sum(sizes), dropped(1_000))
    return
"#;

const NATIVE_SHARED: &str = r#"from std.concurrent import Crashed

enum Plain:
    End
    Two(left: Plain, right: Plain, n: int)

def plain_chain(depth: int) -> Plain:
    mut made = Plain.End
    for at in range(depth):
        made = .Two(left=made, right=.End, n=at)
    return made

## A chain whose every block holds the one below it twice.
def doubled(depth: int) -> Plain:
    mut made = Plain.End
    for at in range(depth):
        made = .Two(left=made, right=made, n=at)
    return made

def top(made: Plain) -> int:
    match made:
        case .Two(_, _, n):
            return n
        case _:
            return -1

## One subtree under two roots, each let go of in turn, the subtree last held by the second.
def two_roots(depth: int) -> int:
    under = plain_chain(depth)
    first = Plain.Two(left=under, right=.End, n=1)
    second = Plain.Two(left=.End, right=under, n=2)
    return top(first) + top(second) + top(under)

def worked(depth: int) -> int:
    return top(plain_chain(depth)) + top(doubled(depth)) + two_roots(depth)

def in_a_task(depth: int) fails Crashed:
    with launch(() => worked(depth))?:
        pass

def main(stdout: Stdout):
    for round in range(40):
        in_a_task(50_000) except Crashed():
            stdout.print("the task crashed")
    mut sizes = [50_000 for _ in range(24)]
    for ref size in parallel(sizes):
        size = worked(size)
    stdout.print("done", sum(sizes), worked(1_000))
    return
"#;

/// Chains 200,000 deep let go of at 1, 4 and 18 threads, in dev and release, nothing left held:
/// enums of native blocks through their first field, one holding strings and a list where no
/// other thread runs and one holding numbers in a task and in `parallel`'s workers, and enums
/// through a list and a dict. A native drop recursing through `left` ran 200,000 calls deep,
/// past the thread sanitizer's stack, which then said a list was freed twice and hung.
#[test]
fn deep_chains_are_let_go_of_anywhere_with_no_stack() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    for (name, source, wanted) in [
        ("deep_threadless", DEEP_THREADLESS, "200032 35\n"),
        ("deep_threaded", DEEP_THREADED, "[599997, 2997, 599997] 599997\n"),
    ] {
        let dir = folder(name)?;
        let (program, executable) = (dir.join(format!("{name}.fen")), dir.join(name));
        std::fs::write(&program, source)?;
        for how in [&[][..], &["--release"][..]] {
            let args: Vec<&str> = ["build"]
                .into_iter()
                .chain(how.iter().copied())
                .chain([program.to_str().unwrap_or_default(), "-o", executable.to_str().unwrap_or_default()])
                .collect();
            let built = fennec(&args, &dir)?;
            assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
            for threads in ["1", "4", "18"] {
                let ran = Command::new(&executable)
                    .env("FENNEC_COUNTS", "1")
                    .env("FENNEC_THREADS", threads)
                    .output_within()?;
                let said = String::from_utf8_lossy(&ran.stderr).into_owned();
                assert_eq!(
                    String::from_utf8_lossy(&ran.stdout),
                    wanted,
                    "{name} {how:?} at {threads}: {said}"
                );
                assert!(
                    said.lines().any(|line| line.ends_with(" live 0")),
                    "{name} {how:?} at {threads}: {said}"
                );
            }
        }
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

const DEEP_THREADLESS: &str = r#"enum Plain:
    End
    Two(left: Plain, right: Plain, n: int)

enum Named:
    Leaf(name: str)
    Pair(left: Named, right: Named, label: str, tags: list[str])

def plain_chain(depth: int) -> Plain:
    mut made = Plain.End
    for at in range(depth):
        made = .Two(left=made, right=.End, n=at)
    return made

def named_chain(depth: int) -> Named:
    mut named = Named.Leaf(name="a leaf long enough for a block of its own")
    for at in range(depth):
        named = .Pair(left=named, right=.Leaf(name=f"<{at}>"), label="a label long enough for a block", tags=["t", f"tag {at}"])
    return named

def dropped(depth: int) -> int:
    plain = plain_chain(depth)
    named = named_chain(depth)
    mut total = 0
    match plain:
        case .Two(_, _, n):
            total += n
        case _:
            pass
    match named:
        case .Pair(_, _, label, tags):
            total += len(label) + len(tags)
        case _:
            pass
    return total

def main(stdout: Stdout):
    stdout.print(dropped(200_000), dropped(3))
    return
"#;

const DEEP_THREADED: &str = r#"from std.concurrent import Crashed

enum Plain:
    End
    Two(left: Plain, right: Plain, n: int)

enum Tree:
    Leaf(n: int)
    Branch(kids: list[Tree], n: int)

enum Map:
    Leaf(n: int)
    Branch(kids: dict[int, Map], n: int)

def plain_chain(depth: int) -> Plain:
    mut made = Plain.End
    for at in range(depth):
        made = .Two(left=made, right=.End, n=at)
    return made

def tree_chain(depth: int) -> Tree:
    mut made = Tree.Leaf(n=0)
    for at in range(depth):
        made = .Branch(kids=[made], n=at)
    return made

def map_chain(depth: int) -> Map:
    mut made = Map.Leaf(n=0)
    for at in range(depth):
        made = .Branch(kids={at: made}, n=at)
    return made

def dropped(depth: int) -> int:
    plain = plain_chain(depth)
    tree = tree_chain(depth)
    map = map_chain(depth)
    mut total = 0
    match plain:
        case .Two(_, _, n):
            total += n
        case _:
            pass
    match tree:
        case .Branch(_, n):
            total += n
        case _:
            pass
    match map:
        case .Branch(_, n):
            total += n
        case _:
            pass
    return total

def in_a_task(depth: int) fails Crashed:
    with launch(() => dropped(depth))?:
        pass

def main(stdout: Stdout):
    in_a_task(200_000) except Crashed():
        stdout.print("the task crashed")
    mut sizes = [200_000, 1_000, 200_000]
    for ref size in parallel(sizes):
        size = dropped(size)
    stdout.print(sizes, dropped(200_000))
    return
"#;

/// An optional of a heap type, a string, a list or a struct, popped from a list of them: by `pop()`
/// and `pop(at)`, kept or let go of with `_ =`, present or `None`, and taken out by `remove` and
/// `discard`. A list holds such an optional as an enum, its case first, where a local holds it as
/// a header or one word: popped whole, the case was taken for a string's first word, and letting
/// it go crashed (#2282). Each is what it was, with nothing left held.
#[test]
fn an_optional_of_a_heap_type_pops_out_of_a_list_as_it_was() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "pop_optional_heap",
        r#"struct Point:
    x: int

def main(stdout: Stdout):
    mut words = list[str?]()
    words.append("kit")
    words.append(None)
    words.append("a word long enough to be held in a block of its own")
    words.append("fox")
    popped_short = words.pop() else "none"
    popped_long = words.pop() else "none"
    popped_none = words.pop() else "none"
    stdout.print(popped_short, popped_long, popped_none, len(words))
    words.append("ash")
    popped_first = words.pop(0) else "none"
    _ = words.pop(0)
    stdout.print(popped_first, len(words), words.pop() else "empty")
    words.append("kit")
    words.append("elm")
    removed = words.remove("kit") else "none"
    words.discard("elm")
    stdout.print(removed, len(words))
    mut rows = list[list[int]?]()
    rows.append([1, 2])
    rows.append(None)
    rows.append([3])
    stdout.print(len((rows.pop() else None) else [9, 9, 9]), len((rows.pop() else None) else [9, 9, 9]), len((rows.pop(0) else None) else [9]), len(rows))
    rows.append([4, 5])
    _ = rows.pop(0)
    stdout.print(len(rows))
    mut points = list[Point?]()
    points.append(Point(x=5))
    points.append(None)
    points.append(Point(x=7))
    stdout.print(((points.pop() else None) else Point(x=0)).x, ((points.pop() else None) else Point(x=-1)).x, ((points.pop(0) else None) else Point(x=0)).x, len(points))
    points.append(Point(x=8))
    _ = points.pop()
    stdout.print(len(points))
    return
"#,
        "fox a word long enough to be held in a block of its own None 1\nkit 0 empty\nkit 0\n1 3 2 0\n0\n7 -1 5 0\n0\n",
    )
}
