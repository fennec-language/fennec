//! Tasks, channels, `parallel` and deadlocks: what crosses between tasks, and what a task's end or crash leaves.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::executables::{FENNEC_DEADLINE, Running, Within, runtime_built};

use super::common::{
    apart_from, counts_of, cpu_with_the_sanitizers_cost, fennec, folder, measured, outcome, peak_memory_of,
    printed_by, prints_holding_nothing, prints_in_both_builds, prints_with_nothing_left, ready,
    same_as_expected_in_both_builds, same_as_pinned,
};

/// The same in a program with tasks, where a lock's value is read through the lock's edge: 2,000
/// pushes under the lock in `main` and 2,000 pushes and pops in a launched task copy nothing a
/// round. What the program copies is only what starting its task copies, the same program with no
/// locks at all. A field read under the lock once held owners of what it read, as letting go at the
/// lock's edge counted as a use, and they made every change copy.
#[test]
fn changing_a_list_in_a_shared_value_in_a_task_copies_nothing() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let locked =
        counts_of("shared_queue_in_a_task", include_str!("../fixtures/workers/shared_queue_in_a_task.fen"))?;
    let unlocked = counts_of(
        "shared_queue_no_locks",
        include_str!("../fixtures/workers/shared_queue_in_a_task_no_locks.fen"),
    )?;
    let copies = |counts: &str| counts.split_whitespace().nth(1).map(str::to_owned);
    assert!(copies(&locked).is_some(), "{locked}");
    assert_eq!(copies(&locked), copies(&unlocked), "{locked} against {unlocked}");
    Ok(())
}

/// A function that makes a value and never uses it builds in a program that launches a task and
/// has a `parallel` call, so runs on the runtime's threads. There a `shared` value is made a table
/// of its own, which can fail, so a function making one can fail even when nothing else in it can:
/// the analysis said it couldn't, and the build stopped with the backend's own error that it fails
/// where it worked out it can't (#2231). A `shared` int, struct, and struct holding a list, and a
/// list, dict, `Table`, text and struct, each made in a function of its own and let go of. It
/// prints what the reference evaluator prints, built either way. CI's workers jobs run it at 1, 4
/// and 8 threads.
#[test]
fn a_value_made_and_never_used_builds_beside_tasks() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds(
        "unused_values_made_beside_tasks",
        include_str!("../fixtures/workers/unused_values_made_beside_tasks.fen"),
        include_str!("../fixtures/workers/unused_values_made_beside_tasks.out"),
    )
}

/// A value that's out of the list or dict holding it goes back when a crash leaves the function,
/// before anything looks at what it came out of. Taken out by a method on it or by hand, in the
/// function that made the list or dict, in one handed it by `ref`, in a struct through `ref self`,
/// and in a function handed part of what a lock holds, a task then crashing partway:
/// - **Under a lock** the value is as it was before the lock. The rollback found the list or dict
///   still holding what was there when the value came out, let go of that a second time, and left
///   the lock's value holding a block that was gone.
/// - **With no lock** nothing the task made outlives it. What the value had come to hold was never
///   let go of.
///
/// It prints what the reference evaluator prints, on one thread and on four, with nothing left.
#[test]
fn a_value_out_of_its_list_or_dict_goes_back_when_a_task_crashes() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("taken_out_when_a_task_crashes")?;
    let program = dir.join("taken_out_when_a_task_crashes.fen");
    std::fs::write(&program, include_str!("../fixtures/workers/taken_out_when_a_task_crashes.fen"))?;
    let (program, executable) =
        (program.to_string_lossy().into_owned(), dir.join("taken_out_when_a_task_crashes"));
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
            let wanted = include_str!("../fixtures/workers/taken_out_when_a_task_crashes.out");
            let errors = String::from_utf8_lossy(&ran.stderr).into_owned();
            assert_eq!(printed, wanted, "{how:?}, {threads} threads: {errors}");
            assert!(ran.status.success(), "{how:?}, {threads} threads: {errors}");
            let counts = errors.lines().find(|line| line.starts_with("copies ")).unwrap_or_default();
            assert!(counts.ends_with(" live 0"), "{how:?}, {threads} threads: {counts}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A flat message crosses a channel as its words, through each thread's buffer, with a copy of each
/// block they name, and no block made for the message itself: a string, short, long and empty; a
/// struct of numbers, bools and a narrow number; one holding strings, an optional string and bytes;
/// and a struct of those inside another. Each arrives as sent, the sender keeps and changes its
/// own, and a message holding a list still goes as a block. It prints what it should in dev and
/// release, and ends with nothing held. CI runs it under the address and thread sanitizers, at 1,
/// 4 and 8 threads.
#[test]
fn a_flat_message_crosses_a_channel_as_its_words() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_holding_nothing(
        "flat_messages",
        include_str!("../fixtures/workers/flat_messages.fen"),
        include_str!("../fixtures/workers/flat_messages.out"),
    )
}

/// Enums in messages: an enum, a struct holding one, an enum holding another, a union and a struct
/// holding one, a struct holding an optional number, and an enum with a case holding a list, which
/// isn't flat. A struct holding a flat enum crosses as its words, with a copy of the blocks only its
/// case names. Each case arrives as sent while the sender changes its own. It prints what it should
/// in dev and release, and ends with nothing held. CI runs it under the address and thread
/// sanitizers, at 1, 4 and 8 threads.
#[test]
fn an_enum_in_a_message_crosses_whole_as_its_words_or_a_block() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_holding_nothing(
        "enum_messages",
        include_str!("../fixtures/workers/enum_messages.fen"),
        include_str!("../fixtures/workers/enum_messages.out"),
    )
}

/// Every other way a missing value goes to another task, pinned beside the lock: a `str?`, a
/// `list[int]?` and a `dict[str, int]?` that are `None`, in a tuple and in a struct, sent on a
/// channel by this thread and by a task that captured them, handed to `parallel` as items and given
/// back by it, and put in a `shared` list alone and in a struct. Each comes out `None`, and an
/// empty string, list or dict beside it comes out empty.
#[test]
fn optionals_that_are_none_reach_another_task_as_none_every_way() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds("none_crosses_every_way", NONE_EVERY_WAY, NONE_EVERY_WAY_PRINTS)?;
    assert!(counts_of("none_crosses_every_way_counts", NONE_EVERY_WAY)?.ends_with(" live 0"));
    Ok(())
}

const NONE_EVERY_WAY: &str = r#"# Optionals that are `None` going every way a value goes to another task: a channel, a task's
# captures, `parallel`'s items and what it gives back, and a lock, for `str?`, `list[int]?` and
# `dict[str, int]?`, each inside a tuple, and where one can be, alone.

from std.concurrent import Closed, Crashed, Sender, channel

struct Maybes:
    text: str?
    items: list[int]?
    counts: dict[str, int]?

def echo_text(back: Sender[(int, str?)], one: (int, str?)):
    back.send(one) except Closed():
        pass

def echo_all(back: Sender[Maybes], one: Maybes):
    back.send(one) except Closed():
        pass

def same(one: str?) -> str?:
    return one

def is_none(one: str?) -> bool:
    return one == None

def put_list(out: shared list[list[int]?], one: list[int]?):
    lock out as ref held:
        held.append(one)
    return

def put_dict(out: shared list[dict[str, int]?], one: dict[str, int]?):
    lock out as ref held:
        held.append(one)
    return

def put_all(out: shared list[Maybes], one: Maybes):
    lock out as ref held:
        held.append(one)
    return

def main(stdout: Stdout, args: Args) fails Crashed:
    # No arguments are given, so each of these is `None`, but the compiler can't know it.
    given = len(args) > 4
    no_text: str? = "given" if given else None
    no_list: list[int]? = [1] if given else None
    no_dict: dict[str, int]? = {"a": 1} if given else None
    texts: list[str?] = [no_text, "", "short", "a text long enough for a block of its own"]
    # A channel, sent by this thread and by a task that captured the value.
    with channel[(int, str?)](size=8) as box:
        for at in range(len(texts)):
            pair = (at, texts[at])
            box.sender().send(pair) except Closed():
                pass
            with launch(() => echo_text(box.sender(), pair))?:
                pass
        got = [box.receive() else (9, "closed") for at in range(8)]
        stdout.print(got)
        stdout.print(got[0][1] == None, got[1][1] == None, got[2][1] == None, got[2][1] == "", got[3] == (1, ""))
    nothing = Maybes(text=no_text, items=no_list, counts=no_dict)
    empty = Maybes(text="", items=[], counts={})
    with channel[Maybes](size=4) as box:
        box.sender().send(nothing) except Closed():
            pass
        with launch(() => echo_all(box.sender(), nothing))?:
            pass
        box.sender().send(empty) except Closed():
            pass
        got = [box.receive() else empty for at in range(3)]
        stdout.print(got)
        stdout.print(got[0] == nothing, got[1] == nothing, got[2] == empty, got[1].items == None, got[1].counts == None, got[2].items == None)
    # `parallel`'s items, and what it gives back.
    back = [same(one) for one in parallel(texts)]
    nones = [is_none(one) for one in parallel(texts)]
    stdout.print(back, back == texts, nones)
    # A lock, for a list and a dict that may be missing, alone and in a struct.
    shared lists = list[list[int]?]()
    shared dicts = list[dict[str, int]?]()
    shared alls = list[Maybes]()
    with launch(() => put_list(lists, no_list))?:
        pass
    put_list(lists, no_list)
    put_list(lists, [])
    with launch(() => put_dict(dicts, no_dict))?:
        pass
    put_dict(dicts, no_dict)
    put_dict(dicts, {})
    with launch(() => put_all(alls, nothing))?:
        pass
    put_all(alls, nothing)
    put_all(alls, empty)
    lock lists as held:
        stdout.print(held, held[0] == None, held[1] == None, held[2] == None)
    lock dicts as held:
        stdout.print(held, held[0] == None, held[1] == None, held[2] == None)
    lock alls as held:
        stdout.print(held)
        stdout.print(held[0] == nothing, held[1] == nothing, held[2] == empty, held[0].text == None, held[2].text == None)
    return
"#;

const NONE_EVERY_WAY_PRINTS: &str = r#"[(0, None), (0, None), (1, ""), (1, ""), (2, "short"), (2, "short"), (3, "a text long enough for a block of its own"), (3, "a text long enough for a block of its own")]
True True False True True
[Maybes(text=None, items=None, counts=None), Maybes(text=None, items=None, counts=None), Maybes(text="", items=[], counts={})]
True True True True True False
[None, "", "short", "a text long enough for a block of its own"] True [True, False, False, False]
[None, None, []] True True False
[None, None, {}] True True False
[Maybes(text=None, items=None, counts=None), Maybes(text=None, items=None, counts=None), Maybes(text="", items=[], counts={})]
True True True True False
"#;

/// A channel whose block ends by an `else return` or an `else fail` is closed and freed, so a
/// launched task still holding a Sender for it is told `Closed` when it sends, rather than its
/// message going nowhere.
#[test]
fn a_send_to_a_channel_whose_block_left_from_an_else_is_closed() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds(
        "channel_dropped_by_an_else",
        include_str!("../fixtures/channel_dropped_by_an_else.fen"),
        "gave up -2\nfailed out\nclosed\nclosed\n",
    )
}

/// The same when the block ends by a `return` from the one case of `except TimedOut() | Closed():`,
/// or from a `case` arm under `except why:`: the channel is closed, as the block's way out runs
/// its cleanup from there too.
#[test]
fn a_send_to_a_channel_whose_block_left_from_an_except_case_is_closed() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    for name in ["channel_dropped_by_an_except_case", "channel_dropped_by_an_except_arm"] {
        let source = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/{name}.fen")),
        )?;
        prints_in_both_builds(name, &source, "gave up -2\nfailed out\nclosed\nclosed\n")?;
    }
    Ok(())
}

/// What the next test runs: three workers drain one queue, which its producer closes rather than
/// sending each a stop message, and then end; a send after the close fails; a task that's done
/// closes its `Sender`, so the loop reading the other end ends; and a channel to `.Every` closed
/// early lets its listener hear what was sent, then end.
const CLOSED_QUEUE: &str = r#"from std.concurrent import Channel, Closed, Crashed, Sender, channel

## Squares each job, until the queue is closed and drained.
def work(jobs: Channel[int], results: Sender[int]) fails Closed:
    for job in jobs:
        results.send(job * job)?

## Sends five numbers, then closes its end.
def produce(numbers: Sender[int]) fails Closed:
    for number in range(5):
        numbers.send(number)?
    numbers.close()

def main(stdout: Stdout) fails Closed | Crashed:
    with channel[int](size=4) as jobs, channel[int](size=32) as results:
        with launch(() => work(jobs, results.sender()))?:
            with launch(() => work(jobs, results.sender()))?:
                with launch(() => work(jobs, results.sender()))?:
                    for job in range(1, 21):
                        jobs.send(job)?
                    jobs.close()
        results.close()
        squares = [square for square in results]
        stdout.print(len(squares), sum(squares))
        jobs.send(1) except Closed():
            stdout.print("closed")
    with channel[int](size=2) as numbers:
        with launch(() => produce(numbers.sender()))?:
            stdout.print(sum(number for number in numbers))
    with channel[int](size=4, to=.Every) as news:
        heard = news.inbox()
        news.send(1)?
        news.send(2)?
        news.close()
        stdout.print([number for number in heard])
"#;

/// `close()` ends a queue before its block does: workers reading it drain what's left and end,
/// with no stop message each, which a pool of them needed before.
#[test]
fn workers_drain_a_closed_queue_then_end() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds("closed_queue", CLOSED_QUEUE, "20 2870\nclosed\n10\n[1, 2]\n")
}

/// Builds `tests/fixtures/deadlocks/{name}.fen` and runs it `runs` times each on 1, 4, 8 and 16
/// threads, wanting what it prints, what it says and its exit code every time. Where it's said a
/// failure happened, its folder is `<dir>`.
fn deadlock_fixture_runs_as(name: &str, runs: usize, wanted: (&str, &str, i32)) -> std::io::Result<()> {
    deadlock_fixture_runs_with(name, runs, &[], wanted)
}

