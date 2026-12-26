//! `parallel` built natively through LLVM: its loops, comprehensions and sums run through the
//! runtime's parallel calls, as `FENNEC_COUNTS` shows, and print what they should.
//! Skipped where LLVM's tools aren't installed, as `llvm.rs` is.

use std::path::Path;
use std::process::{Command, Output};

use crate::executables::{FENNEC_DEADLINE, Running, Within, threads_runtime_built};

fn fennec(args: &[&str], home: &Path) -> std::io::Result<Output> {
    crate::executables::fennec_command().args(args).env("FENNEC_HOME", home).output_before(FENNEC_DEADLINE)
}

/// What the program `{name}.fen` should do, as `parallel_{name}` in `tests/fixtures/expected`
/// (see `crate::llvm::pinned_outcome`).
fn pinned_outcome(name: &str) -> std::io::Result<crate::llvm::Outcome> {
    crate::llvm::pinned_outcome(&format!("parallel_{name}"))
}

/// What a native run printed, said and gave back, with `dir` written as `<dir>`.
fn ran_in(dir: &Path, ran: &Output) -> crate::llvm::Outcome {
    crate::llvm::apart_from(dir, crate::llvm::outcome(ran))
}

/// Whether these tests can run, as `llvm::ready` says. Where `FENNEC_EXPECT_LLVM` is set, what's
/// missing fails the test, the threads runtime included, so a break in it fails every test here
/// rather than letting each pass by returning early.
fn ready() -> bool {
    // Coverage builds `fennec` in a folder of its own, where no runtime library is built. It
    // doesn't set `FENNEC_EXPECT_LLVM`, and where that's set, a runtime missing there fails, as
    // `llvm::ready` would never get to say so (fennec#2557).
    let beside = crate::executables::runtime_beside_fennec();
    assert!(
        beside || !crate::llvm::llvm_expected(),
        "FENNEC_EXPECT_LLVM is set, but there's no runtime library beside `fennec`"
    );
    if !beside || !crate::llvm::ready() {
        return false;
    }
    if crate::llvm::llvm_expected() {
        assert!(threads_runtime_built(), "FENNEC_EXPECT_LLVM is set, but the threads runtime didn't build");
    }
    true
}

/// A tick over units, as an entity system steps them, each changed in place by a `for mut` over
/// `parallel`, and a list worked out before what the loop's body reads, which `take` changes.
const PROGRAM: &str = "\
struct Unit:
    x: float
    health: float

def step(ref units: list[Unit], by: float):
    for ref unit in parallel(units):
        unit.x += by
        if unit.x > 5.0:
            unit.health -= 1.0

def take(ref state: list[int]) -> list[int]:
    state.append(9)
    return [1, 2]

def show(stdout: Stdout, ref state: list[int]):
    for n in parallel(take(ref state)):
        stdout.print(n, len(state))

def main(stdout: Stdout):
    mut units = [Unit(float(n), health=10.0) for n in range(8)]
    step(ref units, 2.0)
    stdout.print([unit.x for unit in parallel(units)])
    stdout.print(sum(unit.health for unit in parallel(units)))
    mut state = [0]
    show(stdout, ref state)
";

#[test]
fn a_for_mut_over_parallel_and_its_kin_run_as_parallel_calls_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir =
        fennec_temp::Temp::at(std::env::temp_dir().join(format!("fennec-parallel-{}", std::process::id())));
    std::fs::create_dir_all(&dir)?;
    let program = dir.join("ticks.fen");
    std::fs::write(&program, PROGRAM)?;
    let (source, executable) = (program.to_string_lossy().into_owned(), dir.join("ticks"));
    let built = fennec(&["build", &source, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).env("FENNEC_COUNTS", "1").output_within()?;
    let pinned_outcome = pinned_outcome("ticks")?;
    // `fennec run` takes LLVM's dev build where it can, so it runs the same calls.
    let run = fennec(&["run", &source], &dir)?;
    std::fs::remove_dir_all(&dir)?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    // Prints inside `parallel` follow real call order, which can differ between runs, so they're
    // compared sorted (decisions.md): under `FENNEC_PARALLEL_STRESS` each item is a range of its own.
    let sorted = |out: &[u8]| {
        let mut lines: Vec<String> = String::from_utf8_lossy(out).lines().map(str::to_owned).collect();
        lines.sort();
        lines
    };
    assert_eq!(sorted(&ran.stdout), sorted(pinned_outcome.0.as_bytes()));
    assert_eq!(sorted(&run.stdout), sorted(pinned_outcome.0.as_bytes()));
    // The `for mut`, the comprehension, the sum and the loop over `take`'s list: four calls, not
    // ordinary loops.
    let counts = String::from_utf8_lossy(&ran.stderr);
    assert!(counts.contains("parallel_calls 4"), "{counts}");
    Ok(())
}

/// Rounds that know their positions, over fields, pairs, a set and a dict too, in every kind of loop:
/// each a parallel call, printing what the same loops without `parallel` do.
const NUMBERED: &str = r#"struct Unit:
    name: str
    at = 0

struct Squad:
    units: list[Unit]

    def placed(ref self, by: int):
        for i, ref unit in enumerate(parallel(self.units)):
            unit.at = i * by
            unit.name += f"@{i}"

error Lost:
    at: int

def found(units: list[Unit], name: str) -> int fails Lost:
    for i, unit in enumerate(parallel(units)):
        if unit.name == name:
            fail Lost(i)
    return -1

def where(units: list[Unit], name: str) -> int:
    return found(units, name) except why: why.at

def main(stdout: Stdout):
    names = [f"unit {n}" for n in range(3000)]
    mut squad = Squad([Unit(name, i) for i, name in enumerate(parallel(names))])
    stdout.print(sum(i * unit.at for i, unit in enumerate(parallel(squad.units))))
    squad.placed(3)
    stdout.print(squad.units[0], squad.units[2999], where(squad.units, "unit 7@7"), where(squad.units, "no"))
    pairs = [(n, f"{n}") for n in range(2000)]
    stdout.print(sum(n * len(text) for n, text in parallel(pairs)))
    stdout.print([i * n for i, n in enumerate(parallel({7, 8, 9}))], [key for key in parallel({"a": 1, "b": 2})])
    stdout.print(list(f"{i}{pair}" for i, pair in enumerate(parallel(pairs)))[-1])
"#;