/// `deadlock_fixture_runs_as`, with `env` set for each run.
fn deadlock_fixture_runs_with(
    name: &str,
    runs: usize,
    env: &[(&str, &str)],
    (out, err, code): (&str, &str, i32),
) -> std::io::Result<()> {
    let dir = folder(&format!("deadlocks-{name}"))?;
    let program = dir.join(format!("{name}.fen"));
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/deadlocks/{name}.fen")),
        &program,
    )?;
    let executable = dir.join(name);
    let (source, built_as) = (program.to_string_lossy(), executable.to_string_lossy());
    let built = fennec(&["build", &source, "-o", &built_as], &dir)?;
    assert!(built.status.success(), "{name}: {}", String::from_utf8_lossy(&built.stderr));
    for threads in ["1", "4", "8", "16"] {
        for _ in 0..runs {
            let ran = Command::new(&executable)
                .env("FENNEC_THREADS", threads)
                .envs(env.iter().copied())
                .output_within()?;
            // As `apart_from` writes it: `<dir>/`, whatever the system's separator.
            let said = apart_from(&dir, outcome(&ran));
            assert_eq!(
                (said.0.as_str(), said.1.as_str(), said.2),
                (out, err, Some(code)),
                "{name} on {threads} threads"
            );
        }
    }
    Ok(())
}

/// A deadlock recorded replays to the same report: each program that deadlocks in the tests below,
/// recorded at 4 threads, says its deadlock and ends with 1, and its recording ends with the
/// deadlock's lines. Replayed, at 1, 4 and 16 threads, each task's waits past its recording's end
/// are the ones it was in, so the check finds the same deadlock, prints the same, and ends with 1.
#[test]
fn a_recorded_deadlock_replays_to_the_same_report() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let deadlocking = [
        "receive_alone",
        "each_other",
        "block_end",
        "send_full",
        "last_ends",
        "inside_a_task",
        "stuck_ranges",
        "stuck_ranges_in_task",
        "nested_call",
        "ring",
        "sibling_fails",
        "two_fail",
        "sibling_crashes",
        // Ranges a failure kept from starting, logged as they're kept, since the call's end, where
        // they were logged, never comes; and tasks whose numbers depend on which range launched
        // first, which a replay says as its recording did (Fable 5.2's review, 2026-11-20).
        "skipped_would_wait",
        "range_at_block_end",
        // A listener's receive on a channel to `.Every` waits past its recording's end, as any
        // receive with no time limit does (#2430).
        "listener_alone",
        "listener_in_a_task",
    ];
    for name in deadlocking {
        let dir = folder(&format!("deadlock-replays-{name}"))?;
        let program = dir.join(format!("{name}.fen"));
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/deadlocks/{name}.fen")),
            &program,
        )?;
        let log = dir.join("run.log");
        // What it printed, and what it said from the deadlock on: a build that isn't cached says
        // hints of its own first, which only the recording, building it, may have.
        let said = |ran: &Output| {
            let errors = String::from_utf8_lossy(&ran.stderr).into_owned();
            let deadlock =
                errors.find("error: ").and_then(|at| errors.get(at..)).unwrap_or(&errors).to_owned();
            (String::from_utf8_lossy(&ran.stdout).into_owned(), deadlock, ran.status.code())
        };
        let recorded = said(
            &crate::executables::fennec_command()
                .args(["run", "--no-test", "--record", &log.to_string_lossy()])
                .arg(&program)
                .current_dir(&dir)
                .env("FENNEC_THREADS", "4")
                .output_within()?,
        );
        assert!(
            recorded.1.starts_with("error: a deadlock") && recorded.2 == Some(1),
            "{name} recorded: {recorded:?}"
        );
        // Many times where which task got which number is the run's own.
        let times = if name == "range_at_block_end" { 24 } else { 1 };
        for threads in ["1", "4", "16"] {
            for _ in 0..times {
                let replayed = crate::executables::fennec_command()
                    .args(["replay", &log.to_string_lossy()])
                    .current_dir(&dir)
                    .env("FENNEC_THREADS", threads)
                    .output_within()?;
                assert_eq!(said(&replayed), recorded, "{name} replayed at {threads} threads");
            }
        }
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

/// When `main` and every task wait on each other for good, in channel sends and receives and at
/// blocks' ends with no time limit, the program stops with exit code 1, after what it printed,
/// saying who waits for what, as Go's "all goroutines are asleep" does. Without threads, `main`
/// alone; with them, two tasks on each other's channels, a task at a full channel, the last task
/// that could move ending, and a task waiting at a block's end of its own. A listener of a channel
/// to `.Every` with nothing new for it is one of the waits too: `main`'s, with a message kept from
/// before it listened, and a task's (#2430).
#[test]
fn a_deadlock_stops_the_program_and_says_who_waits_for_what() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let error = "error: a deadlock: every task is waiting for another, and nothing can wake them\n";
    let main_for =
        |task: u32| format!("  main is waiting at the end of a `with launch` block, for task {task}\n");
    let receives = |task: u32| format!("  task {task} is waiting to receive on a channel that's empty\n");
    let listens = |who: &str| {
        format!(
            "  {who} is waiting to receive as a listener of a channel to `.Every`, with nothing new for it\n"
        )
    };
    let cases = [
        ("receive_alone", "before\n", "  main is waiting to receive on a channel that's empty\n".to_owned()),
        ("each_other", "both launched\n", format!("{}{}{}", main_for(2), receives(1), receives(2))),
        ("block_end", "launched\n", format!("{}{}", main_for(1), receives(1))),
        (
            "send_full",
            "launched\n",
            format!("{}  task 1 is waiting to send on a channel that's full\n", main_for(1)),
        ),
        ("last_ends", "napped\n", format!("{}{}", main_for(2), receives(2))),
        ("listener_alone", "listening\n", listens("main")),
        ("listener_in_a_task", "launched\n", format!("{}{}", main_for(1), listens("task 1"))),
        (
            "inside_a_task",
            "launched inside\n",
            format!(
                "{}  task 1 is waiting at the end of a `with launch` block, for task 2\n{}",
                main_for(1),
                receives(2)
            ),
        ),
    ];
    for (name, printed, lines) in cases {
        deadlock_fixture_runs_as(name, 1, (printed, &format!("{error}{lines}"), 1))?;
    }
    Ok(())
}

/// A waiting `parallel` call's join is a stuck wait too, so a deadlock through its ranges stops the
/// program and says each range, by its call and where it starts: four ranges receiving on a channel
/// nobody sends to, from `main` and from a launched task; a range whose call of its own runs its
/// ranges in it, there being no other worker to give them to; three ranges in a ring of channels;
/// and a range waiting on one that failed or crashed first, which the join's line says: the lowest,
/// when two have.
#[test]
fn a_deadlock_through_a_parallel_calls_ranges_says_each_range() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let error = "error: a deadlock: every task is waiting for another, and nothing can wake them\n";
    let receives = |ranges: std::ops::Range<u32>, call: &str| -> String {
        ranges.fold(String::new(), |mut lines, range| {
            let _ = writeln!(
                lines,
                "  range {range} of {call}'s `parallel` call is waiting to receive on a channel that's empty"
            );
            lines
        })
    };
    let joins = "  main is waiting for the ranges of its `parallel` call";
    let in_task = format!(
        "  main is waiting at the end of a `with launch` block, for task 1\n  \
         task 1 is waiting for the ranges of its `parallel` call\n{}",
        receives(0..4, "task 1")
    );
    let cases = [
        ("stuck_ranges", "", format!("{joins}\n{}", receives(0..4, "main"))),
        ("stuck_ranges_in_task", "", in_task),
        ("nested_call", "", format!("{joins}\n{}", receives(1..2, "main"))),
        ("ring", "made the ring\n", format!("{joins}\n{}", receives(0..3, "main"))),
        ("sibling_fails", "", format!("{joins}, whose range 1 failed\n{}", receives(0..1, "main"))),
        ("two_fail", "", format!("{joins}, whose range 1 failed\n{}", receives(0..1, "main"))),
        (
            "sibling_crashes",
            "",
            format!("{joins}, whose range 1 crashed: division by zero\n{}", receives(0..1, "main")),
        ),
    ];
    for (name, printed, lines) in cases {
        deadlock_fixture_runs_as(name, 1, (printed, &format!("{error}{lines}"), 1))?;
    }
    Ok(())
}

/// A waiting `parallel` call's join is never taken for a deadlock while something can still end
/// it: later ranges still queued that send to earlier ones waiting, from `main` and from a task;
/// ranges waiting on a task that sends after a nap; a reduction whose ranges pass a token round; a
/// task's call stopped while its ranges wait; ranges waiting when a task their caller launched
/// crashes; and calls one after another, each a quick hand-off,
/// the workers asleep as each call's first job is pushed. Napping before each call, each woken
/// worker is held 20 ms before it says it's awake (`FENNEC_TEST_SLOW_WAKE_MS`, which only a debug
/// build reads), so the check finds every worker asleep while the call's job is queued: its look
/// at the queues is what keeps it from a report then. (From Fable 5.2's review of the design.)
#[test]
fn a_parallel_call_that_can_still_end_is_never_a_deadlock() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let refused = "Refused(why=\"leaving this way stops the task\")\n".repeat(5);
    let cases = [
        ("queued", "4600\n"),
        ("task_queued", "4600\n"),
        ("late_sender", "490\n"),
        ("reduce_waiting", "24600\n"),
        ("stopped_partway", &refused),
        ("two_calls", "2100\n"),
    ];
    for (name, printed) in cases {
        deadlock_fixture_runs_as(name, 5, (printed, "", 0))?;
    }
    // A crash of a task main launched, while a call's ranges wait, cuts their waits short: the call
    // ends, and the block's end says the crash.
    let mut crashed = String::new();
    for turn in 0..8 {
        let _ = writeln!(crashed, "{turn} it crashed");
    }
    // Each says where it happened, as a crash on `main` does (#2045), that a task crashed, and
    // where it was launched (#3001).
    let said = "error: a task crashed: index 5 is out of range for length 2\n --> <dir>/crash_under_join.fen:9:12\n  |\n\
                9 |     return numbers[5]\n  |            ^^^^^^^^^^\n  |\n  = in `crashes`\n  = in a task launched at <dir>/crash_under_join.fen:22:21\n"
        .repeat(8);
    deadlock_fixture_runs_as("crash_under_join", 5, (&crashed, &said, 0))?;
    deadlock_fixture_runs_with("two_calls_napping", 5, &[("FENNEC_TEST_SLOW_WAKE_MS", "20")], ("42\n", "", 0))
}

/// A task waiting on the disk holds up only itself: on one thread, one whose read waits, here on a
/// pipe nothing has written to, lets `main` go on to print and then write what it waits for. It's
/// a Unix pipe, the one file whose read waits for as long as a test needs.
#[cfg(unix)]
#[test]
fn a_task_waiting_on_the_disk_holds_up_only_itself() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let source = "from std.concurrent import Closed, Sender, channel

def reads(fs: Fs, results: Sender[str]) fails IoError | Closed:
    results.send(fs.read_text(\"a_pipe\")?)?

def main(fs: Fs, process: Process, clock: Clock, stdout: Stdout):
    _ = process.run(\"mkfifo\", [\"a_pipe\"])?
    with channel[str](size=1) as results:
        with launch(() => reads(fs, results.sender()))?:
            clock.sleep(100ms)
            stdout.print(\"the rest goes on\")
            fs.write_text(\"a_pipe\", \"what it waited for\")?
            stdout.print(results.receive())
";
    let dir = folder("disk_wait")?;
    let (program, executable) = (dir.join("disk_wait.fen"), dir.join("disk_wait"));
    std::fs::write(&program, source)?;
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).current_dir(&dir).env("FENNEC_THREADS", "1").output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "the rest goes on\nwhat it waited for\n",
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    Ok(())
}

/// A wait that something can still end is never taken for a deadlock: a receive with a time limit;
/// one whose sender naps first; a listener of a channel to `.Every` whose sender naps first; one a crash of the task its code launched cuts short, which
/// changes nothing on the channel; a task stopped while it counts that only then comes to a
/// receive, while its launcher waits at the block's end with no time limit left (from Fable 5.2's
/// review of the design); and, where there's `sleep` to run, a task waiting on `main` while `main`
/// runs a process.
#[test]
fn a_wait_something_can_still_end_is_never_a_deadlock() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let mut cases = vec![
        ("timeout_fine", "gave up\n", ""),
        ("sender_naps", "7\n", ""),
        ("listener_naps", "heard 1\nheard 2\nheard 3\n", ""),
        (
            "crash_wakes",
            "it crashed\n",
            "error: a task crashed: index 5 is out of range for length 2\n  --> <dir>/crash_wakes.fen:10:18\n   |\n\
             10 |     stdout.print(numbers[5])\n   |                  ^^^^^^^^^^\n   |\n   = in `crashes`\n  = in a task launched at <dir>/crash_wakes.fen:14:21\n",
        ),
        ("stopped_counting", "counted True\nthe block is over\n", ""),
    ];
    // It runs `sleep`, which Windows doesn't have.
    if cfg!(unix) {
        cases.push(("process_waits", "heard 1\n", ""));
    }
    for (name, printed, said) in cases {
        deadlock_fixture_runs_as(name, 5, (printed, said, 0))?;
    }
    Ok(())
}

/// `main` in each wait that only a task it launched can end comes out of it, at every thread count:
/// sending to a full channel the task drains after a nap, taking a lock the task holds while it
/// counts, and at its block's end while the task naps (with `sender_naps`' receive and
/// `stopped_counting`'s block's end, above). At one thread `main` and its task are on two threads
/// today. These are what `main` run as a task, on the one thread, would have to keep passing: each
/// of these waits would have to park, not hold the thread. Each is also recorded at 4 threads and
/// replays to the same at 1 and 4, `main` waiting for the task's turns.
#[test]
fn a_wait_only_a_task_can_end_in_main_ends_at_every_thread_count() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let cases = [
        ("main_sends_drained", "1275\n"),
        ("main_waits_for_a_lock", "seen 50821\n"),
        ("main_at_block_end", "the task woke\nthe block is over\n"),
    ];
    for (name, printed) in cases {
        deadlock_fixture_runs_as(name, 3, (printed, "", 0))?;
        let dir = folder(&format!("main-waits-replays-{name}"))?;
        let program = dir.join(format!("{name}.fen"));
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/deadlocks/{name}.fen")),
            &program,
        )?;
        let log = dir.join("run.log");
        let recorded = crate::executables::fennec_command()
            .args(["run", "--no-test", "--record", &log.to_string_lossy()])
            .arg(&program)
            .current_dir(&dir)
            .env("FENNEC_THREADS", "4")
            .output_within()?;
        assert_eq!(
            (String::from_utf8_lossy(&recorded.stdout).as_ref(), recorded.status.code()),
            (printed, Some(0)),
            "{name} recorded: {}",
            String::from_utf8_lossy(&recorded.stderr)
        );
        for threads in ["1", "4"] {
            let replayed = crate::executables::fennec_command()
                .args(["replay", &log.to_string_lossy()])
                .current_dir(&dir)
                .env("FENNEC_THREADS", threads)
                .output_within()?;
            assert_eq!(
                (String::from_utf8_lossy(&replayed.stdout).as_ref(), replayed.status.code()),
                (printed, Some(0)),
                "{name} replayed at {threads} threads: {}",
                String::from_utf8_lossy(&replayed.stderr)
            );
        }
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

/// A launched task that crashes inside a `with` runs its source's cleanup, which a failing `x = f()?`
/// or a `fail` in a loop ends, with its failure said under the task's crash, and the task's crash
/// still comes out as `Crashed`.
#[test]
fn a_crashing_task_s_cleanup_ends_where_it_fails_and_says_so() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("crash_cleanup_in_a_task")?;
    let program = dir.join("task.fen");
    std::fs::write(&program, include_str!("../fixtures/crash_cleanup_in_a_task.fen"))?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("task"));
    let output = output.to_string_lossy().into_owned();
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&output).output_within()?;
        let err = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "crashed, cleanup 9\ncrashed, cleanup 2\ncrashed, cleanup 4, ended 4\n",
            "{how:?}: {err}"
        );
        let notes: Vec<&str> = err.lines().filter(|line| line.starts_with("note: ")).collect();
        assert_eq!(
            notes,
            ["note: the cleanup failed: Refused(code=9)", "note: the cleanup failed: Refused(code=2)"],
            "{how:?}: {err}"
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// When two tasks of one `with` line fail, the first launched's failure comes out, and the other's
/// is a note on it: the outer block's task's failure takes the place of the inner one's as it
/// passes, and carries it. The inner one's was once dropped. Each task computes and then fails
/// with no wait between, so neither is stopped before it fails, and the block's code is stopped in
/// its sleep.
#[test]
fn two_failed_tasks_give_the_first_launched_s_failure_with_the_other_s_as_a_note() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("two_failed_tasks")?;
    let program = dir.join("two.fen");
    std::fs::write(
        &program,
        r#"from std.concurrent import Crashed

error First:
    def message(self) -> str:
        return "the first task failed"

error Second:
    def message(self) -> str:
        return "the second task failed"

def first(stdout: Stdout) fails First:
    total = sum(k % 3 for k in range(2_000_000))
    if total < 0:
        stdout.print(total)
    fail First()

def second(stdout: Stdout) fails Second:
    total = sum(k % 3 for k in range(1_000_000))
    if total < 0:
        stdout.print(total)
    fail Second()

def both(clock: Clock, stdout: Stdout) fails Crashed | First | Second:
    with launch(() => first(stdout))?, launch(() => second(stdout))?:
        clock.sleep(10s)
        stdout.print("the block's code is done")

def main(clock: Clock, stdout: Stdout) fails Crashed | First | Second:
    both(clock, stdout)?
"#,
    )?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("two"));
    let output = output.to_string_lossy().into_owned();
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&output).output_within()?;
        let err = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "", "{how:?}: {err}");
        assert!(err.starts_with("error: `main` failed: the first task failed\n"), "{how:?}: {err}");
        let notes: Vec<&str> = err.lines().filter(|line| line.starts_with("note: ")).collect();
        assert_eq!(notes, ["note: the second task failed"], "{how:?}: {err}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A task that crashes inside a `with` runs the block's `lend x except:` before its crash ends it,
/// and a task that doesn't runs the rest of the source instead.
#[test]
fn a_crashing_task_runs_its_blocks_cleanup() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds(
        "task_crash_cleanup",
        r#"from std.concurrent import Crashed, Sender, TimedOut, channel

## Says `text` on `done`, whether or not anything's there to hear it.
def tell(done: Sender[str], text: str):
    done.send(text) except Closed():
        pass

def lent(done: Sender[str]) -> with int:
    lend 7 except:
        tell(done, text="crashed")
    tell(done, text="finished")

def job(done: Sender[str], at: int):
    with lent(done) as held:
        values = [1, 2, 3]
        print_nothing(values[at] + held)

def print_nothing(n: int):
    pass

## Runs a job in a task of its own, and says how its task ended.
def ran(done: Sender[str], at: int) -> str:
    _ = launched(done, at=at) except Crashed():
        return "crashed"
    return "ended"

def launched(done: Sender[str], at: int) fails Crashed:
    with launch(() => job(done, at))?:
        pass

def main(stdout: Stdout):
    with channel[str](size=4) as said:
        stdout.print(ran(said.sender(), at=1), said.receive() else "none")
        ended = ran(said.sender(), at=9)
        late = said.receive_within(1s) except TimedOut(): None
        stdout.print(ended, late else "none")
"#,
        "ended finished\ncrashed crashed\n",
    )
}

/// A task that fails ends its `with launch` block with its own failure, however the block is
/// going: a send to its inbox after it's failed meets a closed channel, but what comes out where
/// the block ends is the task's failure, not `Closed`. The task fails on the first message, on one
/// in the middle and on the last, and once not at all, on one thread and on eight.
#[test]
fn a_failed_tasks_failure_ends_its_block_not_the_closed_inbox() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("task_failure_not_closed")?;
    let program = dir.join("guard.fen");
    std::fs::write(
        &program,
        r#"from std.concurrent import Closed, Crashed, Inbox, TimedOut

error Refused:
    code: int

def guarding(inbox: Inbox[int], at: int) fails Refused:
    for number in inbox:
        if number == at:
            fail Refused(code=number)

def guard_all(items: list[int], at: int) fails Crashed | Closed | TimedOut | Refused:
    with launch((inbox) => guarding(inbox, at))? as sends:
        for item in items:
            sends.send(item)?

def outcome(items: list[int], at: int) -> str:
    guard_all(items, at) except why:
        case Refused(code):
            return f"refused {code}"
        case Closed():
            return "closed"
        case Crashed() | TimedOut():
            return "other"
    return "done"

def main(stdout: Stdout):
    items = [n for n in range(41)]
    for at in [0, 20, 40, 99]:
        stdout.print(outcome(items, at))
"#,
    )?;
    prints_with_nothing_left(&dir, &program, "refused 0\nrefused 20\nrefused 40\ndone\n", &["1", "8"])
}

/// `enumerate` and `zip` in a loop's header take one message at a time from an inbox, so each round
/// can answer its message and a `break` leaves while the channel is open. They gathered every
/// message first, so both loops waited for a close that comes after them.
#[test]
fn enumerate_and_zip_over_an_inbox_take_a_message_at_a_time() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("inbox_a_message_at_a_time")?;
    let program = dir.join("inbox_a_message_at_a_time.fen");
    std::fs::write(
        &program,
        r#"from std.concurrent import Closed, Crashed, Inbox, Sender, channel

def answer(inbox: Inbox[str], out: Sender[str]) fails Closed:
    for at, word in enumerate(inbox):
        out.send(f"{at} {word}")?
    return

def first_long(inbox: Inbox[str]) -> int?:
    for n, word in zip(range(99), inbox):
        if len(word) > 3: return n
    return None

def main(stdout: Stdout) fails Closed | Crashed:
    with channel[str](size=1) as answers:
        back = answers.sender()
        with launch((inbox) => answer(inbox, out=back), inbox_size=1)? as to_task:
            for word in ["ash", "kit", "vex"]:
                to_task.send(word)?
                stdout.print(answers.receive() else "nothing")
    with channel[str](size=4) as words:
        for word in ["ash", "kit", "raven", "vex"]: words.send(word)?
        stdout.print(first_long(words.inbox()), words.receive())
    return
"#,
    )?;
    prints_with_nothing_left(&dir, &program, "0 ash\n1 kit\n2 vex\n2 vex\n", &["1", "4"])
}

/// A message a task reads with `for ... in inbox` stays its own while it makes other values: a
/// struct's text and an enum case's text and list, checked with `==` after fifty other texts are
/// made, where a text freed under it read as one of those. Fable's thread-crossing reproducer, and
/// its three-case enum, which came out wrong silently.
#[test]
fn a_message_read_in_an_inbox_loop_stays_whole_while_the_task_makes_others() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("message_stays_whole")?;
    let program = dir.join("message_stays_whole.fen");
    std::fs::write(
        &program,
        r#"from std.concurrent import Closed, Crashed, Inbox, Sender, channel

struct Event:
    user: int
    text: str

enum Message:
    Said(text: str)
    Count(n: int)
    Many(texts: list[str])

def long(n: int) -> str:
    return "xxxxxxxxxxxxxxxxxxxxxxxxxx" + str(n % 9) + "y"

def filler() -> int:
    mut made = list[str]()
    for at in range(50):
        made.append("zzzzzzzzzzzzzzzzzzzzzzzzzz" + str(at % 9) + "!")
    return len(made)

def shown(message: Message) -> str:
    match message:
        case .Said(text):
            return f"said {text}"
        case .Count(n):
            return f"count {n}"
        case .Many(texts):
            joined = "".join(texts)
            return f"many {joined}"

def events(inbox: Inbox[Event], out: Sender[str]) fails Closed:
    for event in inbox:
        made = filler()
        out.send(f"{event.text}|{made}")?
    return

def messages(inbox: Inbox[Message], out: Sender[str]) fails Closed:
    for message in inbox:
        made = filler()
        out.send(f"{shown(message)}|{made}")?
    return

def main(stdout: Stdout) fails Closed | Crashed:
    mut wrong = 0
    with channel[str](size=4) as results:
        back = results.sender()
        with launch((inbox) => events(inbox, out=back), inbox_size=4)? as to_reader:
            for n in range(6):
                to_reader.send(Event(user=n, text=long(n)))?
                if (results.receive() else "nothing") != f"{long(n)}|50":
                    wrong += 1
        with launch((inbox) => messages(inbox, out=back), inbox_size=4)? as to_reader:
            for n in range(60):
                message = Message.Said(text=long(n)) if n % 3 == 0 else (Message.Count(n=n) if n % 3 == 1 else Message.Many(texts=[long(n), long(n + 1)]))
                to_reader.send(message)?
                if (results.receive() else "nothing") != f"{shown(message)}|50":
                    wrong += 1
    stdout.print("wrong", wrong)
    return
"#,
    )?;
    prints_with_nothing_left(&dir, &program, "wrong 0\n", &["1", "4"])
}

/// A struct field that starts as a module constant, pushed to and popped through `ref self` methods,
/// gives back what was pushed in a launched task as it does on the main thread, after the main
/// thread has read the constant over and over. Each read there once took the constant's count down,
/// below the mark the first launch shares never-freed blocks by, so the task's push was lost.
#[test]
fn a_constant_field_pushed_to_in_a_task_keeps_what_was_pushed() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds(
        "constant_field_in_task",
        r#"from std.concurrent import Crashed

error Oops:
    why: str

NOTHING = list[(str, int)]()

struct Holder:
    items = NOTHING

    def push(ref self, n: int):
        self.items.append(("x", n))

    def top(ref self) -> int fails Oops:
        last = self.items.pop() else fail Oops(why="empty")
        return last[1]

def whole() -> int fails Oops:
    mut holder = Holder()
    holder.push(7)
    return holder.top()? * 10 + len(NOTHING)

def reads() -> int:
    mut total = 0
    for _ in range(50):
        total += len(NOTHING)
    return total

## Called only on the main thread, so its code counts the constant there.
def main_reads() -> int:
    return len(NOTHING) + len(NOTHING) + len(NOTHING)

def in_task(stdout: Stdout) fails Oops:
    stdout.print("task:", whole()?, reads())

def main(stdout: Stdout) fails Oops | Crashed:
    # Kept to say after the task, which prints first.
    before = reads() + main_reads()
    first = whole()?
    with launch(() => in_task(stdout))?:
        pass
    stdout.print("main:", before, first, "after:", whole()?, len(NOTHING))
"#,
        "task: 70 0\nmain: 0 70 after: 70 0\n",
    )
}

/// What the main thread printed before a launch comes out before what the task prints, on its own
/// output, as it was printed first: the main thread's kept output is written as the task starts.
#[test]
fn what_was_printed_before_a_launch_comes_out_before_the_task_s() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds(
        "printed_before_launch",
        r#"from std.concurrent import Crashed

def tasked(stdout: Stdout):
    stdout.print("task")
    return

def main(stdout: Stdout) fails Crashed:
    stdout.print("before")
    with launch(() => tasked(stdout))?:
        pass
    stdout.print("after")
    return
"#,
        "before\ntask\nafter\n",
    )
}

/// A task that crashes while the code that launched it waits on a channel inside the `with launch`
/// block ends that wait, once nothing else that code launched is at work, so the block ends and
/// says `Crashed`, rather than leaving its launcher
/// waiting for good: a `receive` gives nothing, as from a closed channel, and a `send` fails with
/// `Closed`. On the main thread, and in a task that launched one, on one thread and on many.
#[test]
fn a_task_s_crash_ends_its_launcher_s_wait_on_a_channel() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("crash_ends_launcher_wait")?;
    let program = dir.join("crash_ends_wait.fen");
    std::fs::write(
        &program,
        r#"from std.concurrent import Channel, Closed, Crashed, Inbox, Sender, channel

# Crashes before it sends its answer.
def worker(out: Sender[int], n: int) fails Closed:
    short = [1, 2]
    out.send(short[n])?
    return

def waited(back: Sender[int], results: Channel[int]) -> int fails Closed | Crashed:
    mut got = 0
    with launch(() => worker(back, n=5))?:
        got = results.receive() else -1
    return got

def receives() -> str:
    with channel[int](size=1) as results:
        got = waited(results.sender(), results) except Crashed() | Closed():
            return "receive: crashed"
        return f"receive: {got}"

# Crashes at its first message, leaving its inbox full.
def reader(inbox: Inbox[int]) fails Closed:
    short = [1, 2]
    for n in inbox:
        _ = short[n + 5]
    return

def sent_until_closed() -> int fails Closed | Crashed:
    mut sent = 0
    with launch((inbox) => reader(inbox), inbox_size=1)? as to_reader:
        for n in range(100):
            to_reader.send(n) except Closed():
                break
            sent += 1
    return sent

def sends() -> str:
    _ = sent_until_closed() except Crashed() | Closed():
        return "send: crashed"
    return "send: ended"

# A task that launches the worker, and waits on it in its turn.
def middle(out: Sender[str]) fails Closed:
    out.send(receives())?
    return

def main(stdout: Stdout) fails Closed | Crashed:
    stdout.print(receives())
    stdout.print(sends())
    with channel[str](size=1) as said:
        with launch(() => middle(said.sender()))?:
            stdout.print("in a task:", said.receive() else "nothing")
    return
"#,
    )?;
    let wanted = "receive: crashed\nsend: crashed\nin a task: receive: crashed\n";
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("crash_ends_wait"));
    let output = output.to_string_lossy().into_owned();
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for threads in ["1", "4", "16"] {
            let ran = Command::new(&output).env("FENNEC_THREADS", threads).output_within()?;
            let said = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
            assert_eq!(said.0, wanted, "{how:?} on {threads} threads: {}", said.1);
            assert!(ran.status.success(), "{how:?} on {threads} threads: {}", said.1);
        }
    }
    std::fs::remove_dir_all(&dir)
}