#[test]
fn rounds_that_know_their_positions_run_as_parallel_calls_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-numbered-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let executable = build_on_threads(&dir, NUMBERED, "numbered")?;
    let wanted = "8995500500\nUnit(name=\"unit 0@0\", at=0) Unit(name=\"unit 2999@2999\", at=8997) 7 -1\n\
                  7491505\n[0, 8, 18] [\"a\", \"b\"]\n1999(1999, \"1999\")\n";
    for threads in ["1", "4"] {
        let ran = Command::new(&executable)
            .env("FENNEC_THREADS", threads)
            .env("FENNEC_COUNTS", "1")
            .output_within()?;
        let counts = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted, "{threads}: {counts}");
        assert!(counts.contains("parallel_calls 9") && counts.contains("live 0"), "{threads}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Lists wherever they're held, and lists and texts in their items, each changed by a `for ref` over
/// `parallel` with nothing else holding them: each loop is a parallel call, and none makes a copy.
const NOTHING_COPIED: &str = r#"struct Unit:
    at: int
    tags: list[int]
    name: str

struct Spot:
    x: int
    y: int

struct Squad:
    units: list[Unit]
    rows: dict[str, list[int]]
    spare: list[Spot]?
    speed: int

    def step(ref self, by: int):
        for ref unit in parallel(self.units):
            unit.at += by * self.speed
            unit.tags.append(by)
        for ref cell in parallel(self.rows["a"]):
            cell += self.speed
        if self.spare is not None:
            for i, ref spot in enumerate(parallel(self.spare)):
                spot.x += i
                spot.y = spot.x

def main(stdout: Stdout):
    units = [Unit(n, [n], f"unit number {n}") for n in range(4)]
    mut squad = Squad(units, {"a": [1, 2]}, [Spot(0, 0), Spot(1, 1)], 2)
    for turn in range(10):
        squad.step(turn)
    stdout.print(squad.units[3], squad.rows, squad.spare)
"#;

#[test]
fn a_for_ref_over_parallel_copies_nothing_that_nothing_else_holds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-uncopied-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let executable = build_on_threads(&dir, NOTHING_COPIED, "uncopied")?;
    // On one thread: a block belongs to the thread that made it, so another copies it to change it.
    let ran =
        Command::new(&executable).env("FENNEC_THREADS", "1").env("FENNEC_COUNTS", "1").output_within()?;
    let counts = String::from_utf8_lossy(&ran.stderr);
    let wanted = "Unit(at=93, tags=[3, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9], name=\"unit number 3\") \
                  {\"a\": [21, 22]} [Spot(x=0, y=0), Spot(x=11, y=11)]\n";
    assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted, "{counts}");
    assert!(counts.contains("parallel_calls 30") && counts.contains("live 0"), "{counts}");
    assert!(counts.starts_with("copies 0 "), "{counts}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Items that other names hold too, each changed by a `for ref` over `parallel`: a light body, one
/// that waits, strings, and a list in a struct's field. Each item is made its own before it
/// changes, as the same loop without `parallel` makes it, so `base`, `kept` and `held` keep their
/// values. The range read each item without seeing it had other owners, changed the block they
/// all held, and appended to it once for each of them (#2753).
const ITEMS_HELD_ELSEWHERE: &str = r#"struct Unit:
    tags: list[int]

def main(clock: Clock, stdout: Stdout):
    base = [1, 2, 3]
    mut rows = [base for at in range(4)]
    kept = rows[1]
    for ref row in parallel(rows):
        row[0] = 70
    stdout.print(rows, base, kept)
    mut waited = [base for at in range(4)]
    for ref row in parallel(waited):
        clock.sleep(1ms)
        row[0] = 71
        row.append(4)
    stdout.print(waited, base)
    mut words = [[f"word {at} long enough to need a block of its own", "short"] for at in range(4)]
    held = words[2]
    for ref pair in parallel(words):
        pair[1] = pair[0]
        pair.append("more")
    stdout.print(words[2], held)
    mut units = [Unit(tags=base) for at in range(3)]
    for ref unit in parallel(units):
        unit.tags[0] = 72
    stdout.print([unit.tags for unit in units], base)
"#;

#[test]
fn a_for_ref_over_parallel_changes_only_its_own_items() -> std::io::Result<()> {
    let word = "word 2 long enough to need a block of its own";
    let wanted = format!(
        "[[70, 2, 3], [70, 2, 3], [70, 2, 3], [70, 2, 3]] [1, 2, 3] [1, 2, 3]\n\
         [[71, 2, 3, 4], [71, 2, 3, 4], [71, 2, 3, 4], [71, 2, 3, 4]] [1, 2, 3]\n\
         [\"{word}\", \"{word}\", \"more\"] [\"{word}\", \"short\"]\n\
         [[72, 2, 3], [72, 2, 3], [72, 2, 3]] [1, 2, 3]\n"
    );
    changed_apart("apart", ITEMS_HELD_ELSEWHERE, &wanted)
}

/// Every way a list, a dict, a set or a struct is read out of something that holds it, then
/// changed: an optional's value, a case's field, a struct's field, a dict's value, a list's item,
/// a `ref` item, a constant's item, a slice's items, a popped item, a dict's `get`, a closure's
/// result, a generator's item, and a `for ref` over `parallel` of lists of lists, dicts, structs,
/// strings and sets. Each change reaches only what it changes, as the
/// emitter checks that a list read out of anything has one owner before it's changed in place
/// (#2753).
const READ_THEN_CHANGED: &str = r#"enum Held:
    Full(items: list[int])
    Empty

struct Box:
    items: list[int]

struct Unit:
    tags: list[int]
    count: int

ROWS = [[1, 2], [3, 4]]

def twice(base: list[int]) -> Iterator[list[int]]:
    yield base
    yield base

def applied(pick: (list[list[int]]) -> list[int], rows: list[list[int]]) -> list[int]:
    mut got = pick(rows)
    got[2] = 5
    return got

def bump(ref items: list[int]):
    items[0] = 9

def narrowed(stdout: Stdout):
    base = [1, 2, 3]
    mut maybe: list[int]? = base
    if maybe is not None:
        maybe[0] = 9
    stdout.print("narrowed", maybe, base)

def cased(stdout: Stdout):
    base = [1, 2, 3]
    held = Held.Full(items=base)
    match held:
        case .Full(items):
            mut mine = items
            mine[0] = 9
            stdout.print("cased", mine)
        case .Empty:
            pass
    stdout.print("cased", base)

def fields(stdout: Stdout):
    base = [1, 2, 3]
    mut box = Box(items=base)
    box.items[0] = 9
    other = Box(items=base)
    stdout.print("fields", box.items, base, other.items)

def dict_values(stdout: Stdout):
    base = [1, 2, 3]
    mut table = {"a": base}
    table["a"][0] = 9
    table["a"].append(4)
    stdout.print("dict values", table, base)

def nested(stdout: Stdout):
    base = [1, 2, 3]
    mut rows = [base, base]
    rows[0][0] = 9
    rows[1].append(4)
    stdout.print("nested", rows, base)

def ref_item(stdout: Stdout):
    base = [1, 2, 3]
    mut rows = [base, base]
    bump(ref rows[0])
    stdout.print("ref item", rows, base)

def constant(stdout: Stdout):
    mut mine = ROWS[0]
    mine[0] = 9
    stdout.print("constant", mine, ROWS)

def sliced(stdout: Stdout):
    base = [1, 2, 3]
    rows = [base, base, base]
    mut part = rows[0:2]
    part[0][0] = 9
    part[1].append(4)
    stdout.print("sliced", part, rows, base)

def parallel_nested(stdout: Stdout):
    base = [1, 2, 3]
    mut grid = [[base, base] for at in range(3)]
    for ref row in parallel(grid):
        row[0][0] = 9
        row[1].append(4)
    stdout.print("parallel nested", grid, base)

def parallel_dicts(stdout: Stdout):
    base = {"a": 1}
    mut tables = [base for at in range(3)]
    for ref table in parallel(tables):
        table["a"] = 9
        table["b"] = 2
    stdout.print("parallel dicts", tables, base)

def parallel_structs(stdout: Stdout):
    base = [1, 2, 3]
    unit = Unit(tags=base, count=1)
    mut units = [unit for at in range(3)]
    for ref each in parallel(units):
        each.tags.append(4)
        each.count += 1
    stdout.print("parallel structs", [each.tags for each in units], [each.count for each in units])
    stdout.print("parallel structs", unit.tags, unit.count, base)

def parallel_strings(stdout: Stdout):
    base = "a string long enough to need a block of its own"
    mut words = [base for at in range(3)]
    for ref word in parallel(words):
        word += "!"
    stdout.print("parallel strings", words[0], base)

def parallel_sets(stdout: Stdout):
    base = {1, 2}
    mut groups = [base for at in range(3)]
    for ref group in parallel(groups):
        group.add(3)
    stdout.print("parallel sets", groups, base)

def popped(stdout: Stdout):
    base = [1, 2, 3]
    mut rows = [base, base]
    mut last = rows.pop() else [0]
    last[0] = 9
    stdout.print("popped", last, rows, base)

def got_from_a_dict(stdout: Stdout):
    base = [1, 2, 3]
    table = {"a": base}
    mut got = table.get("a") else [0]
    got[1] = 8
    stdout.print("got", got, table, base)

def closure_result(stdout: Stdout):
    base = [1, 2, 3]
    rows = [base, base]
    picked = applied((held) => held[0], rows)
    stdout.print("closure", picked, rows, base)

def yielded(stdout: Stdout):
    base = [1, 2, 3]
    for row in twice(base):
        mut each = row
        each[0] = 6
        stdout.print("yielded", each)
    stdout.print("yielded", base)

def main(stdout: Stdout):
    narrowed(stdout)
    cased(stdout)
    fields(stdout)
    dict_values(stdout)
    nested(stdout)
    ref_item(stdout)
    constant(stdout)
    sliced(stdout)
    parallel_nested(stdout)
    parallel_dicts(stdout)
    parallel_structs(stdout)
    parallel_strings(stdout)
    parallel_sets(stdout)
    popped(stdout)
    got_from_a_dict(stdout)
    closure_result(stdout)
    yielded(stdout)
"#;

#[test]
fn whatever_a_list_is_read_out_of_keeps_its_own_when_it_changes() -> std::io::Result<()> {
    changed_apart(
        "read_then_changed",
        READ_THEN_CHANGED,
        r#"narrowed [9, 2, 3] [1, 2, 3]
cased [9, 2, 3]
cased [1, 2, 3]
fields [9, 2, 3] [1, 2, 3] [1, 2, 3]
dict values {"a": [9, 2, 3, 4]} [1, 2, 3]
nested [[9, 2, 3], [1, 2, 3, 4]] [1, 2, 3]
ref item [[9, 2, 3], [1, 2, 3]] [1, 2, 3]
constant [9, 2] [[1, 2], [3, 4]]
sliced [[9, 2, 3], [1, 2, 3, 4]] [[1, 2, 3], [1, 2, 3], [1, 2, 3]] [1, 2, 3]
parallel nested [[[9, 2, 3], [1, 2, 3, 4]], [[9, 2, 3], [1, 2, 3, 4]], [[9, 2, 3], [1, 2, 3, 4]]] [1, 2, 3]
parallel dicts [{"a": 9, "b": 2}, {"a": 9, "b": 2}, {"a": 9, "b": 2}] {"a": 1}
parallel structs [[1, 2, 3, 4], [1, 2, 3, 4], [1, 2, 3, 4]] [2, 2, 2]
parallel structs [1, 2, 3] 1 [1, 2, 3]
parallel strings a string long enough to need a block of its own! a string long enough to need a block of its own
parallel sets [{1, 2, 3}, {1, 2, 3}, {1, 2, 3}] {1, 2}
popped [9, 2, 3] [[1, 2, 3]] [1, 2, 3]
got [1, 8, 3] {"a": [1, 2, 3]} [1, 2, 3]
closure [1, 2, 5] [[1, 2, 3], [1, 2, 3]] [1, 2, 3]
yielded [6, 2, 3]
yielded [6, 2, 3]
yielded [1, 2, 3]
"#,
    )
}

/// Builds `source` in dev and `--release`, and runs each at 1 and 4 threads and stressed: each must
/// print `wanted`.
fn changed_apart(name: &str, source: &str, wanted: &str) -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-{name}-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let program = dir.join(format!("{name}.fen"));
    std::fs::write(&program, source)?;
    let source = program.to_string_lossy().into_owned();
    for how in ["dev", "release"] {
        let executable = dir.join(format!("{name}-{how}"));
        let out = executable.to_string_lossy().into_owned();
        let release = if how == "release" { vec!["--release"] } else { Vec::new() };
        let args: Vec<&str> =
            ["build"].into_iter().chain(release).chain([source.as_str(), "-o", &out]).collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{name} {how}: {}", String::from_utf8_lossy(&built.stderr));
        for (threads, stress) in [("1", false), ("4", false), ("4", true)] {
            let mut run = Command::new(&executable);
            run.env("FENNEC_THREADS", threads);
            if stress {
                run.env("FENNEC_PARALLEL_STRESS", "1");
            }
            let ran = run.output_within()?;
            let said = String::from_utf8_lossy(&ran.stderr);
            assert!(ran.status.success(), "{name} {how} at {threads} threads, stressed {stress}: {said}");
            let printed = String::from_utf8_lossy(&ran.stdout);
            assert_eq!(printed, wanted, "{name} {how} at {threads} threads, stressed {stress}");
        }
    }
    std::fs::remove_dir_all(&dir)
}

/// A sum whose range fails partway, with enough items to be split into several ranges: the
/// program stops there, printing nothing more.
const FAILING: &str = "\
def main(stdout: Stdout):
    xs = [n for n in range(100_000)]
    stdout.print(sum(100 // (77_777 - x) for x in parallel(xs)) > 0)
    stdout.print(\"after\")
";

#[test]
fn a_range_that_fails_stops_the_program_natively_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-fails-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let program = dir.join("fails.fen");
    std::fs::write(&program, FAILING)?;
    let (source, executable) = (program.to_string_lossy().into_owned(), dir.join("fails"));
    let built = fennec(&["build", &source, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    let pinned_outcome = pinned_outcome("fails")?;
    let ran = ran_in(&dir, &ran);
    std::fs::remove_dir_all(&dir)?;
    assert_ne!(ran.2, Some(0));
    assert_eq!((ran.0, ran.1), (pinned_outcome.0, pinned_outcome.1));
    Ok(())
}

/// A `for mut` over structs holding strings long enough to be blocks, and one over such strings,
/// changing some items and putting the rest back as they were. A struct's string is put back
/// held by nothing but the list, so letting go of the old item first freed it.
const PUT_BACK: &str = include_str!("fixtures/workers/put_back.fen");

#[test]
fn items_put_back_unchanged_stay_whole() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-put-back-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let program = dir.join("words.fen");
    std::fs::write(&program, PUT_BACK)?;
    let source = program.to_string_lossy().into_owned();
    let pinned_outcome = pinned_outcome("words")?;
    let executable = dir.join("words");
    let built = crate::executables::fennec_command()
        .args(["build", &source, "-o"])
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), pinned_outcome.0);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Enough units to be split among workers: a `for mut` and a sum over them.
const ON_WORKERS: &str = include_str!("fixtures/workers/on_workers.fen");

/// A range on a worker that recurses deeper than the worker's stack allows. One item goes deep,
/// late in the range so a worker other than the first takes it, and the rest are quick: with
/// every item going deeper than the last, the workers made billions of calls before one was too
/// deep, and the test took 39 seconds.
const TOO_DEEP: &str = "\
def deep(n: int) -> int:
    if n == 0:
        return 0
    return 1 + deep(n - 1)

def main(stdout: Stdout):
    xs = [n for n in range(50_000)]
    stdout.print(sum(deep(1_000_000_000 if x == 40_000 else x % 10) for x in parallel(xs)))
    stdout.print(\"after\")
";

/// Builds `source` with the runtime with threads into `dir`, giving back the executable.
fn build_on_threads(dir: &Path, source: &str, name: &str) -> std::io::Result<std::path::PathBuf> {
    let program = dir.join(format!("{name}.fen"));
    std::fs::write(&program, source)?;
    let executable = dir.join(name);
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", dir)
        .env("FENNEC_THREADS_RUNTIME", "1")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    Ok(executable)
}

/// Sums over `parallel` whose items count loops of their own (#2499): an inner `sum`, a filtered
/// one, and a comprehension. Each range starts its partial from its own first item. It once took
/// the inner loop's count for its position, so it never started the partial and added into
/// whatever was on the stack. Every turn prints the same, and every sum is worked out by hand:
/// 5,000 items are split into many ranges.
const INNER_LOOPS: &str = "\
def main(stdout: Stdout):
    xs = [n for n in range(5000)]
    for turn in range(3):
        stdout.print(turn, sum(sum(y for y in [1, 2]) for x in parallel(xs)))
        stdout.print(sum(float(x) * sum(float(y) * 1.5 for y in parallel([1, 2]) if y % 2 == 0) for x in parallel(xs)))
        stdout.print(sum(len([y for y in range(x % 3)]) for x in parallel(xs)))
";

#[test]
fn a_sum_whose_items_count_loops_of_their_own_adds_every_item_natively() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-inner-loops-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let executable = build_on_threads(&dir, INNER_LOOPS, "inner")?;
    let ran = Command::new(&executable).env("FENNEC_THREADS", "4").output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    let turn = |turn: u32| format!("{turn} 15000\n37492500.0\n4999\n");
    assert_eq!(String::from_utf8_lossy(&ran.stdout), format!("{}{}{}", turn(0), turn(1), turn(2)));
    Ok(())
}

/// A float sum over `parallel`, as such or through a list comprehension over it, adds its ranges'
/// partials in the runtime's own fixed tree, never in `math.fixed_sum`'s order, which a sum of
/// a list takes. The two orders round these amounts apart, so each sum over `parallel` prints
/// other bits than the same sum of the list, and the same bits on one thread as on four.
const FLOAT_TREE: &str = "\
def main(stdout: Stdout):
    amounts = [float(at % 7) * 0.1 + (1e15 if at % 1000 == 0 else 0.0) for at in range(20_000)]
    stdout.print(sum(parallel(amounts)), sum(amounts))
    stdout.print(sum([amount * 1.5 for amount in parallel(amounts)]), sum([amount * 1.5 for amount in amounts]))
";

#[test]
fn a_float_sum_over_parallel_adds_in_the_runtimes_tree() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-float-tree-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let executable = build_on_threads(&dir, FLOAT_TREE, "float_tree")?;
    let one = Command::new(&executable).env("FENNEC_THREADS", "1").output_within()?;
    let four = Command::new(&executable).env("FENNEC_THREADS", "4").output_within()?;
    std::fs::remove_dir_all(&dir)?;
    for ran in [&one, &four] {
        assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "2.0000000000002588e+16 2.0000000000005572e+16\n3.0000000000002612e+16 3.00000000000082e+16\n"
        );
    }
    Ok(())
}