/// A launched task runs only on the runtime's threads, which have no way to run it in order the way
/// `parallel`'s loops do, so a program that launches one and is built for the plain runtime is
/// refused when it's built, saying why, rather than failing at line 1 when it's run.
#[test]
fn a_program_that_launches_is_refused_without_the_threads_runtime() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("launch-needs-threads")?;
    let program = dir.join("launching.fen");
    std::fs::write(
        &program,
        "def main(stdout: Stdout):\n    with launch(() => stdout.print(\"in a task\"))?:\n        pass\n",
    )?;
    let built = crate::executables::fennec_command()
        .args(["build", &program.to_string_lossy(), "-o", &dir.join("launching").to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_THREADS_RUNTIME", "0")
        .output_before(FENNEC_DEADLINE)?;
    let said = String::from_utf8_lossy(&built.stderr);
    assert!(!built.status.success(), "{said}");
    assert!(said.contains("`launch` runs its task on the runtime's threads"), "{said}");
    assert!(!dir.join("launching").exists(), "nothing's built");
    std::fs::remove_dir_all(&dir)
}

/// A server takes each connection on the runtime's threads. A `fennec` with no threads runtime
/// beside it refuses a program that serves when it's built, saying how to build that runtime, rather
/// than quietly taking one connection at a time, which one slow client would hold up over and over.
/// `FENNEC_THREADS_RUNTIME=0` is refused too: a server has one serving loop, on that runtime.
#[test]
fn a_program_that_serves_is_refused_without_the_threads_runtime() -> std::io::Result<()> {
    if !ready() || !crate::executables::runtime_beside_fennec() {
        return Ok(());
    }
    let dir = folder("serve-needs-threads")?;
    // A `fennec`, with the plain runtime beside it and not the one with threads.
    let base = crate::executables::fennec_command();
    let original = Path::new(base.get_program());
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin)?;
    std::fs::copy(original, bin.join("fennec"))?;
    let runtime = crate::executables::runtime_file();
    std::fs::copy(original.with_file_name(runtime), bin.join(runtime))?;
    let program = dir.join("serving.fen");
    std::fs::write(
        &program,
        "def main(net: Net, stdout: Stdout) -> int:\n    with net.listen(0)? as server:\n        for conn in parallel(server):\n            conn.write(\"hi\\n\") except why:\n                stdout.print(why)\n    return 0\n",
    )?;
    let build = |threads: Option<&str>| {
        let mut command = Command::new(bin.join("fennec"));
        for (name, value) in base.get_envs() {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command.env("FENNEC_HOME", &dir).env_remove("FENNEC_THREADS_RUNTIME");
        if let Some(threads) = threads {
            command.env("FENNEC_THREADS_RUNTIME", threads);
        }
        command
            .args(["build", &program.to_string_lossy(), "-o", &dir.join("serving").to_string_lossy()])
            .output_before(FENNEC_DEADLINE)
    };
    let refused = build(None)?;
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success(), "{said}");
    assert!(said.contains("a server takes each connection on the runtime's threads"), "{said}");
    assert!(said.contains("libfennec_runtime_threads.a"), "{said}");
    assert!(!dir.join("serving").exists(), "nothing's built");
    let plain = build(Some("0"))?;
    let said = String::from_utf8_lossy(&plain.stderr);
    assert!(!plain.status.success(), "{said}");
    assert!(said.contains("FENNEC_THREADS_RUNTIME=0 asks for the runtime without them"), "{said}");
    assert!(!dir.join("serving").exists(), "nothing's built");
    std::fs::remove_dir_all(&dir)
}

/// A source whose body has an `x else fail` and a `with launch(...)?` fails with its own error,
/// and a source over it passes that up with `?`: the launch stays one.
#[test]
fn a_source_failing_instead_holds_its_else_fails_and_its_launch() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let printed = printed_by(
        "source_failing_instead",
        r#"from std.concurrent import Crashed

error Outer:
    why: str

def work():
    pass

def given(bad: bool) -> int?:
    return None if bad else 1

def inner_source(bad: bool) -> with int fails Outer | Crashed:
    first = given(bad) else fail Outer(why="the inner source failed")
    with launch(() => work())?:
        lend first

def outer_source(bad: bool) -> with int fails Outer | Crashed:
    with inner_source(bad)? as n:
        lend n + 1

def run(bad: bool, stdout: Stdout) fails Outer | Crashed:
    with outer_source(bad)? as n:
        stdout.print("got", n)

def main(stdout: Stdout):
    for bad in [False, True]:
        _ = run(bad, stdout) except why:
            stdout.print("failed", why)
            continue
        stdout.print("worked")
"#,
    )?;
    assert_eq!(printed, "got 2\nworked\nfailed Outer(why=\"the inner source failed\")\n");
    Ok(())
}

/// A function handed on through a parameter doesn't say what it captures, so one that captures a
/// generator isn't refused where its task is written (see the checker's
/// `a_task_cant_take_a_function_that_captures_a_generator`). It stops as the task is launched,
/// before any of it runs, and says what to do (#3195).
#[test]
fn a_function_capturing_a_generator_stops_as_its_task_is_launched() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("task_captured_generator")?;
    let program = dir.join("task.fen");
    std::fs::write(
        &program,
        r#"from std.concurrent import Crashed

def numbers() -> Iterator[int]:
    yield 1

def apart(step: () -> int, stdout: Stdout) fails Crashed:
    stdout.print("launching")
    with launch(() => stdout.print(step()))?:
        stdout.print("beside")

def main(stdout: Stdout) fails Crashed:
    made = numbers()
    apart(() => 2, stdout)?
    apart(() => sum(made), stdout)?
"#,
    )?;
    let executable = dir.join("task");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let (out, err, code) = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(code, Some(1), "{err}");
    let (first, second) = out.rsplit_once("launching\n").unwrap_or_default();
    assert_eq!((first.contains("2\n"), second), (true, ""), "{out}{err}");
    assert!(err.contains("can't take a generator yet, nor a function that captures one"), "{err}");
    Ok(())
}

/// A launched task whose free closes a generator let go partway, whose cleanup then fails, stops
/// at that line as `main`'s thread does, saying so: nothing after it runs, and its `with launch`
/// block ends with `Crashed`. It once only held the stop and ran on to its next checked call, so
/// the line after the call that let go of the generator ran (#2127).
#[test]
fn a_task_whose_free_closes_a_generator_that_fails_stops_there() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("task_generator_failing")?;
    let program = dir.join("task.fen");
    std::fs::write(&program, TASK_GENERATOR_FAILING)?;
    let executable = dir.join("task");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let (out, err, code) = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(out, "after kept\nclosing kept\nthe task crashed\n", "{err}");
    assert!(
        err.contains(
            "a generator's cleanup failed as it was let go by its last owner: Shut.Stuck(name=\"kept\")"
        ),
        "{err}"
    );
    Ok(())
}

const TASK_GENERATOR_FAILING: &str = r#"from std.concurrent import Crashed

error Shut:
    Stuck(name: str)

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

def in_a_task(stdout: Stdout):
    kept(stdout) except why:
        stdout.print("kept failed", why)
        return
    stdout.print("ran on past the stop")

def launched(stdout: Stdout) fails Crashed:
    with launch(() => in_a_task(stdout))?:
        pass

def main(stdout: Stdout):
    launched(stdout) except Crashed():
        stdout.print("the task crashed")
        return
    stdout.print("the task ended")
"#;

/// A trace counts what tasks and `parallel`'s workers cost too, where a server's or a worker
/// pool's cost is, and says which kind of thread each place's cost was on.
#[test]
fn a_trace_counts_what_tasks_and_parallel_workers_cost_and_says_where() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "\
from std.concurrent import Crashed

struct Said:
    total: int

def built(n: int) -> int:
    pair = [n, n + 1]
    return pair[0]

def summed(n: int) -> int:
    mut total = 0
    for i in range(3):
        total += built(n + i)
    return total

def tasked(said: shared Said):
    mut total = 0
    for i in range(20):
        total += built(i)
    lock said as ref held:
        held.total += total
    return

def main(stdout: Stdout) fails Crashed:
    shared said = Said(total=0)
    # A loop in its body sends it to the pool, however few its items.
    workers = sum([summed(n) for n in parallel(range(30))])
    with launch(() => tasked(said))?:
        pass
    lock said as held:
        stdout.print(workers, held.total)
    return