#[test]
fn ranges_run_on_the_runtime_s_workers_each_with_its_own_stack_limit_and_failure_flag() -> std::io::Result<()>
{
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-threads-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let (workers, deep) =
        (build_on_threads(&dir, ON_WORKERS, "workers")?, build_on_threads(&dir, TOO_DEEP, "deep")?);
    let on = |executable: &Path| Command::new(executable).env("FENNEC_THREADS", "4").output_within();
    let (ran, too_deep) = (on(&workers)?, on(&deep)?);
    let (pinned_outcome, interpreted_deep) = (pinned_outcome("workers")?, pinned_outcome("deep")?);
    let too_deep = ran_in(&dir, &too_deep);
    std::fs::remove_dir_all(&dir)?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), pinned_outcome.0);
    // Too deep on a worker is the same failure at the same place, not a crash or a pass.
    assert_ne!(too_deep.2, Some(0));
    assert_eq!((too_deep.0, too_deep.1), (interpreted_deep.0, interpreted_deep.1));
    Ok(())
}

/// A launched task that nests calls as deep as its argument says, on a stack smaller than a
/// worker's: 100,000 deep it ends as asked, and a billion deep it's too deep, which crashes it
/// alone.
const TASK_TOO_DEEP: &str = "\
from std.concurrent import Crashed

def depth(n: int) -> int:
    if n == 0:
        return 0
    return 1 + depth(n - 1)

def reach(n: int, stdout: Stdout):
    stdout.print(f\"the task reached {depth(n)}\")

def in_a_task(n: int, stdout: Stdout) fails Crashed:
    with launch(() => reach(n, stdout))?:
        pass
    return

def main(stdout: Stdout):
    for n in [100_000, 1_000_000_000]:
        in_a_task(n, stdout) except Crashed():
            stdout.print(\"the task crashed\")
    stdout.print(\"after\")
";

#[test]
fn a_launched_task_nests_100_000_calls_and_one_too_deep_crashes_only_it() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-task-too-deep-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let deep = build_on_threads(&dir, TASK_TOO_DEEP, "deep")?;
    let ran = Command::new(&deep).env("FENNEC_THREADS", "2").output_within()?;
    let (stdout, stderr, code) = ran_in(&dir, &ran);
    std::fs::remove_dir_all(&dir)?;
    // Too deep in a task is a failure at the call, not a crash of the process.
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(stdout, "the task reached 100000\nthe task crashed\nafter\n");
    // It says where it happened, as one in a range does (#2045), that a task crashed, and where
    // the task was launched (#3001).
    assert_eq!(
        stderr,
        "error: a task crashed: calls nested too deeply\n --> <dir>/deep.fen:6:16\n  |\n6 |     return 1 + \
         depth(n - 1)\n  |                ^^^^^^^^^^^^\n  |\n  = help: check for recursion that never stops\n  \
         = in `depth`\n  = in a task launched at <dir>/deep.fen:12:17\n"
    );
    Ok(())
}

/// A function `parallel` programs share with one that doesn't use it.
const SHARED: &str = "\
def half(n: int) -> int:
    return n // 2
";

#[test]
fn a_parallel_program_built_after_a_plain_one_shares_no_cached_module_that_disagrees() -> std::io::Result<()>
{
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-cache-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let plain = format!("{SHARED}\ndef main(stdout: Stdout):\n    stdout.print(half(10))\n");
    let threaded = format!(
        "{SHARED}\ndef main(stdout: Stdout):\n    xs = [n for n in range(20_000)]\n    stdout.print(sum(half(x) for x in parallel(xs)))\n"
    );
    // The plain one warms the cache with `half`, declaring plain globals.
    let first = build_on_threads(&dir, &plain, "plain")?;
    let second = build_on_threads(&dir, &threaded, "threaded")?;
    let (ran_first, ran_second) =
        (Command::new(&first).output_within()?, Command::new(&second).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran_first.stdout), "5\n");
    assert_eq!(String::from_utf8_lossy(&ran_second.stdout), "99990000\n");
    Ok(())
}

/// Runtime calls in bodies on workers, over blocks the calling thread made, in every way a body
/// can use them: strings and dicts passed to the runtime, things kept past the call, a closure
/// made outside, a lent list copied before it's changed, `for mut` replacing strings, and
/// `parallel` inside `parallel`.
const LENT_BLOCKS: &str = include_str!("fixtures/workers/lent_blocks.fen");

#[test]
fn bodies_on_workers_use_the_calling_thread_s_blocks_as_pinned() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-lent-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let lent = build_on_threads(&dir, LENT_BLOCKS, "lent")?;
    let pinned_outcome = pinned_outcome("lent")?;
    for threads in ["1", "2", "4", "8"] {
        let ran = Command::new(&lent).env("FENNEC_THREADS", threads).output_within()?;
        assert!(ran.status.success(), "{threads} threads: {}", String::from_utf8_lossy(&ran.stderr));
        assert_eq!(String::from_utf8_lossy(&ran.stdout), pinned_outcome.0, "{threads} threads");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A body that prints twice, each print in pieces, on enough items to run on workers, with text
/// long enough that workers write many times during the loop.
const PRINTS: &str = include_str!("fixtures/workers/prints.fen");

#[test]
fn what_bodies_print_on_workers_all_comes_out_whole_and_in_order_within_each_body() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-prints-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let prints = build_on_threads(&dir, PRINTS, "prints")?;
    let ran = Command::new(&prints).env("FENNEC_THREADS", "8").output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    // Bodies run in any order and print in real call order, so this compares lines, sorted: none
    // lost and none mixed with another.
    let text = String::from_utf8_lossy(&ran.stdout);
    let sorted = |text: &str| {
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        lines.sort();
        lines
    };
    assert_eq!(sorted(&text), sorted(&prints_wanted()));
    // What's printed before and after the loop comes before and after all of the loop's output.
    assert!(text.starts_with("before\n"), "{}", text.lines().next().unwrap_or_default());
    assert!(text.ends_with("after\n"), "{}", text.lines().next_back().unwrap_or_default());
    // Each body's first print comes before its second.
    let mut seen = std::collections::HashSet::new();
    for line in text.lines() {
        match line.split_once(' ') {
            Some(("first", rest)) => {
                seen.insert(rest);
            }
            Some(("second", rest)) => assert!(seen.contains(rest), "second before first: {line}"),
            _ => {}
        }
    }
    Ok(())
}

/// What `PRINTS` prints, in order, as pinned.
fn prints_wanted() -> String {
    let mut wanted = String::from("before\n");
    for n in 0..50_000 {
        let word = format!("text long enough to be held in a block of its own, {n}");
        let length = word.len().to_string();
        for first_or_second in ["first ", "second "] {
            wanted.extend([first_or_second, &word, " ", &length, "\n"]);
        }
    }
    wanted + "after\n"
}

/// A program that fails with an error nothing handles, having printed lines just before: in a
/// body on workers, or on the main thread.
const FAILS_ON_A_WORKER: &str = "\
def main(stdout: Stdout):
    stdout.print(\"before the loop\")
    xs = [n for n in range(100_000)]
    for x in parallel(xs):
        stdout.print(\"line\", x)
        stdout.print(10 // (77_777 - x))
    stdout.print(\"after the loop\")
";

const FAILS_ON_THE_MAIN_THREAD: &str = "\
def main(stdout: Stdout):
    xs = [1, 0]
    stdout.print(\"printed just before\")
    stdout.print(10 // xs[1])
";

#[test]
fn what_was_printed_before_a_failure_comes_out() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-failing-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let on_worker = build_on_threads(&dir, FAILS_ON_A_WORKER, "on_worker")?;
    let on_main = build_on_threads(&dir, FAILS_ON_THE_MAIN_THREAD, "on_main")?;
    let (worker, main) = (
        Command::new(&on_worker).env("FENNEC_THREADS", "4").output_within()?,
        Command::new(&on_main).output_within()?,
    );
    std::fs::remove_dir_all(&dir)?;
    assert!(!worker.status.success());
    let text = String::from_utf8_lossy(&worker.stdout);
    assert!(text.starts_with("before the loop\n"), "{text}");
    assert!(text.lines().any(|line| line == "line 77777"), "the failing body's line is missing");
    assert!(!text.contains("after the loop"), "ran on past the failure");
    assert!(String::from_utf8_lossy(&worker.stderr).contains("division by zero"));
    assert!(!main.status.success());
    assert_eq!(String::from_utf8_lossy(&main.stdout), "printed just before\n");
    assert!(String::from_utf8_lossy(&main.stderr).contains("division by zero"));
    Ok(())
}

/// Each character read from a string has a block for the whole run, made by the first thread to
/// read it. A worker's first read of one, and every later read in that call, has to find it.
const FIRST_READS: &str = include_str!("fixtures/workers/first_reads.fen");

#[test]
fn a_character_first_read_on_a_worker_is_found_by_every_range() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-first-reads-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let reads = build_on_threads(&dir, FIRST_READS, "reads")?;
    let ran = Command::new(&reads).env("FENNEC_THREADS", "4").output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "6000 6000\n6000 6000\n");
    Ok(())
}

/// `parallel` bodies that read the program's arguments and its standard input.
const INPUTS: &str = "\
def main(stdout: Stdout, args: Args, stdin: Stdin):
    mut counts = [0, 0, 0, 0, 0, 0, 0, 0]
    for ref count in parallel(counts):
        count = len(args)
    stdout.print(counts)
    mut lines = [0, 0, 0, 0]
    for ref count in parallel(lines):
        count = len(stdin.lines())
    stdout.print(sum(lines))
";

#[test]
fn every_worker_sees_the_arguments_and_reads_the_one_standard_input() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-inputs-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let inputs = build_on_threads(&dir, INPUTS, "inputs")?;
    let given = "a line\n".repeat(1000);
    let ran = Command::new(&inputs)
        .args(["one", "two"])
        .env("FENNEC_PARALLEL_STRESS", "1")
        .env("FENNEC_THREADS", "4")
        .output_given(given.as_bytes(), crate::executables::PROGRAM_DEADLINE)?;
    std::fs::remove_dir_all(&dir)?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "[2, 2, 2, 2, 2, 2, 2, 2]\n1000\n");
    Ok(())
}

/// A body on workers over text that isn't ASCII, in the ways a program reads text.
const NON_ASCII: &str = include_str!("fixtures/workers/non_ascii.fen");

/// A worker printing and making the text of values whose types write their own.
const OWN_TEXT: &str = include_str!("fixtures/workers/own_text.fen");

/// What a program printed, its lines sorted: bodies run and print in any order.
fn sorted_lines(text: &[u8]) -> Vec<String> {
    let mut lines: Vec<String> = String::from_utf8_lossy(text).lines().map(str::to_owned).collect();
    lines.sort();
    lines
}

/// `source`, built with the runtime that has threads, against its pinned outcome on every thread
/// count, each item on a worker in a range of its own.
fn matches_what_was_pinned_on_workers(dir: &Path, name: &str, source: &str) -> std::io::Result<()> {
    let built = build_on_threads(dir, source, name)?;
    let (wanted, _, code) = pinned_outcome(name)?;
    matches_on_workers(&built, name, code, &wanted)
}

/// What `built` prints on every thread count, each item on a worker in a range of its own, is
/// `wanted` once sorted, and it gives back `code`.
fn matches_on_workers(built: &Path, name: &str, code: Option<i32>, wanted: &str) -> std::io::Result<()> {
    for threads in ["1", "2", "4", "8"] {
        let ran = Command::new(built)
            .env("FENNEC_THREADS", threads)
            .env("FENNEC_PARALLEL_STRESS", "1")
            .output_within()?;
        assert_eq!(ran.status.code(), code, "{name} on {threads} threads");
        assert_eq!(sorted_lines(&ran.stdout), sorted_lines(wanted.as_bytes()), "{name} on {threads} threads");
    }
    Ok(())
}

/// `shared` values changed from every worker come out as if the bodies ran one after another.
#[test]
fn workers_take_turns_at_a_shared_value() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-counters-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/shared_counters.fen");
    matches_what_was_pinned_on_workers(&dir, "shared_counters", source)?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// `shared` values holding strings, lists, dicts and structs, changed from every worker.
#[test]
fn workers_take_turns_at_shared_values_holding_blocks() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-shared-blocks-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/shared_blocks.fen");
    matches_what_was_pinned_on_workers(&dir, "shared_blocks", source)?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A closure crosses a `shared` value's lock as any block does: made under a read lock or a write
/// lock, keeping what the value holds, a list or a text of its own or nothing, made outside and
/// called under one, given back from a function that made it under one, and kept while the value
/// changes. A closure only a local held stayed with generated code, which gave the lock no block
/// to copy: the program stopped saying the `shared` value lost it, and one read freed memory on
/// the way out (#2780). It prints what the reference evaluator prints, in dev and release, at 1
/// and 4 threads and stressed. It's a workers fixture, so CI's jobs also run it on real threads,
/// under the address sanitizer and under the thread sanitizer.
#[test]
fn a_closure_crosses_a_lock_as_any_block_does() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    changed_apart(
        "closures_across_a_lock",
        include_str!("fixtures/workers/closures_across_a_lock.fen"),
        include_str!("fixtures/workers/closures_across_a_lock.out"),
    )
}

/// A `shared` value written while another is read, under one lock, given a list the other holds
/// (#2815). It's a copy in the written value's own table, and what's appended to it there is its
/// own, both ways round: the list read is as it was. Native code once counted the read value's list in place, as the thread's
/// own, in a table other threads were reading, and nothing gave the count back: a list and its
/// string were left in that table every turn, about 4,000 of them in `shared_blocks`. Every
/// program a test runs fails if it leaves any.
const GIVEN_WHAT_WAS_READ: &str = r#"struct Purse:
    notes = list[str]()

struct Unit:
    x: int

def main(stdout: Stdout):
    shared first = Purse()
    shared second = Purse()
    mut units = [Unit(x=n) for n in range(400)]
    for ref unit in parallel(units):
        note = f"note {unit.x}, long enough to need a block of its own"
        lock second as ref theirs:
            theirs.notes = [note]
        lock first, second as ref held, looked:
            read = len(looked.notes)
            held.notes = looked.notes
            held.notes.append("added")
            if len(looked.notes) != read or len(held.notes) != read + 1 or held.notes[0] != looked.notes[0]:
                stdout.print("first was given the wrong list")
        lock first as ref theirs:
            theirs.notes = [note]
        lock second, first as ref held, looked:
            read = len(looked.notes)
            held.notes = looked.notes
            held.notes.append("added")
            if len(looked.notes) != read or len(held.notes) != read + 1 or held.notes[0] != looked.notes[0]:
                stdout.print("second was given the wrong list")
    lock first, second as read_first, read_second:
        for notes in [read_first.notes, read_second.notes]:
            if len(notes) == 0 or len(notes[0]) < 40:
                stdout.print("a list didn't read back whole")
    stdout.print("done")
"#;

#[test]
fn a_value_written_while_another_is_read_is_given_its_own_copy_of_what_it_reads() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-given-what-was-read-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let built = build_on_threads(&dir, GIVEN_WHAT_WAS_READ, "given_what_was_read")?;
    matches_on_workers(&built, "given_what_was_read", Some(0), "done\n")?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What `embed` gives lives for the whole run, so every task gets all of it, not just the first.
#[test]
fn every_task_reads_what_was_embedded() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-embed-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("embed_in_tasks.txt"), "embedded")?;
    let source = include_str!("fixtures/workers/embed_in_tasks.fen");
    let built = build_on_threads(&dir, source, "embed_in_tasks")?;
    matches_on_workers(
        &built,
        "embed_in_tasks",
        Some(0),
        "first 8 16 16\nsecond 8 16 16\nthird 8 16 16\ndone\n",
    )?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What one task printed before it told another comes out before what the other prints then.