";
    let dir = folder("trace_threads")?;
    let program = dir.join("threads.fen");
    std::fs::write(&program, source)?;
    let path = program.to_string_lossy().into_owned();
    let traced = fennec(&["dev", "trace", &path], &dir)?;
    let (said, errors) = (String::from_utf8_lossy(&traced.stdout), String::from_utf8_lossy(&traced.stderr));
    assert!(traced.status.success(), "{errors}");
    // The list each call makes, counted where each call ran: none of them on the main thread.
    let at = |on: &str| {
        said.lines().find(|line| line.contains(".fen:7:") && line.contains(on)).unwrap_or_default()
    };
    assert!(at(", in a task:").contains("20 allocations"), "{said}");
    assert!(at(", on a parallel worker:").contains("90 allocations"), "{said}");
    assert!(at(", on main:").is_empty(), "{said}");
    assert!(said.lines().any(|line| line.starts_with("  in a task: ")), "{said}");

    let json = fennec(&["dev", "trace", "--json", &path], &dir)?;
    let json = String::from_utf8_lossy(&json.stdout);
    assert!(json.contains("\"ran_on\":\"task\"") && json.contains("\"ran_on\":\"parallel\""), "{json}");
    assert!(json.contains("\"by_thread\":{"), "{json}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A program with tasks hands what it prints to a writer, so a reader that doesn't read holds up
/// nothing until a megabyte is waiting, and only what prints next then: `main` here goes on past
/// 600 KB, and waits partway through 600 KB more. One with no tasks writes as it prints, so it
/// stops once the pipe is full. A print under a `lock` past a megabyte holds the lock, so a task
/// asking for it waits too. Once read, each has printed every line, in order, and the one that
/// fails says so after them: a program can't end with what it printed unwritten.
#[cfg(unix)]
#[test]
fn a_reader_that_doesnt_read_holds_up_a_print_past_a_megabyte_and_nothing_is_dropped() -> std::io::Result<()>
{
    if !ready() {
        return Ok(());
    }
    // What each says on standard error with nothing read, and once it's all read, and how it ends.
    let failed = "error: `main` failed: nothing is at \"the end\"";
    let lines = |count: usize| {
        let mut lines = String::new();
        for at in 0..count {
            let _ = writeln!(lines, "{at:099}");
        }
        lines
    };
    let twice = lines(6000).repeat(2);
    unread_output_holds_up(
        ("unread_output_tasks", include_str!("../fixtures/unread_output_tasks.fen")),
        (&["600 KB printed"], &["1.2 MB printed", failed]),
        (&twice, 1),
    )?;
    unread_output_holds_up(
        ("unread_output_no_tasks", include_str!("../fixtures/unread_output_no_tasks.fen")),
        (&[], &["600 KB printed", "1.2 MB printed", failed]),
        (&twice, 1),
    )?;
    unread_output_holds_up(
        ("unread_output_under_a_lock", include_str!("../fixtures/unread_output_under_a_lock.fen")),
        (&["asking"], &["the lock had 2"]),
        (&lines(12_000), 0),
    )
}

/// Runs a program whose output nobody reads: it says the lines of `before` on standard error and
/// then no more, until its output is read, all of it `printed`. It then says the lines of `after`
/// and ends with `code`.
#[cfg(unix)]
fn unread_output_holds_up(
    (name, source): (&str, &str),
    (before, after): (&[&str], &[&str]),
    (printed, code): (&str, i32),
) -> std::io::Result<()> {
    use std::io::{BufRead as _, Read as _};
    let dir = folder(name)?;
    let (program, executable) = (dir.join("prints.fen"), dir.join("prints"));
    std::fs::write(&program, source)?;
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{name}: {}", String::from_utf8_lossy(&built.stderr));
    let mut running = Running(
        Command::new(&executable)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?,
    );
    let mut stdout = running.0.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
    let stderr = running.0.stderr.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
    let (says, said) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stderr).lines().map_while(Result::ok) {
            if says.send(line).is_err() {
                break;
            }
        }
    });
    let within = crate::executables::WALL_DEADLINE;
    for wanted in before {
        assert_eq!(said.recv_timeout(within).as_deref(), Ok(*wanted), "{name}, with nothing read");
    }
    let more = said.recv_timeout(std::time::Duration::from_secs(1));
    assert!(more.is_err(), "{name} went on past what its unread output leaves room for: {more:?}");
    assert!(running.0.try_wait()?.is_none(), "{name} ended with its output unread");
    let mut read = String::new();
    stdout.read_to_string(&mut read)?;
    assert!(read == printed, "{name} printed {} bytes, not the lines in order", read.len());
    for wanted in after {
        assert_eq!(said.recv_timeout(within).as_deref(), Ok(*wanted), "{name}, once read");
    }
    assert_eq!(running.0.wait()?.code(), Some(code), "{name}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Where standard output and standard error go to one file, what's said on each reads there in the
/// order it was said, in a program with tasks as in one with none.
#[cfg(unix)]
#[test]
fn output_and_errors_to_one_file_read_in_the_order_they_were_said() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("one_file_in_order")?;
    let (program, executable) = (dir.join("says.fen"), dir.join("says"));
    std::fs::write(
        &program,
        "from std.concurrent import Crashed

def waits(clock: Clock):
    while True: clock.sleep(10ms)

def says(stdout: Stdout, stderr: Stderr) fails IoError:
    for at in range(500):
        stdout.print(\"printed\", at)
        if at % 3 == 0: stderr.write_line(f\"warned {at}\")?

def main(stdout: Stdout, stderr: Stderr, clock: Clock, args: Args) fails IoError | Crashed:
    if len(args) == 0:
        says(stdout, stderr)?
        return
    with launch(() => waits(clock), stop_after=10ms)?:
        says(stdout, stderr)?
",
    )?;
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut wanted = String::new();
    for at in 0..500 {
        let _ = writeln!(wanted, "printed {at}");
        if at % 3 == 0 {
            let _ = writeln!(wanted, "warned {at}");
        }
    }
    for args in [&[][..], &["tasks"]] {
        let shown = dir.join("shown");
        let file = std::fs::File::create(&shown)?;
        let ran = Command::new(&executable).args(args).stdout(file.try_clone()?).stderr(file).status()?;
        assert!(ran.success(), "{args:?}");
        assert_eq!(std::fs::read_to_string(&shown)?, wanted, "{args:?}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What a program prints to a pipe goes out without its waiting for anything: its first line at
/// once, and a line printed 100 ms or more after the last write at once too, so a program killed
/// while it counts loses only its last moment's lines. This one counts for 20 seconds after its
/// second line, and both are read before it ends. Each was kept until the program ended or waited.
#[cfg(unix)]
#[test]
fn printed_lines_go_out_to_a_pipe_in_time_though_the_program_never_waits() -> std::io::Result<()> {
    use std::io::BufRead as _;
    if !ready() {
        return Ok(());
    }
    let dir = folder("printed_in_time")?;
    let program = dir.join("counting.fen");
    std::fs::write(
        &program,
        "# Counts until `millis` have gone, never waiting: a wait writes what's been printed.
def counted(clock: Clock, millis: int) -> int:
    began = clock.now()
    mut total = 0
    while (clock.now() - began).nanos < millis * 1_000_000:
        total = (total + 1) % 1_000_003
    return total

def main(stdout: Stdout, clock: Clock):
    stdout.print(\"first\")
    stdout.print(\"then\", counted(clock, millis=300) % 1)
    stdout.print(\"last\", counted(clock, millis=20_000) % 1)
",
    )?;
    let executable = dir.join("counting");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut counting = Running(Command::new(&executable).stdout(std::process::Stdio::piped()).spawn()?);
    let stdout = counting.0.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
    let (says, said) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stdout).lines() {
            if says.send(line).is_err() {
                break;
            }
        }
    });
    let within = std::time::Duration::from_secs(15);
    let read: Vec<_> = (0..2).map(|_| said.recv_timeout(within).ok().and_then(Result::ok)).collect();
    let still_counting = counting.0.try_wait()?.is_none();
    assert_eq!(read, [Some("first".to_owned()), Some("then 0".to_owned())]);
    assert!(still_counting, "both lines came only once it ended");
    drop(counting);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// One task writes 64 MB, synced, while three others only answer, all on one thread. Each disk
/// wait parks the writer and gives the thread to the others, so they finish first: blocking on
/// the disk would hold all three up until the write was done.
const WRITE_WHILE_ANSWERING: &str = "\
struct Order:
    done = list[int]()

    def finished(ref self, at: int):
        self.done.append(at)

def work(fs: Fs, order: shared Order, at: int) -> int fails IoError:
    if at == 0:
        chunk = \"x\" * 1000000
        with fs.create(\"synced.txt\")? as file:
            for _ in range(64):
                file.write_text(chunk)?
    lock order as ref held:
        held.finished(at)
    return at

## What a round answered, or -1 when it fails.
def answered_by(fs: Fs, order: shared Order, at: int) -> int:
    done = work(fs, order, at) except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other(): -1
    return done

def main(stdout: Stdout, fs: Fs):
    shared order = Order()
    answered = [answered_by(fs, order, at) for at in parallel([0, 1, 2, 3])]
    lock order as held:
        stdout.print(answered, held.done[3])
";

#[test]
fn a_task_writing_a_file_lets_the_others_answer() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("write-while-answering")?;
    let program = dir.join("writes.fen");
    std::fs::write(&program, WRITE_WHILE_ANSWERING)?;
    let executable = dir.join("writes");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).current_dir(&dir).env("FENNEC_THREADS", "1").output_within()?;
    std::fs::remove_dir_all(&dir)?;
    // The writer started first and was the last to finish.
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "[0, 1, 2, 3] 0\n",
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    Ok(())
}

/// A `parallel` comprehension whose items can fail runs on every thread, and the failure that
/// passes up is the first in the list's order, as it is when the items are made in order: here
/// 70007, though 71007 and others fail too. Natively it was once made in order, on one thread.
const FAILING_ITEMS: &str = "\
error TooBig:
    at: int
    why: str

def checked(x: int) -> int fails TooBig:
    if x > 70_000 and x % 1000 == 7:
        fail TooBig(at=x, why=\"a reason long enough to live in a block of its own\")
    return x * 2

def all_of(xs: list[int]) -> list[int] fails TooBig:
    return [checked(x)? for x in parallel(xs)]

def main(stdout: Stdout):
    small = [i for i in range(50_000)]
    big = [i for i in range(100_000)]
    made: list[int]? = all_of(small) except error:
        stdout.print(\"failed\", error.at)
        None
    if made is not None:
        stdout.print(len(made), made[49_999])
    all_made = all_of(big) except error:
        stdout.print(\"failed\", error.at, error.why)
        return
    stdout.print(len(all_made))
";

#[test]
fn a_parallel_comprehension_whose_items_fail_passes_up_the_first() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("failing-items")?;
    let program = dir.join("failing.fen");
    std::fs::write(&program, FAILING_ITEMS)?;
    let executable = dir.join("failing");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let wanted = "50000 99998\nfailed 70007 a reason long enough to live in a block of its own\n";
    for _ in 0..5 {
        let ran = Command::new(&executable).current_dir(&dir).env("FENNEC_THREADS", "4").output_within()?;
        assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted, "{}", String::from_utf8_lossy(&ran.stderr));
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What the next test runs: a `parallel` loop's body printing, and an ordered stream's read until a
/// `break`, each with a line printed after it.
const PRINTING_BODIES: &str = r#"def streamed(stdout: Stdout, n: int) -> int:
    stdout.print("streamed", n)
    return n * n

def main(stdout: Stdout):
    numbers = [n for n in range(200)]
    for n in parallel(numbers):
        stdout.print("loop", n)
    stdout.print("after loop")
    many = [n for n in range(20000)]
    for square in (streamed(stdout, n) for n in parallel(many)):
        if square > 900:
            break
    stdout.print("after break")
"#;

/// What `parallel` bodies print follows real call order, so it's compared sorted, but each print
/// comes out whole, none is lost, and everything printed after a loop or a stream comes after all
/// that its bodies printed, with workers writing as they go and any number of them. A stream's
/// chunks the reader never took may still have run, and print, before its `break` ends them.
#[test]
fn what_parallel_bodies_print_comes_out_whole_and_before_what_follows() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("printing-bodies")?;
    let program = dir.join("printing.fen");
    std::fs::write(&program, PRINTING_BODIES)?;
    let executable = dir.join("printing");
    let mut command = crate::executables::fennec_command();
    command.args(["build", "--release", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let looped: Vec<String> = (0..200).map(|n| format!("loop {n}")).collect();
    for threads in ["1", "4", "16"] {
        for _ in 0..20 {
            let ran = Command::new(&executable)
                .current_dir(&dir)
                .env("FENNEC_THREADS", threads)
                .env("FENNEC_PARALLEL_STRESS", "1")
                .output_within()?;
            let said = String::from_utf8_lossy(&ran.stderr);
            let out = String::from_utf8_lossy(&ran.stdout);
            let lines: Vec<&str> = out.lines().collect();
            let after_loop = lines.iter().position(|line| *line == "after loop").expect(&out);
            let after_break = lines.iter().position(|line| *line == "after break").expect(&out);
            let mut in_loop: Vec<&str> = lines[..after_loop].to_vec();
            in_loop.sort_by_key(|line| line.split(' ').nth(1).and_then(|n| n.parse::<u32>().ok()));
            assert_eq!(in_loop, looped, "{threads} threads: {said}\n{out}");
            let mut seen: Vec<u32> = lines[after_loop + 1..after_break]
                .iter()
                .map(|line| line.strip_prefix("streamed ").and_then(|n| n.parse().ok()).expect(line))
                .collect();
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), after_break - after_loop - 1, "each printed once: {out}");
            assert!((0..=31).all(|n| seen.contains(&n)), "{threads} threads: every item read printed\n{out}");
            assert_eq!(after_break + 1, lines.len(), "{threads} threads: nothing after: {said}\n{out}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Hashing a password in a task parks the task while a thread of its own does the work: a
/// launched task hashes and checks one, and a server's handler one for each of several clients at
/// once (`clients_signing_up`). The call into `std.crypto` held the runtime's state, so no task
/// could park there, and each hash ran on its task's worker, holding up every other task on it for
/// the tens of milliseconds a hash takes. Under `FENNEC_COUNTS`, a wait that blocked its thread is
/// counted, so the counts line has no `blocked_waits` now, where it had 26 with 12 clients (#1815).
///
/// It's built for a heap audit and run under it on 1, 4 and 16 threads, each run cut off at two
/// minutes: it ends with what it should have printed, nothing live and nothing said.
#[test]
fn hashing_a_password_in_a_task_parks_it() -> std::io::Result<()> {
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let clients = clients_signing_up();
    let dir = folder("passwords-hashed-parked")?;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let shape = "passwords_hashed_in_tasks";
    let program = dir.join(format!("{shape}.fen"));
    std::fs::copy(fixtures.join(format!("{shape}.fen")), &program)?;
    let executable = dir.join(shape);
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_AUDIT", "1")
        .env("FENNEC_NO_DAEMON", "1")
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{shape}: {}", String::from_utf8_lossy(&built.stderr));
    for threads in ["1", "4", "16"] {
        // Hashing a password is costly by design, and under the sanitizer the runtime's hashing is
        // checked too: on CI's runner one run of the three used all of a minute's CPU time, in one
        // CI run of three.
        let ended = Command::new(&executable)
            .arg(clients.to_string())
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_COUNTS", "1")
            .env("FENNEC_THREADS", threads)
            .env_remove("FENNEC_AUDIT_SELFTEST")
            .output_limited(cpu_with_the_sanitizers_cost(), std::time::Duration::from_secs(120))?;
        let (printed, said) =
            (String::from_utf8_lossy(&ended.stdout), String::from_utf8_lossy(&ended.stderr));
        assert_eq!(ended.status.code(), Some(0), "on {threads} threads: {printed}{said}");
        assert_eq!(
            printed,
            format!("a task's hash checks: True\n{clients} of {clients} signed up\n"),
            "on {threads} threads: {said}"
        );
        assert!(said.contains(" live 0"), "on {threads} threads: {said}");
        assert!(!said.contains("blocked_waits"), "a hash held its worker, on {threads} threads: {said}");
        assert!(!said.contains("heap audit"), "on {threads} threads: {said}");
    }
    std::fs::remove_dir_all(&dir)
}

/// How many clients sign up at once in `hashing_a_password_in_a_task_parks_it`: 12, more than most
/// machines hash at once, so some wait for a hashing thread. Under `AddressSanitizer`, which only
/// CI's sanitizer jobs run, 3. There the runtime's own hashing is checked too, at 9 times a plain
/// hash's CPU on a Mac (0.5 s to 57 ms), and a client gives up after the 30 s a request waits. On
/// CI's runner, with 4 cores and the other tests beside it, 12 clients' 26 hashes went past that
/// in 5 of 6 runs. 3 clients, fewer than its cores, each wait only for their own hash and check.
fn clients_signing_up() -> usize {
    if std::env::var_os("FENNEC_SANITIZE").is_some_and(|kind| kind == "address") { 3 } else { 12 }
}

/// A server on this machine that answers each connection with a line 300 ms after it's made, as a
/// slow web service would, and counts the most connections it held open at once.
fn slow_server() -> std::io::Result<(u16, std::sync::Arc<std::sync::atomic::AtomicUsize>)> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let (open, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let seen = Arc::clone(&most);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (open, most) = (Arc::clone(&open), Arc::clone(&most));
            std::thread::spawn(move || {
                let now = open.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(300));
                open.fetch_sub(1, Ordering::SeqCst);
                let _ = std::io::Write::write_all(&mut &stream, b"pong\n");
            });
        }
    });
    Ok((port, seen))
}

/// A native `parallel` over more fetches than threads: each item parks while it connects and while
/// its line is on the way, so two threads hold more than two connections open at once, which
/// blocking waits never could.
#[test]
fn fetches_in_parallel_wait_at_once_on_a_few_threads() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let (port, most) = slow_server()?;
    let dir = folder("parallel-fetches")?;
    let program = dir.join("fetches.fen");
    std::fs::write(
        &program,
        format!(
            "from std.net import NetError

def fetch(net: Net, port: int) -> str fails NetError:
    with net.connect(\"127.0.0.1\", port)? as conn:
        return conn.read_line()? else \"nothing\"
    return \"nothing\"

def main(net: Net, stdout: Stdout):
    items = [i for i in range(16)]
    lines = [fetch(net, {port}).expect(\"it answers\") for i in parallel(items)]
    stdout.print(len(lines), lines[0], lines[15])
"
        ),
    )?;
    let executable = dir.join("fetches");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).env("FENNEC_THREADS", "2").output_within()?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "16 pong pong\n",
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let most = most.load(std::sync::atomic::Ordering::SeqCst);
    assert!(most > 2, "the server held at most {most} connections at once, from 2 threads");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A `parallel` loop whose body has a `?` or a `fail`, and a `parallel` sum whose items can fail,
/// run their rounds at once, as a comprehension with `?` does. They ran one round at a time, four
/// 200 ms naps taking 800 ms, with nothing said (first-hour pass 3). A round's failure still
/// passes up, from the loop and from the sum.
#[test]
fn a_parallel_loop_or_sum_that_can_fail_runs_its_rounds_at_once() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("parallel-failing")?;
    let program = dir.join("failing.fen");
    std::fs::write(
        &program,
        "error Tired:
    worker: int

def nap(worker: int, clock: Clock) -> int fails Tired:
    clock.sleep(200ms)
    if worker == 9:
        fail Tired(worker=worker)
    return worker

def looped(workers: list[int], clock: Clock) -> int fails Tired:
    for worker in parallel(workers):
        _ = nap(worker, clock)?
    return 1

def failed(workers: list[int], clock: Clock) -> int fails Tired:
    for worker in parallel(workers):
        clock.sleep(200ms)
        if worker == 9:
            fail Tired(worker=worker)
    return 2

def summed(workers: list[int], clock: Clock) -> int fails Tired:
    return sum((nap(worker, clock)? for worker in parallel(workers)), start=100)

def main(clock: Clock, stdout: Stdout):
    for workers in [[1, 2, 3, 4], [1, 2, 9, 4]]:
        start = clock.now()
        loop_said = looped(workers, clock) except Tired(worker=worker): -worker
        loop_time = clock.now() - start
        start_two = clock.now()
        fail_said = failed(workers, clock) except Tired(worker=worker): -worker
        fail_time = clock.now() - start_two
        start_three = clock.now()
        sum_said = summed(workers, clock) except Tired(worker=worker): -worker
        sum_time = clock.now() - start_three
        stdout.print(loop_said, fail_said, sum_said, loop_time < 600ms, fail_time < 600ms, sum_time < 600ms)
",
    )?;
    let executable = dir.join("failing");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).env("FENNEC_THREADS", "4").output_within()?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "1 2 110 True True True\n-9 -9 -9 True True True\n",
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A program's own types named like the library's, `Delivery`, `Duration` and `Match`, go through
/// a launched task's inbox and a `with` of two channels. Each is checked under a name no source
/// can write, and the source the checker writes in for a `with launch` and for a channel's type
/// names it that way too; the library's own `Duration`, which `stop_after` takes, stays the
/// library's. A channel of one once kept the checker going round until it ran out of memory.
#[test]
fn a_program_type_named_like_a_library_type_goes_through_inboxes_and_channels() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds(
        "renamed_inbox",
        r#"from std.concurrent import Closed, Crashed, Inbox, channel

struct Delivery:
    user: int

struct Match:
    at: int

enum Duration:
    Short
    Long(minutes: int)

def quiet(inbox: Inbox[Delivery], stdout: Stdout):
    mut total = 0
    for delivery in inbox:
        total += delivery.user
    stdout.print(total)
    return

def timed(inbox: Inbox[Duration], stdout: Stdout):
    for length in inbox:
        match length:
            case .Short:
                stdout.print("short")
            case .Long(minutes):
                stdout.print("long", minutes)
    return

def main(stdout: Stdout) fails Closed | Crashed:
    with launch((inbox) => quiet(inbox, stdout), inbox_size=4)? as first:
        first.send(Delivery(user=1))?
        first.send(Delivery(user=2))?
    with launch((inbox) => timed(inbox, stdout), stop_after=5s, inbox_size=4)? as second:
        second.send(.Short)?
        second.send(.Long(minutes=3))?
    with channel[Delivery](size=4) as deliveries, channel[list[Match]](size=2) as matches:
        deliveries.send(Delivery(user=5))?
        matches.send([Match(at=7), Match(at=8)])?
        delivery = deliveries.receive() else return
        found = matches.receive() else return
        stdout.print(delivery.user, len(found), found[1].at)
    return
"#,
        "3\nshort\nlong 3\n5 2 8\n",
    )
}

/// Checking a channel of a program's own type named like a library type takes the memory checking
/// anything small does. The checker once went round and round on it, checking the whole program
/// again a dozen times a second, past 2 GB in seconds, because the source it wrote in for the
/// channel's type couldn't be parsed; a check that never settles can't come back unseen.
#[test]
fn checking_a_channel_of_a_type_named_like_the_librarys_settles() -> std::io::Result<()> {
    let dir = folder("renamed_channel_check")?;
    let program = dir.join("renamed.fen");
    std::fs::write(
        &program,
        "from std.concurrent import Closed, channel\n\nstruct Match:\n    at: int\n\n\
         def main(stdout: Stdout) fails Closed:\n    with channel[Match](size=2) as matches:\n\
         \x20       matches.send(Match(at=7))?\n        found = matches.receive() else return\n\
         \x20       stdout.print(found.at)\n    return\n",
    )?;
    runtime_built();
    let fennec = Path::new(env!("CARGO_BIN_EXE_fennec"));
    let (checked, peak) = peak_memory_of(fennec, &["check", &program.to_string_lossy()], &dir)?;
    std::fs::remove_dir_all(&dir)?;
    assert!(checked.status.success(), "{}", String::from_utf8_lossy(&checked.stderr));
    if let Some(peak) = measured(peak) {
        assert!(peak < 400 << 20, "checking it held {} MB", peak >> 20);
    }
    Ok(())
}

/// What the next test builds: tasks that read an inbox, fail, crash, and are launched in a loop.
const LAUNCHED: &str = "from std.concurrent import Closed, Crashed, Inbox, TimedOut

enum Sound:
    Play(name: str, volume: float)
    StopAll

error Muted:
    why: str

def audio(inbox: Inbox[Sound], stdout: Stdout) fails Muted:
    for sound in inbox:
        match sound:
            case .Play(name, volume):
                if volume > 1.0: fail Muted(why=f\"{name} too loud\")
                stdout.print(f\"play {name}\")
            case .StopAll:
                stdout.print(\"stop\")

def tick(stdout: Stdout):
    stdout.print(\"tick\")

def crashes(xs: list[int], stdout: Stdout):
    stdout.print(xs[5])

def loud(stdout: Stdout) fails Closed | Crashed | Muted | TimedOut:
    with launch((inbox) => audio(inbox, stdout), inbox_size=4)? as sounds:
        sounds.send(.Play(name=\"boom\", volume=3.0))?

def crashing(stdout: Stdout) fails Closed | Crashed | TimedOut:
    xs = [1, 2]
    with launch(() => crashes(xs, stdout))?:
        pass

def counts(inbox: Inbox[int], stdout: Stdout):
    mut received = 0
    for n in inbox:
        received += n
    stdout.print(\"sum\", received)

def main(stdout: Stdout) fails Closed | Crashed | Muted | TimedOut:
    with launch((inbox) => audio(inbox, stdout), stop_after=5s, inbox_size=4)? as sounds:
        sounds.send(.Play(name=\"jump\", volume=0.8))?
        sounds.send(.StopAll)?
    with launch(() => tick(stdout))?:
        pass
    loud(stdout) except too_loud:
        stdout.print(\"failed:\", too_loud)
    crashing(stdout) except crashed:
        stdout.print(\"failed:\", crashed)
    for round in range(200):
        with launch((inbox) => counts(inbox, stdout), inbox_size=8)? as numbers:
            for k in range(10):
                numbers.send(k * round)?
";

/// A launched task runs beside the block that launched it, on the runtime's threads, with what
/// it was given copied for it: it reads its inbox until the block ends and closes it, and the
/// block waits for it. Its failure passes up out of the block as itself, a crash as `Crashed`.
#[test]
fn launched_tasks_run_beside_their_block_natively() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("launched")?;
    let program = dir.join("launched.fen");
    std::fs::write(&program, LAUNCHED)?;
    let executable = dir.join("launched");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).current_dir(&dir).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    let printed = String::from_utf8_lossy(&ran.stdout);
    let sums = (0..200).fold(String::new(), |mut sums, round| {
        let _ = std::fmt::Write::write_fmt(&mut sums, format_args!("sum {}\n", 45 * round));
        sums
    });
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(
        printed,
        format!(
            "play jump\nstop\ntick\nfailed: Muted(why=\"boom too loud\")\nfailed: the task crashed\n{sums}"
        )
    );
    Ok(())
}

/// Launches whose messages and errors are of types a text form can't carry, for the test below.
const LAUNCHED_ANY_TYPE: &str = "from std.concurrent import Closed, Crashed, Inbox, TimedOut

# The library has a `Delivery` too: this one is the program's own.
struct Delivery:
    parcel: str
    if: int

error Lost:
    where: str

error Late:
    by: int

def deliver(inbox: Inbox[Delivery], stdout: Stdout) fails Lost | Late:
    for delivery in inbox:
        if delivery.if > 9: fail Lost(where=delivery.parcel)
        stdout.print(f\"{delivery.parcel} {delivery.if}\")

def tally(inbox: Inbox[dict[str, list[(int, Delivery)]]], stdout: Stdout):
    for batch in inbox:
        for name, items in batch.items():
            stdout.print(name, len(items))

def main(stdout: Stdout) fails Closed | Crashed | Lost | Late | TimedOut:
    with launch((inbox) => deliver(inbox, stdout), inbox_size=2)? as deliveries:
        deliveries.send(Delivery(parcel=\"box\", if=3))?
    with launch((inbox) => tally(inbox, stdout))? as batches:
        batches.send({\"a\": [(1, Delivery(parcel=\"x\", if=1)), (2, Delivery(parcel=\"y\", if=2))]})?
    with launch((inbox) => deliver(inbox, stdout))? as more:
        more.send(Delivery(parcel=\"far\", if=12))?
";

/// What a `with launch` is written in as holds the checked types themselves, never their text:
/// a program's own type named like a library one, which the checker holds under a name a
/// program can't write, a field named by a keyword, a message of nested generics, and a task that
/// fails with a union of errors all come through unchanged. Read back as text, the first didn't
/// build.
#[test]
fn a_launch_carries_any_type_the_checker_holds_through_unchanged() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("launched-any-type")?;
    let program = dir.join("shadow.fen");
    std::fs::write(&program, LAUNCHED_ANY_TYPE)?;
    let executable = dir.join("shadow");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).current_dir(&dir).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "box 3\na 2\n");
    assert!(String::from_utf8_lossy(&ran.stderr).starts_with("error: `main` failed: Lost(where=\"far\")\n"));
    assert_eq!(ran.status.code(), Some(1));
    Ok(())
}

/// A channel that couldn't hold a message fails where it's made, rather than quietly holding one.
#[test]
fn a_channel_of_no_size_fails_where_its_made() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("channel-no-size")?;
    let program = dir.join("none.fen");
    std::fs::write(
        &program,
        "from std.concurrent import channel\n\ndef main(stdout: Stdout):\n    with channel[int](size=0) as ch:\n        stdout.print(\"made\")\n",
    )?;
    let executable = dir.join("none");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert!(!ran.status.success());
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(said.contains("a channel has to hold at least 1 message, but its size is 0"), "{said}");
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "");
    Ok(())
}

/// Each `with launch` in a function has its own `stop_after`, whatever another one was given. A
/// sleep cut short by the stop ends the task quietly, so the sleeper never prints; if the second
/// `stop_after` were lost, it would sleep the full 3 seconds and print False.
#[test]
fn the_second_launch_in_a_function_keeps_its_stop_after() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("second_stop_after")?;
    let program = dir.join("stops.fen");
    std::fs::write(
        &program,
        "from std.concurrent import Crashed\n\ndef sleeper(clock: Clock, stdout: Stdout):\n    start = clock.time()\n    clock.sleep(3s)\n    stdout.print((clock.time() - start).nanos < 2_000_000_000)\n\ndef other(clock: Clock):\n    clock.sleep(10ms)\n\ndef main(clock: Clock, stdout: Stdout) fails Crashed:\n    with launch(() => other(clock))?:\n        with launch(() => sleeper(clock, stdout), stop_after=20ms)?:\n            pass\n    stdout.print(\"done\")\n",
    )?;
    let executable = dir.join("stops");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).current_dir(&dir).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "done\n", "{}", String::from_utf8_lossy(&ran.stderr));
    Ok(())
}

/// A name of the caller's a launched task's arrow reads is the caller's, though what's written
/// in for the launch has a parameter of that name, `stop_after`. Before, the task read that one,
/// which was `None`.
#[test]
fn a_launched_task_reads_its_caller_s_names() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("launch_caller_names")?;
    let program = dir.join("names.fen");
    std::fs::write(
        &program,
        "def main(stdout: Stdout):\n    stop_after = 5\n    with launch(() => stdout.print(stop_after))?:\n        pass\n",
    )?;
    let executable = dir.join("names");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).current_dir(&dir).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "5\n");
    Ok(())
}

/// What `main` printed comes out before the end of a `with launch` block waits for its task. A
/// task writes what it printed before it parks or waits, and this wait on the program's own
/// thread didn't: a program waiting there for a task that goes on, a server say, showed nothing
/// of what it had printed, and lost it if it was stopped.
///
/// The task ends only when a line comes on standard input, so the program is surely waiting at
/// its block's end when its first line is read, and the test then gives it the line. Built for a
/// heap audit and run under it, on 1, 4 and 16 threads: it ends with nothing live and nothing said.
#[test]
fn what_main_printed_comes_out_before_a_block_end_waits_for_its_task() -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let dir = folder("printed-before-waiting")?;
    let program = dir.join("printed.fen");
    std::fs::write(&program, include_str!("../fixtures/printed_before_a_block_end_waits.fen"))?;
    let executable = dir.join("printed");
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_AUDIT", "1")
        .env("FENNEC_NO_DAEMON", "1")
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    for threads in ["1", "4", "16"] {
        let mut command = Command::new(&executable);
        command
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_COUNTS", "1")
            .env("FENNEC_THREADS", threads)
            .env_remove("FENNEC_AUDIT_SELFTEST")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut waiting = Running(command.spawn()?);
        // Read while the task still waits for its line: nothing has been given it yet.
        assert_eq!(waiting.first_line()?, "printed before the block's end", "on {threads} threads");
        let mut told = waiting.0.stdin.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
        told.write_all(b"go\n")?;
        drop(told);
        let deadline = std::time::Instant::now() + crate::executables::WALL_DEADLINE;
        let ended = loop {
            if let Some(status) = waiting.0.try_wait()? {
                break status;
            }
            assert!(std::time::Instant::now() < deadline, "it went on after its task was given a line");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let mut said = String::new();
        if let Some(mut errors) = waiting.0.stderr.take() {
            errors.read_to_string(&mut said)?;
        }
        assert_eq!(ended.code(), Some(0), "on {threads} threads: {said}");
        assert!(said.contains(" live 0"), "on {threads} threads: {said}");
        assert!(!said.contains("heap audit"), "on {threads} threads: {said}");
    }
    std::fs::remove_dir_all(&dir)
}

/// A stop cuts a task's read of standard input short, as `docs/language.md` says it cuts every
/// wait the task is in. The read waited on a blocking thread, which a stop couldn't cut, so the
/// stopped task's block waited until input came or ended (found 2026-12-04). The task
/// reads a line in a block whose end gives it 200 ms, with standard input held open and silent:
/// the block ends at its stop. Built for a heap audit and run under it, on 1, 4 and 16 threads: it
/// ends with nothing live and nothing said.
#[cfg(unix)]
#[test]
fn a_stop_cuts_a_tasks_read_of_standard_input_short() -> std::io::Result<()> {
    use std::io::Read as _;
    if !ready() || !crate::executables::audited_runtimes_built() {
        return Ok(());
    }
    let dir = folder("stdin-read-cut-short")?;
    let program = dir.join("listens.fen");
    std::fs::write(&program, include_str!("../fixtures/stdin_read_cut_short_by_a_stop.fen"))?;
    let executable = dir.join("listens");
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_AUDIT", "1")
        .env("FENNEC_NO_DAEMON", "1")
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    for threads in ["1", "4", "16"] {
        let mut command = Command::new(&executable);
        command
            .env("FENNEC_AUDIT", "1")
            .env("FENNEC_COUNTS", "1")
            .env("FENNEC_THREADS", threads)
            .env_remove("FENNEC_AUDIT_SELFTEST")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut listening = Running(command.spawn()?);
        // Held open and silent until the program ends, or for 20 seconds, when it's closed so a
        // program still waiting for input ends rather than hanging the test.
        let silent = listening.0.stdin.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut silent = Some(silent);
        let ended = loop {
            if let Some(status) = listening.0.try_wait()? {
                break status;
            }
            if std::time::Instant::now() >= deadline {
                silent = None;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        drop(silent);
        let (mut printed, mut said) = (String::new(), String::new());
        if let Some(mut out) = listening.0.stdout.take() {
            out.read_to_string(&mut printed)?;
        }
        if let Some(mut errors) = listening.0.stderr.take() {
            errors.read_to_string(&mut said)?;
        }
        assert_eq!(ended.code(), Some(0), "on {threads} threads: {printed}{said}");
        assert_eq!(
            printed, "in the block\nthe block ended within two seconds: True\n",
            "on {threads} threads"
        );
        assert!(said.contains(" live 0"), "on {threads} threads: {said}");
        assert!(!said.contains("heap audit"), "on {threads} threads: {said}");
    }
    std::fs::remove_dir_all(&dir)
}

/// A channel to `.Every` gives every listener every message. One that falls behind fails loudly
/// unless it asked for `.DropOldest`, when it goes on from the oldest message kept.
#[test]
fn a_channel_to_every_listener() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("channel_every")?;
    let program = dir.join("every.fen");
    std::fs::write(&program, include_str!("../fixtures/channel_every.fen"))?;
    let executable = dir.join("every");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).current_dir(&dir).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "[5050, 5050]\n297\nfailed: the task crashed\n",
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert!(String::from_utf8_lossy(&ran.stderr).contains("when_behind=.DropOldest"));
    Ok(())
}

/// Many short-lived listeners of one channel to `.Every` that lives the whole run, each leaving its
/// loop another way: by `break`, by `return`, by a failure, and cut short by a stop while it waits.
/// Each stops listening as it leaves, so a channel that lives as long as a server keeps nothing for
/// a loop that's over: every listener `FENNEC_COUNTS` says was given out was unlistened, not left
/// for the channel's freeing to forget (#2920). An inbox's goes with its last copy, here a task's.
/// On 1 thread and on 4.
#[test]
fn listeners_of_a_long_lived_channel_stop_listening_however_their_loops_end() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("listeners_let_go")?;
    let program = dir.join("lets.fen");
    std::fs::write(&program, include_str!("../fixtures/workers/listeners_let_go.fen"))?;
    let executable = dir.join("lets");
    let mut command = crate::executables::fennec_command();
    command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    for threads in ["1", "4"] {
        let ran = Command::new(&executable)
            .env("FENNEC_THREADS", threads)
            .env("FENNEC_COUNTS", "1")
            .current_dir(&dir)
            .output_within()?;
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            include_str!("../fixtures/workers/listeners_let_go.out"),
            "on {threads} threads: {said}"
        );
        let count = |word: &str| -> Option<u64> {
            let mut words = said.split_whitespace();
            words.by_ref().find(|seen| *seen == word)?;
            words.next()?.parse().ok()
        };
        let (listened, unlistened) = (count("listened"), count("unlistened"));
        // 40 loops each of four ways out, and 40 inboxes.
        assert!(listened.is_some_and(|listened| listened >= 200), "on {threads} threads: {said}");
        assert_eq!(listened, unlistened, "on {threads} threads: {said}");
        assert!(said.contains(" live 0"), "on {threads} threads: {said}");
    }
    std::fs::remove_dir_all(&dir)
}

/// A generic function opens a channel of a generic struct of its own type parameter, as a pool
/// of `T` does: `channel[Box[T]]` is written in once for each copy, of each kind.
#[test]
fn a_channel_of_a_generic_struct_in_a_generic_function_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "generic_channel",
        r#"from std.concurrent import channel

struct Box[T]:
    value: T

def boxed[T](value: T, fallback: T) -> T:
    with channel[Box[T]](size=1) as boxes:
        boxes.send(Box[T](value=value)) except Closed(): return fallback
        got = boxes.receive() else return fallback
        return got.value
    return fallback

def main(stdout: Stdout):
    stdout.print(boxed(3, fallback=0), boxed("fox", fallback=""), boxed([1, 2], fallback=[]))
"#,
    )?;
    assert_eq!(printed, "3 fox [1, 2]\n");
    Ok(())
}

/// A pool's wait counts only time a value could come free, however slowly the pool's own tasks
/// start or hand a value over. A `take(timeout=10ms)` just after a value was given back timed out on
/// a busy Windows runner, in a doc example on main's Windows run (2026-12-02), as the ask went
/// from the borrower to the dispatcher to the keeper and back. A wait of no time at all makes it
/// sure: a first take, a take while a pool of four has values free, and a take just after the
/// value was given back each get one, and only a take with none free times out, counted as 1000. A hundred pools of
/// one value and of four, on one thread and on four.
#[test]
fn a_pools_wait_counts_only_time_a_value_could_come_free() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("pool-wait")?;
    let program = dir.join("pool_wait.fen");
    std::fs::write(
        &program,
        r"from std.concurrent import Crashed, Pool, PoolError, pool

struct Desk:
    number: int

    def reset(self) -> bool:
        return True

    def close(self):
        pass

def number_now(desks: Pool[Desk]) -> int fails PoolError:
    with desks.take(timeout=0ms)? as desk:
        return desk.number
    return 0

## 1000 when no desk is free at once, as the pool has one only, and it's held.
def none_free(desks: Pool[Desk]) -> int:
    _ = number_now(desks) except why:
        case .TimedOut:
            return 1000
        case .Open:
            return -1
        case .Closed:
            return -1
    return -1

def taken_from(size: int) -> int fails PoolError | Crashed:
    with pool[Desk, InvalidValue](open=() => Desk(number=size), size=size)? as desks:
        mut taken = 0
        with desks.take(timeout=0ms)? as held:
            taken += held.number
            if size == 1:
                taken += none_free(desks)
            else:
                taken += number_now(desks)?
        taken += number_now(desks)?
        return taken
    return 0

def main(stdout: Stdout) fails PoolError | Crashed:
    stdout.print(sum(taken_from(1 if turn % 2 == 0 else 4)? for turn in range(100)))
",
    )?;
    prints_with_nothing_left(&dir, &program, "50700\n", &["1", "4"])
}

/// A channel's messages cross it as the runtime holds them, of each kind: a number, a string long
/// enough for a block, a struct held in place, and a list. A `receive_within` or `send_within`
/// that waits past its time fails as `TimedOut`.
#[test]
fn channels_carry_each_kind_of_message_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "channels",
        "from std.concurrent import Closed, TimedOut, channel
from std.time import Duration

struct Job:
    name: str
    weight: int

def numbers(stdout: Stdout) fails Closed | TimedOut:
    with channel[int](size=4) as ch:
        ch.send(7)?
        ch.send(8)?
        stdout.print(ch.receive() else fail Closed(), ch.receive() else fail Closed())

def signs(stdout: Stdout) fails Closed | TimedOut:
    with channel[int](size=2) as ints:
        ints.send(-7)?
        stdout.print(ints.receive() else fail Closed())
    with channel[float](size=2) as floats:
        floats.send(-1.5)?
        stdout.print(floats.receive() else fail Closed())
    with channel[u64](size=2) as big:
        half: u64 = 9223372036854775807
        big.send(half + half + 1)?
        stdout.print(big.receive() else fail Closed())
    with channel[f32](size=2) as small:
        tenth: f32 = -0.1
        small.send(tenth)?
        stdout.print(small.receive() else fail Closed())
    with channel[int](size=1) as waits:
        got: int? = waits.receive_within(Duration(nanos=-5)) except problem:
            stdout.print(\"at once:\", problem.after)
            None
        if got is not None:
            stdout.print(\"got\", got)

def words(stdout: Stdout) fails Closed | TimedOut:
    with channel[str](size=4) as ch:
        ch.send(\"hi\")?
        ch.send(\"a string long enough to live in a block of its own\")?
        short = ch.receive() else fail Closed()
        long = ch.receive() else fail Closed()
        stdout.print(short, len(long))

def jobs(stdout: Stdout) fails Closed | TimedOut:
    with channel[Job](size=2) as ch:
        ch.send(Job(name=\"first\", weight=3))?
        got = ch.receive() else fail Closed()
        stdout.print(got.name, got.weight)

def lists(stdout: Stdout) fails Closed | TimedOut:
    with channel[list[float]](size=1) as ch:
        ch.send([1.5, 2.5])?
        stdout.print(ch.receive() else fail Closed())

def waits(stdout: Stdout) fails Closed | TimedOut:
    with channel[int](size=1) as ch:
        got: int? = ch.receive_within(Duration(nanos=2_000_000)) except problem:
            stdout.print(\"empty:\", problem.after)
            None
        if got is not None:
            stdout.print(\"got\", got)
        ch.send(1)?
        ch.send_within(2, Duration(nanos=2_000_000)) except full:
            stdout.print(\"full:\", full)

def main(stdout: Stdout) fails Closed | TimedOut:
    numbers(stdout)?
    signs(stdout)?
    words(stdout)?
    jobs(stdout)?
    lists(stdout)?
    waits(stdout)?
",
    )?;
    assert_eq!(
        printed,
        "7 8\n-7\n-1.5\n18446744073709551615\n-0.1\nat once: -5ns\nhi 50\nfirst 3\n[1.5, 2.5]\nempty: 2ms\nfull: gave up after 2ms\n"
    );
    Ok(())
}

/// A function crosses a channel as any block does, copied with what it captured: an arrow, one
/// holding a list, and a named function, each received and called, and one never received, let go
/// of when its channel closes. It checked and then didn't build: "it sends a function on a channel,
/// which the compiler can't build yet" (the 12-06 nightly, comparing
/// `library::a_channel_of_functions_is_written_in` with the oracle).
#[test]
fn a_function_crosses_a_channel_with_what_it_captured() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("functions-on-channels")?;
    let program = dir.join("steps.fen");
    std::fs::write(
        &program,
        "from std.concurrent import Closed, channel

def doubled(number: int) -> int:
    return number * 2

def main(stdout: Stdout) fails Closed:
    bases = [10, 20, 30]
    with channel[(int) -> int](size=3) as jobs:
        add: (int) -> int = (number) => number + 1
        jobs.send(add)?
        jobs.send((number) => number + bases[2])?
        jobs.send(doubled)?
        for step in [jobs.receive(), jobs.receive(), jobs.receive()]:
            if step is not None:
                stdout.print(step(1))
    with channel[(int) -> int](size=2) as left:
        left.send((number) => number + len(bases))?
",
    )?;
    prints_with_nothing_left(&dir, &program, "2\n31\n2\n", &["1", "4"])
}

/// A function sent on a channel that nothing receives from is let go of with the channel, with
/// what it captured. A program that sent one and received none stopped: "a `shared` value lost the
/// block", as only a receive had its functions made where a channel can copy them from.
#[test]
fn a_function_sent_and_never_received_goes_with_its_channel() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("functions-left-on-channels")?;
    let program = dir.join("left.fen");
    std::fs::write(
        &program,
        "from std.concurrent import Closed, channel

def main(stdout: Stdout) fails Closed:
    bases = [10, 20, 30]
    with channel[() -> int](size=2) as left:
        left.send(() => len(bases))?
        count = () => bases[1]
        left.send(count)?
        stdout.print(count())
",
    )?;
    prints_with_nothing_left(&dir, &program, "20\n", &["1", "4"])
}

/// A task's inbox takes functions as a channel does: an arrow, one holding a list, and a named
/// function, each sent to the task and called there. It checked and then didn't build: "it uses a
/// value of type result of with Sender[(int) -> int]", as `with launch` was left unwritten when its
/// message was a function.
#[test]
fn a_tasks_inbox_takes_functions() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("functions-in-an-inbox")?;
    let program = dir.join("steps.fen");
    std::fs::write(
        &program,
        "from std.concurrent import Closed, Crashed, Inbox

def doubled(number: int) -> int:
    return number * 2

def work(inbox: Inbox[(int) -> int], stdout: Stdout):
    for step in inbox:
        stdout.print(step(1))

def main(stdout: Stdout) fails Closed | Crashed:
    bases = [10, 20, 30]
    with launch((inbox) => work(inbox, stdout))? as steps:
        steps.send((number) => number + 1)?
        steps.send((number) => number + bases[2])?
        steps.send(doubled)?
",
    )?;
    prints_with_nothing_left(&dir, &program, "2\n31\n2\n", &["1", "4"])
}

/// With nothing asked, a program that uses `parallel` is built with the runtime that runs it on
/// every core, and prints what it should; `FENNEC_THREADS_RUNTIME=0` keeps it on one thread.
#[test]
fn a_build_runs_parallel_on_every_core_unless_asked_not_to() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("threads-default")?;
    let program = dir.join("squares.fen");
    std::fs::write(
        &program,
        "def main(stdout: Stdout):\n    xs = [i for i in range(100_000)]\n    squares = [x * x % 7 for x in parallel(xs)]\n    stdout.print(sum(n for n in parallel(squares)), squares[99_999])\n",
    )?;
    let built = |threads: Option<&str>, name: &str| -> std::io::Result<PathBuf> {
        let executable = dir.join(name);
        let mut command = crate::executables::fennec_command();
        command.args(["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
        command.env("FENNEC_HOME", &dir).env_remove("FENNEC_THREADS_RUNTIME");
        if let Some(threads) = threads {
            command.env("FENNEC_THREADS_RUNTIME", threads);
        }
        let built = command.output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        Ok(executable)
    };
    let has_pool = |executable: &Path| -> std::io::Result<bool> {
        let symbols = Command::new("nm").arg(executable).output_within()?;
        Ok(String::from_utf8_lossy(&symbols.stdout).contains("crossbeam_deque"))
    };
    let wanted = "199999 2\n";
    let every_core = built(None, "every-core")?;
    let ran = Command::new(&every_core).env("FENNEC_THREADS", "4").output_within()?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted);
    let one_thread = built(Some("0"), "one-thread")?;
    assert_eq!(String::from_utf8_lossy(&Command::new(&one_thread).output_within()?.stdout), wanted);
    // A Windows executable has no symbols to look through.
    if !cfg!(windows) {
        assert!(has_pool(&every_core)?, "the program has no pool to run on");
        assert!(!has_pool(&one_thread)?, "asked for one thread, the program has a pool");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A program that uses `parallel`, built by a `fennec` whose threads runtime is from another
/// build, fails saying so, rather than linking the plain runtime and running on one thread.
#[test]
fn a_stale_threads_runtime_fails_the_build_rather_than_running_on_one_thread() -> std::io::Result<()> {
    if !ready() || !runtime_built() || !crate::executables::runtime_beside_fennec() {
        return Ok(());
    }
    let dir = folder("threads-stale")?;
    let fennec = Path::new(env!("CARGO_BIN_EXE_fennec"));
    let mine = dir.join("bin");
    std::fs::create_dir_all(&mine)?;
    let fennec_here = mine.join(fennec.file_name().unwrap_or_default());
    if std::fs::hard_link(fennec, &fennec_here).is_err() {
        std::fs::copy(fennec, &fennec_here)?;
    }
    let plain = fennec.with_file_name(crate::executables::runtime_file());
    std::fs::copy(&plain, mine.join(crate::executables::runtime_file()))?;
    let stale = ["fennec-runtime-", "build:", &"0".repeat(64)].concat();
    std::fs::write(mine.join("libfennec_runtime_threads.a"), stale)?;
    let program = dir.join("squares.fen");
    std::fs::write(
        &program,
        "def main(stdout: Stdout):\n    squares = [x * x for x in parallel([1, 2, 3])]\n    stdout.print(sum(squares))\n",
    )?;
    let built = Command::new(&fennec_here)
        .args(["build", &program.to_string_lossy(), "-o", &dir.join("squares").to_string_lossy()])
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    let said = String::from_utf8_lossy(&built.stderr).into_owned();
    std::fs::remove_dir_all(&dir)?;
    assert!(!built.status.success(), "built with a stale threads runtime");
    assert!(
        said.contains("libfennec_runtime_threads.a") && said.contains("another build of Fennec"),
        "{said}"
    );
    Ok(())
}

/// A key 20,000 deep that isn't there, in a launched task, whose own stack is small. The dict's
/// lookup says what's missing and crashes only the task, as on the main thread: the key is read
/// for the message with room for its depth, where it was read on the task's own stack, and stopped
/// the whole program from about 8,000 deep. A set's `remove` and a list's `remove` compare it all
/// the way down on that stack and give `None`.
#[test]
fn a_deep_key_missing_in_a_task_crashes_only_the_task_saying_what_is_missing() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("deep_missing")?;
    let program = dir.join("deep_missing.fen");
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/deep_missing.fen"), &program)?;
    let executable = dir.join("deep_missing");
    let built = fennec(
        &["build", "--release", &program.to_string_lossy(), "-o", &executable.to_string_lossy()],
        &dir,
    )?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).env("FENNEC_THREADS", "4").output_within()?;
    let (printed, said) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    let start: String = said.chars().take(300).collect();
    assert!(ran.status.success(), "{start}");
    // A set's and a list's `remove` compare the key all the way down and give `None`.
    assert_eq!(printed, "dict: its task crashed\nTrue\nTrue\nafter\n");
    // The dict's failure names what's missing, all 20,000 levels of it.
    let failures: Vec<&str> = said.lines().filter(|line| line.starts_with("error: ")).collect();
    let [dict] = failures[..] else { panic!("{start}") };
    assert!(
        dict.starts_with("error: a task crashed: the dict has no key Node(n=20000, kids=[Node(n=19999"),
        "{start}"
    );
    assert!(dict.contains("Node(n=-1, kids=[])"), "the key's last level is named too");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A `parallel` call whose body may wait goes to the runtime's `_waiting` entry points, and
/// runs as one whose body only computes does: here a loop, a comprehension and a sum whose
/// ranges sleep, beside ones that don't.
/// A `parallel` comprehension whose item can fail, like `[save(fs.read(path)?)? for path in
/// parallel(paths)]`, builds natively, and fails as pinned: what it fails with has
/// no way out of the runtime's ranges yet, so its items are made in order.
#[test]
fn a_parallel_comprehension_whose_item_can_fail_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "parallel_tries",
        r#"def doubled(text: str) -> int fails InvalidValue:
    return int.parse(text)? * 2

def main(stdout: Stdout) fails InvalidValue:
    texts = ["1", "2", "3"]
    stdout.print([doubled(t)? for t in parallel(texts)], sum(int.parse(t)? for t in parallel(texts)))
    stdout.print([int.parse(t)? for t in parallel(["4", "x"])])
"#,
    )
}

#[test]
fn parallel_bodies_that_wait_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "parallel_waiting",
        r"from std.time import Clock

def rest(clock: Clock, x: int) -> int:
    clock.sleep(1ms)
    return x * 10

def main(stdout: Stdout, clock: Clock):
    mut xs = [1, 2, 3, 4]
    for ref x in parallel(xs):
        clock.sleep(1ms)
        x += 1
    rested = [rest(clock, x) for x in parallel(xs)]
    doubled = [x * 2 for x in parallel(xs)]
    stdout.print(xs, rested, doubled, sum(rest(clock, x) for x in parallel(xs)))
",
    )
}

/// `parallel` puts items back by their case, letting go of what each item held.
#[test]
fn parallel_loops_over_enums_holding_blocks_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "parallel_enums",
        r#"enum Token:
    Blank
    Word(text: str)
    Many(items: list[int], label: str)

def describe(token: Token) -> str:
    match token:
        case .Blank:
            return "blank"
        case .Word(text):
            return text
        case .Many(items, label):
            return f"{label} {len(items)}"

def main(stdout: Stdout):
    long = "a string long enough that it can't be held inline"
    mut tokens = [Token.Word(long), Token.Blank, Token.Many([1, 2], long), Token.Word("short")]
    for ref item in parallel(tokens):
        item = .Word("changed, and long enough that it can't be held inline")
    stdout.print(tokens)
    stdout.print([describe(item) for item in parallel(tokens)])
    mut more = [Token.Word(long + "!") for at in range(200)]
    for ref item in parallel(more):
        if len(describe(item)) > 10:
            item = .Blank
    stdout.print(more[0], more[199], sum(len(describe(item)) for item in parallel(more)))
"#,
    )
}

/// A constant of `bytes([])`, or of `bytes()`, can't fail, so a program with a task keeps it, made
/// once, where it was made again at every read: `bytes` counted as able to fail whatever it was
/// given, which kept std's HTTP from sharing an empty body (#2579). One of `bytes` of a list
/// from anywhere else may hold a number that isn't a byte, so it's still made at each read, which
/// is how a constant that can fail keeps a program with threads from failing before it starts.
#[test]
fn a_constant_of_empty_bytes_is_kept_with_threads() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("bytes_kept")?;
    let allocations = |calls: u32, constant: &str| -> std::io::Result<(String, u64)> {
        let source = format!(
            "from std.concurrent import Crashed\n\ndef numbers() -> list[int]:\n    return [7, 8]\n\n\
             DATA = {constant}\n\ndef idle():\n    pass\n\n\
             def main(stdout: Stdout) fails Crashed:\n    with launch(() => idle())?:\n        pass\n    \
             mut total = 0\n    for _ in range({calls}):\n        total += len(DATA)\n    stdout.print(total)\n"
        );
        let name = format!("calls{calls}_{}", constant.len());
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let executable = dir.join(&name);
        let built =
            fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).env("FENNEC_COUNTS", "1").output_within()?;
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        let made = said
            .split_whitespace()
            .skip_while(|word| *word != "allocations")
            .nth(1)
            .and_then(|count| count.parse().ok())
            .unwrap_or_else(|| panic!("no counts: {said}"));
        Ok((String::from_utf8_lossy(&ran.stdout).into_owned(), made))
    };
    for (constant, each, kept) in [
        ("bytes([])", 0, true),
        ("bytes()", 0, true),
        ("bytes(numbers())", 2, false),
        // A comprehension's list is made empty and then filled: its bytes are its items.
        ("bytes([11 for _ in range(4)])", 4, false),
    ] {
        let (once, made_once) = allocations(1, constant)?;
        let (often, made_often) = allocations(1000, constant)?;
        assert_eq!(once, format!("{each}\n"), "{constant}");
        assert_eq!(often, format!("{}\n", each * 1000), "{constant}");
        if kept {
            assert!(made_often - made_once < 10, "{constant}: {made_once} against {made_often}");
        } else {
            assert!(made_often - made_once >= 999, "{constant}: {made_once} against {made_often}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// The workers of a `parallel` loop race to reach an `embed_file` first, each reading it whole,
/// slicing it and joining parts of it in the runtime. The one copy the process makes is the
/// winner's, but nothing a program or its replay sees says which thread won (#2429).
/// - What it prints and how many blocks it made are the same at 1, 4 and 16 threads.
/// - A run recorded at each of those replays the same at the other two.
#[test]
fn an_embedded_file_is_made_once_whichever_thread_reaches_it_first() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("embedded_raced")?;
    let data: Vec<u8> =
        (0..4096u32).map(|n| u8::try_from(n.wrapping_mul(2_654_435_761) >> 24).unwrap_or(0)).collect();
    std::fs::write(dir.join("data.bin"), &data)?;
    let source = "def data() -> bytes:\n    return embed_file(\"data.bin\")\n\n\
                  def looked(n: int) -> int:\n    file = data()\n    mut total = 0\n    \
                  for i in range(len(file)):\n        total += file[i]\n    \
                  part = file[n:n + 5] + file[:2]\n    return total + len(part) * 1000 + part[0]\n\n\
                  def main(stdout: Stdout):\n    mut totals: list[int] = []\n    \
                  for i in range(64):\n        totals.append(i)\n    \
                  for ref t in parallel(totals):\n        t = looked(t)\n    \
                  stdout.print(sum(totals), data()[0], len(data()[1:4]))\n";
    let program = dir.join("raced.fen");
    std::fs::write(&program, source)?;
    let executable = dir.join("raced");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let byte = |at: usize| data.get(at).copied().map_or(0, u64::from);
    let whole: u64 = data.iter().copied().map(u64::from).sum();
    let expected: u64 = (0..64).map(|n| whole + 7000 + byte(n)).sum();
    let shown = format!("{expected} {} 3\n", byte(0));
    let threads = ["1", "4", "16"];
    let mut first_made = None;
    for count in threads {
        let ran = Command::new(&executable)
            .env("FENNEC_THREADS", count)
            .env("FENNEC_COUNTS", "1")
            .output_within()?;
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        let made: u64 = said
            .split_whitespace()
            .skip_while(|word| *word != "allocations")
            .nth(1)
            .and_then(|made| made.parse().ok())
            .unwrap_or_else(|| panic!("no counts at {count} threads: {said}"));
        assert_eq!(String::from_utf8_lossy(&ran.stdout), shown, "at {count} threads");
        assert_eq!(made, *first_made.get_or_insert(made), "blocks made at {count} threads against 1");
    }
    for recorded_at in threads {
        let log = dir.join(format!("at{recorded_at}.log"));
        let recorded = crate::executables::fennec_command()
            .args(["run", "--no-test", "--record", &log.to_string_lossy()])
            .arg(&program)
            .current_dir(&dir)
            .env("FENNEC_THREADS", recorded_at)
            .output_within()?;
        assert!(recorded.status.success(), "{}", String::from_utf8_lossy(&recorded.stderr));
        for replayed_at in threads {
            let replayed = crate::executables::fennec_command()
                .args(["replay", &log.to_string_lossy()])
                .current_dir(&dir)
                .env("FENNEC_THREADS", replayed_at)
                .output_within()?;
            assert!(replayed.status.success(), "{}", String::from_utf8_lossy(&replayed.stderr));
            assert_eq!(
                replayed.stdout, recorded.stdout,
                "recorded at {recorded_at} threads, replayed at {replayed_at}"
            );
        }
        assert_eq!(String::from_utf8_lossy(&recorded.stdout), shown, "recorded at {recorded_at}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// An error with a note, kept in a `shared` value, given another note under its lock by a task,
/// twice, then failed with under the lock by a task: it keeps every note, on any number of threads.
/// The note the program added on `main` was a list of a kind the runtime numbered there, and a
/// task's thread had numbered its own kinds apart, so it read the list as nothing: the notes went,
/// with nothing said, and which went changed with the threads (#1843).
#[test]
fn an_error_kept_under_a_lock_keeps_its_notes_in_a_task_on_any_number_of_threads() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("notes-under-a-lock")?;
    let program = dir.join("notes.fen");
    std::fs::write(&program, include_str!("../fixtures/workers/notes_kept_under_a_lock.fen"))?;
    let wanted = include_str!("../fixtures/workers/notes_kept_under_a_lock.out");
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("notes"));
    let output = output.to_string_lossy().into_owned();
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for threads in ["1", "4", "16"] {
            let ran = Command::new(&output).env("FENNEC_THREADS", threads).output_within()?;
            let said = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
            assert_eq!(said.0, wanted, "{how:?} on {threads} threads: {}", said.1);
            assert!(ran.status.success(), "{how:?} on {threads} threads: {}", said.1);
        }
    }
    std::fs::remove_dir_all(&dir)
}