#[test]
fn printing_keeps_its_order_across_a_channel() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-print-order-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/print_order_across_a_channel.fen");
    let built = build_on_threads(&dir, source, "print_order")?;
    for threads in ["1", "2", "4"] {
        let ran = Command::new(&built).env("FENNEC_THREADS", threads).output_within()?;
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "1 first prints, then sends\n2 second, after it was told 1\n3 first again, after the reply 1\ndone\n",
            "on {threads} threads"
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A crash under a read lock gives the lock back and ends only that task, as one under `as ref` does.
#[test]
fn a_crash_under_a_read_lock_ends_only_its_task() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-read-crash-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/crash_under_a_read_lock.fen");
    let built = build_on_threads(&dir, source, "crash_under_a_read_lock")?;
    let wanted = "failed: the task crashed\n2\n";
    matches_on_workers(&built, "crash_under_a_read_lock", Some(0), wanted)?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// An `assert` that fails in a launched task lets go of the texts it made to say what happened,
/// each side of a comparison and what an `assert ... fails` got, once the failure has their words,
/// and under a lock too: the task ends and the program goes on, and they were left, two blocks for
/// each failed comparison, live or in the lock's table (#2867). On 1, 2, 4 and 8 threads it prints
/// as pinned and ends with nothing live.
#[test]
fn an_assert_failed_in_a_task_leaves_nothing_of_what_it_said() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-asserts-failed-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/asserts_failed_in_tasks.fen");
    let built = build_on_threads(&dir, source, "asserts_failed_in_tasks")?;
    let wanted = include_str!("fixtures/workers/asserts_failed_in_tasks.out");
    matches_on_workers(&built, "asserts_failed_in_tasks", Some(0), wanted)?;
    for threads in ["1", "4"] {
        let ran =
            Command::new(&built).env("FENNEC_THREADS", threads).env("FENNEC_COUNTS", "1").output_within()?;
        let said = String::from_utf8_lossy(&ran.stderr);
        let counts = said.lines().find(|line| line.starts_with("copies ")).unwrap_or_default();
        assert!(counts.ends_with(" live 0"), "on {threads} threads: {said}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A task holding a lock stays on its thread until it lets go, however long it runs or waits: what
/// says it's in a lock is its thread's, so another task run there would seem to hold the lock too.
#[test]
fn a_task_holding_a_lock_is_not_parked() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-lock-park-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/waiting_inside_a_lock.fen");
    let built = build_on_threads(&dir, source, "waiting_inside_a_lock")?;
    let wanted = "a name that is long enough to need a block of its own 300000000\n";
    matches_on_workers(&built, "waiting_inside_a_lock", Some(0), wanted)?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// The port a server just started prints on its first line, with the rest of what it prints to
/// read. One that ends before it prints one fails the test with how it ended and what it said:
/// what it says is read as it goes, so a server saying a lot never waits on a full pipe.
fn port_of(
    server: &mut std::process::Child,
    threads: &str,
) -> std::io::Result<(std::io::BufReader<std::process::ChildStdout>, u16)> {
    use std::io::{BufRead as _, Read as _};
    let mut errors = server.stderr.take().ok_or_else(|| std::io::Error::other("no stderr"))?;
    let said = std::thread::spawn(move || {
        let mut said = String::new();
        let _ = errors.read_to_string(&mut said);
        said
    });
    let mut out =
        std::io::BufReader::new(server.stdout.take().ok_or_else(|| std::io::Error::other("no stdout"))?);
    let mut port = String::new();
    out.read_line(&mut port)?;
    if let Ok(found) = port.trim().parse::<u16>() {
        return Ok((out, found));
    }
    let ended = server.wait()?;
    let said = said.join().unwrap_or_default();
    Err(std::io::Error::other(format!(
        "on {threads} threads it printed {port:?} for its port and ended with {ended}, saying {said:?}"
    )))
}

/// When a server's loop ends, the blocks it lent to its rounds come back, so what runs next can
/// read and lend them.
#[test]
fn what_a_server_borrowed_comes_back_when_it_ends() -> std::io::Result<()> {
    use std::io::{BufRead as _, BufReader, Read as _};
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-after-server-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/blocks_after_a_server.fen");
    let built = build_on_threads(&dir, source, "blocks_after_a_server")?;
    for threads in ["1", "2", "4"] {
        let mut server = Command::new(&built)
            .env("FENNEC_THREADS", threads)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        let (mut out, port) = port_of(&mut server, threads)?;
        let stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        let mut back = String::new();
        BufReader::new(stream).read_line(&mut back)?;
        let mut rest = String::new();
        out.read_to_string(&mut rest)?;
        assert!(server.wait()?.success(), "on {threads} threads");
        assert_eq!(
            rest, "word number long enough to sit in a block of its own 3!\n5001 x\n",
            "on {threads} threads"
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Runs a built server on `threads` threads, says `lines` to it, one connection each, and waits at
/// most 15 seconds for it to end, the connections staying open. Gives back what it printed after its
/// port, and its exit code.
fn server_ended(built: &Path, threads: &str, lines: &[&str]) -> std::io::Result<(String, Option<i32>)> {
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    let mut server = Command::new(built)
        .env("FENNEC_THREADS", threads)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let mut out = BufReader::new(server.stdout.take().ok_or_else(|| std::io::Error::other("no stdout"))?);
    let mut port = String::new();
    out.read_line(&mut port)?;
    let port: u16 = port.trim().parse().map_err(std::io::Error::other)?;
    let mut open = Vec::new();
    for line in lines {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        if !line.is_empty() {
            stream.write_all(format!("{line}\n").as_bytes())?;
        }
        if *line == "wait" {
            let mut back = String::new();
            BufReader::new(stream.try_clone()?).read_line(&mut back)?;
            assert_eq!(back, "waiting\n");
        }
        open.push(stream);
    }
    let started = std::time::Instant::now();
    let code = loop {
        if let Some(status) = server.try_wait()? {
            break status.code();
        }
        if started.elapsed() > crate::executables::WALL_DEADLINE {
            server.kill()?;
            server.wait()?;
            return Err(std::io::Error::other(format!("the server didn't end on {threads} threads")));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let mut rest = String::new();
    out.read_to_string(&mut rest)?;
    drop(open);
    Ok((rest, code))
}

/// When one round fails, the others are cancelled, and a cancelled task can't wait: its wait for a
/// channel or for a task it launched ends at once, and the server goes.
#[test]
fn a_cancelled_round_doesnt_wait_for_a_channel_or_a_task() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-cancelled-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let channel =
        build_on_threads(&dir, include_str!("fixtures/workers/cancel_channel_wait.fen"), "channel")?;
    let launch = build_on_threads(&dir, include_str!("fixtures/workers/cancel_launch_wait.fen"), "launch")?;
    for built in [&channel, &launch] {
        for threads in ["1", "2"] {
            let (_, code) = server_ended(built, threads, &["wait", "boom"])?;
            assert_eq!(code, Some(1), "{} on {threads} threads", built.display());
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A stop cuts short a read on a served connection, as it does any other wait.
#[test]
fn a_stop_cuts_short_a_read_on_a_served_connection() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-stopped-read-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/stop_a_connection_read.fen");
    let built = build_on_threads(&dir, source, "stop_a_connection_read")?;
    for threads in ["1", "2"] {
        let (printed, code) = server_ended(&built, threads, &[""])?;
        assert_eq!((printed.as_str(), code), ("the block ended\nafter\n", Some(0)), "on {threads} threads");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// One task can write to a connection while another is waiting to read from it.
#[test]
fn a_connection_can_be_written_while_another_task_reads_it() -> std::io::Result<()> {
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-conn-shared-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/connection_shared_by_two_tasks.fen");
    let built = build_on_threads(&dir, source, "connection_shared_by_two_tasks")?;
    for threads in ["1", "2"] {
        let mut server = Command::new(&built)
            .env("FENNEC_THREADS", threads)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        let (mut out, port) = port_of(&mut server, threads)?;
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut heard = String::new();
        reader.read_line(&mut heard)?;
        assert_eq!(heard, "from the launched task\n", "on {threads} threads");
        stream.write_all(b"hello\n")?;
        heard.clear();
        reader.read_line(&mut heard)?;
        assert_eq!(heard, "from the round\n", "on {threads} threads");
        let mut rest = String::new();
        out.read_to_string(&mut rest)?;
        assert!(server.wait()?.success(), "on {threads} threads");
        assert_eq!(
            sorted_lines(rest.as_bytes()),
            sorted_lines(b"launched wrote\nround read hello\nafter server\n")
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Runs a fixture on 1, 2, 4 and 8 threads and checks what it printed, in any order.
fn fixture_prints(name: &str, source: &str, wanted: &str) -> std::io::Result<()> {
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-{name}-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let built = build_on_threads(&dir, source, name)?;
    matches_on_workers(&built, name, Some(0), wanted)?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A task's stack limit is its own again after any wait, not that of whatever ran on its thread
/// meanwhile, however it waited.
#[test]
fn a_tasks_stack_limit_is_its_own_after_a_wait() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let source = include_str!("fixtures/workers/stack_limit_after_a_wait.fen");
    fixture_prints(
        "stack_limit_after_a_wait",
        source,
        "first 1 51\nsecond 2 51\nfirst 3 51\nsecond 4 51\ndone\n",
    )
}

/// A stop ends the task it was for: being stopped in a sleep is that task's failure, and doesn't
/// show up in whichever task its thread runs next. The other task waits on its inbox through the
/// stop and is told once it's over, so it doesn't depend on how long anything sleeps.
#[test]
fn a_stopped_task_keeps_its_failure_to_itself() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let source = include_str!("fixtures/workers/stopped_task_keeps_its_failure.fen");
    fixture_prints(
        "stopped_task_keeps_its_failure",
        source,
        "the stopped one is over\nother ended fine 20000\ndone\n",
    )
}

/// A dict's values go with it across a lock and into a task, as its strings do: a list held in one
/// is the thread's own copy, not the address of a block another thread may reuse.
#[test]
fn a_dicts_lists_are_copied_across_a_lock_and_into_a_task() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-dict-lists-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/shared_dict_of_lists.fen");
    let built = build_on_threads(&dir, source, "shared_dict_of_lists")?;
    let first = "[100, 101, 102, 103, 104, 105, 106, 107]";
    let second = "[200, 201, 202, 203, 204, 205, 206, 207]";
    let wanted = format!("lock {first} {second}\n5000\ntask {first} {second}\n");
    matches_on_workers(&built, "shared_dict_of_lists", Some(0), &wanted)?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A task's end takes only the blocks it still has: one it freed, whose address another task on its
/// worker then got for a block of its own, stays with that task.
#[test]
fn a_task_ending_leaves_another_tasks_blocks_alone() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-task-blocks-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/task_end_keeps_others_blocks.fen");
    let built = build_on_threads(&dir, source, "task_end_keeps_others_blocks")?;
    let base = "the same long text for both tasks, more than twenty three bytes in all";
    let size = 2 * base.len() + 1;
    let start = base.get(..12).unwrap_or_default();
    let joined = size + 1;
    let wanted = format!(
        "A freed, length {size}\nB built {size}\nA ends\nB holds: {size} [ {start} ]\n\
         B joined: {joined} [ {start} ]\nB same: True\n{base}{base}2\n"
    );
    matches_on_workers(&built, "task_end_keeps_others_blocks", Some(0), &wanted)?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Long strings with the same text are equal, whichever threads made them.
#[test]
fn long_strings_made_on_different_threads_are_equal() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-equal-strings-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/equal_long_strings.fen");
    let built = build_on_threads(&dir, source, "equal_long_strings")?;
    matches_on_workers(&built, "equal_long_strings", Some(0), "equal 1\nfound 5\n")?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A list or buffer asked for more room than can exist stops the program with a message, rather
/// than wrap around to a small block and write past it.
#[test]
fn asking_for_more_room_than_can_exist_stops_with_a_message() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-huge-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    for (name, source) in [
        ("huge_list", include_str!("fixtures/workers/huge_list.fen")),
        ("huge_reserve", include_str!("fixtures/workers/huge_reserve.fen")),
    ] {
        let built = build_on_threads(&dir, source, name)?;
        let ran = Command::new(&built).output_within()?;
        assert_eq!(ran.status.code(), Some(1), "{name}: {}", String::from_utf8_lossy(&ran.stderr));
        assert!(String::from_utf8_lossy(&ran.stderr).contains("too big"), "{name}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A `parallel` body that waits for a task it launched runs as a parked task, so its worker can run
/// that task meanwhile. It once ran straight on the worker, which then waited for work only it
/// could do, and a few thousand items hung the program.
#[test]
fn ranges_that_wait_for_tasks_they_launched_all_end() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-ranges-launch-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/ranges_that_launch.fen");
    let built = build_on_threads(&dir, source, "ranges_that_launch")?;
    matches_on_workers(&built, "ranges_that_launch", Some(0), "5000 12497500\n")?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What `task_comprehensions.fen` prints for each place it makes its calls from, less the place.
const TASK_COMPREHENSIONS: &str = "\
[7, 0]\n\
[\"a: 8 longer\", \"list: 2 longer\", \"of: 7 longer\", \"words: 1 longer\", \"that: 2 longer\", \"the: 5 longer\", \"pieces: 0 longer\", \"all: 5 longer\", \"read: 2 longer\"]\n\
12 a greeting long enough to need a block of its own, name 11 12\n\
8.583749889959188\n\
TooFar(at=4)\n\
TooFar(at=4)\n\
[\"pieces\", \"words\", \"pieces\", \"words\", \"pieces\", \"words\", \"pieces\", \"words\", \"pieces\"]\n\
piece 0\n\
piece 1\n\
piece 2\n\
piece 3\n\
piece 4\n\
piece 5\n\
[0, 1, 4, 9, 16, 25] [\"a\", \"list\", \"of\", \"words\", \"that\", \"the\", \"pieces\", \"all\", \"read\"] a greeting long enough to need a block of its own name 0\n";

/// A launched task's comprehensions and waiting sums hand their pieces to the workers, as `main`'s
/// do, while the task parks: the program makes the same calls on `main` and in a task, and prints
/// the same for both, at 1, 4 and 16 threads, with the pieces cut as their lists give and cut down
/// to an item each. Its first call's two pieces only both end when they run at once: the first
/// waits for what the second sends. A task once ran its pieces itself, one after another, so that
/// call hung.
///
/// The pieces read copies of what they capture, as a task can't lend its worker's blocks, so the
/// program also prints what it captured after its calls: nothing comes back from a copy.
#[test]
fn a_task_s_comprehensions_run_their_pieces_at_once_as_main_s_do() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-task-comprehensions-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/task_comprehensions.fen");
    let built = build_on_threads(&dir, source, "task_comprehensions")?;
    for (threads, stressed) in
        [("1", false), ("4", false), ("16", false), ("1", true), ("4", true), ("16", true)]
    {
        let mut run = Command::new(&built);
        run.env("FENNEC_THREADS", threads).env("FENNEC_COUNTS", "1");
        if stressed {
            run.env("FENNEC_PARALLEL_STRESS", "1");
        }
        let ran = run.output_within()?;
        let how = format!("on {threads} threads, stressed: {stressed}");
        let said = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(ran.status.code(), Some(0), "{how}: {said}");
        // Nothing's left live: not the copies its pieces read, what failing pieces had made, nor
        // the captured strings some pieces gave back.
        assert!(said.contains(" live 0"), "{how} left blocks live: {said}");
        let printed = String::from_utf8_lossy(&ran.stdout);
        // What its pieces print comes out in any order, so each place's lines are compared sorted.
        let from = |place: &str| {
            let mut lines: Vec<&str> =
                printed.lines().filter_map(|line| line.strip_prefix(place)?.strip_prefix(' ')).collect();
            lines.sort_unstable();
            lines.join("\n")
        };
        let mut wanted: Vec<&str> = TASK_COMPREHENSIONS.lines().collect();
        wanted.sort_unstable();
        assert_eq!(from("main"), wanted.join("\n"), "from main, {how}");
        assert_eq!(from("task"), from("main"), "from a task, {how}");
        assert!(printed.ends_with("done\n"), "{how}: {printed}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What `task_loops.fen` prints for each place it makes its loops from, less the place.
const TASK_LOOPS: &str = "\
piece 0 heard 7\n\
heard [7, 1]\n\
12 a greeting long enough to need a block of its own, name 0 a greeting long enough to need a block of its own, name 11\n\
a greeting long enough to need a block of its own, unit 0 4\n\
a greeting long enough to need a block of its own\n";

/// A launched task's loops over `parallel` hand their pieces to the workers, as `main`'s do, while
/// the task parks: a `for` and three `for ref`s print the same from `main` and from a task, at 1, 4
/// and 16 threads, stressed and not. The first two loops' pieces only both end when they run at
/// once: the first waits for what the second sends. A task once ran a loop's pieces itself, one
/// after another, so the first waited for a send that never came, and the program stopped as a
/// deadlock (#1802).
///
/// The pieces read a copy of what they capture, as a comprehension's do. A `for ref`'s write their
/// items into the copy's list, which the task's list takes back: the strings they wrote are the
/// list's afterwards, and nothing's left live, neither the copy nor the list's old items.
#[test]
fn a_task_s_loops_run_their_pieces_at_once_as_main_s_do() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-task-loops-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/task_loops.fen");
    let built = build_on_threads(&dir, source, "task_loops")?;
    for (threads, stressed) in
        [("1", false), ("4", false), ("16", false), ("1", true), ("4", true), ("16", true)]
    {
        let mut run = Command::new(&built);
        run.env("FENNEC_THREADS", threads).env("FENNEC_COUNTS", "1");
        if stressed {
            run.env("FENNEC_PARALLEL_STRESS", "1");
        }
        let ran = run.output_within()?;
        let how = format!("on {threads} threads, stressed: {stressed}");
        let said = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(ran.status.code(), Some(0), "{how}: {said}");
        assert!(said.contains(" live 0"), "{how} left blocks live: {said}");
        let printed = String::from_utf8_lossy(&ran.stdout);
        let from = |place: &str| {
            let mut lines: Vec<&str> =
                printed.lines().filter_map(|line| line.strip_prefix(place)?.strip_prefix(' ')).collect();
            lines.sort_unstable();
            lines.join("\n")
        };
        let mut wanted: Vec<&str> = TASK_LOOPS.lines().collect();
        wanted.sort_unstable();
        assert_eq!(from("main"), wanted.join("\n"), "from main, {how}");
        assert_eq!(from("task"), from("main"), "from a task, {how}");
        assert!(printed.ends_with("done\n"), "{how}: {printed}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// The pieces of a comprehension take owners of what they capture while they hold a write lock,
/// odd pieces one lock and even ones another, so two do it at once. From a task they read a copy
/// the task made for them, and a piece holding a lock leaves that copy's counts to the runtime, as
/// it does `main`'s blocks: every count comes out right, so nothing's left live at the end. A lent
/// copy was once marked as what a lock guards is, which its holder counts in place: two pieces
/// under two locks then wrote one count at once. `ThreadSanitizer` runs this program too.
#[test]
fn a_task_s_pieces_holding_write_locks_leave_lent_counts_to_the_runtime() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-two-locks-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/pieces_under_two_locks.fen");
    let built = build_on_threads(&dir, source, "pieces_under_two_locks")?;
    let wanted = include_str!("fixtures/workers/pieces_under_two_locks.out");
    for (threads, stressed) in [("4", false), ("16", false), ("16", true)] {
        let mut run = Command::new(&built);
        run.env("FENNEC_THREADS", threads).env("FENNEC_COUNTS", "1");
        if stressed {
            run.env("FENNEC_PARALLEL_STRESS", "1");
        }
        let ran = run.output_within()?;
        let (printed, said) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        let how = format!("on {threads} threads, stressed: {stressed}");
        assert_eq!(ran.status.code(), Some(0), "{how}: {said}");
        assert_eq!(printed, wanted, "{how}");
        assert!(said.contains(" live 0"), "{how} left blocks live: {said}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Locals from before a write lock, changed under it, are let go of as outside it (#2456): under
/// the lock, `fennec_thread` is the lock's owner, so this thread's own blocks went through the
/// counts kept for other threads, which lost them. Appends, a set index, a reassign, a dict, a
/// read beside a change, a lock that fails, a loop of locks and a read lock each left a block live
/// at the end, on any number of threads. `ThreadSanitizer` runs this program too.
#[test]
fn locals_changed_under_a_write_lock_are_let_go_of_as_outside_it() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-outside-locals-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/outside_locals_changed_under_a_lock.fen");
    let built = build_on_threads(&dir, source, "outside_locals_changed_under_a_lock")?;
    let wanted = include_str!("fixtures/workers/outside_locals_changed_under_a_lock.out");
    for threads in ["1", "4", "8"] {
        let ran =
            Command::new(&built).env("FENNEC_THREADS", threads).env("FENNEC_COUNTS", "1").output_within()?;
        let (printed, said) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert_eq!(ran.status.code(), Some(0), "on {threads} threads: {said}");
        assert_eq!(printed, wanted, "on {threads} threads");
        assert!(said.contains(" live 0"), "on {threads} threads it left blocks live: {said}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A task that crashes under a write lock, after an earlier lock called a `ref self` method on the
/// shared value with a computed argument, leaves the value as that lock left it (#2516). The
/// computed argument made the method's place wait for the call, and something after the call took
/// it out a second time, leaving its slot saying it was out: the crash wrote the emptied local
/// over the value, whose next lock found its list and dict gone and crashed the process. The same
/// program with a plain argument is beside it, and one with two such calls in the lock.
/// `ThreadSanitizer` runs all three.
#[test]
fn a_crash_under_a_lock_after_a_ref_call_with_a_computed_argument_keeps_the_value() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-lock-crash-ref-call-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    // The same with two calls in the lock, each of which takes the place out for itself.
    let programs = [
        (
            "lock_crash_after_a_ref_call_computed",
            include_str!("fixtures/workers/lock_crash_after_a_ref_call_computed.fen"),
            include_str!("fixtures/workers/lock_crash_after_a_ref_call_computed.out"),
        ),
        (
            "lock_crash_after_a_ref_call_plain",
            include_str!("fixtures/workers/lock_crash_after_a_ref_call_plain.fen"),
            include_str!("fixtures/workers/lock_crash_after_a_ref_call_plain.out"),
        ),
        (
            "lock_crash_after_two_ref_calls",
            include_str!("fixtures/workers/lock_crash_after_two_ref_calls.fen"),
            include_str!("fixtures/workers/lock_crash_after_two_ref_calls.out"),
        ),
    ];
    for (name, source, wanted) in programs {
        let built = build_on_threads(&dir, source, name)?;
        for threads in ["1", "4", "8"] {
            let ran = Command::new(&built)
                .env("FENNEC_THREADS", threads)
                .env("FENNEC_COUNTS", "1")
                .output_within()?;
            let (printed, said) =
                (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
            assert_eq!(ran.status.code(), Some(0), "{name} on {threads} threads: {said}");
            assert_eq!(printed, wanted, "{name} on {threads} threads");
            assert!(said.contains("the dict has no key \"a\""), "{name} on {threads} threads: {said}");
            assert!(said.contains(" live 0"), "{name} on {threads} threads left blocks live: {said}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A task that's stopped while it's parked in a comprehension passes the stop on to its pieces,
/// which sleep on every worker: each sleep is cut short, the call ends, and the task with it. The
/// pieces sleep for two hours, so a stop that only reached the task would leave the program
/// waiting them out, past this test's limit.
#[test]
fn a_stop_reaches_the_pieces_a_task_s_comprehension_waits_for() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-task-stopped-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/task_comprehension_stopped.fen");
    let built = build_on_threads(&dir, source, "task_comprehension_stopped")?;
    for threads in ["1", "4", "16"] {
        let ran = Command::new(&built).env("FENNEC_THREADS", threads).output_within()?;
        assert_eq!(
            ran.status.code(),
            Some(0),
            "on {threads} threads: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "the stopped one is over\n", "on {threads} threads");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A launched task that crashes stops the code that launched it, where that code is waiting in a
/// comprehension: the waits are its pieces', on other threads, and each is cut short, so the code
/// ends at the `with launch` line, where the crash comes out. The same from `main` and from a task.
#[test]
fn a_crash_of_a_launched_task_stops_the_pieces_its_launcher_waits_for() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-crash-pieces-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/crash_while_pieces_wait.fen");
    let built = build_on_threads(&dir, source, "crash_while_pieces_wait")?;
    let wanted = include_str!("fixtures/workers/crash_while_pieces_wait.out");
    for threads in ["1", "4", "16"] {
        let ran = Command::new(&built).env("FENNEC_THREADS", threads).output_within()?;
        assert_eq!(
            ran.status.code(),
            Some(0),
            "on {threads} threads: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted, "on {threads} threads");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A launched task that fails stops the code that launched it, as a crash does: its launcher,
/// waiting for a reply it will never get though it holds a sender of the replies itself, is cut
/// short there, as is a send waiting for room, and the failure comes out of the `with launch` line.
/// `docs/language.md` says so, and the oracle holds the fixture to the same output.
#[test]
fn a_failure_of_a_launched_task_stops_the_code_that_launched_it() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-failed-waits-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/failed_while_its_launcher_waits.fen");
    let built = build_on_threads(&dir, source, "failed_while_its_launcher_waits")?;
    let wanted = include_str!("fixtures/workers/failed_while_its_launcher_waits.out");
    for threads in ["1", "4", "16"] {
        let ran = Command::new(&built).env("FENNEC_THREADS", threads).output_within()?;
        assert_eq!(
            ran.status.code(),
            Some(0),
            "on {threads} threads: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted, "on {threads} threads");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A workers fixture by its name: the name, its source and what it prints.
macro_rules! workers_fixture {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!("fixtures/workers/", $name, ".fen")),
            include_str!(concat!("fixtures/workers/", $name, ".out")),
        )
    };
}

/// The fixtures `a_task_s_failure_stops_its_block_and_comes_out_of_its_line` runs.
const STOPPED_FIXTURES: [(&str, &str, &str); 9] = [
    workers_fixture!("stop_cuts_a_sleep"),
    workers_fixture!("stop_computes_to_its_next_wait"),
    workers_fixture!("stop_passes_an_outer_task"),
    workers_fixture!("failed_inside_a_task"),
    workers_fixture!("launched_in_a_generator"),
    workers_fixture!("stop_reaches_the_block_s_other_tasks"),
    workers_fixture!("stop_gives_cleanups_a_grace"),
    workers_fixture!("stop_waits_for_a_computing_task"),
    workers_fixture!("round_crash_beside_round"),
];

/// Builds each of `fixtures` in a folder named for `named`, and runs it at 1, 4 and 16 threads, each
/// run giving what it's pinned to.
fn each_runs_as_pinned(named: &str, fixtures: &[(&str, &str, &str)]) -> std::io::Result<()> {
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-{named}-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    for (name, source, wanted) in fixtures {
        let built = build_on_threads(&dir, source, name)?;
        for threads in ["1", "4", "16"] {
            let ran = Command::new(&built).env("FENNEC_THREADS", threads).output_within()?;
            assert_eq!(
                ran.status.code(),
                Some(0),
                "{name} on {threads} threads: {}",
                String::from_utf8_lossy(&ran.stderr)
            );
            assert_eq!(String::from_utf8_lossy(&ran.stdout), *wanted, "{name} on {threads} threads");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A task that fails or crashes stops its block's code at once, and its failure comes out of the
/// `with launch` line: a sleep is cut short; code that's computing runs on to its next wait; a
/// failure passing out through an outer block stops that block's task; the block's other tasks stop
/// though its code's computing; a cleanup after the stop may wait for a second, and is cut short
/// after; the block's end still waits for a task that's computing; and one server round's task
/// crashing stops only that round (#3238). In a generator it ends the generator, and was said to be
/// a bug in Fennec. `docs/language.md` says so, and each output is worked
/// out from it.
#[test]
fn a_task_s_failure_stops_its_block_and_comes_out_of_its_line() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    each_runs_as_pinned("stopped-blocks", &STOPPED_FIXTURES)
}

/// A task that returns closes its inbox, as one that crashes or fails does: a send to it fails with
/// `Closed` while a ticker beside it still runs. Before, the send waited for room for good.
#[test]
fn a_task_s_inbox_closes_when_it_returns() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    each_runs_as_pinned(
        "inbox-on-return",
        &[workers_fixture!("returned_task_closes_its_inbox_beside_a_ticker")],
    )
}

/// A launched task can serve: its rounds read what it gave them, and other tasks on its worker go on
/// meanwhile.
#[test]
fn a_launched_task_can_serve() -> std::io::Result<()> {
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-serve-task-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/serve_from_a_task.fen");
    let built = build_on_threads(&dir, source, "serve_from_a_task")?;
    for threads in ["1", "2", "4"] {
        let mut server = Command::new(&built)
            .env("FENNEC_THREADS", threads)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        let mut out = BufReader::new(server.stdout.take().ok_or_else(|| std::io::Error::other("no stdout"))?);
        let mut port = String::new();
        out.read_line(&mut port)?;
        let port: u16 = port.trim().parse().map_err(std::io::Error::other)?;
        for line in ["one", "two", "last"] {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
            stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
            stream.write_all(format!("{line}\n").as_bytes())?;
            let mut back = String::new();
            BufReader::new(stream).read_line(&mut back)?;
            assert_eq!(
                back,
                format!(
                    "a greeting long enough to need a block of its own: {line}, the first name, also long enough and the second say hi\n"
                ),
                "on {threads} threads"
            );
        }
        let mut rest = String::new();
        out.read_to_string(&mut rest)?;
        let ended = server.wait_with_output()?;
        assert!(ended.status.success(), "on {threads} threads: {}", String::from_utf8_lossy(&ended.stderr));
        assert_eq!(rest, "the server ended\ndone the second\n", "on {threads} threads");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// An HTTP request from a `parallel` round parks its task while it waits, so the worker it was on
/// serves meanwhile: requests from rounds to a server in the same program, and a server whose
/// rounds call another, are answered at any number of threads. A request once held its worker, so
/// two rounds' requests to the program's own server timed out at 2 and 4 threads and hung at 1.
#[test]
fn http_requests_from_rounds_park_rather_than_hold_their_worker() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-http-rounds-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/http_requests_from_rounds.fen");
    let built = build_on_threads(&dir, source, "http_requests_from_rounds")?;
    let wanted = "from main: 200 the back's answer\n".to_owned()
        + &"from a round: 200 the back's answer\n".repeat(4)
        + &"through the front: 200 the front heard 200 the back's answer\n".repeat(4)
        + "the front: 200 stopped\nthe back: 200 the back's answer\n";
    matches_on_workers(&built, "http_requests_from_rounds", Some(0), &wanted)?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A hundred requests from `parallel` rounds to a server in the same program, whose handler makes
/// a call that takes one of the runtime's blocking threads: all are answered, at any number of
/// threads. A request holds a blocking thread only while its connection opens. It once held one
/// until it was answered, so as many requests as there were blocking threads held them all, no
/// handler got one, and every request ran out its time: eight were enough.
///
/// A hundred is more than the 64 blocking threads and under the 128 connections the Mac keeps
/// waiting for a server to accept. With three hundred, a loaded machine left the server's accepts
/// behind, the queue overflowed and the Mac reset the rest: 37 and 126 of 300 in two runs (#1903).
#[test]
fn requests_from_rounds_leave_the_blocking_threads_to_the_handlers_they_wait_for() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-http-posts-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/http_posts_while_handlers_block.fen");
    let built = build_on_threads(&dir, source, "http_posts_while_handlers_block")?;
    matches_on_workers(&built, "http_posts_while_handlers_block", Some(0), "100 of 100 answered\nstopped\n")?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A server's round in each kind of wait, when the task serving it is stopped, and what each
/// program prints: the round's first line, `main`'s answer, and the end. A round is cancelled when
/// its server stops, and fails as stopped at whatever wait it's in, so it goes no further.
///
/// `sleep` is no program on Windows, so the round running it is Unix only.
pub(crate) fn stopped_rounds() -> Vec<(&'static str, &'static str, &'static str)> {
    STOPPED_ROUNDS.iter().chain(UNIX_STOPPED_ROUNDS.iter()).copied().collect()
}

/// The rounds of `STOPPED_ROUNDS` that only Unix has.
#[cfg(unix)]
const UNIX_STOPPED_ROUNDS: [(&str, &str, &str); 1] =
    [("another program", include_str!("fixtures/stopped_rounds/stopprocess.fen"), "the slow one began")];

/// The rounds of `STOPPED_ROUNDS` that only Unix has: none elsewhere.
#[cfg(not(unix))]
const UNIX_STOPPED_ROUNDS: [(&str, &str, &str); 0] = [];

const STOPPED_ROUNDS: [(&str, &str, &str); 12] = [
    ("sleep", include_str!("fixtures/stopped_rounds/stophandler.fen"), "the slow one began"),
    ("sleeps in a loop", include_str!("fixtures/stopped_rounds/stopspin.fen"), "the slow one began"),
    ("sleeps for ever", include_str!("fixtures/stopped_rounds/stopforever.fen"), "the slow one began"),
    ("its own block's end", include_str!("fixtures/stopped_rounds/stoplaunch.fen"), "the slow one began"),
    ("a channel", include_str!("fixtures/stopped_rounds/stopchannel.fen"), "the slow one began"),
    (
        "a database another holds",
        include_str!("fixtures/stopped_rounds/stopsqlite.fen"),
        "the slow one began",
    ),
    ("a lock, then a sleep", include_str!("fixtures/stopped_rounds/stoplock.fen"), "the slow one counted"),
    ("its cleanup's wait", include_str!("fixtures/stopped_rounds/stopcleanup.fen"), "the slow one began 1"),
    (
        "a database's turn another has",
        include_str!("fixtures/stopped_rounds/stopturn.fen"),
        "the late one began",
    ),
    ("a blocking job", include_str!("fixtures/stopped_rounds/stophash.fen"), "the slow one began"),
    (
        "its own connection",
        include_str!("fixtures/stopped_rounds/stopconn.fen"),
        "the quiet one connected True",
    ),
    ("a server of its own", include_str!("fixtures/stopped_rounds/stopserving.fen"), "the slow one began"),
];

/// What a program of `STOPPED_ROUNDS` prints, the round's line `first`: `stoplock.fen` counts the
/// round it saw, and `stopcleanup.fen`'s cleanup begins.
pub(crate) fn stopped_round_printed(name: &str, first: &str) -> String {
    let end = if name == "a lock, then a sleep" { "the server is over 1" } else { "the server is over" };
    let cleanup = if name == "its cleanup's wait" { "the cleanup began\n" } else { "" };
    format!("{first}\nhello /one\n{cleanup}{end}\n")
}

/// A server's round that's asleep, at its own block's end, running another program, pausing for a
/// database, past a lock, or waiting its turn at a database's connection, when the task serving it
/// is stopped, ends there, quietly, at 1 and 4 threads. A round's sleep, its block's end, a
/// program's wait and a database's pause went on as if they'd ended, so it printed what it never
/// should have, and a round that slept in a loop never ended, nor did its program (#1915). A
/// channel's wait already ended it. One stopped waiting its turn ran its statement once the turn
/// before it ended (#1951). One stopped in its cleanup's wait said its cleanup crashed (#1948). A
/// blocking job and a read of the round's own connection let it go on too, and a round serving a
/// server of its own never ended (#1950).
#[test]
fn a_round_stopped_in_any_wait_ends_there() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-stopped-rounds-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    for (at, (name, source, first)) in stopped_rounds().into_iter().enumerate() {
        let built = build_on_threads(&dir, source, &format!("stopped_{at}"))?;
        for threads in ["1", "4"] {
            let ran =
                Command::new(&built).env("FENNEC_THREADS", threads).current_dir(&dir).output_within()?;
            let said = String::from_utf8_lossy(&ran.stderr);
            assert_eq!(ran.status.code(), Some(0), "{name} on {threads} threads: {said}");
            assert_eq!(
                sorted_lines(&ran.stdout),
                sorted_lines(stopped_round_printed(name, first).as_bytes()),
                "{name} on {threads} threads: {said}"
            );
            assert!(!said.contains("error"), "{name} on {threads} threads: {said}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A server's round stopped while it waits its turn at a file, which another round's read has,
/// doesn't read it, at 1 and 4 threads: `main` reads the line the late round would have. The file is
/// the program's standard input, which gets its two lines only seconds later, once the round's
/// been stopped. The read was done once the read before it ended (#1951). Unix only, for
/// `/dev/stdin`.
#[cfg(unix)]
#[test]
fn a_round_stopped_waiting_its_turn_at_a_file_doesnt_read_it() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-stopped-turn-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/stopped_rounds/stopturnfile.fen");
    let built = build_on_threads(&dir, source, "stopturnfile")?;
    for threads in ["1", "4"] {
        let ran = Command::new("sh")
            .arg("-c")
            .arg("(sleep 3; printf 'one\\ntwo\\n') | \"$0\"")
            .arg(&built)
            .env("FENNEC_THREADS", threads)
            .current_dir(&dir)
            .output_within()?;
        let said = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(ran.status.code(), Some(0), "on {threads} threads: {said}");
        assert_eq!(
            sorted_lines(&ran.stdout),
            sorted_lines(b"the late one began\nhello /one\nthe server is over\n"),
            "on {threads} threads: {said}"
        );
        assert!(!said.contains("error"), "on {threads} threads: {said}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A launched task stopped after the turn it waited for at a database was handed to it, but before
/// it ran, doesn't run its insert. Its worker took the hand-over's wake ahead of the stop, and the
/// task did the work and went on (#1988). No timing: `main` stops it only once it hears the query
/// before it has ended. At 1 thread only, where the task's worker is the busy one: with more, it
/// has a worker of its own, which runs its insert before the stop comes, as it should.
#[test]
fn a_task_stopped_once_its_turn_was_handed_over_does_no_work() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-handed-turn-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let built = build_on_threads(&dir, include_str!("fixtures/handed_turn.fen"), "handed_turn")?;
    let ran = Command::new(&built).env("FENNEC_THREADS", "1").current_dir(&dir).output_within()?;
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(0), "{said}");
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "the late one began\nthe slow query's task counted on True\nthe insert was never run\n",
        "{said}"
    );
    assert!(!said.contains("error"), "{said}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A server's round serving a server of its own ends, and so does its program, at 1, 2, 4 and 16
/// threads, in each order the stop can come: two rounds on two workers each serving one, a round
/// that began to serve after the stop was sent, and one cancelled where it made way, which then
/// served. Each waited, holding its worker, for workers to leave its server, which they couldn't
/// while it did, so none ended (#2004). From Fable 5.2's review of #1993.
#[test]
fn a_round_serving_a_server_of_its_own_ends_whenever_the_stop_comes() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-own-servers-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let one = "the slow one began\nhello /one\nthe server is over\n";
    let programs = [
        (
            "twoserving",
            include_str!("fixtures/stopped_rounds/twoserving.fen"),
            "a slow one began\na slow one began\nhello /one\nthe server is over\n",
        ),
        ("lockthenserve", include_str!("fixtures/stopped_rounds/lockthenserve.fen"), one),
        ("tickthenserve", include_str!("fixtures/stopped_rounds/tickthenserve.fen"), one),
    ];
    for (name, source, printed) in programs {
        let built = build_on_threads(&dir, source, name)?;
        for threads in ["1", "2", "4", "16"] {
            let ran =
                Command::new(&built).env("FENNEC_THREADS", threads).current_dir(&dir).output_within()?;
            let said = String::from_utf8_lossy(&ran.stderr);
            assert_eq!(ran.status.code(), Some(0), "{name} on {threads} threads: {said}");
            assert_eq!(
                sorted_lines(&ran.stdout),
                sorted_lines(printed.as_bytes()),
                "{name} on {threads} threads: {said}"
            );
            assert!(!said.contains("error"), "{name} on {threads} threads: {said}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A launched task can read every constant the program has, not only its strings.
#[test]
fn a_task_reads_the_programs_constants() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-constants-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/constants_in_a_task.fen");
    let built = build_on_threads(&dir, source, "constants_in_a_task")?;
    let list = "[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]";
    let wanted =
        format!("a constant title long enough to live in a block of its own 10 {list}\ndone {list}\n");
    matches_on_workers(&built, "constants_in_a_task", Some(0), &wanted)?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What a read lock's method makes holding a `shared` value's strings, a list made under it among
/// them, is the reader's own once the lock is let go: each string prints, and isn't blank.
#[test]
fn what_a_read_lock_gives_back_holds_strings_the_reader_can_print() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-read-out-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = include_str!("fixtures/workers/shared_read_out.fen");
    matches_what_was_pinned_on_workers(&dir, "shared_read_out", source)?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn a_worker_failing_under_a_lock_ends_the_program() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-failing-under-lock-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    for (name, fields) in [("numbers", ""), ("blocks", "    names = [\"x\"]\n")] {
        let source = format!(
            "struct Counter:\n    total = 0\n{fields}\n\
             def main(stdout: Stdout):\n    shared one = Counter()\n    \
             mut items = [n for n in range(50_000)]\n    for ref item in parallel(items):\n        \
             lock one as ref x:\n            x.total = 100 // (item - 25_000)\n        item += 1\n    \
             stdout.print(len(items))\n"
        );
        let built = build_on_threads(&dir, &source, name)?;
        for threads in ["1", "4"] {
            let ran = Command::new(&built).env("FENNEC_THREADS", threads).output_within()?;
            assert_eq!(ran.status.code(), Some(1), "{name} on {threads} threads");
            let said = String::from_utf8_lossy(&ran.stderr);
            assert!(said.contains("error:"), "{name} on {threads} threads: {said}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A body changing, through places, its own copy of what the caller holds: each block on the way
/// is the caller's until it's copied, from the root down, and the caller's stays as it was.
const CHANGED_PLACES: &str = include_str!("fixtures/workers/places.fen");

/// The same with built-ins and waiting to take a place out: a lent item and a lent grid's, changed
/// through methods, `append` reading the root, `extend`, `pop`, `insert`, and given what came from them.
const LENT_PLACES: &str = include_str!("fixtures/workers/places_lent.fen");

/// Enums and structs in place holding lists, read by workers from what the caller holds, which
/// retains those lists through the checks for who owns them: a tree holding itself through a list
/// with a long string inside, a copy of its list appended to, a struct in a list holding a tree,
/// and a struct's list changed by a `for mut` body.
const THROUGH_LISTS: &str = include_str!("fixtures/workers/through_lists.fen");

/// A map walked with no list made: captured by a body, where every thread reads the caller's, and
/// changed and walked by a `for mut` body, which has a copy of its own.
const WALKS: &str = include_str!("fixtures/workers/walks.fen");

/// Rounds that `continue`, `break` and a failure end, changing their items or not.
const ROUNDS_LEFT_EARLY: &str = include_str!("fixtures/workers/rounds_left_early.fen");

/// Lists, sets, dicts and sums of what an `if` keeps, and of what can fail.
const WHAT_RANGES_KEEP: &str = include_str!("fixtures/workers/what_ranges_keep.fen");

/// Generators over `parallel` whose items read the text and lists that the reader made, which only its
/// own thread can find unless they're lent.
const STREAMS_OF_TEXT: &str = include_str!("fixtures/workers/streams_of_text.fen");

/// What such generators make, kept once they're done: it may lean on what was lent to make it.
const STREAMS_KEPT: &str = include_str!("fixtures/workers/streams_kept.fen");

/// The reader changes what such a generator reads while it's being read, and leaves it early.
const STREAMS_READ_WHILE_CHANGED: &str = include_str!("fixtures/workers/streams_read_while_changed.fen");

/// A server: what's captured is read from the thread that's waiting, each connection answers until
/// the other side is done, and how a task fails ends only that task.
const SERVER: &str = "\
from std.net import Connection, NetError

def deep(n: int) -> int:
    if n == 0:
        return 0
    # Held across the call, so the call stays a call.
    kept = [n]
    return deep(n - 1) + 1 + kept[0] - n

def waited(connection: Connection) -> str:
    _ = connection.read_line(timeout=20ms) except error:
        return error.message()
    return \"heard something\"

def answer(connection: Connection, greeting: str, marks: list[str]) -> int fails NetError:
    connection.write(greeting + \"\\n\")?
    mut count = 0
    for line in connection.lines()?:
        if line == \"divide\":
            connection.write(\"dividing\\n\")?
            count += 1 // (count - count)
        elif line == \"deep\":
            connection.write(f\"{deep(2000)}\\n\")?
        elif line == \"too deep\":
            connection.write(\"going deep\\n\")?
            connection.write(f\"{deep(100000000)}\\n\")?
        elif line == \"wait\":
            connection.write(waited(connection) + \"\\n\")?
        else:
            connection.write(line + marks[0] + \"\\n\")?
        count += 1
    return count

def main(net: Net, stdout: Stdout) fails NetError:
    greeting = \"hello from \" + str(1 + 1)
    marks = [\"!\"]
    with net.listen(0)? as server:
        stdout.print(server.port)
        for connection in parallel(server):
            count = answer(connection, greeting, marks) except error:
                stdout.print(\"failed\", error.message())
                continue
            stdout.print(\"answered\", count, connection.peer != \"\")
";

/// One client's whole talk with a server: each line sent, what came back, and the end.
fn talk(port: u16, lines: &[&str]) -> std::io::Result<Vec<String>> {
    use std::io::{BufRead, BufReader, Write};
    let stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut read = || -> std::io::Result<String> {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        Ok(line.trim_end().to_owned())
    };
    let mut heard = vec![read()?];
    for line in lines {
        writeln!(&stream, "{line}")?;
        heard.push(read()?);
    }
    Ok(heard)
}

#[test]
fn a_native_server_runs_each_connection_as_its_own_task() -> std::io::Result<()> {
    use std::io::{BufRead, BufReader};
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir =
        fennec_temp::Temp::at(std::env::temp_dir().join(format!("fennec-server-{}", std::process::id())));
    std::fs::create_dir_all(&dir)?;
    let executable = build_on_threads(&dir, SERVER, "server")?;
    let mut server = Running(
        Command::new(&executable)
            .env("FENNEC_THREADS", "4")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?,
    );
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    let greeting = "hello from 2";
    let clients: Vec<_> = (0..50)
        .map(|at| {
            std::thread::spawn(move || {
                talk(port, &[&format!("line {at}"), "deep", "wait", &format!("again {at}")])
            })
        })
        .collect();
    for (at, client) in clients.into_iter().enumerate() {
        let heard = client.join().map_err(|_| std::io::ErrorKind::Other)??;
        let line = format!("line {at}!");
        let again = format!("again {at}!");
        assert_eq!(heard, [greeting, &line, "2000", "gave up after 0.02s", &again]);
    }
    // A failure ends only its own task, running out of stack too, and the server goes on.
    assert_eq!(talk(port, &["divide"])?, [greeting, "dividing"]);
    assert_eq!(talk(port, &["too deep"])?, [greeting, "going deep"]);
    assert_eq!(talk(port, &["after"])?, [greeting, "after!"]);
    // Each says why, and where in the server's source, once it gets there (#2045).
    let (says, said) = std::sync::mpsc::channel();
    let errors = BufReader::new(server.0.stderr.take().ok_or(std::io::ErrorKind::BrokenPipe)?);
    std::thread::spawn(move || errors.lines().map_while(Result::ok).try_for_each(|line| says.send(line)));
    let wait = crate::executables::WALL_DEADLINE;
    let (mut lines, mut places) = (Vec::new(), 0);
    while lines.len() < 2 || places < 2 {
        match said.recv_timeout(wait) {
            Ok(line) if line.starts_with("error: ") => lines.push(Ok(line)),
            Ok(line) => {
                places += usize::from(line.trim_start().starts_with("--> ") && line.contains("server.fen:"));
            }
            Err(error) => {
                lines.push(Err(error));
                places += 1;
            }
        }
    }
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    lines.sort_by_key(|line| line.as_ref().is_ok_and(|line| line.contains("nested")));
    // A crash ends only its connection's task, which the first line says (#3001).
    let wanted = [
        "error: a task crashed: division by zero".to_owned(),
        "error: a task crashed: calls nested too deeply".to_owned(),
    ];
    assert_eq!(lines, wanted.map(Ok), "{lines:?}");
    Ok(())
}

/// A server whose connections share a counter: one fails inside a `lock` on it.
const SERVER_HOLDING: &str = "\
from std.net import Connection, NetError

struct Counter:
    total = 0

def answer(connection: Connection, counter: shared Counter) -> int fails NetError:
    connection.write(\"ready\\n\")?
    for line in connection.lines()?:
        if line == \"fail\":
            lock counter as ref held:
                held.total += 100
                held.total = 1 // (held.total - held.total)
        else:
            mut total = 0
            lock counter as ref held:
                held.total += 1
                total = held.total
            connection.write(f\"{total}\\n\")?
    return 0

def main(net: Net, stdout: Stdout) fails NetError:
    shared counter = Counter()
    with net.listen(0)? as server:
        stdout.print(server.port)
        for connection in parallel(server):
            _ = answer(connection, counter) except error:
                stdout.print(\"failed\", error.message())
                continue
            stdout.print(\"answered\")
";

/// A connection's task that crashes while it holds a lock ends only itself: the lock's changes are
/// put back first, so the next connection sees none of them, and the server goes on.
#[test]
fn a_server_task_crashing_under_a_lock_rolls_back_and_the_server_goes_on() -> std::io::Result<()> {
    use std::io::{BufRead as _, BufReader};
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-server-holding-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let executable = build_on_threads(&dir, SERVER_HOLDING, "server")?;
    let mut server = Running(
        Command::new(&executable)
            .env("FENNEC_THREADS", "4")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?,
    );
    let port: u16 = server.first_line()?.trim().parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    assert_eq!(talk(port, &["count"])?, ["ready", "1"]);
    let failing = std::thread::spawn(move || talk(port, &["fail"]));
    let _ = failing.join();
    // The crashed round's `+= 100` was put back, and the next round is answered.
    let after = talk(port, &["count"]);
    // The crash is said just after its connection closes, so the next round can be answered first:
    // the server is stopped once it's said, or after a while.
    let (says, said) = std::sync::mpsc::channel();
    let errors = BufReader::new(server.0.stderr.take().ok_or(std::io::ErrorKind::BrokenPipe)?);
    std::thread::spawn(move || errors.lines().map_while(Result::ok).try_for_each(|line| says.send(line)));
    let mut lines = Vec::new();
    while let Ok(line) = said.recv_timeout(crate::executables::WALL_DEADLINE) {
        let crash = line.contains("division by zero");
        lines.push(line);
        if crash {
            break;
        }
    }
    server.0.kill()?;
    let _ = server.0.wait()?;
    std::fs::remove_dir_all(&dir)?;
    let said = lines.join("\n");
    assert_eq!(after?, ["ready", "2"], "{said}");
    assert!(said.contains("division by zero"), "{said}");
    Ok(())
}

#[test]
fn every_parallel_program_prints_what_it_should_on_real_threads() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-stress-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let programs = [
        ("non_ascii", NON_ASCII),
        ("lent", LENT_BLOCKS),
        ("own_text", OWN_TEXT),
        ("places", CHANGED_PLACES),
        ("places_lent", LENT_PLACES),
        ("through_lists", THROUGH_LISTS),
        ("walks", WALKS),
        ("rounds_left_early", ROUNDS_LEFT_EARLY),
        ("what_ranges_keep", WHAT_RANGES_KEEP),
        ("streams_of_text", STREAMS_OF_TEXT),
        ("streams_kept", STREAMS_KEPT),
        ("streams_read_while_changed", STREAMS_READ_WHILE_CHANGED),
    ];
    for (name, source) in programs {
        matches_what_was_pinned_on_workers(&dir, name, source)?;
    }
    // Too much to pin, so it's written out here.
    matches_on_workers(&build_on_threads(&dir, PRINTS, "prints")?, "prints", Some(0), &prints_wanted())?;
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut covered = Vec::new();
    for entry in std::fs::read_dir(examples)? {
        let path = entry?.path();
        let source = std::fs::read_to_string(&path).unwrap_or_default();
        let name = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        // A server's example needs a network, and is covered by what it calls. An example prints
        // what its `.out` says.
        if source.contains("parallel(") && !source.contains("Net") {
            let wanted = std::fs::read_to_string(path.with_extension("out"))?;
            matches_on_workers(&build_on_threads(&dir, &source, &name)?, &name, Some(0), &wanted)?;
            covered.push(name);
        }
    }
    std::fs::remove_dir_all(&dir)?;
    assert!(covered.len() >= 3, "only {covered:?} use `parallel`");
    Ok(())
}

/// Strings of one size with their characters in different places, let go of between calls, so a
/// later one can have the address of an earlier one. A worker reading the caller's string keeps
/// where it got to, and has to forget that when the range ends.
const CHARACTER_PLACES: &str = include_str!("fixtures/workers/character_places.fen");

#[test]
fn a_worker_forgets_where_it_got_to_in_a_string_when_its_range_ends() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-places-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let places = build_on_threads(&dir, CHARACTER_PLACES, "places")?;
    let ran = Command::new(&places).env("FENNEC_THREADS", "4").output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "373332\n");
    Ok(())
}

/// A constant read on workers is worked out once, on the calling thread, before any of them starts.
/// It holds a string too long to fit in a header and a list, read in a body and passed to a runtime
/// call, so counting on a worker has blocks of the caller's to count.
#[test]
fn workers_read_a_constant_the_calling_thread_worked_out() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-parallel-worked-out-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = "LONG = f\"{1 + 1} and then a string too long to fit in a header\"\n\
                  WORDS = [\"a\", \"b\", LONG]\n\n\
                  def main(stdout: Stdout):\n    mut counts = [at for at in range(2000)]\n    for ref count in parallel(counts):\n        count = len(LONG) + len(WORDS) + len(WORDS[2].upper())\n    stdout.print(sum(counts), LONG, len(WORDS))\n    mut mine = WORDS\n    mine.append(\"mine\")\n    stdout.print(len(mine), len(WORDS))\n";
    let executable = build_on_threads(&dir, source, "constants")?;
    let ran = Command::new(&executable).env("FENNEC_THREADS", "4").output_within()?;
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    let pinned_outcome = pinned_outcome("constants")?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), pinned_outcome.0);
    assert!(ran.stdout.starts_with(b"1"), "{}", String::from_utf8_lossy(&ran.stdout));
    Ok(())
}

/// What a stream's items count as they're made, and how far ahead of its reader that ever got.
const STREAM_COUNTER: &str = "\
struct Made:
    count = 0
    most_ahead = 0

def made(seen: shared Made, x: int) -> int:
    lock seen as ref held:
        held.count += 1
    return x * 3

def ahead(seen: shared Made, read: int) -> int:
    lock seen as ref held:
        if held.count - read > held.most_ahead:
            held.most_ahead = held.count - read
        return held.most_ahead

def made_so_far(seen: shared Made) -> int:
    lock seen as held:
        return held.count

";

/// `(f(x) for x in parallel(xs))` comes in the list's order, and a slow reader holds the workers
/// back: they never get more than a window of chunks ahead of it, here well under half the list.
#[test]
fn a_stream_comes_in_order_and_its_workers_wait_for_its_reader() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-stream-order-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = format!(
        "{STREAM_COUNTER}def main(stdout: Stdout):
    shared seen = Made()
    xs = [n for n in range(400_000)]
    mut read = 0
    mut in_order = True
    mut most = 0
    for y in (made(seen, x) for x in parallel(xs)):
        if y != read * 3:
            in_order = False
        read += 1
        slow = sum(step % 7 for step in range(40))
        most = ahead(seen, read) + slow * 0
    stdout.print(read, in_order, most < 200_000, most > 0)
    return
"
    );
    let built = build_on_threads(&dir, &source, "order")?;
    for threads in ["1", "4", "16"] {
        let ran = Command::new(&built).env("FENNEC_THREADS", threads).output_within()?;
        let printed = String::from_utf8_lossy(&ran.stdout);
        // On more than one thread the workers do run ahead, so it's the window that holds them.
        let wanted = if threads == "1" { "400000 True True " } else { "400000 True True True\n" };
        assert!(
            printed.starts_with(wanted),
            "{threads} threads: {printed} {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A `break` out of a stream ends it: the chunks running then finish, and none starts after, so
/// what's been made stays what it was once the loop is left.
#[test]
fn a_break_out_of_a_stream_lets_its_running_chunks_finish_and_starts_no_more() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-stream-break-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = format!(
        "{STREAM_COUNTER}def main(stdout: Stdout):
    shared seen = Made()
    xs = [n for n in range(400_000)]
    mut first = -1
    for y in (made(seen, x) for x in parallel(xs)):
        if y == 30:
            first = y
            break
    after = made_so_far(seen)
    spin = sum(step % 3 for step in range(3_000_000))
    later = made_so_far(seen)
    stdout.print(first, after == later, after >= 11, after < 400_000, spin > 0)
    return
"
    );
    let built = build_on_threads(&dir, &source, "broken")?;
    for threads in ["1", "4", "16"] {
        let ran = Command::new(&built)
            .env("FENNEC_THREADS", threads)
            .env("FENNEC_PARALLEL_STRESS", "1")
            .output_within()?;
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "30 True True True True\n",
            "{threads} threads: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// An item that fails stops the stream and the program, at the item's place: nothing after it is
/// read, and what was printed before comes out.
#[test]
fn an_item_that_fails_cuts_a_stream_short() -> std::io::Result<()> {
    if !ready() || !threads_runtime_built() {
        return Ok(());
    }
    let dir = fennec_temp::Temp::at(
        std::env::temp_dir().join(format!("fennec-stream-fails-{}", std::process::id())),
    );
    std::fs::create_dir_all(&dir)?;
    let source = "def risky(x: int) -> int:
    return 1000 // (x - 150_000)

def total(xs: list[int]) -> int:
    mut running = 0
    for y in (risky(x) for x in parallel(xs)):
        running += y
    return running

def main(stdout: Stdout):
    xs = [n for n in range(300_000)]
    stdout.print(\"before\")
    stdout.print(total(xs))
    stdout.print(\"after\")
    return
";
    let built = build_on_threads(&dir, source, "fails")?;
    for threads in ["1", "4", "16"] {
        let ran = Command::new(&built)
            .env("FENNEC_THREADS", threads)
            .env("FENNEC_PARALLEL_STRESS", "1")
            .output_within()?;
        let said = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "before\n", "{threads} threads: {said}");
        assert!(
            said.starts_with("error: ") && said.contains("1000 // (x - 150_000)"),
            "{threads} threads: {said}"
        );
        assert_eq!(ran.status.code(), Some(1), "{threads} threads: {said}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
